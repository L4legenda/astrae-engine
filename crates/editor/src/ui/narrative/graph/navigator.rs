//! A single searchable node list for navigation, diagnostics and wiring.
use super::*;
use crate::components::icon;

#[derive(Clone, Default)]
struct Search {
    query: String,
    cursor: usize,
    hits: Vec<Hit>,
    rows: usize,
}

#[derive(Clone)]
struct Hit {
    id: u32,
    answer: Option<usize>,
    kind: NodeKind,
    title: String,
    detail: String,
}

fn results(doc: &Dialogue, assets: &mut Assets, mode: Popup, query: &str) -> Vec<Hit> {
    let needle = widgets::normalized(query.trim());
    let number = needle.strip_prefix('#').and_then(|s| s.parse::<u32>().ok());
    let matches = |s: &str| {
        if needle.is_empty() {
            return true;
        }
        let text = widgets::normalized(s);
        needle.split_whitespace().all(|part| text.contains(part))
    };
    let mut warnings: HashMap<u32, Vec<astrae_dialogue::NodeWarning>> = HashMap::new();
    if mode == Popup::Issues {
        for problem in issues(doc, assets.catalog) {
            warnings.entry(problem.node).or_default().push(problem);
        }
    }
    let mut hits = vec![];
    for n in &doc.nodes {
        if mode == Popup::Targets && n.kind == NodeKind::Start
            || mode == Popup::Issues && !warnings.contains_key(&n.id)
            || number.is_some_and(|id| id != n.id)
        {
            continue;
        }
        let mut title = format!("{} #{}", n.kind.label(), n.id);
        if let Some(person) = n.speaker.as_deref().and_then(|file| assets.character(file)) {
            title.push_str("  ·  ");
            title.push_str(&person.name);
        }
        let plain;
        let body = match n.kind {
            NodeKind::Start => &doc.title,
            NodeKind::Jump => n.dialogue.as_deref().unwrap_or("Диалог не выбран"),
            _ if n.text.contains('[') => {
                plain = text::styled_runs(&n.text, &n.text_format, &n.text_spans, usize::MAX)
                    .into_iter()
                    .map(|(text, _)| text)
                    .collect::<String>();
                &plain
            }
            _ => n.text.as_str(),
        };
        if let Some(issues) = warnings.remove(&n.id) {
            for issue in issues {
                if number.is_some() || matches(&format!("{title} {} {body}", issue.message)) {
                    hits.push(Hit {
                        id: n.id,
                        answer: issue.answer,
                        kind: n.kind,
                        title: title.clone(),
                        detail: issue.message,
                    });
                }
            }
            continue;
        }
        let (detail, answer) =
            if number.is_some() || needle.is_empty() || matches(&format!("{title} {body}")) {
                let line = body
                    .lines()
                    .find(|line| !line.trim().is_empty() && matches(line))
                    .or_else(|| body.lines().find(|line| !line.trim().is_empty()))
                    .unwrap_or("Без текста");
                (line.to_owned(), None)
            } else if let Some((i, answer)) = n
                .answers()
                .iter()
                .enumerate()
                .find(|(_, c)| matches(&format!("{title} {}", c.text)))
            {
                (format!("Ответ {}  ·  {}", i + 1, answer.text), Some(i))
            } else {
                continue;
            };
        hits.push(Hit {
            id: n.id,
            answer,
            kind: n.kind,
            title,
            detail,
        });
    }
    hits
}

