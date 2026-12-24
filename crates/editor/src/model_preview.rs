//! Shared, CPU-side model projection for file cards and transparent image layers.
//! Both go through the asset loader, including the skin, material and texture caches.
use anyhow::{Context, Result, ensure};
use astrae_assets::{
    Assets,
    authoring::Character,
    model::{AlphaMode, Model, ModelMeshId, NodePose, PbrMaterialId, Texture},
};
use egui::ColorImage;
use glam::{Mat4, Vec2, Vec3};
use std::path::Path;

pub const WIDTH: usize = 224;
pub const HEIGHT: usize = 140;
/// Shared deformation and material bindings for image layers and file previews.
pub struct Drawable {
    pub(crate) mesh: ModelMeshId,
    pub(crate) material: PbrMaterialId,
    pub(crate) transform: Mat4,
    pub(crate) joints: Option<Vec<Mat4>>,
}

pub fn load_model_drawables(
    assets: &mut Assets,
    path: &Path,
    matrix: Mat4,
    character: Option<&Character>,
) -> Result<Vec<Drawable>> {
    let model_id = match character {
        Some(actor) => assets.load_model_scene(path, actor.model_scene)?,
        None => assets.load_model(path)?,
    };
    let model = assets.model(model_id);
    let rest = model.rest_pose();
    Ok(collect_drawables(model, &rest, matrix, character))
}

pub(crate) fn drawables(model: &Model, poses: &[NodePose], matrix: Mat4) -> Vec<Drawable> {
    collect_drawables(model, poses, matrix, None)
}

