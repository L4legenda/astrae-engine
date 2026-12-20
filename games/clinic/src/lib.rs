mod app;
mod arrival;
mod asset_paths;
mod character;
mod desk_physics;
mod dialogue;
mod editor_snapshot;
mod examination;
mod fabric;
mod game;
mod handbook;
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
mod picking;
mod pill_physics;
mod preview;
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

use crate::scene::Level;

const DEFAULT_SCENE: &str = "levels/doctor_office.scene";

#[derive(Default)]
struct Options {
    scene: Option<PathBuf>,
    assets: Option<PathBuf>,
    shot: Option<String>,
    screenshot: Option<PathBuf>,
    width: u32,
    height: u32,
    diagnostics: bool,
    check: bool,
    dialogue: Option<String>,
    positional: Option<String>,
    editor_play: bool,
    character: bool,
    fabric: bool,
    marker: Option<String>,
    seat: bool,
    animation: Option<String>,
    time: f32,
    game_shot: Option<PathBuf>,
    benchmark: Option<usize>,
    window_benchmark: Option<usize>,
    start_game: bool,
    run_seconds: f32,
    auto_dialogue: bool,
    auto_play: bool,
    tour: Option<String>,
    choice: Option<usize>,
}

fn parse_options() -> Result<Options> {
    let mut options = Options::default();
    let mut args = std::env::args_os().skip(1).peekable();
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
            "--check" => options.check = true,
            "--editor-play" => options.editor_play = true,
            "--dialogue" => {
                let id = value("--dialogue")?.to_string_lossy().into_owned();
                let name = id.strip_prefix("cases/").unwrap_or(&id);
                anyhow::ensure!(
                    !name.is_empty()
                        && name != "index"
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                    "Unknown dialogue: {id}"
                );
                options.dialogue = Some(id);
                options.start_game = true;
            }
            "--fabric" => options.fabric = true,
            "--marker" => {
                options.marker = Some(
                    args.next_if(|v| !v.to_string_lossy().starts_with('-'))
                        .map(|v| v.to_string_lossy().into_owned())
                        .unwrap_or_else(|| hologram::DEFAULT_MARKER.to_owned()),
                );
            }
            "--character" => options.character = true,
            "--seat" => options.seat = true,
            "--animation" => {
                options.animation = Some(value("--animation")?.to_string_lossy().into_owned())
            }
            "--time" => options.time = value("--time")?.to_string_lossy().parse()?,
            "--game-shot" => options.game_shot = Some(PathBuf::from(value("--game-shot")?)),
            "--benchmark" | "--window-benchmark" => {
                let frames = value(&text)?.to_string_lossy().parse::<usize>()?;
                anyhow::ensure!(
                    (1..=1_000_000).contains(&frames),
                    "expected 1..=1000000 frames"
                );
                if text == "--window-benchmark" {
                    options.window_benchmark = Some(frames);
                } else {
                    options.benchmark = Some(frames);
                }
            }
            "--start-game" => options.start_game = true,
            "--play" => {}
            "--run-seconds" => {
                options.run_seconds = value("--run-seconds")?.to_string_lossy().parse()?
            }
            "--auto-dialogue" => options.auto_dialogue = true,
            "--auto-play" => options.auto_play = true,
            "--walkthrough" => options.tour = Some("walkthrough".into()),
            "--tour" => options.tour = Some(value("--tour")?.to_string_lossy().into_owned()),
            "--choice" => options.choice = Some(value("--choice")?.to_string_lossy().parse()?),
            "--help" | "-h" => {
                println!(
                    r#"Clinic of Desires — Astrae

  --play                    Открыть главное меню (по умолчанию)
  --start-game              Открыть кабинет, пропустив меню
  --dialogue ID             Вступительный диалог, например intro или seated
  --scene PATH              Игровая комната или другая сцена для просмотра
  --assets PATH             Корень ресурсов, также доступен --asset-root
  --editor-play             Открыть уровень из окружения редактора
  --check                   Проверить импорт всех моделей glTF без окна
  --diagnostics             Вывести статистику импорта уровня
  --walkthrough             Проверить всю первую главу с помощью игровых кликов
  --game-shot PNG           Сохранить игровой кадр без окна
  --run-seconds N           Длительность симуляции для игрового кадра
  --auto-dialogue           Продвигать диалоги автоматически
  --choice N                Номер автоматического ответа с нуля
  --auto-play               Пройти приём пациентов автоматически
  --tour NAME               Сценарий для кадра или замера (exam, book, paper,
                            pill, injection, palpation, stethoscope, robe,
                            corridor, toilet, ending, highlight, hover, marker)
  --benchmark N             Измерить N кадров с ожиданием GPU после прогрева
  --window-benchmark N      Измерить N кадров в видимом окне с VSync
  [FILE.glb|.fbx|.scene]    Просмотр модели или запуск уровня из assets
  --marker [FILE]           Анимация маркера .hovl
  --fabric                  Вращающийся образец ткани
  --shot NAME               Камера для снимка уровня (по умолчанию gameplay)
  --screenshot PNG          Сохранить кадр уровня или модели без окна
  --character [--seat]      Добавить героиню в снимок уровня
  --animation NAME          Выбрать анимацию модели
  --time N                  Время анимации в секундах
  --width N --height N      Размер кадра в пикселях (по умолчанию 1280×720)"#
                );
                std::process::exit(0);
            }
            other if !other.starts_with('-') && options.positional.is_none() => {
                options.positional = Some(text);
            }
            other => bail!("unknown argument {other}; try --help"),
        }
    }
    anyhow::ensure!(
        options.run_seconds.is_finite() && options.run_seconds >= 0.0,
        "--run-seconds must be a non-negative finite number"
    );
    anyhow::ensure!(
        options.time.is_finite() && options.time >= 0.0,
        "--time must be a non-negative finite number"
    );
    Ok(options)
}

