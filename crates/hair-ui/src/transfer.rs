//! A per-launch mailbox. There is at most one unacknowledged proposal.
//! Only the inspector edits the document. No scene path is taken from a message.
use anyhow::{Result, ensure};
use astrae_assets::authoring::hair::Profile;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{NamedTempFile, TempDir};

const VARIABLE: &str = "ASTRAE_HAIR_PREVIEW_V1";
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub base: Profile,
    pub edited: Profile,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub error: Option<String>,
}

fn publish(dir: &Path, name: &str, data: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(data)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Настройки волос слишком велики"
    );
    let mut tmp = NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut tmp, &bytes)?;
    tmp.persist_noclobber(dir.join(name))?;
    Ok(())
}

fn read<T: DeserializeOwned>(dir: &Path, name: &str) -> Result<Option<T>> {
    let path = dir.join(name);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound && dir.is_dir() => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = vec![];
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        "Размер сообщения F5 превышен"
    );
    Ok(Some(serde_json::from_slice(&bytes)?))
}

pub struct Inbox {
    dir: TempDir,
    next: u64,
}

impl Inbox {
    pub fn new(command: &mut Command) -> Result<Self> {
        let dir = tempfile::Builder::new().prefix("astrae-hair-").tempdir()?;
        command.env(VARIABLE, dir.path());
        Ok(Self { dir, next: 1 })
    }

    /// Seed the new viewer once. Subsequent clicks in either window are local.
    pub fn set_initial_selection(&self, selection: &crate::Selection) -> Result<()> {
        publish(self.dir.path(), "selection.json", selection)
    }

    /// Consume a request exactly once, including when the player has just quit.
    pub fn poll(&mut self, receive: impl FnOnce(Proposal) -> Result<()>) -> Result<bool> {
        let id = self.next;
        let request = format!("{id}.json");
        let result = match read::<Proposal>(self.dir.path(), &request) {
            Ok(None) => return Ok(false),
            Err(e) => Err(e),
            Ok(Some(msg)) => (|| {
                msg.base.validate()?;
                msg.edited.validate()?;
                ensure!(msg.base.same_rig(&msg.edited), "Группы прядей изменились");
                receive(msg)
            })(),
        };
        self.next += 1;
        let receipt = Receipt {
            error: result.as_ref().err().map(|e| format!("{e:#}")),
        };
        publish(self.dir.path(), &format!("reply-{id}.json"), &receipt)?;
        let _ = std::fs::remove_file(self.dir.path().join(request));
        result.map(|()| true)
    }
}

pub struct Outbox {
    dir: PathBuf,
    next: u64,
    pending: Option<Profile>,
}

impl Outbox {
    pub fn initial_selection(&self, profile: &Profile) -> Option<crate::Selection> {
        let selection = read::<crate::Selection>(&self.dir, "selection.json").ok()??;
        let group = profile.groups.iter().find(|g| g.name == selection.group)?;
        if selection.hide
            || selection
                .root
                .as_ref()
                .is_some_and(|r| !group.roots.contains(r))
        {
            return None;
        }
        Some(selection)
    }

    pub fn connect() -> Option<Self> {
        let dir = PathBuf::from(std::env::var_os(VARIABLE)?);
        dir.is_dir().then_some(Self {
            dir,
            next: 1,
            pending: None,
        })
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn send(&mut self, base: &Profile, edited: &Profile) -> Result<()> {
        ensure!(!self.pending(), "Дождитесь ответа инспектора");
        edited.validate()?;
        let msg = Proposal {
            base: base.clone(),
            edited: edited.clone(),
        };
        publish(&self.dir, &format!("{}.json", self.next), &msg)?;
        self.pending = Some(msg.edited);
        Ok(())
    }

    /// Return the acknowledged snapshot, even when the user has kept editing.
    pub fn poll(&mut self) -> Result<Option<Profile>> {
        if !self.pending() {
            return Ok(None);
        }
        let name = format!("reply-{}.json", self.next);
        let Some(receipt) = read::<Receipt>(&self.dir, &name)? else {
            return Ok(None);
        };
        self.next += 1;
        let _ = std::fs::remove_file(self.dir.join(name));
        let accepted = self.pending.take();
        if let Some(error) = receipt.error {
            anyhow::bail!("{error}")
        }
        Ok(accepted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astrae_assets::authoring::hair::{Group, Parameter, Value};

    #[test]
    fn one_receipt_per_proposal_and_no_implicit_save() -> Result<()> {
        let mut command = Command::new("preview");
        let mut inbox = Inbox::new(&mut command)?;
        let mut outbox = Outbox {
            dir: inbox.dir.path().to_owned(),
            next: 1,
            pending: None,
        };
        let base = Profile {
            groups: vec![Group {
                name: "Top".into(),
                roots: vec!["root".into()],
                ..Default::default()
            }],
        };
        let focus = crate::Selection {
            group: "Top".into(),
            root: Some("root".into()),
            param: Parameter::Damping,
            through: true,
            ..Default::default()
        };
        assert!(outbox.initial_selection(&base).is_none());
        inbox.set_initial_selection(&focus)?;
        assert_eq!(outbox.initial_selection(&base), Some(focus));
        assert!(outbox.initial_selection(&Profile::default()).is_none());
        let mut other = base.clone();
        other.groups[0].roots[0] = "renamed".into();
        assert!(outbox.initial_selection(&other).is_none());
        assert!(!inbox.poll(|_| unreachable!())?);
        let mut draft = base.clone();
        draft.groups[0].set(None, Parameter::Damping, Some(Value::constant(150)));
        outbox.send(&base, &draft)?;
        assert!(outbox.send(&base, &draft).is_err());
        assert!(outbox.poll()?.is_none());
        let sent = draft.clone();
        draft.groups[0].set(None, Parameter::Damping, Some(Value::constant(175)));
        assert!(inbox.poll(|proposal| {
            assert_eq!(proposal.edited, sent);
            Ok(())
        })?);
        assert!(!inbox.poll(|_| unreachable!())?);
        assert_eq!(outbox.poll()?, Some(sent.clone()));
        outbox.send(&sent, &draft)?;
        assert!(inbox.poll(|_| anyhow::bail!("conflict")).is_err());
        assert!(outbox.poll().is_err());
        assert!(!outbox.pending());
        outbox.send(&sent, &draft)?;
        drop(outbox);
        assert!(inbox.poll(|_| Ok(()))?);
        Ok(())
    }
}
