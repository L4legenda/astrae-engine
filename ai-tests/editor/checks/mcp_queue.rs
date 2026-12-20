use super::*;
use crate::mcp::tests::context;
use std::{sync::Arc, time::Duration};

#[test]
fn publishing_requires_a_current_uncancelled_job_and_an_idle_editor() {
    let (_dir, mut work) = context();
    let mut jobs = Jobs::new(Arc::new(|| {}));
    let cmd = Command::parse("tab_activate", json!({"tab_id":1})).unwrap();
    let mut pending = |name: &str, deadline| {
        jobs.begin(name, &cmd).unwrap();
        let p = Pending {
            id: name.into(),
            deadline,
            write: true,
            publish: Box::new(|w| {
                w.editor
                    .tab()
                    .insert("Published".into(), None, glam::Vec3::ZERO);
                Ok(Reply::ok(json!({})))
            }),
        };
        (p, jobs.task(name))
    };

    let now = Instant::now();
    let later = now + Duration::from_secs(60);
    let (p, t) = pending("expired", now);
    assert_eq!(p.apply(&mut work, &t, false).error.unwrap().code, "timeout");
    let (p, t) = pending("cancelled", later);
    t.cancel();
    assert_eq!(p.apply(&mut work, &t, false).status, Status::Cancelled);
    let (p, t) = pending("occupied", later);
    assert_eq!(p.apply(&mut work, &t, true).error.unwrap().code, "busy");
    assert!(work.editor.tab().document.nodes.is_empty());
    assert_eq!(work.editor.tab().undo_len(), 0);

    let (p, t) = pending("current", later);
    assert_eq!(p.apply(&mut work, &t, false).status, Status::Succeeded);
    assert_eq!(work.editor.tab().document.nodes.len(), 1);
    assert_eq!(work.editor.tab().undo_len(), 1);
}