pub(crate) fn frame_objects<'a>(level: &'a Level, out: &mut Vec<astrae_render::PbrObject<'a>>) {
    out.clear();
    out.reserve(level.objects.len());
    for (index, object) in level.objects.iter().enumerate() {
        if level.hidden_objects.contains(&index) {
            continue;
        }
        let mut render =
            astrae_render::PbrObject::new(object.mesh, object.material, object.transform);
        render.motion_id = object.motion_id;
        render.casts_shadows = !level.non_casters.contains(&index);
        if level.mirror_indices.contains(&index) {
            render = render.mirror();
        }
        match object.skin {
            Some(slot) => out.push(render.skinned(&level.joint_sets[slot])),
            None => out.push(render),
        }
    }
}

pub(crate) fn setup_environment(
    renderer: &mut astrae_render::PbrRenderer,
    gpu: &astrae_render::Gpu,
    root: &std::path::Path,
) {
    let Ok(path) = asset_paths::file(root, "lighting/office_probe.ktx2") else {
        return;
    };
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

pub(crate) const CLEAR_COLOR: wgpu::Color = wgpu::Color {
    r: 0.004,
    g: 0.007,
    b: 0.009,
    a: 1.0,
};

pub fn run_cli() -> ExitCode {
    run_cli_at(None)
}

/// The standalone game also knows its source asset directory when run from
/// another working directory. A packaged copy beside the executable wins.
pub fn run_cli_at(project: Option<&Path>) -> ExitCode {
    match run(project) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Run the full game window from an asset root. Used by the engine player when
/// a Clinic project/scene is opened, so F5 and `astrae --scene` launch the game.
pub fn run_preview() -> Result<()> {
    let options = parse_options()?;
    run_window(
        options.assets.context("missing --asset-root")?,
        options.scene,
        true,
    )
}

pub fn run_window(root: PathBuf, scene: Option<PathBuf>, start_game: bool) -> Result<()> {
    eprintln!(
        "Clinic of Desires: запуск из плеера astrae (assets: {}, сцена: {})",
        root.display(),
        scene
            .as_deref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "по умолчанию".into())
    );
    app::run(root, scene, start_game, None, None)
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

fn default_root(project: Option<&Path>) -> PathBuf {
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        let packaged = directory.join("assets");
        if packaged.is_dir() {
            return packaged;
        }
        if directory.ends_with("dist")
            && let Some(parent) = directory.parent()
            && parent.join("assets").is_dir()
        {
            return parent.join("assets");
        }
    }
    project
        .map(|dir| dir.join("assets"))
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from("assets"))
}

