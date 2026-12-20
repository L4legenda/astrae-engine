//! Split associative normal-over stacks for real-time GPU previews. Masks,
//! effects and complex blending continue through the full compositor.
use crate::PhotoDocument;
use photocraft_color::PixelFormat;
use photocraft_doc::{BlendMode, Document, Layer, LayerContent, LayerId};
use photocraft_raster::Rgba8Image;

pub struct Planes {
    pub size: [u32; 2],
    pub under: Rgba8Image,
    pub moving: Rgba8Image,
    pub above: Rgba8Image,
    pub selection: Option<Vec<u8>>,
}

pub struct Source {
    doc: Document,
    moving: Vec<LayerId>,
    whole: Vec<LayerId>,
    frame: [f32; 4],
}
// Flatten only associative normal-over stacks. Unsupported blends/masks/effects
// keep the native path rather than showing an inaccurate preview.
fn flatten(
    layers: &[Layer],
    selected: &[LayerId],
    inherited: bool,
    visible: bool,
    flat: &mut Vec<Layer>,
    moving: &mut Vec<LayerId>,
    whole: &mut Vec<LayerId>,
) -> Option<()> {
    for layer in layers {
        if layer.mask.is_some()
            || layer.vector_mask.is_some()
            || !layer.effects.items.is_empty()
            || layer.frame.is_some()
            || layer.clipped
            || layer.excluded_channels != 0
            || layer.blend_if != Default::default()
            || layer.advanced != Default::default()
            || layer.video.is_some()
        {
            return None;
        }
        let chosen = inherited || selected.contains(&layer.id);
        match &layer.content {
            LayerContent::Group(group)
                if matches!(layer.blend, BlendMode::Normal | BlendMode::PassThrough)
                    && layer.opacity == 1.0
                    && layer.fill_opacity == 1.0
                    && group.artboard.is_none() =>
            {
                flatten(
                    &group.children,
                    selected,
                    chosen,
                    visible && layer.visible,
                    flat,
                    moving,
                    whole,
                )?;
            }
            LayerContent::Raster(_) if layer.blend == BlendMode::Normal => {
                let mut copy = layer.clone();
                copy.visible &= visible;
                if chosen {
                    moving.push(layer.id);
                    if inherited {
                        whole.push(layer.id);
                    }
                }
                flat.push(copy);
            }
            _ => return None,
        }
    }
    Some(())
}
impl Source {
    pub fn new(doc: &PhotoDocument, frame: [f32; 4]) -> Option<Self> {
        let selected = if doc.selected.is_empty() {
            doc.active_id().into_iter().collect()
        } else {
            doc.selected.clone()
        };
        let targets =
            photocraft_engine::commands::transform_cmds::box_targets(&doc.document, &selected);
        if targets.iter().any(|id| !selected.contains(id)) {
            return None;
        }
        Self::for_layers(doc, frame, &selected)
    }

    /// Render only the stationary layers. A live 3D target will replace
    /// the selected raster, with opacity applied once after depth testing.
    pub fn for_model(doc: &PhotoDocument, layer: LayerId) -> Option<(Self, f32)> {
        if doc.document.selection.is_some() {
            return None;
        }
        let mut source = Self::for_layers(doc, [0., 0., 1., 1.], &[layer])?;
        let raster = source.doc.layer_mut(layer)?;
        let opacity = if raster.visible {
            raster.opacity * raster.fill_opacity
        } else {
            0.
        };
        raster.visible = false;
        Some((source, opacity))
    }

