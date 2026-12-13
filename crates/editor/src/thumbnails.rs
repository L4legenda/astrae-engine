use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender},
};

use astrae_assets::{
    Assets, Mesh,
    authoring::{Document, native, resolve_asset},
};
use egui::{ColorImage, Context, TextureHandle};
use glam::{Mat4, Vec2, Vec3};

use crate::{files, import};

const WIDTH: usize = 224;
const HEIGHT: usize = 140;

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
}

struct Complete {
    path: PathBuf,
    pixels: Option<ColorImage>,
    revision: u64,
}

struct Worker {
    jobs: SyncSender<Job>,
    completed: Receiver<Complete>,
}

struct Cached {
    texture: Option<TextureHandle>,
    last_seen: u64,
}

#[derive(Default)]
pub struct Thumbnails {
    worker: Option<Worker>,
    entries: HashMap<PathBuf, Cached>,
    revision: u64,
}

impl Thumbnails {
    pub fn update(&mut self, ctx: &Context, revision: u64) {
        if revision != self.revision {
            self.revision = revision;
            self.entries.clear();
        }
        if let Some(worker) = &self.worker {
            for complete in worker.completed.try_iter() {
                if complete.revision == self.revision
                    && let Some(entry) = self.entries.get_mut(&complete.path)
                {
                    entry.texture = complete.pixels.map(|pixels| {
                        ctx.load_texture(
                            complete.path.display().to_string(),
                            pixels,
                            egui::TextureOptions::LINEAR,
                        )
                    });
                }
            }
        }
        if self.entries.len() > 128 {
            let frame = ctx.cumulative_frame_nr();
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
            std::thread::spawn(move || {
                for job in waiting {
                    let pixels = thumbnail(&job.root, &job.path, job.kind);
                    if finished
                        .send(Complete {
                            path: job.path,
                            pixels,
                            revision: job.revision,
                        })
                        .is_err()
                    {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
            Worker { jobs, completed }
        });
        if !self.entries.contains_key(path)
            && worker
                .jobs
                .try_send(Job {
                    root: root.to_owned(),
                    path: path.to_owned(),
                    kind,
                    revision: self.revision,
                })
                .is_ok()
        {
            self.entries.insert(
                path.to_owned(),
                Cached {
                    texture: None,
                    last_seen: frame,
                },
            );
        }
        let entry = self.entries.get_mut(path)?;
        entry.last_seen = frame;
        entry.texture.as_ref()
    }
}

fn thumbnail(root: &Path, relative: &Path, kind: Kind) -> Option<ColorImage> {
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
    let mut assets = Assets::default();
    let drawables = if matches!(kind, Kind::Model) {
        let mesh = assets.load_mesh(&path).ok()?;
        let color = model_color(&path).unwrap_or(Vec3::new(0.56, 0.58, 0.66));
        vec![(mesh, Mat4::IDENTITY, color)]
    } else {
        let doc = if native::is_source(&path) || native::is_packed(&path) {
            native::open(&path, root).ok().or_else(|| {
                let legacy = native::legacy_json(&path).ok()??;
                Some(import::project_legacy(&legacy, root).ok()?.0)
            })?
        } else if files::is_scene(&path) {
            Document::read(&path).ok()?
        } else {
            Document::from_legacy(&path, root).ok()?
        };
        let poses = doc.world_poses().ok()?;
        let mut drawables = Vec::new();
        for node in doc.nodes.iter().take(256) {
            let (matrix, visible) = poses[&node.id];
            if let Some(relative) = node.mesh.as_ref().filter(|_| visible)
                && let Ok(mesh_path) = resolve_asset(root, relative)
                && let Ok(mesh) = assets.load_mesh(&mesh_path)
            {
                drawables.push((mesh, matrix, Vec3::from_array(node.color)));
            }
        }
        drawables
    };
    render(
        &drawables
            .iter()
            .map(|(mesh, model, color)| (assets.mesh(*mesh), *model, *color))
            .collect::<Vec<_>>(),
        matches!(kind, Kind::Scene),
    )
}

fn model_color(path: &Path) -> Option<Vec3> {
    let file = gltf::Gltf::open(path).ok()?;
    let material = file.meshes().next()?.primitives().next()?.material();
    let [r, g, b, _] = material.pbr_metallic_roughness().base_color_factor();
    Some(Vec3::new(r, g, b))
}

fn render(objects: &[(&Mesh, Mat4, Vec3)], scene: bool) -> Option<ColorImage> {
    const TRIANGLE_LIMIT: usize = 100_000;
    let triangles: usize = objects
        .iter()
        .map(|(mesh, _, _)| mesh.indices.len() / 3)
        .sum();
    if triangles == 0 || triangles > TRIANGLE_LIMIT {
        return None;
    }
    let toward = Vec3::new(0.67, 0.5, 0.94).normalize();
    let right = Vec3::Y.cross(toward).normalize();
    let up = toward.cross(right);
    let project = |p: Vec3| Vec3::new(p.dot(right), p.dot(up), p.dot(toward));
    let (mut min, mut max) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let geometry: Vec<_> = objects
        .iter()
        .map(|(mesh, model, color)| {
            let normal_matrix = model.inverse().transpose();
            let vertices = mesh
                .vertices
                .iter()
                .map(|vertex| {
                    let position = project(model.transform_point3(vertex.position.into()));
                    min = min.min(position);
                    max = max.max(position);
                    let normal = normal_matrix
                        .transform_vector3(vertex.normal.into())
                        .normalize_or_zero();
                    (position, normal)
                })
                .collect::<Vec<_>>();
            (mesh, vertices, *color)
        })
        .collect();
    let bounds = max - min;
    let scale =
        (WIDTH as f32 * 0.81 / bounds.x.max(1e-6)).min(HEIGHT as f32 * 0.78 / bounds.y.max(1e-6));
    let center = (min + max) * 0.5;
    let key = (toward * 0.55 - right * 0.55 + up).normalize();
    let mut remaining_pixels = 12_000_000;
    let mut depth = vec![f32::NEG_INFINITY; WIDTH * HEIGHT];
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
    for (mesh, vertices, color) in geometry {
        let points: Vec<_> = vertices
            .into_iter()
            .map(|(position, normal)| {
                let p = (position - center) * scale;
                (
                    Vec3::new(WIDTH as f32 * 0.5 + p.x, HEIGHT as f32 * 0.5 - p.y, p.z),
                    0.27 + 0.73 * normal.dot(key).max(0.),
                )
            })
            .collect();
        for indices in mesh.indices.chunks_exact(3) {
            let [a, b, c] =
                [indices[0], indices[1], indices[2]].map(|index| points[index as usize]);
            rasterize(
                &mut pixels,
                &mut depth,
                [a, b, c],
                color,
                &mut remaining_pixels,
            )?;
        }
    }
    Some(ColorImage::new([WIDTH, HEIGHT], pixels))
}

fn rasterize(
    pixels: &mut [egui::Color32],
    depth: &mut [f32],
    triangle: [(Vec3, f32); 3],
    color: Vec3,
    remaining_pixels: &mut usize,
) -> Option<()> {
    let [a, b, c] = triangle.map(|(p, _)| p.truncate());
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
    for y in y_min..=y_max {
        for x in x_min..=x_max {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let weights =
                Vec3::new(edge(b - p, c - p), edge(c - p, a - p), edge(a - p, b - p)) / area;
            if weights.min_element() < -0.001 {
                continue;
            }
            let index = y * WIDTH + x;
            let z = weights.dot(Vec3::from_array(triangle.map(|(p, _)| p.z)));
            if z <= depth[index] {
                continue;
            }
            depth[index] = z;
            let intensity = weights.dot(Vec3::from_array(triangle.map(|(_, s)| s)));
            let [r, g, b] = (color * intensity)
                .to_array()
                .map(|v| (255. * v.clamp(0., 1.).powf(1. / 2.2)) as u8);
            pixels[index] = egui::Color32::from_rgb(r, g, b);
        }
    }
    Some(())
}