fn check_models(root: &Path) -> Result<()> {
    fn collect(dir: &Path, models: &mut Vec<PathBuf>) -> Result<()> {
        for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                collect(&path, models)?;
            } else if kind.is_file()
                && path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("glb") || ext.eq_ignore_ascii_case("gltf")
                })
            {
                models.push(path);
            }
        }
        Ok(())
    }
    let mut models = Vec::new();
    collect(root, &mut models)?;
    anyhow::ensure!(
        !models.is_empty(),
        "No .glb or .gltf files in {}",
        root.display()
    );
    models.sort();
    let mut failed = 0;
    for path in &models {
        // Release imported images and meshes after each model, including large rooms.
        let mut assets = Assets::default();
        match assets.load_model(path) {
            Ok(id) if !assets.model(id).nodes.is_empty() => continue,
            Ok(_) => eprintln!("{}: empty model", path.display()),
            Err(error) => eprintln!("{}: {error:#}", path.display()),
        }
        failed += 1;
    }
    println!(
        "Astrae loaded {}/{} glTF assets with their dependencies.",
        models.len() - failed,
        models.len()
    );
    anyhow::ensure!(failed == 0, "{failed} asset(s) failed the load check");
    Ok(())
}

fn run(project: Option<&Path>) -> Result<()> {
    let mut options = parse_options()?;
    if options.editor_play {
        let root = PathBuf::from(
            std::env::var_os("BEVY_EDITOR_ASSET_ROOT").context("Missing editor asset directory")?,
        );
        let level = std::env::var_os("BEVY_EDITOR_LEVEL").context("Missing editor level")?;
        options.scene = Some(match std::env::var_os("BEVY_EDITOR_PLAY_SNAPSHOT") {
            Some(snapshot) => {
                let path = PathBuf::from(snapshot);
                editor_snapshot::check_room(&root, Path::new(&level), &path)?;
                path
            }
            None => level.into(),
        });
        options.assets = Some(root);
        options.start_game = true;
    }
    if options.fabric {
        return show_preview(
            preview::Preview::Fabric(Box::new(fabric::Swatch::new(0.0))),
            &options,
        );
    }
    let root = options
        .assets
        .take()
        .unwrap_or_else(|| default_root(project));
    anyhow::ensure!(
        root.is_dir(),
        "asset directory {} does not exist",
        root.display()
    );
    if let Some(marker) = &options.marker {
        let path = root.join(asset_paths::resolve_asset_path(&root, marker)?);
        return show_preview(preview::Preview::marker(&root, &path)?, &options);
    }
    if options.check {
        return check_models(&root);
    }
    if let Some(id) = &options.dialogue {
        dialogue::library(&root)
            .load(id)
            .with_context(|| format!("Unknown dialogue: {id}"))?;
    }
    if let Some(relative) = options.positional.take() {
        anyhow::ensure!(options.scene.is_none(), "Choose one scene");
        let original = asset_paths::original_asset_path(&root, &relative)?;
        let path = root.join(asset_paths::resolve_asset_path(&root, &relative)?);
        anyhow::ensure!(path.is_file(), "Asset file not found: {}", path.display());
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("glb") || ext.eq_ignore_ascii_case("fbx"))
        {
            return show_preview(
                preview::Preview::model(&path, &original, options.animation.as_deref())?,
                &options,
            );
        }
        anyhow::ensure!(
            path.extension().is_some_and(|ext| ext == "scene"),
            "Expected .scene, .glb or .fbx"
        );
        if original != DEFAULT_SCENE
            || options.start_game
            || options.screenshot.is_some()
            || options.diagnostics
        {
            options.scene = Some(path);
        }
    }
    if let Some(path) = &mut options.scene {
        if path.is_relative() && !path.is_file() {
            *path = root.join(asset_paths::resolve_asset_path(
                &root,
                &path.to_string_lossy(),
            )?);
        }
        anyhow::ensure!(path.is_file(), "Scene not found: {}", path.display());
        options.start_game = true;
    }
    if options.game_shot.is_some()
        || options.benchmark.is_some()
        || options.tour.as_deref() == Some("walkthrough")
    {
        let game = headless::GameShotOptions {
            scene: options.scene.clone(),
            dialogue: options.dialogue.clone(),
            start_game: options.start_game
                || options.benchmark.is_some()
                || options.tour.is_some()
                || options.auto_play,
            benchmark: options.benchmark,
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
        headless::run(&root, &game, options.game_shot.as_deref())?;
        return Ok(());
    }
    if !options.diagnostics && options.screenshot.is_none() {
        return app::run(
            root,
            options.scene,
            options.start_game,
            options.dialogue,
            options
                .window_benchmark
                .map(|frames| (frames, options.auto_dialogue)),
        );
    }
    let scene_path = match &options.scene {
        Some(path) => path.clone(),
        None => root.join(asset_paths::resolve_asset_path(&root, DEFAULT_SCENE)?),
    };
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
    Ok(())
}

