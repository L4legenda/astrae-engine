use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    time::Duration,
};

use astrae_assets::{
    Assets,
    authoring::{Document, resolve_asset, resolve_asset_ref},
    files as project_files,
    model::{AlphaMode, ModelMeshId, PbrMaterialId, Texture},
};
use egui::{ColorImage, Context, TextureHandle};
use glam::{Mat4, Vec2, Vec3};

const WIDTH: usize = 224;
const HEIGHT: usize = 140;
const UPLOADS_PER_FRAME: usize = 4;

#[derive(Clone, Copy)]
pub enum Kind {
    Model,
    Scene,
    Image,
}

struct Job {
    root: PathBuf,
    path: PathBuf,
    kind: Kind,
    revision: u64,
    generation: u64,
}

struct Complete {
    path: PathBuf,
    pixels: Option<ColorImage>,
    generation: u64,
}

struct Worker {
    jobs: SyncSender<Job>,
    completed: Receiver<Complete>,
    generation: Arc<AtomicU64>,
}

struct Cached {
    image: CachedImage,
    last_seen: u64,
}

enum CachedImage {
    Pending(u64),
    Ready(Option<TextureHandle>),
}

struct VisibleCards {
    folder: PathBuf,
    query: String,
    entries: Range<usize>,
}

#[derive(Default)]
pub struct Thumbnails {
    worker: Option<Worker>,
    entries: HashMap<PathBuf, Cached>,
    revision: u64,
    visible: Option<VisibleCards>,
    generation: u64,
    upload_frame: u64,
    uploads: usize,
}

impl Thumbnails {
    pub fn focus(
        &mut self,
        ctx: &Context,
        revision: u64,
        folder: &Path,
        query: &str,
        entries: Range<usize>,
    ) {
        let refreshed = revision != self.revision;
        if refreshed
            || !self.visible.as_ref().is_some_and(|current| {
                current.folder == folder && current.query == query && current.entries == entries
            })
        {
            self.visible = Some(VisibleCards {
                folder: folder.to_owned(),
                query: query.to_owned(),
                entries,
            });
            self.invalidate_jobs();
        }
        self.update(ctx, revision);
    }

    pub fn suspend(&mut self) {
        if self.visible.take().is_some() {
            self.invalidate_jobs();
        }
    }

    fn invalidate_jobs(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(worker) = &self.worker {
            worker.generation.store(self.generation, Ordering::Relaxed);
        }
    }

    fn update(&mut self, ctx: &Context, revision: u64) {
        if revision != self.revision {
            self.revision = revision;
            self.entries.clear();
        }
        let frame = ctx.cumulative_frame_nr();
        if self.upload_frame != frame {
            self.upload_frame = frame;
            self.uploads = 0;
        }
        if let Some(worker) = &self.worker {
            while self.uploads < UPLOADS_PER_FRAME {
                let Ok(complete) = worker.completed.try_recv() else {
                    break;
                };
                if complete.generation == self.generation
                    && let Some(entry) = self.entries.get_mut(&complete.path)
                {
                    entry.image = CachedImage::Ready(complete.pixels.map(|pixels| {
                        self.uploads += 1;
                        ctx.load_texture(
                            complete.path.display().to_string(),
                            pixels,
                            egui::TextureOptions::LINEAR,
                        )
                    }));
                }
            }
            if self.uploads == UPLOADS_PER_FRAME {
                ctx.request_repaint();
            }
        }
        if self.entries.len() > 128 {
            self.entries
                .retain(|_, item| frame.saturating_sub(item.last_seen) < 120);
        }
    }