fn collect_drawables(
    model: &Model,
    poses: &[NodePose],
    matrix: Mat4,
    character: Option<&Character>,
) -> Vec<Drawable> {
    let node_matrices = model.world_matrices(poses);
    let joint_sets: Vec<Vec<Mat4>> = (0..model.skins.len())
        .map(|skin| model.joint_matrices(skin, &node_matrices))
        .collect();
    let mut out = Vec::new();
    for (node, node_matrix) in model.nodes.iter().zip(&node_matrices) {
        if !node.visible || node.primitives.is_empty() {
            continue;
        }
        // The worker reuses imports across cards. Keep outfit visibility local
        // to this instance without caching a new copy of the rig for each edit.
        if character.is_some_and(|actor| {
            actor
                .wardrobe
                .iter()
                .any(|item| !item.worn && item.node == node.name)
        }) {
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
    out
}

#[derive(Clone, Copy)]
struct ThumbVertex {
    screen: Vec3,
    uv: Vec2,
    shade: f32,
    tint: Vec3,
}

struct Geometry {
    vertices: Vec<Vec<ThumbVertex>>,
    min: Vec3,
    max: Vec3,
}

fn project_model(
    assets: &Assets,
    objects: &[Drawable],
    toward: Vec3,
    key: Vec3,
) -> Option<Geometry> {
    let right = Vec3::Y.cross(toward).normalize();
    let up = toward.cross(right);
    let project = |p: Vec3| Vec3::new(p.dot(right), p.dot(up), p.dot(toward));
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
    (max - min).is_finite().then_some(Geometry {
        vertices: geometry,
        min,
        max,
    })
}

pub fn render(assets: &Assets, objects: &[Drawable], scene: bool) -> Result<ColorImage> {
    // Detailed rigs can exceed 100k triangles even in a one-character scene.
    // Bound geometry separately from the rasterizer's pixel budget.
    const TRIANGLE_LIMIT: usize = 500_000;
    let triangles: usize = objects
        .iter()
        .map(|drawable| assets.model_mesh(drawable.mesh).indices.len() / 3)
        .sum();
    ensure!(triangles > 0, "Нет видимой геометрии для превью");
    ensure!(
        triangles <= TRIANGLE_LIMIT,
        "Слишком много треугольников для превью ({triangles} из {TRIANGLE_LIMIT})"
    );
    let toward = if scene {
        Vec3::new(0.42, 0.62, 0.96).normalize()
    } else {
        Vec3::new(0.67, 0.5, 0.94).normalize()
    };
    let right = Vec3::Y.cross(toward).normalize();
    let up = toward.cross(right);
    let key = (toward * 0.55 - right * 0.55 + up).normalize();
    let Geometry {
        min,
        max,
        vertices: geometry,
    } = project_model(assets, objects, toward, key)
        .context("Не удалось определить границы модели")?;
    let bounds = max - min;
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
                [WIDTH, HEIGHT],
                [a, b, c],
                assets,
                drawable.material,
                &mut remaining_pixels,
            )
            .context("Превышен лимит отрисовки превью")?;
        }
    }
    Ok(ColorImage::new([WIDTH, HEIGHT], pixels))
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
    size: [usize; 2],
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
        .min(Vec2::new((size[0] - 1) as f32, (size[1] - 1) as f32));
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
            let index = y * size[0] + x;
            let z = weights.dot(Vec3::from_array(triangle.map(|vertex| vertex.screen.z)));
            if z <= depth[index] {
                continue;
            }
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
            depth[index] = z;
            let out = [gamma(color.x), gamma(color.y), gamma(color.z)];
            if blend {
                let dst = pixels[index];
                let inverse = 1. - coverage;
                pixels[index] = egui::Color32::from_rgba_premultiplied(
                    (out[0] as f32 * coverage + dst.r() as f32 * inverse) as u8,
                    (out[1] as f32 * coverage + dst.g() as f32 * inverse) as u8,
                    (out[2] as f32 * coverage + dst.b() as f32 * inverse) as u8,
                    (coverage * 255. + dst.a() as f32 * inverse).round() as u8,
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

pub struct Framing {
    pub pivot: Vec3,
    pub scale: f32,
}

pub fn framing(assets: &Assets, model: &Model, size: astrae_paint::geom::Size) -> Option<Framing> {
    let objects = drawables(model, &model.rest_pose(), Mat4::IDENTITY);
    let Geometry { min, max, .. } = project_model(assets, &objects, Vec3::Z, Vec3::Y)?;
    let extent = (max - min).truncate().max_element();
    if extent < 1e-6 {
        return None;
    }
    Some(Framing {
        pivot: (min + max) * 0.5,
        scale: 0.6 * (size.width.min(size.height) as f32) / extent,
    })
}

/// Project the same geometry that drives the rig overlay. Clip the depth
/// buffer to the visible model instead of allocating a canvas-sized target.
pub fn transparent(
    assets: &Assets,
    model: &Model,
    pose: &[NodePose],
    matrix: Mat4,
    size: astrae_paint::geom::Size,
    quality: bool,
) -> Option<astrae_paint::raster::Surface> {
    use astrae_paint::{color::PixelFormat, geom::Rect, raster::Surface};
    let objects = drawables(model, pose, matrix);
    let Geometry { min, max, vertices } = project_model(
        assets,
        &objects,
        Vec3::Z,
        Vec3::new(-0.45, 0.74, 0.59).normalize(),
    )?;
    let area = Rect::new(
        min.x.floor() as i32,
        (-max.y).floor() as i32,
        max.x.ceil() as i32,
        (-min.y).ceil() as i32,
    )
    .intersect(&Rect::from_size(size));
    let mut surface = Surface::new(PixelFormat::RGBA8);
    if area.is_empty() {
        return Some(surface);
    }
    let factor = if quality && area.size().area() < 2_097_152 {
        2
    } else {
        1
    };
    let (width, height) = (
        area.width() as usize * factor,
        area.height() as usize * factor,
    );
    let mut pixels = vec![egui::Color32::TRANSPARENT; width * height];
    let mut depth = vec![f32::NEG_INFINITY; width * height];
    let mut budget = 240_000_000;
    for (part, mut batch) in objects.iter().zip(vertices) {
        for v in &mut batch {
            v.screen.x = (v.screen.x - area.x0 as f32) * factor as f32;
            v.screen.y = (-v.screen.y - area.y0 as f32) * factor as f32;
        }
        for t in assets.model_mesh(part.mesh).indices.chunks_exact(3) {
            let triangle = [t[0], t[1], t[2]].map(|i| batch[i as usize]);
            rasterize(
                &mut pixels,
                &mut depth,
                [width, height],
                triangle,
                assets,
                part.material,
                &mut budget,
            )?;
        }
    }
    let mut raw = Vec::with_capacity(area.size().area() as usize * 4);
    if factor == 1 {
        raw.extend(
            pixels
                .into_iter()
                .flat_map(|pixel| pixel.to_srgba_unmultiplied()),
        );
    } else {
        for y in (0..height).step_by(2) {
            for x in (0..width).step_by(2) {
                let i = y * width + x;
                let four = [i, i + 1, i + width, i + width + 1].map(|i| pixels[i].to_array());
                let [r, g, b, a] = std::array::from_fn(|c| {
                    ((four.iter().map(|p| p[c] as u32).sum::<u32>() + 2) / 4) as u8
                });
                raw.extend_from_slice(
                    &egui::Color32::from_rgba_premultiplied(r, g, b, a).to_srgba_unmultiplied(),
                );
            }
        }
    }
    surface.write_interleaved(area, &raw);
    Some(surface)
}
