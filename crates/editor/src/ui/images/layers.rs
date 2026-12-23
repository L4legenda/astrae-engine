//! Image layer inspector, keyboard actions and transactional form previews.
mod catalog;
mod fields;
mod flyout;
mod forms;
mod mask_import;
mod tree;
mod ux;

use super::*;
use astrae_paint::{
    LayerLibraries, LayerMove, color, doc,
    doc::{Layer, LayerContent, LayerId},
    engine, photo_effect_params as effects,
};
use catalog::{color_hex, parse_color, title};
use forms::{FieldKind, Form};
use serde_json::Value;

#[derive(Default)]
pub struct Clipboard {
    layers: Vec<Layer>,
    style: Option<engine::CopiedStyle>,
    library: Option<LayerLibraries>,
    readonly: bool,
    samples: Vec<[f32; 4]>,
}

fn library_path() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(
        crate::project_manager::Store::settings_dir()
            .ok()?
            .join("image-layer-libraries.astraedata"),
    )
}

impl Clipboard {
    fn prepare(&mut self, doc: &mut PhotoDocument, notice: &mut Option<String>) {
        if self.library.is_none() {
            self.library = Some(
                match library_path()
                    .filter(|path| path.exists())
                    .map(|path| LayerLibraries::load(&path))
                {
                    Some(Ok(loaded)) => loaded,
                    Some(Err(e)) => {
                        self.readonly = true;
                        *notice = Some(format!("Не удалось прочитать библиотеку слоёв. {e}"));
                        LayerLibraries::default()
                    }
                    None => LayerLibraries::default(),
                },
            );
        }
        doc.set_libraries(self.library.as_ref().unwrap());
    }
    fn remember(&mut self, doc: &PhotoDocument) -> Result<(), String> {
        self.library = Some(doc.libraries());
        if self.readonly {
            return Err(
                "Повреждённая библиотека оставлена без изменений. Наборы доступны в этой сессии."
                    .into(),
            );
        }
        if let Some(path) = library_path() {
            self.library.as_ref().unwrap().save(&path)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum LayerAction {
    Quick(&'static str),
    Command(&'static str),
    Category(&'static str),
    Properties,
    Group,
    Copy,
    Paste,
    Preview,
    Advanced,
    Apply,
    Cancel,
    ImportMask,
    SaveEffectDefault,
    ResetEffectDefault,
    Select(usize, bool, bool),
    ToggleClipping(u64),
    Collapse(u64),
    Mask(usize),
    MaskPreview(bool),
    VectorMask(usize),
    FilterMask(usize),
    SmartFilter(usize, usize),
    SmartFilterVisible(usize, usize),
    EffectEdit(usize, usize),
    EffectToggle(usize, usize),
    EffectRemove(usize, usize),
    Move(u64, u64, &'static str, bool),
    SetBlend(LayerId, color::BlendMode),
    Label(doc::LabelColor),
    ToggleLock(u64),
    Lock(&'static str),
    Visibility(usize),
    Rename(usize),
}

#[derive(Default)]
struct Filter {
    filter: String,
    filter_kind: &'static str,
    filter_label: Option<doc::LabelColor>,
    only_selected: bool,
    only_visible: bool,
}

struct Preview {
    original: LayerMove,
    command: &'static str,
    params: Value,
    revision: u64,
}
struct MaskJob {
    layer: LayerId,
    revision: u64,
    read: Task<Option<astrae_paint::raster::Surface>>,
}

#[derive(Default)]
pub struct Inspector {
    panel: Option<&'static str>,
    anchor: Option<f32>,
    form: Option<Form>,
    advanced: bool,
    preview_enabled: bool,
    balance_tone: usize,
    preview: Option<Preview>,
    error: Option<String>,
    rename: Option<(usize, String, bool)>,
    search_open: bool,
    filter: Filter,
    query: String,
    import: Option<MaskJob>,
    tree: tree::Tree,
    property: Option<Preview>,
    picking: Option<(usize, palette::Picker, [f32; 4])>,
}
impl Inspector {
    pub fn deactivate(&mut self, doc: &mut PhotoDocument) {
        self.restore(doc);
        self.close();
        self.rename = None;
    }
    pub fn modal(&self) -> bool {
        self.panel.is_some()
            || self.form.is_some()
            || self.rename.is_some()
            || self.import.is_some()
    }

    pub fn keys(
        &mut self,
        ui: &Ui,
        doc: &mut PhotoDocument,
        clip: &mut Clipboard,
        notice: &mut Option<String>,
    ) {
        use LayerAction::*;
        let m = ui.input(|i| i.modifiers);
        let key = |k| ui.input(|i| i.key_pressed(k));
        let action = if m.command || m.ctrl {
            if key(Key::G) {
                Some(Quick(if m.shift {
                    "layer.ungroupLayers"
                } else if m.alt {
                    "layer.createClippingMask"
                } else {
                    "layer.groupLayers"
                }))
            } else if key(Key::N) && m.shift {
                Some(Quick("layer.new.layer"))
            } else if key(Key::J) {
                Some(Quick("layer.duplicate"))
            } else if key(Key::E) {
                Some(Quick(if m.shift {
                    "layer.mergeVisible"
                } else {
                    "layer.mergeLayers"
                }))
            } else if key(Key::C) || ui.input(|i| i.events.contains(&egui::Event::Copy)) {
                Some(Copy)
            } else if key(Key::V)
                || ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))))
            {
                Some(Paste)
            } else if key(Key::OpenBracket) {
                Some(Quick("layer.arrange.sendBackward"))
            } else if key(Key::CloseBracket) {
                Some(Quick("layer.arrange.bringForward"))
            } else {
                None
            }
        } else if key(Key::F2) {
            Some(Rename(doc.active))
        } else if key(Key::Delete) || key(Key::Backspace) {
            Some(Quick("layer.delete"))
        } else {
            None
        };
        if let Some(action) = action {
            self.action(ui, doc, clip, action, notice);
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        panel: Rect,
        doc: &mut PhotoDocument,
        clip: &mut Clipboard,
        notice: &mut Option<String>,
    ) {
        if let Some(job) = &self.import
            && let Some(result) = job.read.poll()
        {
            match result {
                Ok(Some(mask)) => {
                    if doc.revision != job.revision || !mask_import::apply(doc, job.layer, mask) {
                        *notice = Some("Слой изменился во время загрузки маски".into());
                    } else if doc.active_id() == Some(job.layer) {
                        doc.mask_target = true;
                    }
                }
                Ok(None) => {}
                Err(e) => *notice = Some(e.to_string()),
            }
            self.import = None;
        }
        let mut action = None;
        if panel.width() > 60. {
            ui.add_enabled_ui(
                self.panel.is_none() && self.form.is_none() && self.import.is_none(),
                |ui| {
                    action = self.list(ui, panel, doc, notice);
                },
            );
        }
        if let Some(action) = action {
            self.action(ui, doc, clip, action, notice);
        }
        if self.panel.is_some() || self.form.is_some() {
            self.flyout(ui, panel, doc, clip, notice);
        }
    }

    fn restore(&mut self, doc: &mut PhotoDocument) {
        if let Some(mut preview) = self.preview.take()
            && preview.revision == doc.revision
        {
            doc.cancel_move(&mut preview.original);
        }
    }
    fn update_preview(&mut self, doc: &mut PhotoDocument) {
        let Some(form) = &self.form else { return };
        if !self.preview_enabled || !ux::can_preview(form.command) {
            return;
        }
        let command = form.command;
        let params = match form.values() {
            Ok(v) => v,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        if self
            .preview
            .as_ref()
            .is_some_and(|p| p.revision != doc.revision || p.command != command)
        {
            self.restore(doc);
            self.form = None;
            return;
        }
        let p = self.preview.get_or_insert_with(|| Preview {
            original: doc.begin_move(),
            command,
            params: Value::Null,
            revision: doc.revision,
        });
        if p.params == params {
            self.error = None;
            return;
        }
        match doc.preview_layer_command(&mut p.original, command, params.clone()) {
            Ok(()) => {
                p.params = params;
                self.error = None;
            }
            Err(e) => {
                p.params = Value::Null;
                self.error = Some(e);
            }
        }
        p.revision = doc.revision;
    }
    fn close(&mut self) {
        self.form = None;
        self.panel = None;
        self.anchor = None;
        self.error = None;
        self.property = None;
        self.picking = None;
    }

    pub(super) fn open_command(
        &mut self,
        doc: &PhotoDocument,
        command: &'static str,
    ) -> Option<(&'static str, Value)> {
        let spec = engine::commands::find(command)?;
        let form = Form::new(spec, doc);
        self.panel = None;
        self.anchor = None;
        self.preview_enabled = true;
        if form.fields.is_empty() {
            return Some((command, form.params));
        }
        self.form = Some(form);
        None
    }

    fn action(
        &mut self,
        ui: &Ui,
        doc: &mut PhotoDocument,
        clip: &mut Clipboard,
        action: LayerAction,
        notice: &mut Option<String>,
    ) {
        use LayerAction::*;
        if matches!(
            action,
            Cancel
                | Category(_)
                | Command(_)
                | Properties
                | EffectEdit(..)
                | SmartFilter(..)
                | ImportMask
                | VectorMask(..)
        ) {
            self.restore(doc);
            self.advanced = false;
            self.preview_enabled = true;
            self.balance_tone = 1;
            self.error = None;
            self.property = None;
        }
        if matches!(
            action,
            Command(_)
                | Properties
                | Apply
                | SaveEffectDefault
                | ResetEffectDefault
                | EffectEdit(..)
        ) {
            clip.prepare(doc, notice);
        }
        let mut call = None;
        match action {
            Category(category) => {
                self.panel = Some(category);
                self.query.clear();
                self.form = None;
            }
            Apply => {
                if self.preview_enabled
                    && self
                        .form
                        .as_ref()
                        .is_some_and(|f| ux::can_preview(f.command))
                {
                    self.update_preview(doc);
                    if self.error.is_none() {
                        self.preview = None;
                        self.close();
                    }
                } else if let Some(form) = &self.form {
                    match form.values() {
                        Ok(params) => call = Some((form.command, params)),
                        Err(e) => self.error = Some(e),
                    }
                }
            }
            Cancel => self.close(),
            Advanced => self.advanced ^= true,
            Preview => {
                self.preview_enabled ^= true;
                if !self.preview_enabled {
                    self.restore(doc);
                }
            }
            Quick(command) => {
                call = Some((command, json!({})));
                self.close();
            }
            Group => {
                call = Some((
                    if doc.selected.len() > 1 {
                        "layer.groupLayers"
                    } else {
                        "layer.new.group"
                    },
                    json!({}),
                ));
                self.close();
            }
            Copy => {
                clip.layers = doc.copy_layers();
                self.close();
            }
            Paste => {
                if let Err(e) = doc.paste_layers(&clip.layers) {
                    *notice = Some(e);
                }
                self.close();
            }
            Visibility(index) => doc.visibility(index),
            Rename(index) => {
                if let Some(layer) = doc.layer(index) {
                    self.rename = Some((index, layer.name.clone(), true));
                    self.close();
                }
            }
            ImportMask => {
                self.close();
                if let Some(layer) = doc.active_id().filter(|&id| mask_import::can_add(doc, id)) {
                    let size = doc.size();
                    self.import = Some(MaskJob {
                        layer,
                        revision: doc.revision,
                        read: Task::spawn(Some(ui.ctx()), move || {
                            crate::ui::file_dialog::OpenFile::Mask
                                .choose()?
                                .map(|p| {
                                    mask_import::read_mask(&p, size).map_err(anyhow::Error::msg)
                                })
                                .transpose()
                        }),
                    });
                }
            }
            SaveEffectDefault => {
                if let Some(form) = &self.form
                    && let Some(kind) = form.command.strip_prefix("layer.layerStyle.")
                {
                    match form.values() {
                        Ok(mut params) => {
                            if let Some(params) = params.as_object_mut() {
                                for key in ["layer", "layers", "document", "add", "coalesce"] {
                                    params.remove(key);
                                }
                            }
                            call = Some((
                                "layer.layerStyle.makeDefault",
                                json!({"kind":kind,"params":params}),
                            ))
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
            }
            ResetEffectDefault => {
                if let Some(spec) = self
                    .form
                    .as_ref()
                    .and_then(|f| engine::commands::find(f.command))
                {
                    self.form = Some(Form::new(spec, doc));
                }
            }
            Collapse(id) => {
                let expanded = doc.document.layer(LayerId(id)).is_some_and(tree::collapsed);
                call = Some(("layer.setExpanded", json!({"layer":id,"expanded":expanded})));
            }
            Select(index, toggle, range) => {
                let ids = if range {
                    let rows = tree::tree_rows(doc, &self.filter);
                    rows.iter()
                        .position(|(i, _)| *i == doc.active)
                        .zip(rows.iter().position(|(i, _)| *i == index))
                        .map(|(a, b)| {
                            rows[a.min(b)..=a.max(b)]
                                .iter()
                                .map(|(_, (_, _, l))| l.id)
                                .collect::<Vec<_>>()
                        })
                } else {
                    None
                };
                doc.select(index, toggle, false);
                if let Some(ids) = ids {
                    doc.selected = ids;
                }
            }
            ToggleClipping(id) => {
                let id = LayerId(id);
                if let Some(layer) = doc.document.layer(id) {
                    let command = if layer.clipped {
                        "layer.releaseClippingMask"
                    } else if doc
                        .document
                        .path_of(id)
                        .and_then(|path| path.last().copied())
                        .is_some_and(|index| index > 0)
                    {
                        "layer.createClippingMask"
                    } else {
                        return;
                    };
                    call = Some((command, json!({"layer":id.0})));
                }
            }
            Mask(index) => {
                doc.select(index, false, false);
                doc.mask_target = doc.active_layer().is_some_and(|l| l.mask.is_some());
            }
            MaskPreview(overlay) => {
                call = Some((
                    "view.layerMask",
                    json!({"mode":if overlay{"toggleOverlay"}else{"toggleGray"},"mask":if doc.filter_target{"filter"}else{"layer"}}),
                ))
            }
            VectorMask(index) => {
                doc.select(index, false, false);
                if let Some(spec) = engine::commands::find("layer.vectorMask.edit") {
                    self.form = Some(Form::new(spec, doc));
                }
            }
            FilterMask(index) => {
                doc.select(index, false, false);
                match doc.ensure_filter_mask() {
                    Ok(()) => {
                        call = Some(("view.layerMask", json!({"mask":"filter","mode":"gray"})))
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            SmartFilter(index, filter) => {
                doc.select(index, false, false);
                if let Some(layer) = doc.active_layer()
                    && let LayerContent::Smart(s) = &layer.content
                    && let Some(value) = s.smart_filters.get(filter)
                {
                    self.form = Some(Form::structured(
                        "layer.smartFilter.setParams",
                        title(&value.command),
                        json!({"layer":layer.id.0,"index":filter,"params":value.params}),
                    ));
                }
            }
            SmartFilterVisible(index, filter) => {
                if let Some(layer) = doc.layer(index)
                    && let LayerContent::Smart(s) = &layer.content
                    && let Some(value) = s.smart_filters.get(filter)
                {
                    call = Some((
                        "layer.smartFilter.setVisible",
                        json!({"layer":layer.id.0,"index":filter,"visible":!value.visible}),
                    ));
                }
            }
            Move(from, to, position, copy) => {
                call = Some((
                    "layer.moveTo",
                    json!({"layers": if doc.selected.contains(&LayerId(from)) { doc.selected.iter().map(|l| l.0).collect::<Vec<_>>() } else {vec![from]}, "target":to,"position":position,"copy":copy}),
                ))
            }

            SetBlend(layer, blend) => {
                call = Some((
                    "layer.setProps",
                    json!({"layers":[layer.0],"blend":blend.label()}),
                ));
            }
            Label(value) => {
                call = Some(("layer.setLabelColor", json!({"color":value.id()})));
            }
            ToggleLock(id) => {
                if let Some(layer) = doc.document.layer(LayerId(id)) {
                    call = Some((
                        "layer.setProps",
                        json!({"layers":[id],"locks":{"all":!layer.locks.all}}),
                    ));
                }
            }
            Lock(key) => {
                let locks = doc
                    .active_id()
                    .map(|id| doc.document.effective_locks(id))
                    .unwrap_or_default();
                let locked = match key {
                    "all" => locks.all,
                    "pixels" => locks.pixels,
                    "position" => locks.position,
                    "transparency" => locks.transparency,
                    _ => false,
                };
                call = Some((
                    "layer.setProps",
                    json!({"layers":doc.selected.iter().map(|l| l.0).collect::<Vec<_>>(),"locks":{key:!locked}}),
                ));
            }
            EffectToggle(index, effect) | EffectRemove(index, effect) => {
                if let Some(layer) = doc.layer(index) {
                    let mut items = layer.effects.items.clone();
                    if matches!(action, EffectRemove(..)) {
                        if effect < items.len() {
                            items.remove(effect);
                        }
                    } else if let Some(fx) = items.get_mut(effect) {
                        fx.set_enabled(!fx.enabled());
                    }
                    call = Some((
                        "layer.layerStyle.replace",
                        json!({"layer":layer.id.0,"effects":items.into_iter().map(|fx|json!({"kind":engine::layer_style::kind_of(&fx),"params":{},"fx":fx})).collect::<Vec<_>>()}),
                    ));
                }
            }
            EffectEdit(index, effect) => {
                self.panel = None;
                self.anchor = None;
                doc.select(index, false, false);
                if let Some(layer) = doc.active_layer() {
                    let angle = doc.document.global_light.angle;
                    let effects = layer
                        .effects
                        .items
                        .iter()
                        .map(|fx| {
                            json!({
                                "kind": engine::layer_style::kind_of(fx),
                                "params": effects::values_of(fx, angle),
                                "on": fx.enabled(),
                                "fx": serde_json::to_value(fx).unwrap_or(Value::Null)
                            })
                        })
                        .collect::<Vec<_>>();
                    self.form = Some(Form::structured(
                        "layer.layerStyle.replace",
                        "Эффекты слоя".into(),
                        json!({"layer":layer.id.0,"effects":effects}),
                    ));
                    if let Some(form) = self.form.as_mut() {
                        form.effect = Some(effect);
                        form.title = layer
                            .effects
                            .items
                            .get(effect)
                            .map(|fx| {
                                title(&format!(
                                    "layer.layerStyle.{}",
                                    engine::layer_style::kind_of(fx)
                                ))
                            })
                            .unwrap_or_else(|| "Эффект слоя".into());
                    }
                }
            }
            Command(command) => {
                call = self.open_command(doc, command);
            }
            Properties => {
                self.panel = None;
                self.anchor = None;
                if let Some(layer) = doc.active_layer() {
                    if doc.mask_target
                        && doc.filter_target
                        && let LayerContent::Smart(smart) = &layer.content
                        && let Some(mask) = &smart.filter_mask
                    {
                        self.form = Some(Form::structured(
                            "editor.filterMaskOptions",
                            "Маска смарт-фильтров".into(),
                            json!({"layer":layer.id.0,"enabled":mask.enabled,"linked":mask.linked,"density":mask.density*100.0,"feather":mask.feather}),
                        ));
                        return;
                    }
                    let command = match &layer.content {
                        _ if doc.mask_target => "layer.layerMask.edit",
                        LayerContent::Adjustment(_) => "layer.setAdjustment",
                        LayerContent::Fill(doc::Fill::Solid(_)) => "layer.fill.solidColor.set",
                        LayerContent::Fill(doc::Fill::Gradient { .. }) => "gradient.fill.set",
                        LayerContent::Fill(doc::Fill::Pattern { .. }) => "layer.fill.pattern.set",
                        LayerContent::Text(_) => "type.edit",
                        LayerContent::Shape(_) => "shape.edit",
                        _ => {
                            self.panel = Some("Параметры слоя");
                            return;
                        }
                    };
                    if let Some(spec) = engine::commands::find(command) {
                        self.form = Some(Form::new(spec, doc));
                    }
                }
            }
        }
        if let Some((command, params)) = call {
            if command == "layer.layerStyle.pasteLayerStyle" {
                doc.set_copied_style(clip.style.clone());
            }
            match doc.layer_command(command, params) {
                Ok(value) => {
                    if command == "layer.layerStyle.copyLayerStyle" {
                        clip.style = doc.copied_style();
                    }
                    if command != "layer.layerStyle.makeDefault" {
                        self.form = None;
                        self.panel = None;
                    }
                    *notice = value["warnings"]
                        .as_array()
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(" · ")
                        })
                        .filter(|s| !s.is_empty());
                    if library_mutation(command)
                        && let Err(e) = clip.remember(doc)
                    {
                        *notice = Some(e);
                    }
                }
                Err(e) => {
                    if self.form.is_some() {
                        self.error = Some(e);
                    } else {
                        *notice = Some(e);
                    }
                }
            }
        }
    }
}

fn library_mutation(command: &str) -> bool {
    (command.starts_with("style.presets.")
        || command.starts_with("pattern.")
        || command.starts_with("gradient.presets.")
        || command.starts_with("shape.presets.")
        || command.starts_with("layer.layerStyle.contours.")
        || command == "layer.layerStyle.makeDefault"
        || command == "edit.definePattern")
        && !command.ends_with(".list")
        && !command.ends_with(".apply")
        && !command.to_ascii_lowercase().contains("export")
}