    pub fn image(
        &mut self,
        ctx: &Context,
        root: &Path,
        path: &Path,
        kind: Kind,
    ) -> Option<&TextureHandle> {
        let frame = ctx.cumulative_frame_nr();
        let worker = self.worker.get_or_insert_with(|| {
            let (jobs, waiting) = mpsc::sync_channel::<Job>(24);
            let (finished, completed) = mpsc::channel();
            let ctx = ctx.clone();
            let generation = Arc::new(AtomicU64::new(self.generation));
            let current = generation.clone();
            std::thread::spawn(move || {
                // Reuse decoded models and textures between cards of the same
                // folder/revision (three clinic scenes share most assets).
                let mut cached_root = PathBuf::new();
                let mut cached_revision = u64::MAX;
                let mut cached_folder = PathBuf::new();
                let mut cached_assets = Assets::default();
                for job in waiting {
                    if job.generation != current.load(Ordering::Relaxed) {
                        continue;
                    }
                    let folder = job.path.parent().map(Path::to_path_buf).unwrap_or_default();
                    if cached_root != job.root
                        || cached_revision != job.revision
                        || cached_folder != folder
                    {
                        cached_root.clone_from(&job.root);
                        cached_revision = job.revision;
                        cached_folder = folder;
                        cached_assets = Assets::default();
                    }
                    let pixels =
                        thumbnail_with_assets(&job.root, &job.path, job.kind, &mut cached_assets);
                    if job.generation != current.load(Ordering::Relaxed) {
                        continue;
                    }
                    if finished
                        .send(Complete {
                            path: job.path,
                            pixels,
                            generation: job.generation,
                        })
                        .is_err()
                    {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
            Worker {
                jobs,
                completed,
                generation,
            }
        });
        if self.entries.get(path).is_none_or(|entry| {
            matches!(entry.image, CachedImage::Pending(generation) if generation != self.generation)
        }) {
            match worker.jobs.try_send(Job {
                root: root.to_owned(),
                path: path.to_owned(),
                kind,
                revision: self.revision,
                generation: self.generation,
            }) {
                Ok(()) => {
                    self.entries.insert(path.to_owned(), Cached {
                        image: CachedImage::Pending(self.generation),
                        last_seen: frame,
                    });
                }
                Err(TrySendError::Full(_)) => ctx.request_repaint_after(Duration::from_millis(20)),
                Err(TrySendError::Disconnected(_)) => {}
            }
        }
        let entry = self.entries.get_mut(path)?;
        entry.last_seen = frame;
        match &entry.image {
            CachedImage::Ready(texture) => texture.as_ref(),
            CachedImage::Pending(_) => None,
        }
    }
}

#[cfg(test)]
fn thumbnail(root: &Path, relative: &Path, kind: Kind) -> Option<ColorImage> {
    let mut assets = Assets::default();
    thumbnail_with_assets(root, relative, kind, &mut assets)
}

fn thumbnail_with_assets(
    root: &Path,
    relative: &Path,
    kind: Kind,
    assets: &mut Assets,
) -> Option<ColorImage> {
    let path = resolve_asset(root, relative).ok()?;
    let file_size = path.metadata().ok()?.len();
    if file_size > 64 << 20 {
        return None;
    }
    if matches!(kind, Kind::Image) {
        let mut reader = image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 << 20);
        reader.limits(limits);
        let resized = reader.decode().ok()?.thumbnail(356, 222).into_rgba8();
        return Some(ColorImage::from_rgba_unmultiplied(
            [resized.width() as usize, resized.height() as usize],
            resized.as_raw(),
        ));
    }
    let drawables = if matches!(kind, Kind::Model) {
        load_model_drawables(assets, &path, Mat4::IDENTITY)?
    } else {
        let doc = if project_files::is_native_scene(&path) {
            Document::open(&path, root).ok()?
        } else {
            Document::from_legacy(&path, root).ok()?
        };
        let poses = doc.world_poses().ok()?;
        let mut drawables = Vec::new();
        for node in doc.nodes.iter().take(256) {
            let (matrix, visible) = poses[&node.id];
            if !visible || is_ceiling(&node.name) {
                continue;
            }
            let Some(relative) = &node.mesh else {
                continue;
            };
            let Ok(resolved) = resolve_asset_ref(root, relative, node.mesh_uid.as_deref()) else {
                continue;
            };
            if let Some(mut added) = load_model_drawables(assets, &resolved, matrix) {
                drawables.append(&mut added);
            }
        }
        drawables
    };
    render(assets, &drawables, matches!(kind, Kind::Scene))
}

/// Scene thumbnails show the interior like a cutaway; ceilings would hide it.
fn is_ceiling(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("ceiling") || name.contains("потолок") || name.contains("roof")
}

/// One material-bearing primitive for the CPU thumbnail rasterizer.
struct Drawable {
    mesh: ModelMeshId,
    material: PbrMaterialId,
    transform: Mat4,
    joints: Option<Vec<Mat4>>,
}

fn load_model_drawables(assets: &mut Assets, path: &Path, matrix: Mat4) -> Option<Vec<Drawable>> {
    let model_id = assets.load_model(path).ok()?;
    let model = assets.model(model_id);
    let rest = model.rest_pose();
    let node_matrices = model.world_matrices(&rest);
    let joint_sets: Vec<Vec<Mat4>> = (0..model.skins.len())
        .map(|skin| model.joint_matrices(skin, &node_matrices))
        .collect();
    let mut out = Vec::new();
    for (node, node_matrix) in model.nodes.iter().zip(&node_matrices) {
        if !node.visible || node.primitives.is_empty() {
            continue;
        }
        if let Some(skin) = node.skin {
            let joints = joint_sets.get(skin).cloned();
            for primitive in &node.primitives {
                out.push(Drawable {
                    mesh: primitive.mesh,
                    material: primitive.material,
                    transform: matrix,
                    joints: joints.clone(),
                });
            }
        } else {
            let transform = matrix * node_matrix * node.mesh_transform;
            for primitive in &node.primitives {
                out.push(Drawable {
                    mesh: primitive.mesh,
                    material: primitive.material,
                    transform,
                    joints: None,
                });
            }
        }
    }
    Some(out)
}

#[derive(Clone, Copy)]
struct ThumbVertex {
    screen: Vec3,
    uv: Vec2,
    shade: f32,
    tint: Vec3,
}

fn render(assets: &Assets, objects: &[Drawable], scene: bool) -> Option<ColorImage> {
    const TRIANGLE_LIMIT: usize = 100_000;
    let triangles: usize = objects
        .iter()
        .map(|drawable| assets.model_mesh(drawable.mesh).indices.len() / 3)
        .sum();
    if triangles == 0 || triangles > TRIANGLE_LIMIT {
        return None;
    }
    let toward = if scene {
        Vec3::new(0.42, 0.62, 0.96).normalize()
    } else {
        Vec3::new(0.67, 0.5, 0.94).normalize()
    };
    let right = Vec3::Y.cross(toward).normalize();
    let up = toward.cross(right);
    let project = |p: Vec3| Vec3::new(p.dot(right), p.dot(up), p.dot(toward));
    let key = (toward * 0.55 - right * 0.55 + up).normalize();
    let (mut min, mut max) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let mut geometry: Vec<Vec<ThumbVertex>> = Vec::with_capacity(objects.len());
    for drawable in objects {
        let mesh = assets.model_mesh(drawable.mesh);
        let normal_matrix = drawable.transform.inverse().transpose();
        let joint_matrices: Option<Vec<Mat4>> = drawable.joints.as_ref().map(|joints| {
            joints
                .iter()
                .map(|joint| drawable.transform * *joint)
                .collect()
        });
        let mut vertices = Vec::with_capacity(mesh.vertices.len());
        for vertex in &mesh.vertices {
            let local_position = Vec3::from_array(vertex.position);
            let local_normal = Vec3::from_array(vertex.normal);
            let (world, normal) = if let Some(joints) = &joint_matrices {
                let mut skin = Mat4::ZERO;
                for weight in 0..4 {
                    let amount = vertex.weights[weight];
                    if amount > 0.0
                        && let Some(joint) = joints.get(vertex.joints[weight] as usize)
                    {
                        skin += *joint * amount;
                    }
                }
                if skin == Mat4::ZERO {
                    (local_position, local_normal)
                } else {
                    (
                        skin.transform_point3(local_position),
                        skin.transform_vector3(local_normal),
                    )
                }
            } else {
                (
                    drawable.transform.transform_point3(local_position),
                    normal_matrix.transform_vector3(local_normal),
                )
            };
            let normal = normal.normalize_or_zero();
            let position = project(world);
            min = min.min(position);
            max = max.max(position);
            let shade = 0.32 + 0.68 * normal.dot(key).max(0.0);
            vertices.push(ThumbVertex {
                screen: position,
                uv: Vec2::from_array(vertex.uv),
                shade,
                tint: Vec3::new(vertex.color[0], vertex.color[1], vertex.color[2]),
            });
        }
        geometry.push(vertices);
    }
    let bounds = max - min;
    if !bounds.is_finite() {
        return None;
    }
    let scale =
        (WIDTH as f32 * 0.81 / bounds.x.max(1e-6)).min(HEIGHT as f32 * 0.78 / bounds.y.max(1e-6));
    let center = (min + max) * 0.5;
    let mut remaining_pixels = 12_000_000usize;
    let mut depth = vec![f32::NEG_INFINITY; WIDTH * HEIGHT];
    let mut pixels = background(scene);
    for (drawable, vertices) in objects.iter().zip(geometry) {
        let mesh = assets.model_mesh(drawable.mesh);
        for indices in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [indices[0], indices[1], indices[2]].map(|index| {
                let vertex = vertices[index as usize];
                let position = (vertex.screen - center) * scale;
                ThumbVertex {
                    screen: Vec3::new(
                        WIDTH as f32 * 0.5 + position.x,
                        HEIGHT as f32 * 0.5 - position.y,
                        position.z,
                    ),
                    ..vertex
                }
            });
            rasterize(
                &mut pixels,
                &mut depth,
                [a, b, c],
                assets,
                drawable.material,
                &mut remaining_pixels,
            )?;
        }
    }
    Some(ColorImage::new([WIDTH, HEIGHT], pixels))
}

fn background(scene: bool) -> Vec<egui::Color32> {
    let mut pixels = Vec::with_capacity(WIDTH * HEIGHT);
    for y in 0..HEIGHT {
        let t = y as f32 / HEIGHT as f32;
        let (top, bottom) = if scene {
            (Vec3::new(170., 178., 204.), Vec3::new(102., 120., 151.))
        } else {
            (Vec3::new(31., 35., 48.), Vec3::new(17., 20., 29.))
        };
        let color = top
            .lerp(bottom, t)
            .to_array()
            .map(|component| component as u8);
        pixels.extend(std::iter::repeat_n(
            egui::Color32::from_rgb(color[0], color[1], color[2]),
            WIDTH,
        ));
    }
    pixels
}

fn rasterize(
    pixels: &mut [egui::Color32],
    depth: &mut [f32],
    triangle: [ThumbVertex; 3],
    assets: &Assets,
    material_id: PbrMaterialId,
    remaining_pixels: &mut usize,
) -> Option<()> {
    let [a, b, c] = triangle.map(|vertex| vertex.screen.truncate());
    let edge = |a: Vec2, b: Vec2| a.perp_dot(b);
    let area = edge(b - a, c - a);
    if area.abs() < 1e-4 {
        return Some(());
    }
    let min = a.min(b).min(c).max(Vec2::ZERO);
    let max = a
        .max(b)
        .max(c)
        .min(Vec2::new((WIDTH - 1) as f32, (HEIGHT - 1) as f32));
    let (x_min, y_min) = (min.x as usize, min.y as usize);
    let (x_max, y_max) = (max.x.ceil() as usize, max.y.ceil() as usize);
    if x_min > x_max || y_min > y_max {
        return Some(());
    }
    *remaining_pixels = remaining_pixels.checked_sub((x_max - x_min + 1) * (y_max - y_min + 1))?;
    let material = assets.pbr_material(material_id);
    let texture = material.base_color_texture.map(|id| assets.texture(id));
    let base = Vec3::new(
        material.base_color[0],
        material.base_color[1],
        material.base_color[2],
    );
    let alpha = material.base_color[3];
    let emissive = Vec3::from_array(material.emissive);
    let unlit = material.unlit;
    let blend = matches!(material.alpha_mode, AlphaMode::Blend | AlphaMode::Add);
    for y in y_min..=y_max {
        for x in x_min..=x_max {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let weights =
                Vec3::new(edge(b - p, c - p), edge(c - p, a - p), edge(a - p, b - p)) / area;
            if weights.min_element() < -0.001 {
                continue;
            }
            let index = y * WIDTH + x;
            let z = weights.dot(Vec3::from_array(triangle.map(|vertex| vertex.screen.z)));
            if z <= depth[index] {
                continue;
            }
            depth[index] = z;
            let uv = Vec2::new(
                weights.dot(Vec3::new(
                    triangle[0].uv.x,
                    triangle[1].uv.x,
                    triangle[2].uv.x,
                )),
                weights.dot(Vec3::new(
                    triangle[0].uv.y,
                    triangle[1].uv.y,
                    triangle[2].uv.y,
                )),
            );
            let shade = weights.dot(Vec3::from_array(triangle.map(|vertex| vertex.shade)));
            let tint = Vec3::new(
                weights.dot(Vec3::new(
                    triangle[0].tint.x,
                    triangle[1].tint.x,
                    triangle[2].tint.x,
                )),
                weights.dot(Vec3::new(
                    triangle[0].tint.y,
                    triangle[1].tint.y,
                    triangle[2].tint.y,
                )),
                weights.dot(Vec3::new(
                    triangle[0].tint.z,
                    triangle[1].tint.z,
                    triangle[2].tint.z,
                )),
            );
            let mut color = base;
            let mut coverage = alpha;
            if let Some(texture) = texture {
                let sample = sample_texture(texture, uv);
                let (r, g, b) = if texture.srgb {
                    (
                        srgb_to_linear(sample[0]),
                        srgb_to_linear(sample[1]),
                        srgb_to_linear(sample[2]),
                    )
                } else {
                    (sample[0], sample[1], sample[2])
                };
                color *= Vec3::new(r, g, b);
                coverage *= sample[3];
            }
            color *= tint;
            let light = if unlit { 1.0 } else { shade };
            let color = color * light + emissive * 0.35;
            if coverage < 0.08 {
                continue;
            }
            let out = [gamma(color.x), gamma(color.y), gamma(color.z)];
            if blend {
                let dst = pixels[index];
                let inverse = 1.0 - coverage;
                pixels[index] = egui::Color32::from_rgb(
                    (out[0] as f32 * coverage + dst.r() as f32 * inverse) as u8,
                    (out[1] as f32 * coverage + dst.g() as f32 * inverse) as u8,
                    (out[2] as f32 * coverage + dst.b() as f32 * inverse) as u8,
                );
            } else {
                pixels[index] = egui::Color32::from_rgb(out[0], out[1], out[2]);
            }
        }
    }
    Some(())
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn gamma(channel: f32) -> u8 {
    (255.0 * channel.clamp(0.0, 1.0).powf(1.0 / 2.2)) as u8
}

fn sample_texture(texture: &Texture, uv: Vec2) -> [f32; 4] {
    if texture.width == 0 || texture.height == 0 {
        return [1.0; 4];
    }
    let width = texture.width as i32;
    let height = texture.height as i32;
    let u = uv.x.rem_euclid(1.0) * width as f32 - 0.5;
    let v = uv.y.rem_euclid(1.0) * height as f32 - 0.5;
    let x0 = u.floor() as i32;
    let y0 = v.floor() as i32;
    let fx = u - x0 as f32;
    let fy = v - y0 as f32;
    let texel = |x: i32, y: i32| -> [f32; 4] {
        let x = x.rem_euclid(width) as usize;
        let y = y.rem_euclid(height) as usize;
        let index = (y * width as usize + x) * 4;
        [
            texture.rgba[index] as f32 / 255.0,
            texture.rgba[index + 1] as f32 / 255.0,
            texture.rgba[index + 2] as f32 / 255.0,
            texture.rgba[index + 3] as f32 / 255.0,
        ]
    };
    let c00 = texel(x0, y0);
    let c10 = texel(x0 + 1, y0);
    let c01 = texel(x0, y0 + 1);
    let c11 = texel(x0 + 1, y0 + 1);
    let mut out = [0.0f32; 4];
    for channel in 0..4 {
        let top = c00[channel] + (c10[channel] - c00[channel]) * fx;
        let bottom = c01[channel] + (c11[channel] - c01[channel]) * fx;
        out[channel] = top + (bottom - top) * fy;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the local Clinic of Desires project assets"]
    fn clinic_thumbnails_use_materials() {
        let root = PathBuf::from(std::env::var("ASTRAE_CLINIC_ASSETS").unwrap_or_else(|_| {
            "/Users/l4legenda/Projects/Clinic-of-desires-astrae/assets".into()
        }));
        let mut assets = Assets::default();
        for name in [
            "levels/doctor_office.scene",
            "levels/clinic_corridor.scene",
            "levels/clinic_toilet.scene",
        ] {
            let start = std::time::Instant::now();
            let image = thumbnail_with_assets(&root, Path::new(name), Kind::Scene, &mut assets)
                .unwrap_or_else(|| panic!("{name}: thumbnail"));
            eprintln!("{name}: {:?}", start.elapsed());
            assert_eq!(image.size, [WIDTH, HEIGHT]);
            let (mut cool, mut varied) = (0usize, 0usize);
            for pixel in &image.pixels {
                let [r, g, b, _] = pixel.to_array();
                if g as i32 > r as i32 + 12 {
                    cool += 1;
                }
                if r.abs_diff(120) > 15 || g.abs_diff(100) > 20 || b.abs_diff(120) > 20 {
                    varied += 1;
                }
            }
            eprintln!("{name}: cool={cool} varied={varied}");
            let out = format!(
                "/tmp/astrae-thumb-{}.png",
                Path::new(name).file_stem().unwrap().to_string_lossy()
            );
            let raw: Vec<u8> = image
                .pixels
                .iter()
                .flat_map(|pixel| pixel.to_array())
                .collect();
            image::RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, raw)
                .unwrap()
                .save(&out)
                .unwrap();
            eprintln!("saved {out}");
            assert!(
                cool > 100,
                "{name}: textured thumbnail has teal/green surfaces"
            );
            assert!(varied > 1000, "{name}: thumbnail is not a flat clay colour");
        }
        // Textured and skinned model cards use the same material-aware path.
        for name in [
            "models/pill_box/pill_box.glb",
            "scenes/desk_handbook.glb",
            "scenes/character/body.glb",
        ] {
            let start = std::time::Instant::now();
            let image = thumbnail_with_assets(&root, Path::new(name), Kind::Model, &mut assets)
                .unwrap_or_else(|| panic!("{name}: model thumbnail"));
            eprintln!("{name}: {:?}", start.elapsed());
            let out = format!(
                "/tmp/astrae-thumb-model-{}.png",
                Path::new(name).file_stem().unwrap().to_string_lossy()
            );
            let raw: Vec<u8> = image
                .pixels
                .iter()
                .flat_map(|pixel| pixel.to_array())
                .collect();
            image::RgbaImage::from_raw(WIDTH as u32, HEIGHT as u32, raw)
                .unwrap()
                .save(&out)
                .unwrap();
            eprintln!("saved {out}");
        }
    }

    #[test]
    #[ignore = "requires the local Clinic of Desires project assets"]
    fn browser_thumbnail_worker_delivers_textured_scenes() {
        let root = PathBuf::from(std::env::var("ASTRAE_CLINIC_ASSETS").unwrap_or_else(|_| {
            "/Users/l4legenda/Projects/Clinic-of-desires-astrae/assets".into()
        }));
        let ctx = egui::Context::default();
        let mut thumbnails = Thumbnails::default();
        for name in [
            "levels/doctor_office.scene",
            "levels/clinic_corridor.scene",
            "levels/clinic_toilet.scene",
        ] {
            let start = std::time::Instant::now();
            let deadline = start + std::time::Duration::from_secs(15);
            loop {
                thumbnails.update(&ctx, 0);
                if thumbnails
                    .image(&ctx, &root, Path::new(name), Kind::Scene)
                    .is_some()
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "{name}: worker did not deliver a thumbnail"
                );
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            eprintln!("{name}: worker thumbnail in {:?}", start.elapsed());
        }
    }

    #[test]
    fn switching_folders_discards_old_jobs_and_limits_uploads_per_frame() {
        let ctx = Context::default();
        let (jobs, _) = mpsc::sync_channel(1);
        let (send, completed) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let mut thumbnails = Thumbnails {
            worker: Some(Worker {
                jobs,
                completed,
                generation: generation.clone(),
            }),
            ..Default::default()
        };
        thumbnails.focus(&ctx, 0, Path::new("old"), "", 0..5);
        let stale_generation = generation.load(Ordering::Relaxed);
        thumbnails.focus(&ctx, 0, Path::new("new"), "", 0..5);
        let active_generation = generation.load(Ordering::Relaxed);
        assert_ne!(stale_generation, active_generation);
        let mut queue = |path: PathBuf, generation| {
            thumbnails.entries.insert(
                path.clone(),
                Cached {
                    image: CachedImage::Pending(generation),
                    last_seen: 0,
                },
            );
            send.send(Complete {
                path,
                pixels: Some(ColorImage::filled([1, 1], egui::Color32::WHITE)),
                generation,
            })
            .unwrap();
        };
        let old = Path::new("old/icon.png");
        queue(old.to_owned(), stale_generation);
        for i in 0..5 {
            queue(PathBuf::from(format!("new/{i}.png")), active_generation);
        }
        let ready = |thumbs: &Thumbnails| {
            thumbs
                .entries
                .values()
                .filter(|entry| matches!(entry.image, CachedImage::Ready(Some(_))))
                .count()
        };
        thumbnails.update(&ctx, 0);
        thumbnails.update(&ctx, 0);
        assert_eq!(ready(&thumbnails), 4);
        let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
        thumbnails.update(&ctx, 0);
        assert_eq!(ready(&thumbnails), 5);
        assert!(matches!(
            thumbnails.entries[old].image,
            CachedImage::Pending(_)
        ));
    }

    #[test]
    fn renders_fbx_geometry_in_the_model_thumbnail() {
        let directory = tempfile::tempdir().unwrap();
        let path = Path::new("triangle.fbx");
        std::fs::write(
            directory.path().join(path),
            include_bytes!("../../assets/tests/fixtures/triangle.fbx"),
        )
        .unwrap();
        let image = thumbnail(directory.path(), path, Kind::Model).expect("FBX thumbnail");
        assert_eq!(image.size, [WIDTH, HEIGHT]);
        assert!(image.pixels.windows(2).any(|pair| pair[0] != pair[1]));
    }
}
