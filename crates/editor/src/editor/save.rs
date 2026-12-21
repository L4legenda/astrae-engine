//! Scene save workflows, prompts and instance updates.
use super::*;

impl Editor {
    pub fn begin_save(&mut self, index: usize, as_new: bool) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        self.save_or_prompt(index, as_new, None)
    }

    pub fn save_before_close(&mut self, request: CloseRequest) -> Result<()> {
        if self.images.get(request.tab()).is_some() {
            return self.save_image(request.tab(), Some(request));
        }
        if self.stories.get(request.tab()).is_some() {
            self.save_story(request.tab())?;
            self.continue_close(request);
            return Ok(());
        }
        let index = self
            .tab_index(request.tab())
            .context("Вкладка уже закрыта")?;
        self.save_or_prompt(index, false, Some(request))
    }

    fn save_or_prompt(
        &mut self,
        index: usize,
        as_new: bool,
        after: Option<CloseRequest>,
    ) -> Result<()> {
        let tab = &self.tabs[index];
        ensure!(!tab.is_preview(), "Откройте сцену для сохранения");
        if let Some(path) = tab.path.clone().filter(|_| !as_new && !tab.projected()) {
            self.complete_save(tab.id, path, after)?;
        } else {
            let path = tab
                .path
                .clone()
                .filter(|_| !tab.projected())
                .unwrap_or_else(|| format!("{}{}", tab.document.name, SUFFIX).into());
            self.prompt_save(tab.id, path, after);
        }
        Ok(())
    }

    fn prompt_save(&mut self, tab: u64, path: PathBuf, after: Option<CloseRequest>) {
        self.dialog = Some(Dialog::Save {
            tab,
            path: path.to_string_lossy().into_owned(),
            after,
            focus: true,
            error: None,
        });
    }

    pub fn complete_save(
        &mut self,
        tab: u64,
        path: PathBuf,
        after: Option<CloseRequest>,
    ) -> Result<()> {
        let index = self.tab_index(tab).context("Вкладка уже закрыта")?;
        self.save(index, path)?;
        if let Some(request) = after {
            self.continue_close(request);
        }
        Ok(())
    }

    pub fn save(&mut self, index: usize, mut path: PathBuf) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        let _lock = transfer::Lock::idle(&self.root)?;
        ensure!(
            !self.tabs[index].is_preview(),
            "Откройте сцену для сохранения"
        );
        ensure!(
            !native::is_packed(&path),
            "бинарная сцена предназначена для чтения"
        );
        if !project_files::is_native_scene(&path) {
            let name = path
                .file_name()
                .context("укажите имя сцены")?
                .to_string_lossy();
            path.set_file_name(format!("{name}{SUFFIX}"));
        }
        let target = project_files::destination(&self.root, &path)?;
        let tab = &mut self.tabs[index];
        let replaces = tab.path.as_ref() == Some(&path);
        ensure!(
            !(tab.projected() && replaces),
            "сохраните проекцию составной сцены в новый файл",
        );
        let mode = if replaces {
            SaveMode::Replace
        } else if tab.path.is_some() {
            SaveMode::Copy
        } else {
            SaveMode::New
        };
        let expected = if replaces {
            tab.revision.unwrap_or(Revision::read(&target)?)
        } else {
            Revision::Missing
        };
        let (source, revision) = files::save_scene(
            &self.root,
            &target,
            &tab.document,
            tab.saved_source(),
            mode,
            expected,
        )?;
        let scope = BTreeSet::from([path.clone()]);
        tab.mark_saved(path, source, revision);
        let scan = self.scanner.lock().unwrap().run(Some(&scope));
        // The scene is already committed. A preset error must not cause a second save.
        let preset = if scan.is_ok() {
            self.publish_environment(index)
        } else {
            Ok(())
        };
        self.refresh_status("Сцена сохранена", scan.map(drop), None);
        if let Err(error) = preset {
            self.status
                .push_str(&format!(" · Окружение не сохранено: {error:#}"));
        }
        self.refresh_scene_instances(Some(index));
        Ok(())
    }

    pub(super) fn refresh_scene_instances(&mut self, skip: Option<usize>) {
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if skip == Some(index) {
                continue;
            }
            if let Err(error) = tab.refresh_instances(&self.root) {
                self.status
                    .push_str(&format!(" · {}: {error:#}", tab.document.name));
            }
        }
    }
}