    fn for_layers(doc: &PhotoDocument, frame: [f32; 4], selected: &[LayerId]) -> Option<Self> {
        if doc.mask_target
            || doc.mask_view.is_some()
            || doc.document.mode != photocraft_doc::ColorMode::Rgb
            || doc.document.depth != photocraft_doc::SampleType::U8
        {
            return None;
        }
        if !frame
            .into_iter()
            .all(|v| v.is_finite() && v.abs() <= 32768.)
            || frame[0] >= frame[2]
            || frame[1] >= frame[3]
        {
            return None;
        }
        let mut source = Source {
            doc: doc.document.clone(),
            moving: Vec::new(),
            whole: Vec::new(),
            frame,
        };
        let mut flat = Vec::new();
        flatten(
            &doc.document.layers,
            selected,
            false,
            true,
            &mut flat,
            &mut source.moving,
            &mut source.whole,
        )?;
        let indices = flat
            .iter()
            .enumerate()
            .filter(|(_, l)| source.moving.contains(&l.id))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if indices.is_empty() || indices.windows(2).any(|p| p[1] != p[0] + 1) {
            return None;
        }
        if source.moving.len() > 1
            && source.doc.selection.is_some()
            && source.whole.len() != source.moving.len()
        {
            return None;
        }
        // A selected fragment rejoins its original layer before that layer's
        // opacity is applied. Baking opacity separately into both pieces would
        // make overlapping translucent fragments too opaque in the live view.
        if source.doc.selection.is_some()
            && flat.iter().any(|l| {
                source.moving.contains(&l.id)
                    && !source.whole.contains(&l.id)
                    && (l.opacity != 1.0 || l.fill_opacity != 1.0)
            })
        {
            return None;
        }
        source.doc.layers = flat;
        Some(source)
    }
    pub fn prepare(self) -> Result<Planes, String> {
        prepare(self)
    }
}
fn bitmap(doc: &Document, rect: photocraft_geom::Rect) -> Rgba8Image {
    if !doc.layers.iter().any(|l| l.visible) {
        return Rgba8Image::new(1, 1);
    }
    let side = rect.width().max(rect.height());
    if side > 4096 {
        photocraft_compose::render_reduced_rect(
            doc,
            rect,
            (rect.width() * 4096 / side).max(1),
            (rect.height() * 4096 / side).max(1),
        )
        .to_rgba8()
    } else {
        photocraft_compose::render(doc, rect).to_rgba8()
    }
}
fn prepare(source: Source) -> Result<Planes, String> {
    let mut under = source.doc.clone();
    let mut moving = source.doc.clone();
    let mut above = source.doc.clone();
    let first = source
        .doc
        .layers
        .iter()
        .position(|l| source.moving.contains(&l.id))
        .unwrap();
    let last = source
        .doc
        .layers
        .iter()
        .rposition(|l| source.moving.contains(&l.id))
        .unwrap();
    under.layers.truncate(last + 1);
    above.layers.drain(..last + 1);
    moving.layers = source.doc.layers[first..=last].to_vec();
    for layer in &mut under.layers {
        if !source.moving.contains(&layer.id) {
            continue;
        }
        if let Some(selection) = source
            .doc
            .selection
            .as_ref()
            .filter(|_| !source.whole.contains(&layer.id))
        {
            let (part, rest) = photocraft_engine::commands::transform_cmds::split_selected(
                layer.surface().unwrap(),
                selection,
            )
            .map_err(|e| e.to_string())?;
            layer.content = LayerContent::Raster(rest);
            moving
                .layers
                .iter_mut()
                .find(|l| l.id == layer.id)
                .unwrap()
                .content = LayerContent::Raster(part);
        } else {
            layer.visible = false;
        }
    }
    let f = source.frame;
    let rect = photocraft_geom::Rect::new(f[0] as i32, f[1] as i32, f[2] as i32, f[3] as i32);
    Ok(Planes {
        under: bitmap(&under, under.bounds()),
        moving: bitmap(&moving, rect),
        above: bitmap(&above, above.bounds()),
        size: [source.doc.size.width, source.doc.size.height],
        selection: source.doc.selection.as_ref().map(|mask| {
            mask.convert(PixelFormat::GRAY8)
                .to_interleaved(source.doc.bounds())
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_geom::{Rect, Size};
    use photocraft_raster::Surface;

    fn raster(rect: Rect, color: [u8; 4]) -> Layer {
        let mut surface = Surface::new(PixelFormat::RGBA8);
        surface.write_interleaved(rect, &color.repeat((rect.width() * rect.height()) as usize));
        Layer::new("test", LayerContent::Raster(surface))
    }
    fn pixel(image: &Rgba8Image, x: usize, y: usize) -> [u8; 4] {
        let i = (y * image.width as usize + x) * 4;
        image.pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn live_transform_planes_keep_stationary_pixels_and_occluding_layers() {
        let mut doc = Document::new("test", Size::new(24, 16), ColorMode::Rgb, SampleType::U8);
        let bottom = raster(doc.bounds(), [240, 240, 240, 255]);
        let middle = raster(Rect::new(2, 2, 20, 14), [40, 100, 220, 255]);
        let top = raster(Rect::new(12, 4, 23, 10), [240, 70, 30, 255]);
        let id = middle.id;
        doc.layers = vec![bottom, middle, top];
        let mut selection = Surface::new(PixelFormat::GRAY8);
        selection.write_interleaved(Rect::new(4, 3, 10, 11), &[255; 48]);
        doc.selection = Some(selection);
        let planes = prepare(Source {
            doc: doc.clone(),
            moving: vec![id],
            whole: vec![],
            frame: [4.0, 3.0, 10.0, 11.0],
        })
        .unwrap();
        assert_eq!(pixel(&planes.under, 5, 5), [240, 240, 240, 255]);
        assert_eq!(pixel(&planes.under, 2, 5), [40, 100, 220, 255]);
        assert_eq!(pixel(&planes.moving, 2, 2), [40, 100, 220, 255]);
        assert_eq!(pixel(&planes.above, 14, 6), [240, 70, 30, 255]);
        assert_eq!(pixel(&planes.above, 5, 5)[3], 0);

        let mut flat = vec![];
        let mut moving = vec![];
        let mut whole = vec![];
        doc.layers[1].blend = BlendMode::Multiply;
        assert!(
            flatten(
                &doc.layers,
                &[id],
                false,
                true,
                &mut flat,
                &mut moving,
                &mut whole
            )
            .is_none(),
            "Blends dependent on underlying pixels require native compositing"
        );
    }

    #[test]
    fn live_transform_groups_inherit_visibility_and_ignore_fragment_selection() {
        let child = raster(Rect::new(2, 2, 6, 6), [40, 100, 220, 255]);
        let child_id = child.id;
        let mut group = Layer::group("group", vec![child]);
        group.visible = false;
        let mut flat = vec![];
        let mut moving = vec![];
        let mut whole = vec![];
        flatten(
            std::slice::from_ref(&group),
            &[group.id],
            false,
            true,
            &mut flat,
            &mut moving,
            &mut whole,
        )
        .unwrap();
        assert_eq!(moving, vec![child_id]);
        assert_eq!(whole, vec![child_id]);
        assert!(!flat[0].visible);
    }
}
