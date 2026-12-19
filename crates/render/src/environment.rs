//! Linear HDR cube textures shared by lighting and the optional skybox.

use std::io::Read;

use anyhow::{Result, ensure};

use crate::Gpu;

#[derive(Debug)]
pub struct EnvironmentCube {
    size: u32,
    levels: Vec<Vec<u8>>,
}

impl EnvironmentCube {
    /// Each level contains tightly packed RGBA16F data in +X, -X, +Y, -Y, +Z, -Z order.
    pub fn new(size: u32, levels: Vec<Vec<u8>>) -> Result<Self> {
        ensure!((1..=1024).contains(&size), "HDRI cube face size is invalid");
        ensure!(
            !levels.is_empty() && levels.len() <= size.ilog2() as usize + 1,
            "HDRI mip count is invalid"
        );
        for (index, level) in levels.iter().enumerate() {
            let edge = (size >> index).max(1) as usize;
            ensure!(
                level.len() == edge * edge * 8 * 6,
                "HDRI mip {index} has an invalid byte count"
            );
        }
        Ok(Self { size, levels })
    }

    pub fn from_ktx2(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() >= 104 && bytes.starts_with(b"\xabKTX 20\xbb\r\n\x1a\n"),
            "not a KTX2 cubemap"
        );
        let word =
            |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let long =
            |offset: usize| u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap());
        let scheme = word(44);
        ensure!(
            word(12) == 97 && matches!(scheme, 0 | 2),
            "expected RGBA16F KTX2 with no compression or Zstandard"
        );
        let size = word(20);
        ensure!(
            (1..=1024).contains(&size) && word(24) == size,
            "expected square cube faces"
        );
        ensure!(
            word(28) == 0 && word(32) == 0 && word(36) == 6,
            "expected a single six-face cubemap"
        );
        let count = word(40) as usize;
        ensure!(
            (1..=size.ilog2() as usize + 1).contains(&count) && bytes.len() >= 80 + count * 24,
            "invalid KTX2 mip index"
        );
        let levels = (0..count)
            .map(|index| {
                let entry = 80 + index * 24;
                let start = usize::try_from(long(entry))?;
                let len = usize::try_from(long(entry + 8))?;
                let edge = (size >> index).max(1) as usize;
                let expected = edge * edge * 8 * 6;
                ensure!(
                    long(entry + 16) == expected as u64,
                    "invalid KTX2 mip length"
                );
                ensure!(
                    start <= bytes.len() && len <= bytes.len() - start,
                    "truncated KTX2 cubemap"
                );
                let level = &bytes[start..start + len];
                if scheme == 0 {
                    ensure!(
                        level.len() == expected,
                        "invalid uncompressed KTX2 mip length"
                    );
                    return Ok(level.to_vec());
                }
                let decoder = ruzstd::decoding::StreamingDecoder::new(level)
                    .map_err(|error| anyhow::anyhow!("invalid KTX2 Zstandard frame: {error}"))?;
                let mut raw = Vec::with_capacity(expected);
                decoder.take(expected as u64 + 1).read_to_end(&mut raw)?;
                ensure!(raw.len() == expected, "invalid decoded KTX2 mip length");
                Ok(raw)
            })
            .collect::<Result<_>>()?;
        Self::new(size, levels)
    }

    pub(super) fn upload(&self, gpu: &Gpu, label: &str) -> wgpu::TextureView {
        let cube_extent = |size| wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: cube_extent(self.size),
            mip_level_count: self.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (index, bytes) in self.levels.iter().enumerate() {
            let edge = (self.size >> index).max(1);
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: index as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(edge * 8),
                    rows_per_image: Some(edge),
                },
                cube_extent(edge),
            );
        }
        texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        })
    }
}

#[derive(Debug)]
pub struct EnvironmentMaps {
    pub diffuse: EnvironmentCube,
    pub specular: EnvironmentCube,
    /// Presets can use the top specular mip for the background.
    pub skybox: Option<EnvironmentCube>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ktx2_reads_every_mip_and_rejects_invalid_offsets() {
        let mut bytes = vec![0; 128 + 192 + 48];
        bytes[..12].copy_from_slice(b"\xabKTX 20\xbb\r\n\x1a\n");
        for (index, value) in [(12, 97u32), (20, 2), (24, 2), (36, 6), (40, 2)] {
            bytes[index..index + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (index, value) in [
            (80, 128u64),
            (88, 192),
            (96, 192),
            (104, 320),
            (112, 48),
            (120, 48),
        ] {
            bytes[index..index + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[320..].fill(17);
        let cube = EnvironmentCube::from_ktx2(&bytes).unwrap();
        assert_eq!(cube.size, 2);
        assert_eq!(cube.levels, vec![vec![0; 192], vec![17; 48]]);
        bytes[104..112].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(EnvironmentCube::from_ktx2(&bytes).is_err());
    }
}
