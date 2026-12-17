use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    Assets, Transform,
    authoring::{Document, Node, decompose_pose, native, resolve_asset},
    files::{destination, is_model},
};
use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use serde_json::Value;

mod linked_import;

pub fn copy_scene(source: &Path, target: &Path) -> Result<(Document, Vec<String>)> {
    let source = source.canonicalize()?;
    let root = source
        .ancestors()
        .skip(1)
        .find(|path| {
            path.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("assets"))
        })
        .or_else(|| source.parent())
        .context("папка ресурсов Bevy")?;
    ensure!(
        !target.canonicalize()?.starts_with(root),
        "выберите проект Astrae отдельно от исходного проекта"
    );
    let bytes = fs::read(&source)?;
    if let Ok(scene) = bevy_scene_format::Scene::from_slice(&bytes) {
        return linked_import::copy(scene, &source, root, target);
    }
    let data: Value =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
    project_scene(&data, root, Some(target))
}

pub fn project_legacy(data: &Value, root: &Path) -> Result<(Document, Vec<String>)> {
    project_scene(data, root, None)
}

fn project_scene(
    data: &Value,
    root: &Path,
    target: Option<&Path>,
) -> Result<(Document, Vec<String>)> {
    let modern = data["format"] == "bevy_scene";
    let name = if modern {
        data["name"].as_str()
    } else {
        data["scene"]["label"].as_str()
    };
    let mut scene = Document::new(name.unwrap_or("Импорт Bevy").into());
    let mut warnings = Vec::new();
    let entries = if modern {
        ensure!(data["version"] == 1, "неподдерживаемая версия Bevy .scene");
        data["entities"]
            .as_array()
            .context("ожидался список entities")?
    } else {
        if data.get("nodes").is_some_and(|nodes| !nodes.is_null()) {
            warnings.push("nodes: данные прежнего редактора пропущены".into());
        }
        data["models"]
            .as_array()
            .context("ожидался список models")?
    };
    let ids: HashMap<_, _> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, entry)| Some((entry["id"].as_str()?, i as u64 + 1)))
        .collect();
    if modern {
        ensure!(
            ids.len() == entries.len(),
            "повторяющийся или отсутствующий ID Bevy"
        );
    }
    let mut importer = ModelImporter::new(root, target);
    for (i, entry) in entries.iter().enumerate() {
        let id = i as u64 + 1;
        let reference = if modern {
            entry["model"]
                .as_str()
                .and_then(|key| data["resources"][key]["path"].as_str())
        } else {
            entry["asset"].as_str()
        };
        let name = entry["name"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                reference
                    .and_then(|path| Path::new(path).file_stem())
                    .map(|value| value.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| format!("Объект {id}"));
        let pose = if modern {
            &entry["transform"]
        } else {
            &entry["pose"]
        };
        let mut node = Node::new(id, name.clone(), None);
        if modern {
            node.parent = entry["parent"]
                .as_str()
                .and_then(|parent| ids.get(parent).copied());
            if entry["parent"].is_string() && node.parent.is_none() {
                warnings.push(format!("{name}: родитель отсутствует"));
            }
            let components = &entry["components"];
            node.camera = native::import_camera(&components["camera"]);
            node.light = native::import_light(&components["light"]);
            if components["light"]["enabled"] == false {
                node.visible = false;
            }
            if !components["camera"].is_null() && node.camera.is_none() {
                warnings.push(format!("{name}: проекция камеры не поддерживается"));
            }
            if !components["light"].is_null() && node.light.is_none() {
                warnings.push(format!("{name}: тип источника света не поддерживается"));
            }
            if !entry["instance"].is_null() {
                warnings.push(format!("{name}: ссылка на вложенную сцену пропущена"));
            }
            if let Some(components) = components.as_object() {
                for key in components
                    .keys()
                    .filter(|key| *key != "camera" && *key != "light")
                {
                    warnings.push(format!("{name}: компонент {key} пропущен"));
                }
            }
        }
        let Some(transform) = parse_pose(pose) else {
            warnings.push(format!(
                "{name}: неподдерживаемый масштаб или поза. Сохранена пустая группа"
            ));
            node.visible = false;
            scene.nodes.push(node);
            continue;
        };
        node.transform = transform;
        if let Some(reference) = reference {
            match importer.import(Path::new(reference)) {
                Ok(path) => node.mesh = Some(path),
                Err(error) => warnings.push(format!("{name}: {error:#}")),
            }
        } else if modern && entry["model"].is_string() {
            warnings.push(format!("{name}: ресурс модели не найден"));
        }
        scene.nodes.push(node);
    }
    if !modern {
        for camera in data["scene"]["cameras"].as_array().into_iter().flatten() {
            let placement = &camera["placement"];
            let Some(lens) = native::import_camera(&serde_json::json!({
                "projection": camera["projection"], "lens": placement["lens"]
            })) else {
                warnings.push("Проекция камеры не поддерживается".into());
                continue;
            };
            let Some(transform) = parse_pose(&placement["pose"]) else {
                warnings.push("Не удалось перенести позу камеры".into());
                continue;
            };
            let mut node = Node::new(
                scene.nodes.len() as u64 + 1,
                camera["label"].as_str().unwrap_or("Камера").into(),
                None,
            );
            node.transform = transform;
            node.camera = Some(lens);
            scene.nodes.push(node);
        }
        for light in data["lights"].as_array().into_iter().flatten() {
            let Some(settings) = native::import_light(light) else {
                warnings.push("Тип источника света не поддерживается".into());
                continue;
            };
            let Some(transform) = parse_pose(&light["pose"]) else {
                warnings.push("Не удалось перенести позу источника света".into());
                continue;
            };
            let mut node = Node::new(
                scene.nodes.len() as u64 + 1,
                light["name"].as_str().unwrap_or("Свет").into(),
                None,
            );
            node.transform = transform;
            node.visible = light["enabled"] != false;
            node.light = Some(settings);
            scene.nodes.push(node);
        }
    }
    scene.play_camera = scene
        .nodes
        .iter()
        .find(|node| node.camera.is_some())
        .map(|node| node.id);
    let environment = if modern {
        &data["settings"]["environment"]
    } else {
        &data["lighting"]
    };
    if let Some(mut settings) = native::import_environment(environment) {
        if let Some(map) = settings.map.take() {
            match importer.copy(&map) {
                Ok(path) => settings.map = Some(path),
                Err(error) => warnings.push(format!("HDRI {}: {error:#}", map.display())),
            }
        }
        scene.environment = settings;
    }
    scene.bytes()?;
    Ok((scene, warnings))
}

