mod app;
mod asset_paths;
mod character;
mod desk_physics;
mod dialogue;
mod examination;
mod fabric;
mod game;
mod handbook;
mod hdri;
mod headless;
mod hologram;
mod hud;
mod injection;
mod injection_physics;
mod interaction_outline;
mod locations;
mod markers;
mod menu;
mod navigation;
mod office;
mod paper;
mod pill_physics;
mod prop;
mod reaction;
mod rooms;
mod scene;
mod ui;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use astrae_assets::Assets;
use astrae_render::PbrFrame;

use crate::scene::{Environment, Level};

const DEFAULT_SCENE: &str = "assets/levels/doctor_office.scene";

#[derive(Default)]
struct Options {
    scene: Option<PathBuf>,
    assets: Option<PathBuf>,
    shot: Option<String>,
    screenshot: Option<PathBuf>,
    width: u32,
    height: u32,
    diagnostics: bool,
    character: bool,
    fabric: bool,
    seat: bool,
    animation: Option<String>,
    time: f32,
    game_shot: Option<PathBuf>,
    start_game: bool,
    run_seconds: f32,
    auto_dialogue: bool,
    auto_play: bool,
    tour: Option<String>,
    choice: Option<usize>,
}

fn parse_options() -> Result<Options> {
    let mut options = Options::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().into_owned();
        let mut value = |name: &str| -> Result<std::ffi::OsString> {
            args.next()
                .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
        };
        match text.as_str() {
            "--scene" => options.scene = Some(PathBuf::from(value("--scene")?)),
            "--assets" | "--asset-root" => options.assets = Some(PathBuf::from(value("--assets")?)),
            "--shot" => options.shot = Some(value("--shot")?.to_string_lossy().into_owned()),
            "--screenshot" => options.screenshot = Some(PathBuf::from(value("--screenshot")?)),
            "--width" => options.width = value("--width")?.to_string_lossy().parse()?,
            "--height" => options.height = value("--height")?.to_string_lossy().parse()?,
            "--diagnostics" => options.diagnostics = true,
            "--fabric" => options.fabric = true,
            "--character" => options.character = true,
            "--seat" => options.seat = true,
            "--animation" => {
                options.animation = Some(value("--animation")?.to_string_lossy().into_owned())
            }
            "--time" => options.time = value("--time")?.to_string_lossy().parse()?,
            "--game-shot" => options.game_shot = Some(PathBuf::from(value("--game-shot")?)),
            "--start-game" => options.start_game = true,
            "--run-seconds" => {
                options.run_seconds = value("--run-seconds")?.to_string_lossy().parse()?
            }
            "--auto-dialogue" => options.auto_dialogue = true,
            "--auto-play" => options.auto_play = true,
            "--tour" => options.tour = Some(value("--tour")?.to_string_lossy().into_owned()),
            "--choice" => options.choice = Some(value("--choice")?.to_string_lossy().parse()?),
            "--help" | "-h" => {
                println!(
                    "Clinic of Desires — Astrae\n\n  --scene PATH       level document (default {DEFAULT_SCENE})\n  --assets PATH      asset root (default assets; alias --asset-root)\n  --start-game       открыть кабинет сразу, минуя меню\n  --game-shot PNG    оффскрин-кадр игры (с --start-game, --run-seconds, --auto-play, --tour)\n  --run-seconds N    сколько секунд симулировать для --game-shot\n  --auto-dialogue    автоматически проходить диалоги в --game-shot\n  --auto-play        автоматически пройти всю смену в --game-shot\n  --tour NAME        отладочный тур (corridor, toilet, ending, robe, exam, book, ...)\n  --fabric           rotating fabric sample (--screenshot PNG --time N)\n  --shot NAME        named camera (default gameplay)\n  --screenshot PNG   render one frame offscreen\n  --width N --height N\n  --diagnostics      print imported asset statistics"
                );
                std::process::exit(0);
            }
            other => bail!("unknown argument {other}; try --help"),
        }
    }
    Ok(options)
}

pub(crate) fn frame_objects<'a>(level: &'a Level, out: &mut Vec<astrae_render::PbrObject<'a>>) {
    out.clear();
    let mut mirror_indices: Vec<usize> = Vec::new();
    for name in ["MirrorGlass0", "MirrorGlass1"] {
        if let Some(indices) = level.groups.get(name) {
            mirror_indices.extend(indices.iter().copied());
        }
    }
    for (index, object) in level.objects.iter().enumerate() {
        if level.hidden_objects.contains(&index) {
            continue;
        }
        let mut render =
            astrae_render::PbrObject::new(object.mesh, object.material, object.transform);
        render.motion_id = object.motion_id;
        if mirror_indices.contains(&index) {
            render = render.mirror();
        }
        match object.skin {
            Some(slot) => out.push(render.skinned(&level.joint_sets[slot])),
            None => out.push(render),
        }
    }
}

