//! The standalone model, scene, HOVL and fabric viewers share the game window and
//! the same PBR path for interactive use and deterministic captures.

use std::path::Path;

use anyhow::{Result, ensure};
use astrae_assets::{
    Assets,
    model::{ModelMesh, ModelVertex, PbrMaterial, PbrMaterialId},
};
use astrae_render::{Gpu, Light, PbrFrame, PbrObject, PbrRenderer, PostProcess, Tonemap};
use glam::{EulerRot, Mat4, Quat, Vec3};

use crate::{
    fabric::Swatch,
    game::Input,
    hologram::{self, MarkerClip},
    prop::ModelProp,
};

pub enum Preview {
    Fabric(Box<Swatch>),
    Asset(Box<Viewer>),
}

enum Subject {
    Level(Box<crate::scene::Level>),
    Model(Box<ModelProp>),
    Marker {
        clip: MarkerClip,
        material: PbrMaterialId,
        ground: Box<PbrObject<'static>>,
    },
}

pub struct Viewer {
    assets: Assets,
    subject: Subject,
    center: Vec3,
    radius: f32,
    distance: f32,
    yaw: f32,
    pitch: f32,
    time: f32,
}

impl Preview {
    /// Demo documents belong to the editor. They have no patient or office
    /// actors, so use an orbit camera instead of starting the shift.
    pub fn level(root: &Path, path: &Path) -> Result<Self> {
        let mut assets = Assets::default();
        let level = crate::scene::load(path, root, &mut assets)?;
        let mut objects = Vec::new();
        crate::frame_objects(&level, &mut objects);
        let (mut center, radius) = bounds(&assets, &objects)?;
        let mut distance = 2.8 * radius;
        let (mut yaw, mut pitch) = (0.55, 0.35);
        if let Some(shot) = level.cameras.get("overview") {
            let forward = shot.forward();
            distance = (center - shot.position).dot(forward).max(radius * 0.15);
            center = shot.position + forward * distance;
            yaw = (-forward.x).atan2(-forward.z);
            pitch = (-forward.y).asin().clamp(-1.5, 1.5);
        }
        Ok(Self::Asset(Box::new(Viewer {
            assets,
            subject: Subject::Level(Box::new(level)),
            center,
            radius,
            distance,
            yaw,
            pitch,
            time: 0.0,
        })))
    }

    pub fn model(path: &Path, original: &str, animation: Option<&str>) -> Result<Self> {
        let mut assets = Assets::default();
        let mut prop = ModelProp::spawn(&mut assets, path, Mat4::IDENTITY, None)?;
        let book = original == "scenes/interactive_book.glb";
        if book {
            prop.pair_surfaces(&mut assets, "Book page ", 0.82, 0.22);
        }
        if let Some(name) = animation {
            ensure!(
                prop.set_animation(&assets, name, true),
                "Animation not found: {name}"
            );
        } else if book {
            prop.set_animation(&assets, "Open", false);
        } else if original == "scenes/character/assembled.glb" {
            prop.set_animation(&assets, "anim_idle", true);
        }
        prop.advance(0.0, &mut assets);
        let mut objects = Vec::new();
        prop.append_objects(&mut objects);
        let (mut center, mut radius) = bounds(&assets, &objects)?;
        if book {
            center.x = 0.0;
            radius *= 1.6;
        }
        Ok(Self::Asset(Box::new(Viewer {
            assets,
            subject: Subject::Model(Box::new(prop)),
            center,
            radius,
            distance: 3.0 * radius,
            yaw: 0.55,
            pitch: if book { 0.85 } else { 0.24 },
            time: 0.0,
        })))
    }

