//! Import luminance times alpha as an independent raster mask.
use super::{LayerId, PhotoDocument};
use astrae_paint::{
    color,
    doc::LayerMask,
    geom::{Rect, Size},
    raster::Surface,
};
use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn can_add(doc: &PhotoDocument, id: LayerId) -> bool {
    doc.document
        .layer(id)
        .is_some_and(|layer| layer.mask.is_none())
        && !doc.document.effective_locks(id).all
}

pub(super) fn apply(doc: &mut PhotoDocument, id: LayerId, surface: Surface) -> bool {
    if !can_add(doc, id) {
        return false;
    }
    doc.checkpoint();
    if let Some(layer) = doc.document.layer_mut(id) {
        layer.mask = Some(LayerMask {
            surface,
            ..LayerMask::reveal_all()
        });
    }
    doc.changed();
    true
}

pub(super) fn read_mask(path: &Path, size: Size) -> Result<Surface, String> {
    use image::ImageDecoder;
    let mut reader = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|error| format!("Не удалось открыть изображение маски: {error}"))?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > astrae_paint::MAX_PIXELS {
        return Err("Изображение маски должно быть не больше 16 Мп.".into());
    }
    let orientation = decoder.orientation().map_err(|error| error.to_string())?;
    let mut image =
        image::DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    image.apply_orientation(orientation);
    // Treat alpha as coverage before resampling, so hidden RGB cannot bleed into the mask.
    let gray = image.to_luma_alpha8();
    let gray = image::GrayImage::from_fn(gray.width(), gray.height(), |x, y| {
        let [light, alpha] = gray.get_pixel(x, y).0;
        image::Luma([((u16::from(light) * u16::from(alpha) + 127) / 255) as u8])
    });
    let fitted = if gray.dimensions() == (size.width, size.height) {
        gray
    } else {
        image::imageops::resize(
            &gray,
            size.width,
            size.height,
            image::imageops::FilterType::Triangle,
        )
    };
    let mut surface = Surface::new(color::PixelFormat::GRAY8);
    surface.write_interleaved(Rect::from_size(size), fitted.as_raw());
    Ok(surface)
}

pub(super) fn choose_image() -> io::Result<Option<PathBuf>> {
    #[cfg(target_os = "windows")]
    let output = {
        use std::os::windows::process::CommandExt;
        Command::new("powershell.exe").creation_flags(0x0800_0000)
            .args(["-NoProfile", "-STA", "-Command", concat!(
                "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
                "Add-Type -AssemblyName System.Windows.Forms; ",
                "$dialog = New-Object System.Windows.Forms.OpenFileDialog; ",
                "$dialog.Title = 'Astrae Editor — маска'; ",
                "$dialog.Filter = 'Images|*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.tga;*.gif;*.ico|All files|*.*'; ",
                "if ($dialog.ShowDialog() -eq 'OK') { [Console]::Write($dialog.FileName) }; $dialog.Dispose()"
            )]).output()?
    };
    #[cfg(target_os = "macos")]
    let output = Command::new("/usr/bin/osascript").args(["-e",
        "try\nreturn POSIX path of (choose file with prompt \"Выберите изображение маски\")\non error number -128\nreturn \"\"\nend try"
    ]).output()?;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let output = match Command::new("zenity")
        .args(["--file-selection", "--title=Изображение маски"])
        .output()
    {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Command::new("kdialog")
            .args(["--getopenfilename", "."])
            .output()?,
        result => result?,
    };
    if !output.status.success() {
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        if output.status.code() == Some(1) {
            return Ok(None);
        }
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    let value = String::from_utf8(output.stdout).map_err(io::Error::other)?;
    let path = value.trim_end_matches(['\r', '\n']);
    Ok((!path.is_empty()).then(|| PathBuf::from(path)))
}
