use super::{CloseRequest, Dialog, Editor};

impl Editor {
    pub fn ask_close(&mut self, index: usize) {
        if !crate::mcp::inspect::allow_tab_change() {
            return;
        }
        self.check_player();
        if self.tabs[index].dirty() {
            self.activate(index);
            self.dialog = Some(Dialog::ConfirmClose {
                request: CloseRequest::Tab(self.tabs[index].id),
                focus: true,
                error: None,
            });
        } else {
            self.close(index);
        }
    }

    pub fn request_exit(&mut self) {
        if let Some(tab) = self.stories.current_mut()
            && let Some(session) = tab.graph.text_edit.as_mut()
        {
            if session.dirty() {
                session.exiting = true;
                session.confirm = true;
                return;
            }
            tab.graph.text_edit = None;
        }
        if matches!(
            self.dialog,
            Some(
                Dialog::Project(_)
                    | Dialog::ConfirmClose { .. }
                    | Dialog::Save { after: Some(_), .. }
                    | Dialog::ImageCopy(_)
            )
        ) {
            return;
        }
        if self.play.as_ref().is_some_and(|p| p.hair.is_some()) {
            self.stop_player();
        }
        // Save prompts may temporarily select other documents during shutdown.
        self.exit_active = self
            .stories
            .active
            .or_else(|| self.active_tab().map(|tab| tab.id));
        let active = self
            .active_tab()
            .filter(|tab| tab.dirty())
            .map(|tab| tab.id)
            .or_else(|| {
                self.images
                    .current()
                    .filter(|t| t.dirty() || t.saving())
                    .map(|t| t.id)
            })
            .or_else(|| {
                self.stories
                    .current()
                    .filter(|tab| tab.dirty())
                    .map(|tab| tab.id)
            });
        self.exit_queue = active
            .into_iter()
            .chain(
                self.tabs
                    .iter()
                    .filter(|tab| Some(tab.id) != active && tab.dirty())
                    .map(|tab| tab.id),
            )
            .chain(
                self.stories
                    .tabs
                    .iter()
                    .filter(|tab| Some(tab.id) != active && tab.dirty())
                    .map(|tab| tab.id),
            )
            .chain(
                self.images
                    .tabs
                    .iter()
                    .filter(|t| Some(t.id) != active && (t.dirty() || t.saving()))
                    .map(|t| t.id),
            )
            .collect();
        self.advance_exit();
    }

    pub fn cancel_close(&mut self) {
        self.exit_queue.clear();
        self.exit_active = None;
    }

    pub fn continue_close(&mut self, request: CloseRequest) {
        match request {
            CloseRequest::Tab(tab) => {
                if let Some(index) = self.tab_index(tab) {
                    self.close(index);
                } else if self.images.get(tab).is_some() {
                    self.dismiss_image(tab);
                } else {
                    self.stories.close(tab);
                }
            }
            CloseRequest::Exit(_) => self.advance_exit(),
        }
    }

    fn advance_exit(&mut self) {
        while let Some(tab) = self.exit_queue.pop_front() {
            if let Some(image) = self.images.tabs.iter_mut().find(|t| t.id == tab) {
                if image.saving() {
                    image.after = Some(CloseRequest::Exit(tab));
                    return;
                }
                if image.dirty() {
                    self.activate_image(tab);
                    self.dialog = Some(Dialog::ConfirmClose {
                        request: CloseRequest::Exit(tab),
                        focus: true,
                        error: None,
                    });
                    return;
                }
            }
            if self.stories.get(tab).is_some_and(|tab| tab.dirty()) {
                self.images.active = None;
                self.stories.active = Some(tab);
                self.dialog = Some(Dialog::ConfirmClose {
                    request: CloseRequest::Exit(tab),
                    focus: true,
                    error: None,
                });
                return;
            }
            if let Some(index) = self.tab_index(tab)
                && self.tabs[index].dirty()
            {
                self.activate(index);
                self.dialog = Some(Dialog::ConfirmClose {
                    request: CloseRequest::Exit(tab),
                    focus: true,
                    error: None,
                });
                return;
            }
        }
        self.exit = true;
    }

    pub fn close(&mut self, index: usize) {
        let return_to_scene = index == self.active && self.tabs[index].is_preview();
        self.tabs.remove(index);
        self.model_return = self.model_return.and_then(|previous| {
            (previous != index).then(|| previous - usize::from(index < previous))
        });
        if self.tabs.is_empty() {
            self.active = 0;
            if self.stories.active.is_none() && self.images.active.is_none() {
                self.images.active = self.images.tabs.last().map(|t| t.id);
            }
            if self.stories.active.is_none() && self.images.active.is_none() {
                self.stories.active = self.stories.tabs.last().map(|tab| tab.id);
            }
            self.dragged_model = None;
            self.status.clear();
        } else {
            self.active = (self.active - usize::from(index < self.active)).min(self.tabs.len() - 1);
            if return_to_scene && let Some(previous) = self.model_return {
                self.active = previous;
            }
        }
    }
}