    pub fn marker(root: &Path, path: &Path) -> Result<Self> {
        ensure!(
            path.extension().is_some_and(|ext| ext == "hovl"),
            "Expected a .hovl marker file"
        );
        let mut assets = Assets::default();
        let clip = hologram::load_clip(&mut assets, path)?;
        let material = hologram::load_material(&mut assets, root)?;
        let center = (clip.min + clip.max) * 0.5;
        let radius = (0.5 * (clip.max - clip.min).length()).max(0.005);
        let offset = Vec3::new(0.35, 1.25, 1.7);
        let ground = Box::new(ground_plane(&mut assets));
        Ok(Self::Asset(Box::new(Viewer {
            assets,
            subject: Subject::Marker {
                clip,
                material,
                ground,
            },
            center,
            radius,
            distance: offset.length() * radius,
            yaw: offset.x.atan2(offset.z),
            pitch: offset.normalize().y.asin(),
            time: 0.0,
        })))
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Fabric(_) => "Clinic of Desires · Cloth fabric",
            Self::Asset(viewer) => match viewer.subject {
                Subject::Marker { .. } => "Clinic of Desires · HOVL",
                Subject::Model(_) => "Clinic of Desires · Модель",
                Subject::Level(_) => "Clinic of Desires · Сцена",
            },
        }
    }

    pub fn update(&mut self, dt: f32, input: &Input) {
        match self {
            Self::Fabric(swatch) => swatch.time += dt,
            Self::Asset(viewer) => {
                viewer.time += dt;
                if let Subject::Model(model) = &mut viewer.subject {
                    model.advance(dt, &mut viewer.assets);
                }
                if !matches!(viewer.subject, Subject::Marker { .. }) {
                    if input.left {
                        viewer.yaw -= input.mouse_delta.x * 0.008;
                        viewer.pitch =
                            (viewer.pitch + input.mouse_delta.y * 0.008).clamp(-1.5, 1.5);
                    }
                    let zoom = input.wheel * 0.15 + input.wheel_pixels * 0.003;
                    viewer.distance = (viewer.distance * (-zoom).exp())
                        .clamp(viewer.radius * 0.15, viewer.radius * 12.0);
                }
            }
        }
    }

    pub fn render(
        &self,
        gpu: &Gpu,
        renderer: &mut PbrRenderer,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: [u32; 2],
    ) -> Result<()> {
        let viewer = match self {
            Self::Fabric(swatch) => return swatch.render(gpu, renderer, encoder, target, size),
            Self::Asset(viewer) => viewer,
        };
        let direction = Quat::from_euler(EulerRot::YXZ, viewer.yaw, -viewer.pitch, 0.0) * Vec3::Z;
        let eye = viewer.center + viewer.distance * direction;
        let view = Mat4::look_at_rh(eye, viewer.center, Vec3::Y);
        let [width, height] = size.map(|v| v as f32);
        let projection = Mat4::perspective_rh(
            std::f32::consts::FRAC_PI_4,
            width / height,
            viewer.radius * 0.005,
            viewer.radius * 50.0,
        );
        let lights = [Light::directional(
            Vec3::new(-3.0, -5.0, -4.0).normalize(),
            Vec3::ONE,
            5.0,
        )];
        let mut objects = Vec::new();
        let mut post = PostProcess {
            tonemap: Tonemap::AgX,
            ..Default::default()
        };
        match &viewer.subject {
            Subject::Level(level) => {
                crate::frame_objects(level, &mut objects);
                renderer.use_environment_maps(gpu, level.environment_maps.as_ref());
                let lens = level
                    .cameras
                    .get("overview")
                    .map_or(45.0, |shot| shot.lens_degrees);
                let view_projection = Mat4::perspective_rh(
                    lens.to_radians(),
                    width / height,
                    viewer.radius * 0.001,
                    viewer.radius * 50.0,
                ) * view;
                let frame = PbrFrame {
                    view_projection,
                    camera_position: eye,
                    ambient: level.ambient,
                    clear: crate::CLEAR_COLOR,
                    lights: if level.lights.is_empty() {
                        &lights
                    } else {
                        &level.lights
                    },
                    objects: &objects,
                    viewport: [width, height],
                    clip_plane: [0.0, 0.0, 0.0, 1.0],
                    time: viewer.time,
                    post: level.post,
                    environment: level.lighting,
                };
                return crate::app::render_scene(
                    renderer,
                    gpu,
                    &viewer.assets,
                    encoder,
                    target,
                    frame,
                    level.reflection(eye, view_projection),
                );
            }
            Subject::Model(model) => model.append_objects(&mut objects),
            Subject::Marker {
                clip,
                material,
                ground,
            } => {
                objects.push(**ground);
                clip.append(
                    &mut objects,
                    *material,
                    Mat4::IDENTITY,
                    clip.replay_time(viewer.time),
                );
                post.bloom_intensity = 0.2;
                post.bloom_threshold = 0.9;
                post.bloom_softness = 0.6;
            }
        }
        renderer.render_into(
            gpu,
            &viewer.assets,
            encoder,
            target,
            &PbrFrame {
                view_projection: projection * view,
                camera_position: eye,
                ambient: [0.45; 3],
                clear: wgpu::Color {
                    r: 0.012,
                    g: 0.018,
                    b: 0.032,
                    a: 1.0,
                },
                lights: &lights,
                objects: &objects,
                viewport: [width, height],
                clip_plane: [0.0, 0.0, 0.0, 1.0],
                time: viewer.time,
                post,
                environment: [0.0; 2],
            },
        )
    }
}

fn bounds(assets: &Assets, objects: &[PbrObject<'_>]) -> Result<(Vec3, f32)> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for object in objects {
        if let Some(bounds) = assets.model_mesh_bounds(object.mesh, object.joints) {
            let world = bounds.transformed(object.transform);
            min = min.min(world.min);
            max = max.max(world.max);
        }
    }
    ensure!(
        min.is_finite() && max.is_finite(),
        "Model has no visible geometry"
    );
    Ok(((min + max) * 0.5, (0.5 * (max - min).length()).max(0.005)))
}

fn ground_plane(assets: &mut Assets) -> PbrObject<'static> {
    let vertices =
        [[-15.0, -15.0], [-15.0, 15.0], [15.0, 15.0], [15.0, -15.0]].map(|[x, z]| ModelVertex {
            position: [x, -0.17, z],
            normal: [0.0, 1.0, 0.0],
            color: [1.0; 4],
            ..Default::default()
        });
    let mesh = assets.add_model_mesh(ModelMesh {
        vertices: vertices.to_vec(),
        indices: vec![0, 1, 2, 0, 2, 3],
        radius: 22.0,
        morph_targets: Vec::new(),
        default_weights: Vec::new(),
    });
    let [r, g, b] = crate::scene::srgb_to_linear([0.025, 0.035, 0.055]);
    let material = assets.add_pbr_material(PbrMaterial {
        base_color: [r, g, b, 1.0],
        unlit: true,
        ..Default::default()
    });
    PbrObject::new(mesh, material, Mat4::IDENTITY)
}