pub(in crate::ui::narrative) fn navigate(ui: &Ui, tab: &mut StoryTab, assets: &mut Assets) {
    let (Content::Dialogue(doc), Some(mode)) = (&tab.content, tab.popup) else {
        return;
    };
    let heading = match mode {
        Popup::Targets => "Выберите ноду для перехода",
        Popup::Find => "Поиск по графу",
        Popup::Issues => "Замечания к графу",
        _ => return,
    };
    let id = ui.scope_id().with(("navigator", tab.id, mode));
    let saved = ui.data_mut(|d| d.remove_temp::<Search>(id));
    let fresh = saved.is_none();
    let mut state = saved.unwrap_or_default();
    let mut choice = None;
    let (_, close) = widgets::modal(ui, id, heading, |ui| {
        let input = id.with("search");
        let [up, down, enter] = widgets::list_keys(ui, input);
        let rect = ui.allocate_space(vec2(ui.available_width(), 36.)).1;
        let hint = if mode == Popup::Issues {
            "Текст замечания или #номер"
        } else {
            "Реплика, ответ, персонаж или #номер"
        };
        let r = widgets::search(ui, input, rect, &mut state.query, hint);
        if fresh {
            r.request_focus();
        }
        if r.changed() {
            state.cursor = 0;
        }
        // The underlying graph is locked while this modal is open. Build
        // results only on edits and keep the input still as the list shrinks.
        if fresh || r.changed() {
            state.hits = results(doc, assets, mode, &state.query);
            if fresh {
                state.rows = state.hits.len().clamp(1, 6);
            }
        }
        let hits = &state.hits;
        let height = (ui.available_height() - 28.).clamp(56., state.rows as f32 * 58.);
        if hits.is_empty() {
            let note = if mode == Popup::Targets && doc.nodes.len() <= 1 {
                "Пока нет нод для перехода. Добавьте реплику или завершение."
            } else {
                "Совпадений нет. Измените запрос."
            };
            ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
                ui.set_min_height(height);
                ui.colored_label(MUTED, note);
            });
        }
        if up {
            state.cursor = state.cursor.saturating_sub(1);
        }
        if down {
            state.cursor += 1;
        }
        state.cursor = state.cursor.min(hits.len().saturating_sub(1));
        if enter && let Some(hit) = hits.get(state.cursor) {
            choice = Some((hit.id, hit.answer));
        }
        ui.spacing_mut().item_spacing.y = 2.;
        if !hits.is_empty() {
            egui::ScrollArea::vertical()
                .id_salt("nodes")
                .max_height(height)
                .auto_shrink([false, false])
                .show_rows(ui, 56., hits.len(), |ui, range| {
                    if up || down || r.changed() || fresh {
                        widgets::reveal_row(ui, range.start, state.cursor, 56.);
                    }
                    for i in range {
                        let hit = &hits[i];
                        let (rect, row) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 56.), Sense::click());
                        let active = i == state.cursor && r.has_focus();
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        if active {
                            ui.painter().rect_filled(rect, 7., theme::HOVER);
                        }
                        widgets::plate(ui, &row, 7., false);
                        let ink = color(hit.kind);
                        icon::paint(
                            ui,
                            symbol(hit.kind),
                            ink,
                            rect.left_center() + vec2(20., 0.),
                            17.,
                        );
                        let content = rect.shrink2(vec2(38., 6.));
                        widgets::clipped_font(
                            ui,
                            content.with_max_y(content.center().y),
                            &hit.title,
                            widgets::strong(13.),
                            TEXT,
                        );
                        widgets::clipped(
                            ui,
                            content.with_min_y(content.center().y),
                            &hit.detail,
                            13.,
                            if mode == Popup::Issues { AMBER } else { MUTED },
                        );
                        if active || row.hovered() || row.has_focus() {
                            icon::paint(
                                ui,
                                Icon::Forward,
                                FOCUS,
                                rect.right_center() - vec2(19., 0.),
                                16.,
                            );
                        }
                        row.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                row.enabled(),
                                format!("{} · {}", hit.title, hit.detail),
                            )
                        });
                        if row.on_hover_text(&hit.detail).clicked() {
                            choice = Some((hit.id, hit.answer));
                        }
                    }
                });
        }
        ui.add_space(8.);
        let verb = if mode == Popup::Targets {
            "соединить"
        } else {
            "перейти"
        };
        ui.label(
            RichText::new(format!(
                "Найдено {}     ·     ↑ ↓  выбор     ·     Enter  {verb}",
                hits.len()
            ))
            .size(12.)
            .color(MUTED),
        );
    });
    if close || choice.is_some() {
        tab.popup = None;
        if let Some((to, answer)) = choice {
            if mode == Popup::Targets {
                if let Some((from, index)) = tab.graph.link {
                    apply(ui, tab, Change::Link(from, index, Some(to)));
                }
            } else {
                tab.graph.focus_node = Some((to, answer));
            }
        }
        tab.graph.link = None;
        ui.ctx().request_repaint();
    } else {
        ui.data_mut(|d| d.insert_temp(id, state));
    }
}
