//! The library and external editor commands share the same validation and disk revision.
use super::{Catalog, Content, Path, Revision, Workspace};
use astrae_assets::files;

pub(crate) fn commit(root: &Path, ws: &mut Workspace, catalog: Catalog) -> anyhow::Result<()> {
    crate::mcp::inspect::allow_write()?;
    for (&id, old) in &ws.catalog.variables {
        if catalog.variables.get(&id).is_some_and(|v| {
            std::mem::discriminant(&v.default) == std::mem::discriminant(&old.default)
        }) {
            continue;
        }
        let used = |content: &Content| {
            matches!(content,Content::Dialogue(d) if d.nodes.iter().any(|n|
            std::iter::once(&n.condition).chain(n.choices.iter().map(|c|&c.condition)).any(|condition|condition.rules.iter().any(|r|r.variable==id))))
        };
        anyhow::ensure!(
            !ws.tabs.iter().any(|t| used(&t.content)),
            "Переменная используется в открытом диалоге"
        );
        for entry in crate::files::scan(root)?
            .into_iter()
            .filter(|e| !e.directory && files::is_dialogue(&e.path))
        {
            let content = Content::read(root, &entry.path).map_err(anyhow::Error::msg)?;
            anyhow::ensure!(
                !used(&content),
                "Переменная используется в {}",
                entry.path.display()
            );
        }
    }
    let path = root.join(".dialogue-variables.json");
    let expected = ws.catalog_revision.unwrap_or(Revision::Missing);
    ws.catalog_revision = Some(bevy_scene_format::atomic_write(
        &path,
        &serde_json::to_vec_pretty(&catalog)?,
        expected,
    )?);
    ws.tests.retain(|id, value| {
        catalog.variables.get(id).is_some_and(|definition| {
            std::mem::discriminant(value) == std::mem::discriminant(&definition.default)
                && *value != definition.default
        })
    });
    ws.catalog = catalog;
    Ok(())
}
