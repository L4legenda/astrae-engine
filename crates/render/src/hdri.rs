//! HDRI assets prepared while the scene is loading, with diffuse and specular filtering.

use crate::{EnvironmentCube, EnvironmentMaps};
use anyhow::{Context, Result, ensure};
use glam::{Vec2, Vec3};
use serde::Deserialize;
use std::{
    f32::consts::{PI, TAU},
    io::{self, Cursor},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    SmallStudio,
    PhotoStudio,
    SoftStudio,
    Warehouse,
    Interior,
    Cloudy,
    VeniceSunset,
    IndustrialSunset,
    Forest,
    Night,
}

impl Preset {
    fn name(self) -> &'static str {
        match self {
            Self::SmallStudio => "studio_small_09",
            Self::PhotoStudio => "brown_photostudio_02",
            Self::SoftStudio => "christmas_photo_studio_07",
            Self::Warehouse => "empty_warehouse_01",
            Self::Interior => "lebombo",
            Self::Cloudy => "kloofendal_48d_partly_cloudy_puresky",
            Self::VeniceSunset => "venice_sunset",
            Self::IndustrialSunset => "industrial_sunset_02_puresky",
            Self::Forest => "phalzer_forest_01",
            Self::Night => "moonless_golf",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct PanoramaAsset {
    pub asset: PathBuf,
}

pub fn load(
    root: &Path,
    asset: Option<&PanoramaAsset>,
    preset: Option<Preset>,
) -> Result<Option<EnvironmentMaps>> {
    if let Some(asset) = asset {
        let resolved = resolve(root, &asset.asset)?;
        let bytes = astrae_assets::io::read(&resolved)
            .with_context(|| format!("reading HDRI {}", resolved.display()))?;
        let extension = resolved
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        // Editor presets are saved as a path to the specular cube. Use
        // the corresponding diffuse cube when restoring the authored probe.
        if extension == "ktx2" {
            let specular = EnvironmentCube::from_ktx2(&bytes)?;
            let diffuse = if let Some(prefix) = resolved
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".specular.ktx2"))
            {
                let diffuse = resolved.with_file_name(format!("{prefix}.diffuse.ktx2"));
                if astrae_assets::io::is_file(&diffuse) {
                    EnvironmentCube::from_ktx2(&astrae_assets::io::read(resolve(root, &diffuse)?)?)?
                } else {
                    EnvironmentCube::from_ktx2(&bytes)?
                }
            } else {
                EnvironmentCube::from_ktx2(&bytes)?
            };
            return Ok(Some(EnvironmentMaps {
                specular,
                diffuse,
                skybox: None,
            }));
        }
        let panorama = decode(&bytes, &extension)
            .with_context(|| format!("decoding HDRI {}", resolved.display()))?;
        let sky_size = (panorama.width / 4).clamp(16, 1024).next_power_of_two();
        return prepare(panorama, sky_size, 256, 64).map(Some);
    }
    let Some(preset) = preset else {
        return Ok(None);
    };
    let cube = |kind: &str| -> Result<EnvironmentCube> {
        let path = PathBuf::from(format!("hdri/editor/{}.{kind}.ktx2", preset.name()));
        let path = resolve(root, &path)?;
        let bytes = astrae_assets::io::read(&path)
            .with_context(|| format!("reading HDRI {}", path.display()))?;
        EnvironmentCube::from_ktx2(&bytes)
            .with_context(|| format!("decoding HDRI {}", path.display()))
    };
    Ok(Some(EnvironmentMaps {
        diffuse: cube("diffuse")?,
        specular: cube("specular")?,
        skybox: None,
    }))
}

fn resolve(root: &Path, path: &Path) -> Result<PathBuf> {
    let root = astrae_assets::io::canonicalize(root)?;
    let resolved = astrae_assets::io::canonicalize(root.join(path))
        .with_context(|| format!("finding HDRI asset {}", path.display()))?;
    ensure!(
        resolved.starts_with(&root),
        "HDRI asset is outside the project asset directory"
    );
    Ok(resolved)
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn decode(bytes: &[u8], extension: &str) -> io::Result<Panorama> {
    let format = match extension {
        "hdr" => image::ImageFormat::Hdr,
        "exr" => image::ImageFormat::OpenExr,
        _ => return Err(invalid("Нужна панорама HDR или EXR")),
    };
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(2048);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|error| invalid(error.to_string()))?
        .into_rgb32f();
    let (width, height) = image.dimensions();
    if width != 2 * height || height < 8 {
        return Err(invalid(
            "Панорама должна иметь пропорции 2:1 и разрешение до 4K",
        ));
    }
    let mut pixels = image.into_raw();
    for value in &mut pixels {
        *value = if value.is_finite() {
            value.clamp(0.0, 60_000.0)
        } else {
            0.0
        };
    }
    Ok(Panorama {
        width,
        height,
        pixels,
    })
}

