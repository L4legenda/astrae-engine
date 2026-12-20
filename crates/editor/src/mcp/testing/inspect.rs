//! Instrument actual egui layout and interaction rectangles. No registry or string
//! formatting is allocated on normal frames.
use super::*;
use egui::{Context as Ctx, LayerId, Pos2, Rect, Response, Ui};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

#[derive(Clone)]
struct Entry {
    kind: &'static str,
    rect: Rect,
    visible: Rect,
    layer: LayerId,
    enabled: bool,
    hovered: bool,
    pressed: bool,
}
#[derive(Default)]
struct Pass {
    entries: BTreeMap<String, Entry>,
    blocked: Option<String>,
    loading: bool,
}
thread_local! {
    static CURRENT:RefCell<Option<Pass>>=const{RefCell::new(None)};
    static SYNTHETIC:Cell<bool>=const{Cell::new(false)};
    static SAVED:Cell<bool>=const{Cell::new(false)};
}

pub(crate) fn synthetic() -> bool {
    SYNTHETIC.get()
}
pub(crate) fn recording() -> bool {
    CURRENT.with_borrow(Option::is_some)
}
pub(crate) fn pending_asset() {
    CURRENT.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.loading = true
        }
    })
}
pub(crate) fn live_input() -> bool {
    synthetic() && !SAVED.get()
}

pub(crate) fn allow_tab_change() -> bool {
    if live_input() {
        block(
            "Сценарий привязан к одной вкладке. Для смены вкладки завершите тест и используйте tab_open, tab_activate или tab_close",
        );
        return false;
    }
    true
}
pub(crate) fn allow_write() -> Result<()> {
    if live_input() {
        block("Для записи в проект используйте явную команду MCP");
        return Err(reject(
            "explicit_command_required",
            "Нужна отдельная команда записи",
        ));
    }
    Ok(())
}
pub(crate) fn block(why: &str) {
    CURRENT.with_borrow_mut(|v| {
        if let Some(pass) = v {
            pass.blocked = Some(why.into())
        }
    });
}
pub(crate) fn target(ui: &Ui, id: impl std::fmt::Display, kind: &'static str, rect: Rect) {
    record(ui, id, kind, rect, None)
}
pub(crate) fn response(
    ui: &Ui,
    id: impl std::fmt::Display,
    kind: &'static str,
    response: &Response,
) {
    record(ui, id, kind, response.rect, Some(response))
}
fn record(
    ui: &Ui,
    id: impl std::fmt::Display,
    kind: &'static str,
    rect: Rect,
    r: Option<&Response>,
) {
    CURRENT.with_borrow_mut(|v| {
        let Some(pass) = v else { return };
        let visible = rect.intersect(ui.clip_rect());
        if !visible.is_positive() || !visible.is_finite() || pass.entries.len() >= 4096 {
            return;
        }
        pass.entries.insert(
            id.to_string(),
            Entry {
                kind,
                rect,
                visible,
                layer: ui.layer_id(),
                enabled: ui.is_enabled() && r.is_none_or(Response::enabled),
                hovered: r.is_some_and(Response::hovered),
                pressed: r.is_some_and(Response::is_pointer_button_down_on),
            },
        );
    });
}
pub(in crate::mcp) fn begin(synthetic: bool, saved: bool) {
    SYNTHETIC.set(synthetic);
    SAVED.set(saved);
    CURRENT.with_borrow_mut(|pass| *pass = Some(Pass::default()));
}
pub(crate) fn pass() {
    CURRENT.with_borrow_mut(|pass| {
        if let Some(pass) = pass {
            pass.entries.clear()
        }
    })
}

