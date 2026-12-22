use super::{Dialog, Editor};
use crate::files::{
    self,
    model::primitives::{Settings, Shape},
    transfer,
};
use anyhow::{Result, ensure};
use astrae_assets::{
    authoring::{Document, native},
    files::destination,
};
use std::{io::Cursor, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Scene,
    Image,
    Primitive(Shape),
    Fog,
}

impl Kind {
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Scene => ".scene",
            Self::Image => ".png",
            Self::Primitive(_) => ".glb",
            Self::Fog => ".fog",
        }
    }
}

pub(crate) struct Form {
    pub folder: PathBuf,
    pub kind: Kind,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub transparent: bool,
    pub mesh: Settings,
    pub focus: bool,
    pub error: Option<String>,
}

impl Form {
    pub fn stem(&self) -> &str {
        let name = self.name.trim();
        let suffix = self.kind.suffix();
        if name.to_ascii_lowercase().ends_with(suffix) {
            &name[..name.len() - suffix.len()]
        } else {
            name
        }
    }

    pub fn target(&self) -> Result<PathBuf> {
        let stem = self.stem();
        ensure!(
            !stem.is_empty()
                && !stem.contains(['/', '\\'])
                && !stem.starts_with('.')
                && !stem.ends_with([' ', '.']),
            "Введите название файла без пути"
        );
        let target = self.folder.join(format!("{stem}{}", self.kind.suffix()));
        ensure!(
            self.kind != Kind::Scene || native::is_source(&target),
            "Сохраните расширение .scene"
        );
        Ok(target)
    }

    fn suggest(&mut self, editor: &Editor) {
        let stem = match self.kind {
            Kind::Image => "Новое изображение",
            Kind::Primitive(shape) => shape.label(),
            Kind::Fog => "Туман",
            Kind::Scene => "Новая сцена",
        };
        let parent = editor.root.join(&self.folder);
        self.name = (1..10_000)
            .map(|n| {
                if n == 1 {
                    stem.into()
                } else {
                    format!("{stem} ({n})")
                }
            })
            .find(|name| {
                let p = parent.join(format!("{name}{}", self.kind.suffix()));
                !p.exists()
                    && (!matches!(self.kind, Kind::Primitive(_))
                        || !p.with_extension("editdata").exists())
            })
            .unwrap_or_else(|| stem.into());
    }
}

impl Editor {
    pub(crate) fn request_creation(&mut self, folder: PathBuf, kind: Kind) {
        let mut form = Form {
            folder,
            kind,
            name: String::new(),
            width: 1024,
            height: 1024,
            transparent: true,
            mesh: Settings::default(),
            focus: true,
            error: None,
        };
        match kind {
            Kind::Primitive(shape) => {
                form.mesh.shape = shape;
                if shape == Shape::Torus {
                    form.mesh.rings = 24;
                }
            }
            Kind::Fog => form.mesh.size = glam::Vec3::new(10., 2., 10.),
            _ => {}
        }
        form.suggest(self);
        self.dialog = Some(Dialog::Create(Box::new(form)));
    }

    pub(crate) fn create_resource(&mut self, form: &Form) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let relative = form.target()?;
        let _lock = transfer::Lock::idle(&self.root)?;
        files::paths::checked(&self.root, &relative.to_string_lossy())?;
        let path = destination(&self.root, &relative)?;
        ensure!(!path.exists(), "Файл уже существует");
        match form.kind {
            Kind::Scene => {
                let (bytes, _) = native::save(&Document::new(form.stem().into()), false)?;
                files::atomic_create(&path, &bytes)?;
            }
            Kind::Image => {
                let (w, h) = (form.width, form.height);
                ensure!(
                    (1..=8192).contains(&w) && (1..=8192).contains(&h) && w * h <= 4096 * 4096,
                    "Допустимо от 1 до 8192 пикселей по каждой стороне и до 16 Мп всего"
                );
                let fill = if form.transparent { [0; 4] } else { [255; 4] };
                let image = image::RgbaImage::from_pixel(w, h, image::Rgba(fill));
                let mut data = Cursor::new(Vec::new());
                image.write_to(&mut data, image::ImageFormat::Png)?;
                files::atomic_create(&path, data.get_ref())?;
            }
            Kind::Primitive(_) => {
                form.mesh
                    .build(form.stem())?
                    .publish(&self.root, &relative, false)?;
            }
            Kind::Fog => {
                // Bevy applies its default FogVolumeSettings to an empty settings object.
                let preset =
                    serde_json::json!({"version":1,"size":form.mesh.size.to_array(),"settings":{}});
                ensure!(
                    form.mesh
                        .size
                        .to_array()
                        .into_iter()
                        .all(|s| (0.01..=1000.).contains(&s)),
                    "Размер от 0,01 до 1000 метров"
                );
                files::atomic_create(&path, &serde_json::to_vec_pretty(&preset)?)?;
            }
        }
        self.refresh_after_change(&format!("Создан файл · {}", relative.display()));
        self.browser.enter(form.folder.clone());
        self.browser.focus_file(relative);
        Ok(())
    }
}
