//! Test values belong to one preview. They never go through the catalogue writer.
use super::*;
use crate::documents::Content;
use api::PreviewAction;
use astrae_dialogue::{
    conditions::Value as Var,
    runtime::{DialogueAction, DialoguePhase},
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Playback {
    prior: Option<BTreeMap<u64, Var>>,
    serial: u64,
    steps: u32,
    tab: Option<u64>,
}
impl Playback {
    pub fn owned(&self) -> bool {
        self.tab.is_some()
    }
    pub fn stop(&mut self, ed: &mut Editor) {
        if let Some(id) = self.tab.take()
            && let Some(t) = ed.stories.tabs.iter_mut().find(|t| t.id == id)
        {
            t.graph.preview = None;
        }
        if let Some(previous) = self.prior.take() {
            ed.stories.tests = previous
        }
    }
    pub fn claim(&mut self, ed: &Editor, id: u64) {
        if self.tab.is_none() {
            self.prior = Some(ed.stories.tests.clone());
            self.tab = Some(id);
            self.serial += 1;
        }
    }
    fn begin(&mut self, ed: &mut Editor, id: u64, a: &api::DialoguePreview) -> Result<()> {
        let (catalog, revision) = narrative::read_catalog(&ed.root)?;
        let mut tests = BTreeMap::new();
        if let Some(values) = &a.values {
            for (&key, val) in values {
                let var = catalog
                    .variables
                    .get(&key)
                    .context("Нет такой переменной")?;
                let value = narrative::variable(val);
                ensure!(
                    narrative::same_type(var.default, value),
                    "Несовместимое значение {}",
                    var.name
                );
                tests.insert(key, value);
            }
        }
        let t = ed.stories.current().context("Откройте диалог")?;
        ensure!(
            t.id == id && matches!(t.content, Content::Dialogue(_)),
            "Ожидалась вкладка диалога"
        );
        if t.graph.preview.is_some() && self.tab != Some(id) {
            return Err(reject("busy", "Уже открыт другой предпросмотр"));
        }
        if a.action == PreviewAction::Start && t.graph.preview.is_some() {
            return Err(reject("busy", "Предпросмотр уже запущен"));
        }
        if a.action == PreviewAction::Restart && a.values.is_none() && self.tab.is_some() {
            tests = ed.stories.tests.clone();
        }
        self.stop(ed);
        self.claim(ed, id);
        self.steps = 0;
        ed.stories.catalog = catalog;
        ed.stories.catalog_revision = Some(revision);
        ed.stories.tests = tests;
        if let Err(e) = ed.preview_story() {
            self.stop(ed);
            return Err(e);
        }
        if let Some(issue) = ed
            .stories
            .current()
            .and_then(|t| t.graph.preview.as_ref())
            .and_then(|p| p.issue.clone())
        {
            self.stop(ed);
            return Err(reject("preview_failed", issue));
        }
        Ok(())
    }
    pub fn run(&mut self, ed: &mut Editor, id: u64, a: &api::DialoguePreview) -> Result<Value> {
        use PreviewAction::*;
        ensure!(
            a.values.is_none() || matches!(a.action, Start | Restart),
            "Значения можно указать при запуске или перезапуске"
        );
        ensure!(
            (a.action == Choose) == a.choice_id.is_some(),
            "Для choose нужен choice_id"
        );
        if a.action == Stop {
            self.stop(ed);
            return Ok(json!({"active":false}));
        }
        if matches!(a.action, Start | Restart) {
            self.begin(ed, id, a)?
        }
        ensure!(self.tab == Some(id), "Запустите предпросмотр");
        let t = ed.stories.current_mut().context("Нет активного диалога")?;
        let preview = t.graph.preview.as_mut().context("Предпросмотр закрыт")?;
        let player = &mut preview.player;
        let token =
            |revision: u64, i: usize| format!("{}-{}-{revision}-{i}", a.test_id, self.serial);
        if matches!(a.action, Choose | Advance) {
            if self.steps >= 512 {
                return Err(reject("step_limit", "Достигнут предел 512 переходов"));
            }
            let action = if let Some(choice) = &a.choice_id {
                let i = player
                    .choices()
                    .iter()
                    .enumerate()
                    .find(|(i, c)| !c.next_id.is_empty() && token(player.revision(), *i) == *choice)
                    .map(|(i, _)| i)
                    .ok_or_else(|| reject("stale_choice", "Ответ недоступен на текущем шаге"))?;
                DialogueAction::Choose(i)
            } else {
                ensure!(
                    player.phase() == DialoguePhase::Continue,
                    "Сейчас нельзя продолжить без выбора"
                );
                DialogueAction::Advance
            };
            player.apply(action, &mut Vec::new());
            self.steps += 1;
        }
        // The preview UI also reveals the line immediately, unlike game playback.
        if player.phase() == DialoguePhase::Typing {
            player.apply(DialogueAction::Advance, &mut Vec::new());
        }
        let line = player.current_line();
        let source = line.and_then(|l| l.source.as_ref());
        let choices=player.choices().iter().enumerate().map(|(i,c)|json!({
            "choice_id":token(player.revision(),i),"text":c.text,"enabled":!c.next_id.is_empty(),
            "next":c.next_id,"exit":player.choice_is_exit(c)
        })).collect::<Vec<_>>();
        Ok(
            json!({"active":player.is_active(),"step":self.steps,"path":source.map(|s|&s.0),"node_id":source.map(|s|s.1),
            "text":line.map(|l|&l.text),"speaker":line.map(|l|&l.speaker),
            "portrait":player.current_character().and_then(|c|c.portrait.as_ref()),"choices":choices,
            "phase":format!("{:?}",player.phase()).to_lowercase(),"values":ed.stories.tests}),
        )
    }
}
