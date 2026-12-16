use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    Assets, DirectionalLight, Transform,
    authoring::{Document, Node, aim_camera, aim_direction, decompose_pose, matrix, resolve_asset},
    files::{destination, is_model},
};
use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec3};
use serde_json::Value;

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
        for field in ["nodes", "lighting", "lights"] {
            if data.get(field).is_some() && !data[field].is_null() {
                warnings.push(format!("{field}: данные прежнего редактора пропущены"));
            }
        }
        let camera = data["scene"]["cameras"]
            .as_array()
            .and_then(|list| list.first());
        if let Some(c) = camera {
            set_camera(
                &mut scene,
                &c["placement"]["pose"],
                &c["projection"],
                &c["placement"]["lens"],
                &mut warnings,
            );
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
    let mut camera_seen = false;
    let mut light_seen = false;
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
            ModernComponents {
                scene: &mut scene,
                warnings: &mut warnings,
                camera_seen: &mut camera_seen,
                light_seen: &mut light_seen,
            }
            .apply(entry, &name, pose, node.parent.is_none());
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
                Ok(path) => {
                    node.mesh = Some(path);
                    warnings.push(format!("{name}: применён одноцветный материал Astrae"));
                }
                Err(error) => warnings.push(format!("{name}: {error:#}")),
            }
        } else if modern && entry["model"].is_string() {
            warnings.push(format!("{name}: ресурс модели не найден"));
        }
        scene.nodes.push(node);
    }
    if modern
        && data["settings"]
            .as_object()
            .is_some_and(|settings| !settings.is_empty())
    {
        warnings.push("Настройки окружения и расширения Bevy пропущены".into());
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
        let input = resolve_asset(self.root, relative)?;
        let Some(target) = self.target else {
            return Ok(relative.to_owned());
        };
        if let Some(path) = self.copied.get(&input) {
            return Ok(path.clone());
        }
        self.sample.load_mesh(&input)?;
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

struct ModernComponents<'a> {
    scene: &'a mut Document,
    warnings: &'a mut Vec<String>,
    camera_seen: &'a mut bool,
    light_seen: &'a mut bool,
}

impl ModernComponents<'_> {
    fn apply(&mut self, entry: &Value, name: &str, pose: &Value, parented: bool) {
        let camera = &entry["components"]["camera"];
        if !camera.is_null() && !*self.camera_seen && parented {
            *self.camera_seen = set_camera(
                self.scene,
                pose,
                &camera["projection"],
                &camera["lens"],
                self.warnings,
            );
        } else if !camera.is_null() {
            self.warnings.push(format!(
                "{name}: дополнительная или вложенная камера пропущена"
            ));
        }
        let light = &entry["components"]["light"];
        if !light.is_null() {
            if light["kind"] == "directional" && parented && !*self.light_seen {
                if let Some(transform) = parse_pose(pose) {
                    let direction = aim_direction(matrix(transform));
                    let color =
                        array(&light["color"], [1., 1., 1.]).map(|value| value.clamp(0., 1.));
                    self.scene.light = DirectionalLight {
                        direction: direction.into(),
                        color,
                    };
                    *self.light_seen = true;
                }
            } else {
                self.warnings
                    .push(format!("{name}: источник света пропущен"));
            }
        }
        if !entry["instance"].is_null() {
            self.warnings
                .push(format!("{name}: ссылка на вложенную сцену пропущена"));
        }
        if let Some(components) = entry["components"].as_object() {
            for key in components
                .keys()
                .filter(|key| *key != "camera" && *key != "light")
            {
                self.warnings
                    .push(format!("{name}: компонент {key} пропущен"));
            }
        }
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

fn set_camera(
    scene: &mut Document,
    pose: &Value,
    projection: &Value,
    lens: &Value,
    warnings: &mut Vec<String>,
) -> bool {
    if projection.as_str().is_some_and(|p| p != "perspective") {
        warnings.push("Ортографическая камера заменена камерой по умолчанию".into());
        return false;
    }
    let Some(transform) = parse_pose(pose) else {
        warnings.push("Не удалось перенести позу камеры".into());
        return false;
    };
    aim_camera(&mut scene.camera, matrix(transform));
    if let Some(fov) = lens.as_f64() {
        scene.camera.fov_degrees = (fov as f32).clamp(2., 178.);
    }
    true
}
