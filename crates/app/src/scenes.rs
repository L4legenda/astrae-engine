use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use astrae_assets::authoring::{Document, SceneFormat, native};
use astrae_assets::{
    Assets, Camera, DirectionalLight, Material, Mesh, Object, Scene, Transform, Vertex,
    files as project_files,
};

use crate::{room, runtime::Runtime};

/// Scene, room or embedded demo to load into a session.
#[derive(Clone, Debug)]
pub enum Input {
    /// Pick the loader from the file contents: JSON rooms and flat scenes.
    Auto(PathBuf),
    /// Force the native/legacy/flat scene loader.
    Scene(PathBuf),
    /// Force the JSON room loader.
    Room(PathBuf),
    /// The embedded triangle used by `--triangle` and smoke tests.
    Triangle,
}

/// Explicit source kind for tooling: `Input::file` and MCP `scene_open`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Auto,
    Scene,
    Room,
}

impl Kind {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "auto" => Ok(Self::Auto),
            "scene" => Ok(Self::Scene),
            "room" => Ok(Self::Room),
            other => bail!("unknown scene kind {other:?}; expected auto, scene or room"),
        }
    }
}

impl Input {
    /// Build an [`Input`] from an explicit [`Kind`] and a path.
    pub fn file(kind: Kind, path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        match kind {
            Kind::Auto => Self::Auto(path),
            Kind::Scene => Self::Scene(path),
            Kind::Room => Self::Room(path),
        }
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Auto(path) => format!("auto:{}", path.display()),
            Self::Scene(path) => format!("scene:{}", path.display()),
            Self::Room(path) => format!("room:{}", path.display()),
            Self::Triangle => "triangle".to_owned(),
        }
    }

    /// Load a game runtime from this source, using an optional scene asset directory.
    pub fn load_runtime(&self, asset_root: Option<&Path>, assets: &mut Assets) -> Result<Runtime> {
        let scene = match self {
            Self::Triangle => triangle(assets),
            Self::Room(path) => return room::load(path, assets),
            Self::Auto(path) if project_files::is_json(path) => {
                match room::load(path, assets) {
                    Ok(runtime) => return Ok(runtime),
                    Err(room_error) => load(path, asset_root, assets).map_err(|scene_error| {
                        anyhow!(
                            "{} is neither a room nor a scene\nroom: {room_error:#}\nscene: {scene_error:#}",
                            path.display()
                        )
                    })?,
                }
            }
            Self::Scene(path) | Self::Auto(path) => load(path, asset_root, assets)?,
        };
        Ok(Runtime::new(scene, assets))
    }
}

/// Load any scene form the player understands: native `.scene`, packed
/// `.sceneb`, legacy `.astrae.scene` or a flat `scene.json`.
pub fn load(path: &Path, asset_root: Option<&Path>, assets: &mut Assets) -> Result<Scene> {
    match (SceneFormat::of_path(path), asset_root) {
        (SceneFormat::Flat, Some(root)) => assets.load_scene_from_root(path, root),
        (SceneFormat::Flat, None) => assets.load_scene(path),
        (_, root) => {
            let root = match root {
                Some(root) => root,
                None => native::asset_root(path)?,
            };
            let document = Document::open(path, root)?;
            let mut scene = document.load(root, assets)?;
            if let Ok(pbr) = document.load_pbr(root, assets)
                && !pbr.objects.is_empty()
            {
                scene.pbr = Some(pbr);
            }
            Ok(scene)
        }
    }
}

/// Pack a native `.scene` source into a binary `.sceneb` file.
pub fn cook(source: &Path, output: &Path) -> Result<()> {
    native::cook_to(source, output)
}

/// The embedded triangle used by `--triangle` and the headless smoke tests.
pub fn triangle(assets: &mut Assets) -> Scene {
    let mesh = assets.add_mesh(Mesh {
        vertices: [[-0.9, -0.65, 0.0], [0.9, -0.65, 0.0], [0.0, 0.85, 0.0]]
            .into_iter()
            .map(|position| Vertex {
                position,
                normal: [0.0, 0.0, 1.0],
            })
            .collect(),
        indices: vec![0, 1, 2],
        radius: 1.2,
    });
    let material = assets.add_material(Material {
        version: 1,
        base_color: [0.04, 0.64, 0.52],
    });
    Scene {
        camera: Camera {
            position: [0.0, 0.0, 3.0],
            yaw_degrees: 0.0,
            pitch_degrees: 0.0,
            fov_degrees: 60.0,
            near: 0.1,
            far: 100.0,
        },
        light: DirectionalLight {
            direction: [0.0, -0.25, -1.0],
            color: [1.0; 3],
        },
        pbr: None,
        objects: vec![Object {
            model_override: None,
            mesh,
            material,
            transform: Transform {
                translation: [0.0; 3],
                rotation_degrees: [0.0; 3],
                scale: 1.0,
            },
        }],
    }
}
