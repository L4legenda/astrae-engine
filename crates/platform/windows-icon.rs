// Shared Cargo build script for the editor and player executables.
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    use image::imageops::{FilterType, resize};
    use std::{env, fs::File, path::PathBuf};

    if env::var("CARGO_CFG_TARGET_OS")? != "windows" {
        return Ok(());
    }
    println!("cargo:rerun-if-changed=../platform/logo.rgba");
    let logo = image::RgbaImage::from_raw(48, 48, include_bytes!("logo.rgba").to_vec())
        .expect("expected a 48x48 RGBA logo");
    let mut frames = Vec::new();
    for size in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
        let pixels = resize(&logo, size, size, FilterType::Lanczos3);
        frames.push(IcoFrame::as_png(
            &pixels,
            size,
            size,
            image::ExtendedColorType::Rgba8,
        )?);
    }
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("astrae.ico");
    IcoEncoder::new(File::create(&path)?).encode_images(&frames)?;
    winresource::WindowsResource::new()
        .set_icon(&path.to_string_lossy())
        .compile_for(env!("CARGO_PKG_NAME"))?;
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
