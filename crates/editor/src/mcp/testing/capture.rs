use super::*;
use base64::Engine;
use image::ImageEncoder;
use std::sync::mpsc;

/// A readback is delivered only to the exact test that requested these pixels.
pub(crate) struct Shot {
    pub target: api::CaptureTarget,
    pub camera_id: Option<u64>,
    pub frame: u64,
    metadata: Value,
    file: PathBuf,
    single: bool,
    tx: mpsc::Sender<Result<Encoded>>,
    wake: jobs::Wake,
}

pub(super) struct Encoded {
    pub data: Value,
    pub png: Option<String>,
}

impl Shot {
    pub(super) fn new(
        live: &Live,
        target: api::CaptureTarget,
        camera_id: Option<u64>,
        label: Option<String>,
        single: bool,
        tx: mpsc::Sender<Result<Encoded>>,
    ) -> Self {
        let frame = &live.frame;
        let file = live.dir.join(format!("frame-{:06}.png", frame.id));
        let metadata = json!({"test_id":live.id,"source":live.mode,"frame_id":frame.id,"time":frame.clock,"unix_ms":unix_ms(),
            "target":target,"camera_id":camera_id,"scale":frame.scale,"window_size":frame.size,"graph_zoom":frame.zoom,
            "tab_id":frame.tab,"revision":frame.rev,"resources_pending":frame.loading,"pointer":frame.interaction(),"label":label,"path":file});
        Self {
            target,
            camera_id,
            frame: frame.id,
            metadata,
            file,
            single,
            tx,
            wake: live.wake.clone(),
        }
    }
    pub fn fail(self, reason: &str) {
        let _ = self.tx.send(Err(reject("capture_unavailable", reason)));
        (self.wake)()
    }
    pub fn pixels(self, pixels: Option<egui::ColorImage>) {
        let Some(image) = pixels else {
            return self.fail("Не удалось прочитать текстуру");
        };
        let wake = self.wake.clone();
        let tx = self.tx.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("editor-png".into())
            .spawn(move || {
                let result = self.encode(image);
                let _ = self.tx.send(result);
                (self.wake)()
            })
        {
            let _ = tx.send(Err(error.into()));
            wake();
        }
    }
    fn encode(&self, image: egui::ColorImage) -> Result<Encoded> {
        use std::io::Write;
        let [w, h] = image.size;
        ensure!(w * h <= 8_388_608, "Слишком большой снимок");
        let mut png = Vec::new();
        let bytes: &[u8] = bytemuck::cast_slice(&image.pixels);
        image::codecs::png::PngEncoder::new_with_quality(
            &mut png,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Sub,
        )
        .write_image(bytes, w as u32, h as u32, image::ExtendedColorType::Rgba8)?;
        std::fs::File::create_new(&self.file)?.write_all(&png)?;
        let mut data = self.metadata.clone();
        data["width"] = json!(w);
        data["height"] = json!(h);
        data["blake3"] = json!(blake3::hash(&png).to_hex().to_string());
        let image = if self.single && png.len() <= 22 * 1024 * 1024 {
            Some(base64::engine::general_purpose::STANDARD.encode(png))
        } else {
            None
        };
        Ok(Encoded { data, png: image })
    }
}