pub(crate) fn ambient(environment: &Environment) -> [f32; 3] {
    let linear = environment.ambient_color.map(|channel| {
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    linear.map(|channel| channel * environment.ambient_brightness * 0.004)
}

/// Load the authored office reflection probe into a PBR renderer.
pub(crate) fn setup_environment(
    renderer: &mut astrae_render::PbrRenderer,
    gpu: &astrae_render::Gpu,
    root: &std::path::Path,
) {
    let path = root.join("lighting/office_probe.ktx2");
    match std::fs::read(&path) {
        Ok(bytes) => {
            if let Err(error) = renderer.load_environment_ktx2(gpu, &bytes) {
                eprintln!(
                    "Cannot load environment probe {}: {error:#}",
                    path.display()
                );
            }
        }
        Err(error) => eprintln!("Cannot read environment probe {}: {error}", path.display()),
    }
}

pub(crate) fn clear_color(environment: &Environment) -> wgpu::Color {
    let _ = environment;
    wgpu::Color {
        r: 0.004,
        g: 0.007,
        b: 0.009,
        a: 1.0,
    }
}

pub fn run_cli() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Run the full game window from an asset root. Used by the engine player when
/// a Clinic project/scene is opened, so F5 and `astrae --scene` launch the game.
pub fn run_window(root: PathBuf, scene: Option<PathBuf>, start_game: bool) -> Result<()> {
    eprintln!(
        "Clinic of Desires: запуск из плеера astrae (assets: {}, сцена: {})",
        root.display(),
        scene
            .as_deref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "по умолчанию".into())
    );
    app::run(root, scene, start_game)
}

/// Asset root for unit tests: game assets live in the sibling game project;
/// set `CLINIC_ASSETS` to override when the layout differs.
#[cfg(test)]
pub(crate) fn test_assets_root() -> PathBuf {
    std::env::var_os("CLINIC_ASSETS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../Clinic-of-desires-astrae/assets")
        })
}

fn run() -> Result<()> {
    let options = parse_options()?;
    if options.fabric {
        if let Some(path) = &options.screenshot {
            return fabric::screenshot(
                options.time,
                [
                    if options.width == 0 {
                        1280
                    } else {
                        options.width
                    },
                    if options.height == 0 {
                        720
                    } else {
                        options.height
                    },
                ],
                path,
            );
        }
        return app::run_fabric();
    }
    let root = options
        .assets
        .clone()
        .unwrap_or_else(|| PathBuf::from("assets"));
    let scene_path = options
        .scene
        .clone()
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SCENE));
    if !root.is_dir() {
        bail!("asset directory {} does not exist", root.display());
    }
    if let Some(path) = &options.game_shot {
        let game = headless::GameShotOptions {
            scene: options.scene.clone(),
            start_game: options.start_game,
            run_seconds: options.run_seconds,
            auto_dialogue: options.auto_dialogue,
            auto_play: options.auto_play,
            tour: options.tour.clone(),
            choice: options.choice,
            width: if options.width == 0 {
                1280
            } else {
                options.width
            },
            height: if options.height == 0 {
                720
            } else {
                options.height
            },
        };
        headless::screenshot(&root, &game, path)?;
        return Ok(());
    }
    let mut assets = Assets::default();
    let level = scene::load(&scene_path, &root, &mut assets)?;
    if options.diagnostics {
        eprintln!(
            "{}: {} objects, {} lights, cameras [{}], {} models, {} meshes, {} materials, {} textures",
            scene_path.display(),
            level.objects.len(),
            level.lights.len(),
            level.cameras.keys().cloned().collect::<Vec<_>>().join(", "),
            assets.model_ids().len(),
            assets.model_mesh_ids().len(),
            assets.pbr_material_ids().len(),
            assets.texture_ids().len(),
        );
    }
    if let Some(path) = &options.screenshot {
        let width = if options.width == 0 {
            1280
        } else {
            options.width
        };
        let height = if options.height == 0 {
            720
        } else {
            options.height
        };
        screenshot(&level, &mut assets, &options, &root, width, height, path)?;
        return Ok(());
    }
    let _ = (level, assets);
    app::run(root, options.scene.clone(), options.start_game)
}

