//! Place assets and manipulate linked scene instances.
use super::*;

impl Editor {
    pub(crate) fn placement_scene(&self) -> Option<usize> {
        let tab = self.active_tab()?;
        if !tab.is_preview() {
            return Some(self.active);
        }
        self.model_return
            .filter(|&i| self.tabs.get(i).is_some_and(|t| !t.is_preview()))
    }

    /// Only an explicit placement action can leave a read-only preview and edit
    /// its originating scene. Keep the preview active if loading fails.
    pub(crate) fn place_asset(&mut self, path: PathBuf, point: Vec3) -> Result<()> {
        let target = self
            .placement_scene()
            .context("Откройте сцену для размещения")?;
        let previous = self.active;
        let mut point = point;
        if target != previous {
            ensure!(
                crate::mcp::inspect::allow_tab_change(),
                "Смена вкладок недоступна"
            );
            if let Some(camera) = self.tabs[target].free_view {
                point = camera.pivot;
            }
            self.activate(target);
        }
        let result = if project_files::is_image(&path) {
            files::model::reference::Reference::prepare(&self.root, &path)
                .and_then(|reference| self.add_reference(reference, point))
        } else if project_files::is_model(&path) {
            self.add_model(path, point)
        } else {
            self.add_scene_instance(&path, point)
        };
        if result.is_err() && previous != target {
            self.activate(previous);
        }
        result
    }

    pub fn add_model(&mut self, path: PathBuf, point: Vec3) -> Result<()> {
        ensure!(
            self.active_scene().is_some(),
            "Откройте сцену для добавления модели"
        );
        ensure!(project_files::is_model(&path), "поддерживаются GLB и FBX");
        Assets::default().load_mesh(&resolve_asset(&self.root, &path)?)?;
        self.add_loaded_model(path, point)
    }

    pub(crate) fn add_reference(
        &mut self,
        reference: files::model::reference::Reference,
        point: Vec3,
    ) -> Result<()> {
        crate::mcp::inspect::allow_write()?;
        ensure!(
            self.active_scene().is_some(),
            "Откройте сцену для размещения референса"
        );
        let _lock = transfer::Lock::idle(&self.root)?;
        let path = reference.publish(&self.root)?;
        self.tab().insert(reference.name, Some(path), point);
        self.status = "Добавлен референс изображения".into();
        Ok(())
    }

    pub(crate) fn add_loaded_model(&mut self, path: PathBuf, point: Vec3) -> Result<()> {
        ensure!(
            self.active_scene().is_some(),
            "Откройте сцену для размещения"
        );
        resolve_asset(&self.root, &path)?;
        self.tabs[self.active].insert_model(&self.root, path, point)
    }

    pub fn add_scene_instance(&mut self, path: &Path, point: Vec3) -> Result<()> {
        let tab = self
            .active_scene()
            .context("Откройте сцену для добавления экземпляра")?;
        let (document, id) = native::instantiate(&tab.document, &self.root, path, point)?;
        self.tab().replace_scene(document, id);
        Ok(())
    }

    pub fn reset_scene_override(&mut self, id: u64) -> Result<()> {
        let tab = self.active_scene().context("Сцена не открыта")?;
        let document = native::reset_override(&tab.document, &self.root, id)?;
        self.tab().replace_scene(document, id);
        Ok(())
    }

    pub fn duplicate_selection(&mut self) -> Result<()> {
        let tab = self.active_scene().context("Сцена не открыта")?;
        if tab.document.native.is_none() {
            self.tab().clone_selected();
            return Ok(());
        }
        let roots = tab.selection.roots(&tab.document);
        if roots.is_empty() {
            return Ok(());
        }
        let (document, copies) = native::duplicate_branches(&tab.document, &self.root, &roots)?;
        self.tab().replace_with_copies(document, &copies);
        Ok(())
    }

    pub fn unpack_scene_instance(&mut self, id: u64) -> Result<()> {
        let tab = self.active_scene().context("Сцена не открыта")?;
        let document = native::unpack_instance(&tab.document, &self.root, id)?;
        self.tab().replace_scene(document, id);
        Ok(())
    }
}