struct ModelImporter<'a> {
    root: &'a Path,
    target: Option<&'a Path>,
    copied: HashMap<PathBuf, PathBuf>,
    sample: Assets,
}

impl<'a> ModelImporter<'a> {
    fn new(root: &'a Path, target: Option<&'a Path>) -> Self {
        Self {
            root,
            target,
            copied: HashMap::new(),
            sample: Assets::default(),
        }
    }

    fn import(&mut self, relative: &Path) -> Result<PathBuf> {
        ensure!(is_model(relative), "Astrae импортирует модели GLB и FBX");
        if self.target.is_some() {
            self.sample
                .load_mesh(&resolve_asset(self.root, relative)?)?;
        }
        self.copy(relative)
    }

    fn copy(&mut self, relative: &Path) -> Result<PathBuf> {
        let input = resolve_asset(self.root, relative)?;
        let Some(target) = self.target else {
            return Ok(relative.to_owned());
        };
        if let Some(path) = self.copied.get(&input) {
            return Ok(path.clone());
        }
        let leaf = relative.file_name().context("пустое имя ресурса")?;
        let folder = target.join("imported");
        fs::create_dir_all(&folder)?;
        resolve_asset(target, Path::new("imported"))?;
        let mut serial = 1;
        let output = loop {
            let path =
                PathBuf::from("imported").join(format!("{serial}-{}", leaf.to_string_lossy()));
            let output = destination(target, &path)?;
            match fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(output)
            {
                Ok(mut file) => {
                    std::io::copy(&mut fs::File::open(&input)?, &mut file)?;
                    break path;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => serial += 1,
                Err(error) => return Err(error.into()),
            }
        };
        self.copied.insert(input, output.clone());
        Ok(output)
    }
}

fn array<const N: usize>(value: &Value, default: [f32; N]) -> [f32; N]
where
    [f32; N]: serde::de::DeserializeOwned,
{
    serde_json::from_value(value.clone()).unwrap_or(default)
}

fn parse_pose(pose: &Value) -> Option<Transform> {
    let [x, y, z] = array(&pose["scale"], [1.; 3]);
    let rotation = Quat::from_array(array(&pose["rotation"], [0., 0., 0., 1.]));
    let translation = Vec3::from_array(array(
        pose.get("translation").unwrap_or(&pose["position"]),
        [0.; 3],
    ));
    if !translation.is_finite()
        || !(x > 0. && (x - y).abs() < 1e-5 && (x - z).abs() < 1e-5)
        || !rotation.is_finite()
        || rotation.length_squared() < 1e-6
    {
        return None;
    }
    let scale = Vec3::new(x, y, z);
    let (transform, _) = decompose_pose(translation, rotation, scale, true);
    Some(transform)
}