fn show_preview(mut preview: preview::Preview, options: &Options) -> Result<()> {
    preview.update(options.time, &game::Input::default());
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
        capture_scene([width, height], path, |gpu, renderer, encoder, target| {
            preview.render(gpu, renderer, encoder, target, [width, height])
        })
    } else {
        app::run_preview(preview)
    }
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
        let joint_sets;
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
            ambient: level.ambient,
            clear: CLEAR_COLOR,
            lights: &level.lights,
            objects: &objects,
            viewport: [width as f32, height as f32],
            clip_plane: [0.0, 0.0, 0.0, 1.0],
            time: 0.0,
            post: level.post,
            environment: level.lighting,
        };
        let reflection = level.reflection(shot.position, frame.view_projection);
        app::render_scene(renderer, gpu, assets, encoder, view, frame, reflection)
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
    use astrae_render::{Capture, Gpu, PbrRenderer};
    let instance = astrae_render::platform_instance();
    let gpu = pollster::block_on(Gpu::new(&instance, None, false))?;
    let capture = Capture::try_new(&gpu, width, height)?;
    let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, width, height);
    let mut encoder = gpu.encoder();
    draw(&gpu, &mut renderer, &mut encoder, &capture.view)?;
    capture.copy(&mut encoder);
    gpu.queue.submit([encoder.finish()]);
    let rgba = capture.rgba(&gpu)?;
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
    let model_id =
        assets.load_model(&asset_paths::file(root, "scenes/character/assembled.glb")?)?;
    let outfit = character::outfit::prepare(assets, model_id);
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
        (office::SPAWN, office::SPAWN_YAW)
    };
    let root = glam::Mat4::from_scale_rotation_translation(
        glam::Vec3::splat(office::PLAYER_SCALE),
        glam::Quat::from_rotation_y(yaw),
        position,
    );
    let mut joints = Vec::new();
    let mut parts = Vec::new();
    for (node, node_matrix) in model.nodes.iter().zip(&world) {
        if !node.visible || node.primitives.is_empty() {
            continue;
        }
        if let Some(skin) = node.skin {
            let matrices = model.joint_matrices(skin, &world);
            let index = joints.len();
            joints.push(matrices);
            for primitive in &node.primitives {
                let primitive = outfit.primitive(primitive);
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
    let name = name.unwrap_or_else(|| {
        if level.cameras.contains_key("gameplay") {
            "gameplay"
        } else {
            "overview"
        }
    });
    let shot = level
        .cameras
        .get(name)
        .with_context(|| format!("level has no camera named {name}"))?;
    Ok(shot)
}
