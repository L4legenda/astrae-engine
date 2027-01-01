use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
};

use anyhow::{Context, Result};
use astrae_assets::{Assets, authoring::Document};

use crate::files;

pub(super) struct PreviewProcess {
    child: Child,
    tab_id: u64,
    revision: u64,
    pub(super) hair: Option<super::hair::Session>,
    // The running player may still be opening this snapshot.
    _snapshot: Option<tempfile::TempDir>,
}

impl PreviewProcess {
    pub(super) fn start(
        executable: &Path,
        root: &Path,
        tab: &super::Tab,
        scene: Option<&Path>,
        menu: bool,
    ) -> Result<Self> {
        let mut player = Command::new(executable);
        let mut directory = None;
        if menu {
            player.arg("--play");
        } else if let Some(path) = scene {
            player.arg("--scene").arg(path);
        } else {
            let (dir, path) = snapshot(root, &tab.document)?;
            player.arg("--scene").arg(path);
            directory = Some(dir);
        }
        let hair = if menu {
            None
        } else {
            super::hair::Session::open(&mut player, root, tab)?
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            player.creation_flags(0x08000000); // CREATE_NO_WINDOW for console-based players.
        }
        let child = player
            .env("ASTRAE_EDITOR_PREVIEW", "1")
            .arg("--asset-root")
            .arg(root)
            .spawn()
            .with_context(|| {
                format!(
                    "соберите игрок или укажите --player ({})",
                    executable.display()
                )
            })?;
        Ok(Self {
            child,
            hair,
            tab_id: tab.id,
            revision: tab.draft_revision(),
            _snapshot: directory,
        })
    }

    pub(super) fn source(&self) -> (u64, u64, bool) {
        (self.tab_id, self.revision, self._snapshot.is_some())
    }

    pub(super) fn exited(&mut self) -> bool {
        self.child.try_wait().is_ok_and(|status| status.is_some())
    }

    pub(super) fn stop(&mut self) {
        if !self.exited() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for PreviewProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(super) fn snapshot(root: &Path, document: &Document) -> Result<(tempfile::TempDir, PathBuf)> {
    let directory = tempfile::tempdir()?;
    document.load(root, &mut Assets::default())?;
    // An external player may need original entity IDs, named cameras and custom
    // game components. Preserve those when previewing a dirty native document.
    if let Some(source) = &document.native {
        source.validate_instances(root)?;
    }
    let bytes = astrae_assets::authoring::native::save(document, false)?.0;
    let path = directory.path().join("preview.scene");
    files::atomic_write(&path, &bytes)?;
    Ok((directory, path))
}