struct Panorama {
    width: u32,
    height: u32,
    pixels: Vec<f32>,
}

/// A self-contained studio for material inspection, even in projects without HDRIs.
pub fn preview_studio() -> Result<EnvironmentMaps> {
    let (width, height) = (256, 128);
    let mut pixels = Vec::with_capacity((width * height * 3) as usize);
    let key = Vec3::new(-0.65, 0.72, 0.50).normalize();
    let rim = Vec3::new(0.80, 0.38, -0.55).normalize();
    for y in 0..height {
        let (sin_theta, cos_theta) = ((y as f32 + 0.5) * PI / height as f32).sin_cos();
        for x in 0..width {
            let phi = ((x as f32 + 0.5) / width as f32 - 0.5) * TAU;
            let dir = Vec3::new(sin_theta * phi.cos(), cos_theta, sin_theta * phi.sin());
            let room = Vec3::splat(0.09 + 0.32 * dir.y.max(0.) + 0.12 * (-dir.y).max(0.));
            let softbox = |axis| ((dir.dot(axis) - 1.) * 22.).exp();
            let color = room
                + Vec3::new(6.5, 6.2, 5.9) * softbox(key)
                + Vec3::new(3.2, 3.6, 4.2) * softbox(rim);
            pixels.extend(color.to_array());
        }
    }
    // Use the same diffuse convolution and roughness mip chain as imported HDRIs.
    prepare(
        Panorama {
            width,
            height,
            pixels,
        },
        1,
        64,
        32,
    )
}

impl Panorama {
    fn pixel(&self, x: u32, y: u32) -> Vec3 {
        let index = ((y * self.width + x) * 3) as usize;
        Vec3::from_slice(&self.pixels[index..index + 3])
    }

    fn sample(&self, uv: Vec2) -> Vec3 {
        let x = uv.x * self.width as f32 - 0.5;
        let y = (uv.y * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let x0 = x.floor() as i32;
        let y0 = y.floor() as u32;
        let x1 = (x0 + 1).rem_euclid(self.width as i32) as u32;
        let x0_wrapped = x0.rem_euclid(self.width as i32) as u32;
        let y1 = (y0 + 1).min(self.height - 1);
        self.pixel(x0_wrapped, y0)
            .lerp(self.pixel(x1, y0), x - x0 as f32)
            .lerp(
                self.pixel(x0_wrapped, y1)
                    .lerp(self.pixel(x1, y1), x - x0 as f32),
                y - y0 as f32,
            )
    }

    fn half_size(&self) -> Self {
        let (width, height) = (self.width / 2, self.height / 2);
        let mut pixels = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                pixels.extend_from_slice(
                    &((self.pixel(x * 2, y * 2)
                        + self.pixel(x * 2 + 1, y * 2)
                        + self.pixel(x * 2, y * 2 + 1)
                        + self.pixel(x * 2 + 1, y * 2 + 1))
                        * 0.25)
                        .to_array(),
                );
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }
}

fn uv(direction: Vec3) -> Vec2 {
    Vec2::new(
        direction.z.atan2(direction.x) / TAU + 0.5,
        direction.y.clamp(-1.0, 1.0).acos() / PI,
    )
}

fn cube_direction(face: u32, x: u32, y: u32, size: u32) -> Vec3 {
    let u = (x as f32 + 0.5) * 2.0 / size as f32 - 1.0;
    let v = (y as f32 + 0.5) * 2.0 / size as f32 - 1.0;
    match face {
        0 => Vec3::new(1.0, -v, -u),
        1 => Vec3::new(-1.0, -v, u),
        2 => Vec3::new(u, 1.0, v),
        3 => Vec3::new(u, -1.0, -v),
        4 => Vec3::new(u, -v, 1.0),
        _ => Vec3::new(-u, -v, -1.0),
    }
    .normalize()
}

fn pack(color: Vec3, bytes: &mut Vec<u8>) {
    for value in [color.x, color.y, color.z, 1.0] {
        bytes.extend_from_slice(
            &half::f16::from_f32(value.clamp(0.0, 60_000.0))
                .to_bits()
                .to_le_bytes(),
        );
    }
}

fn sh_basis(d: Vec3) -> [f32; 9] {
    [
        0.2820948,
        0.48860252 * d.x,
        0.48860252 * d.y,
        0.48860252 * d.z,
        1.0925485 * d.x * d.y,
        1.0925485 * d.y * d.z,
        0.31539157 * (3.0 * d.z * d.z - 1.0),
        1.0925485 * d.x * d.z,
        0.54627424 * (d.x * d.x - d.y * d.y),
    ]
}

fn irradiance(source: &Panorama) -> [Vec3; 9] {
    let mut coefficients = [Vec3::ZERO; 9];
    for y in 0..source.height {
        let theta = (y as f32 + 0.5) * PI / source.height as f32;
        let weight = theta.sin() * TAU / source.width as f32 * PI / source.height as f32;
        for x in 0..source.width {
            let phi = ((x as f32 + 0.5) / source.width as f32 - 0.5) * TAU;
            let direction = Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            );
            let color = source.pixel(x, y) * weight;
            for (coefficient, basis) in coefficients.iter_mut().zip(sh_basis(direction)) {
                *coefficient += color * basis;
            }
        }
    }
    let bands = [
        1.0,
        2.0 / 3.0,
        2.0 / 3.0,
        2.0 / 3.0,
        0.25,
        0.25,
        0.25,
        0.25,
        0.25,
    ];
    std::array::from_fn(|i| coefficients[i] * bands[i])
}