fn screenshot(
    level: &Level,
    assets: &mut Assets,
    options: &Options,
    root: &Path,
    width: u32,
    height: u32,
    path: &Path,
) -> Result<()> {
    capture_scene([width, height], path, |gpu, renderer, encoder, view| {
        crate::setup_environment(renderer, gpu, root);
        renderer.use_environment_maps(gpu, level.environment_maps.as_ref());
        let shot = select_shot(level, options.shot.as_deref())?;
        let aspect = width as f32 / height as f32;
        let mut objects = Vec::new();
        frame_objects(level, &mut objects);
        let mut joint_sets: Vec<Vec<glam::Mat4>> = Vec::new();
        if options.character {
            let animation = options.animation.as_deref().unwrap_or(if options.seat {
                "anim_sit"
            } else {
                "anim_idle"
            });
            let (parts, joints) =
                character_parts(assets, root, animation, options.time, options.seat)?;
            joint_sets = joints;
            for part in &parts {
                let object = match part.skin {
                    Some(index) => {
                        astrae_render::PbrObject::new(part.mesh, part.material, part.transform)
                            .skinned(&joint_sets[index])
                    }
                    None => astrae_render::PbrObject::new(part.mesh, part.material, part.transform),
                };
                objects.push(object);
            }
        }
        let frame = PbrFrame {
            view_projection: shot.view_projection(aspect, 0.05, 100.0),
            camera_position: shot.position,
            ambient: ambient(&level.environment),
            clear: clear_color(&level.environment),
            lights: &level.lights,
            objects: &objects,
            viewport: [width as f32, height as f32],
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            time: 0.0,
            post: astrae_render::PostProcess {
                skybox: level.environment.hdri_background,
                ..Default::default()
            },
            environment: level.authored_environment().unwrap_or([0.0; 2]),
        };
        renderer.render_into(gpu, assets, encoder, view, &frame)
    })
}

fn capture_scene(
    [width, height]: [u32; 2],
    path: &Path,
    draw: impl FnOnce(
        &astrae_render::Gpu,
        &mut astrae_render::PbrRenderer,
        &mut wgpu::CommandEncoder,
        &wgpu::TextureView,
    ) -> Result<()>,
) -> Result<()> {
    use astrae_render::{Gpu, PbrRenderer};
    let instance = astrae_render::platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false))?;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut renderer = PbrRenderer::new(&gpu, format, width, height);
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Screenshot target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let mut encoder = gpu.encoder();
    draw(&gpu, &mut renderer, &mut encoder, &view)?;
    let padded = (width * 4).div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Screenshot readback"),
        size: (padded * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = send.send(result);
    });
    gpu.wait(None)?;
    receive.recv().context("missing screenshot map result")??;
    let data = slice.get_mapped_range();
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for row in data.chunks_exact(padded as usize) {
        rgba.extend_from_slice(&row[..width as usize * 4]);
    }
    drop(data);
    buffer.unmap();
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    image::save_buffer(path, &rgba, width, height, image::ExtendedColorType::Rgba8)?;
    println!("saved {} ({}x{})", path.display(), width, height);
    Ok(())
}

pub(crate) struct CharacterPart {
    pub mesh: astrae_assets::model::ModelMeshId,
    pub material: astrae_assets::model::PbrMaterialId,
    pub transform: glam::Mat4,
    pub skin: Option<usize>,
}

pub(crate) fn character_parts(
    assets: &mut Assets,
    root: &Path,
    animation: &str,
    time: f32,
    seated: bool,
) -> Result<(Vec<CharacterPart>, Vec<Vec<glam::Mat4>>)> {
    let model_id = assets.load_model(&root.join("scenes/character/assembled.glb"))?;
    let model = assets.model(model_id);
    let mut poses = model.rest_pose();
    let animation_index = model
        .animations
        .iter()
        .position(|clip| clip.name == animation)
        .with_context(|| format!("character has no animation {animation}"))?;
    model.sample_animation(animation_index, time, &mut poses);
    let world = model.world_matrices(&poses);
    let (position, yaw) = if seated {
        (glam::Vec3::new(-2.555_075, -0.03, -1.622_121), 2.815_568_2)
    } else {
        (glam::Vec3::new(1.902_831_4, 0.0, -2.470_508), -0.440_001_2)
    };
    let root = glam::Mat4::from_scale_rotation_translation(
        glam::Vec3::splat(1.5),
        glam::Quat::from_rotation_y(yaw),
        position,
    );
    let mut joints = Vec::new();
    let mut parts = Vec::new();
    for (node, node_matrix) in model.nodes.iter().zip(&world) {
        if node.primitives.is_empty() {
            continue;
        }
        if let Some(skin) = node.skin {
            let matrices = model.joint_matrices(skin, &world);
            let index = joints.len();
            joints.push(matrices);
            for primitive in &node.primitives {
                parts.push(CharacterPart {
                    mesh: primitive.mesh,
                    material: primitive.material,
                    transform: root,
                    skin: Some(index),
                });
            }
        } else {
            let transform = root * *node_matrix * node.mesh_transform;
            for primitive in &node.primitives {
                parts.push(CharacterPart {
                    mesh: primitive.mesh,
                    material: primitive.material,
                    transform,
                    skin: None,
                });
            }
        }
    }
    Ok((parts, joints))
}

fn select_shot<'a>(level: &'a Level, name: Option<&str>) -> Result<&'a scene::CameraShot> {
    let name = name.unwrap_or("gameplay");
    let shot = level
        .cameras
        .get(name)
        .with_context(|| format!("level has no camera named {name}"))?;
    Ok(shot)
}
