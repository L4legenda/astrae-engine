use super::{CloseRequest, Dialog, Editor};

impl Editor {
    pub fn ask_close(&mut self, index: usize) {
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
        if matches!(
            self.dialog,
            Some(Dialog::ConfirmClose { .. } | Dialog::Save { after: Some(_), .. })
        ) {
            return;
        }
        let active = self
            .active_tab()
            .filter(|tab| tab.dirty())
            .map(|tab| tab.id);
        self.exit_queue = active
            .into_iter()
            .chain(
                self.tabs
                    .iter()
                    .filter(|tab| Some(tab.id) != active && tab.dirty())
                    .map(|tab| tab.id),
            )
            .collect();
        self.advance_exit();
    }

    pub fn cancel_close(&mut self) {
        self.exit_queue.clear();
    }

    pub fn continue_close(&mut self, request: CloseRequest) {
        match request {
            CloseRequest::Tab(tab) => {
                if let Some(index) = self.tab_index(tab) {
                    self.close(index);
                }
            }
            CloseRequest::Exit(_) => self.advance_exit(),
        }
    }

    fn advance_exit(&mut self) {
        while let Some(tab) = self.exit_queue.pop_front() {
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
        let return_to_scene = index == self.active && self.tabs[index].is_model;
        self.tabs.remove(index);
        self.model_return = self.model_return.and_then(|previous| {
            (previous != index).then(|| previous - usize::from(index < previous))
        });
        if self.tabs.is_empty() {
            self.active = 0;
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