fn face_bytes(size: u32, color: impl Fn(u32, Vec3) -> Vec3 + Sync) -> Vec<u8> {
    let render = |face| {
        let mut bytes = Vec::with_capacity((size * size * 8) as usize);
        for y in 0..size {
            for x in 0..size {
                pack(color(face, cube_direction(face, x, y, size)), &mut bytes);
            }
        }
        bytes
    };
    #[cfg(target_arch = "wasm32")]
    {
        (0..6).flat_map(render).collect()
    }
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..6)
            .map(|face| {
                let render = &render;
                scope.spawn(move || render(face))
            })
            .collect();
        jobs.into_iter()
            .flat_map(|job| job.join().expect("HDRI filter worker panicked"))
            .collect()
    })
}

fn prepare(
    source: Panorama,
    sky_size: u32,
    spec_size: u32,
    samples: u32,
) -> Result<EnvironmentMaps> {
    let mut mips = vec![source];
    while mips.last().unwrap().height >= 2 {
        mips.push(mips.last().unwrap().half_size());
    }
    let projection = mips.iter().find(|image| image.width <= 512).unwrap();
    let coefficients = irradiance(projection);
    let diffuse = face_bytes(32, |_, direction| {
        coefficients
            .iter()
            .zip(sh_basis(direction))
            .fold(Vec3::ZERO, |sum, (c, b)| sum + *c * b)
            .max(Vec3::ZERO)
    });
    let skybox = face_bytes(sky_size, |_, direction| mips[0].sample(uv(direction)));
    let mut specular = vec![face_bytes(spec_size, |_, direction| {
        mips[0].sample(uv(direction))
    })];
    let levels = spec_size.ilog2() + 1;
    for level in 1..levels {
        let roughness = level as f32 / (levels - 1) as f32;
        let alpha2 = roughness.powi(4);
        let points: Vec<_> = (0..samples)
            .map(|index| {
                let xi = (index as f32 + 0.5) / samples as f32;
                let azimuth = index.reverse_bits() as f32 * (1.0 / 4294967296.0) * TAU;
                let cos_h = ((1.0 - xi) / (1.0 + (alpha2 - 1.0) * xi)).sqrt();
                let sin_h = (1.0 - cos_h * cos_h).max(0.0).sqrt();
                let nl = (2.0 * cos_h * cos_h - 1.0).max(0.0);
                let pdf = alpha2 / (4.0 * PI * (cos_h * cos_h * (alpha2 - 1.0) + 1.0).powi(2));
                (
                    Vec3::new(sin_h * azimuth.cos(), sin_h * azimuth.sin(), cos_h),
                    nl,
                    pdf,
                )
            })
            .filter(|(_, weight, _)| *weight > 0.0)
            .collect();
        let weight_sum: f32 = points.iter().map(|(_, weight, _)| *weight).sum();
        specular.push(face_bytes(spec_size >> level, |_, normal| {
            let up = if normal.y.abs() > 0.99 {
                Vec3::X
            } else {
                Vec3::Y
            };
            let tangent = up.cross(normal).normalize();
            let bitangent = normal.cross(tangent);
            let mut sum = Vec3::ZERO;
            for (h, weight, pdf) in &points {
                let half = tangent * h.x + bitangent * h.y + normal * h.z;
                let light = half * (2.0 * h.z) - normal;
                let area = 2.0 * PI * PI / (mips[0].width * mips[0].height) as f32
                    * (1.0 - light.y * light.y).max(0.0).sqrt().max(1e-4);
                let lod = (0.5 * (1.0 / (samples as f32 * pdf * area)).log2())
                    .clamp(0.0, (mips.len() - 1) as f32);
                let first = lod.floor() as usize;
                let coordinate = uv(light);
                let color = mips[first].sample(coordinate).lerp(
                    mips[(first + 1).min(mips.len() - 1)].sample(coordinate),
                    lod.fract(),
                );
                sum += color * *weight;
            }
            sum / weight_sum
        }));
    }
    Ok(EnvironmentMaps {
        diffuse: EnvironmentCube::new(32, vec![diffuse])?,
        specular: EnvironmentCube::new(spec_size, specular)?,
        skybox: Some(EnvironmentCube::new(sky_size, vec![skybox])?),
    })
}