fn coords(rect: Rect) -> [f32; 4] {
    [rect.min.x, rect.min.y, rect.max.x, rect.max.y]
}
#[derive(Default)]
pub(in crate::mcp) struct Frame {
    pub id: u64,
    pub size: [u32; 2],
    pub scale: f32,
    pub clock: f64,
    pub tab: u64,
    pub rev: u64,
    pub zoom: Option<f32>,
    entries: BTreeMap<String, Entry>,
    pub layout: u64,
    pub identity_since: u64,
    modal: bool,
    pub loading: bool,
    pointer: Option<Pos2>,
}
impl Frame {
    pub fn end(&mut self, ctx: &Ctx, ed: &Editor, size: [u32; 2], scale: f32) -> Option<String> {
        SYNTHETIC.set(false);
        SAVED.set(false);
        let mut pass = CURRENT.with_borrow_mut(Option::take).unwrap_or_default();
        let tab = tabs::active(ed).unwrap_or(u64::MAX);
        let rev = tabs::revision(ed, tab).unwrap_or(0);
        let zoom = ed.stories.current().map(|t| t.zoom);
        let drawer = [("browser.panel", "browser."), ("music.panel", "music.")]
            .into_iter()
            .find_map(|(id, prefix)| pass.entries.get(id).map(|e| (e.visible, prefix)));
        let modal = ed.dialog.is_some()
            || egui::Popup::is_any_open(ctx)
            || ed
                .stories
                .current()
                .is_some_and(|t| t.preview.is_some() || t.text_edit.is_some() || t.popup.is_some())
            || ed.stories.show_variables;
        for (id, e) in &mut pass.entries {
            let center = e.visible.center();
            let covered = drawer
                .is_some_and(|(r, prefix)| r.contains(center) && !id.starts_with(prefix))
                && e.layer.order < egui::Order::Foreground;
            let under_modal = modal
                && !id.starts_with("preview.")
                && !id.starts_with("modal.")
                && e.layer.order < egui::Order::Foreground;
            if covered
                || under_modal
                || ctx
                    .layer_id_at(center)
                    .is_some_and(|l| l != e.layer && l.order > e.layer.order)
            {
                e.enabled = false;
            }
        }
        let changed = self.modal != modal
            || self.size != size
            || self.scale != scale
            || self.tab != tab
            || self.rev != rev
            || self.zoom != zoom
            || self.entries.len() != pass.entries.len()
            || self.entries.iter().any(|(id, e)| {
                pass.entries.get(id).is_none_or(|n| {
                    n.enabled != e.enabled
                        || n.rect != e.rect
                        || n.visible != e.visible
                        || n.layer != e.layer
                })
            });
        self.id += 1;
        if self.tab != tab || self.rev != rev || self.identity_since == 0 {
            self.identity_since = self.id
        }
        if changed || self.layout == 0 {
            self.layout = self.id
        }
        self.modal = modal;
        self.tab = tab;
        self.rev = rev;
        self.size = size;
        self.scale = scale;
        self.clock = ctx.input(|i| i.time);
        self.pointer = ctx.input(|i| i.pointer.latest_pos());
        self.loading = pass.loading;
        self.entries = pass.entries;
        self.zoom = zoom;
        pass.blocked
    }
    pub fn interaction(&self) -> Value {
        let hover: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, e)| e.hovered)
            .map(|(id, _)| id)
            .collect();
        let press: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, e)| e.pressed)
            .map(|(id, _)| id)
            .collect();
        json!({"position":self.pointer.map(|p|[p.x,p.y]),"hovered":hover,"pressed":press})
    }
    pub fn phase(&self, id: &str, hover: Option<bool>, press: Option<bool>) -> bool {
        hover.is_none_or(|x| self.entries.get(id).is_some_and(|e| e.hovered == x))
            && press.is_none_or(|x| self.entries.get(id).is_some_and(|e| e.pressed == x))
    }
    pub fn describe(&self, a: &api::UiInspect) -> Value {
        let query = a.query.as_deref().unwrap_or("").to_lowercase();
        let values=self.entries.iter().filter(|(id,e)|a.area.as_ref().is_none_or(|area|id.split('.').next()==Some(area))
            &&(id.to_lowercase().contains(&query)||e.kind.contains(&query))).map(|(id,e)|json!({
            "id":id,"kind":e.kind,"rect":coords(e.rect),"visible_rect":coords(e.visible),
            "center":[e.visible.center().x,e.visible.center().y],"enabled":e.enabled,"hovered":e.hovered,"pressed":e.pressed
        })).collect::<Vec<_>>();
        json!({"test_id":a.test_id,"frame_id":self.id,"layout_since":self.layout,"size":self.size,"scale":self.scale,
            "time":self.clock,"pointer":self.interaction(),"graph_zoom":self.zoom,"resources_pending":self.loading,"tab_id":self.tab,"revision":self.rev,"elements":values})
    }
    pub fn matches(
        &self,
        id: &str,
        visible: Option<bool>,
        enabled: Option<bool>,
        rect: Option<[f32; 4]>,
    ) -> bool {
        let entry = self.entries.get(id);
        visible.unwrap_or(true) == entry.is_some()
            && enabled.is_none_or(|enabled| entry.is_some_and(|e| e.enabled == enabled))
            && rect.is_none_or(|r| {
                entry.is_some_and(|e| {
                    coords(e.rect)
                        .iter()
                        .zip(r)
                        .all(|(a, b)| (a - b).abs() <= 0.5)
                })
            })
    }
    pub fn locate(&self, aim: &api::Aim, old: Option<u64>) -> Result<Pos2> {
        match aim {
            api::Aim::Id(id) => {
                let entry = self.entries.get(id).ok_or_else(|| {
                    reject("target_unavailable", format!("Нет видимого элемента {id}"))
                })?;
                if !entry.enabled {
                    return Err(reject(
                        "target_blocked",
                        format!("Элемент {id} перекрыт или недоступен"),
                    ));
                }
                Ok(entry.visible.center())
            }
            api::Aim::Point([x, y]) => {
                if old.is_some_and(|f| f < self.layout)
                    || *x < 0.
                    || *y < 0.
                    || *x * self.scale >= self.size[0] as f32
                    || *y * self.scale >= self.size[1] as f32
                {
                    return Err(reject(
                        "stale_frame",
                        "Обновите размеры и координаты через ui_inspect",
                    ));
                }
                Ok(egui::pos2(*x, *y))
            }
        }
    }
}
