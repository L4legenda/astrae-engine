use std::path::Path;

use anyhow::Result;
use astrae_assets::authoring::{Document, LEGACY_SUFFIX, native};
use astrae_assets::{
    Assets, Camera, DirectionalLight, Material, Mesh, Object, Scene, Transform, Vertex,
};

/// Load any scene form the player understands: native `.scene`, packed
/// `.sceneb`, legacy `.astrae.scene` or a flat `scene.json`.
pub fn load(path: &Path, asset_root: Option<&Path>, assets: &mut Assets) -> Result<Scene> {
    let native_source = native::is_source(path) || native::is_packed(path);
    let legacy = path
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(LEGACY_SUFFIX);
    if !native_source && !legacy && asset_root.is_none() {
        return assets.load_scene(path);
    }
    let root = match asset_root {
        Some(root) => root.to_path_buf(),
        None => native::asset_root(path)?.to_path_buf(),
    };
    let document = if native_source {
        native::open(path, &root)?
    } else {
        Document::read(path)?
    };
    document.load(&root, assets)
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
