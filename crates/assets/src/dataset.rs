//! User-defined, ordered records for game data. A record ID is independent of its
//! displayed name and position. Only asset-typed cells follow project file moves.
use crate::{authoring::resolve_asset, files, registry};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dataset {
    pub version: u32,
    pub title: String,
    pub fields: Vec<Field>,
    pub records: Vec<Record>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Multiline,
    Integer,
    Number,
    Bool,
    Image,
    Asset,
    Color,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    pub values: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub uids: BTreeMap<String, String>,
}

impl Record {
    /// Decode just the fields this project uses, without depending on their order.
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T> {
        T::deserialize(
            serde::de::value::MapDeserializer::<_, serde_json::Error>::new(
                self.values.iter().map(|(key, value)| (key.as_str(), value)),
            ),
        )
        .with_context(|| format!("Не удалось прочитать запись «{}»", self.id))
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        self.values.get(key)?.as_str()
    }

    /// Replace a cell, dropping the previous file identity when changing its path.
    pub fn set(&mut self, key: &str, value: Value) {
        if self.values.get(key) != Some(&value) {
            self.uids.remove(key);
            self.values.insert(key.into(), value);
        }
    }
}

impl Kind {
    pub fn is_asset(self) -> bool {
        matches!(self, Self::Image | Self::Asset)
    }

    pub fn initial(self) -> Value {
        match self {
            Self::Integer | Self::Number => json!(0),
            Self::Bool => json!(false),
            Self::Color => json!([140, 57, 68]),
            _ => json!(""),
        }
    }

    pub fn accepts(self, cell: &Value) -> bool {
        match self {
            Self::Text | Self::Multiline => cell.is_string(),
            Self::Integer => cell.is_i64(),
            Self::Number => cell.as_f64().is_some_and(f64::is_finite),
            Self::Bool => cell.is_boolean(),
            Self::Image | Self::Asset => cell.as_str().is_some_and(|p| {
                p.is_empty()
                    || (files::is_portable_asset_path(p)
                        && files::relevant(Path::new(p))
                        && (self == Self::Asset || files::is_image(Path::new(p))))
            }),
            Self::Color => cell.as_array().is_some_and(|a| {
                a.len() == 3 && a.iter().all(|v| v.as_u64().is_some_and(|n| n <= 255))
            }),
        }
    }
}

pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

impl Field {
    pub fn new(key: &str, label: &str, kind: Kind) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            kind,
            required: false,
        }
    }
}

impl Dataset {
    pub fn new(title: String) -> Self {
        Self {
            version: VERSION,
            title,
            fields: vec![
                Field::new("name", "Название", Kind::Text),
                Field::new("image", "Изображение", Kind::Image),
                Field::new("description", "Описание", Kind::Multiline),
            ],
            records: vec![],
        }
    }

    pub fn read(root: &Path, relative: &Path) -> Result<Self> {
        ensure!(files::is_dataset(relative), "Ожидается файл .dataset");
        let path = resolve_asset(root, relative)?;
        let bytes = bevy_scene_format::read_limited(&path, 8 * 1024 * 1024)?;
        Self::from_bytes(root, &bytes).with_context(|| format!("Чтение {}", relative.display()))
    }

    pub fn from_bytes(root: &Path, bytes: &[u8]) -> Result<Self> {
        let mut doc: Self = serde_json::from_slice(bytes)?;
        doc.validate()?;
        let index = registry::index(root)?;
        doc.visit_assets_mut(|path, uid| index.read_ref(path, uid));
        Ok(doc)
    }

    pub fn bytes(&self, root: &Path) -> Result<Vec<u8>> {
        self.validate()?;
        let mut doc = self.clone();
        let index = registry::index(root)?;
        doc.visit_assets_mut(|path, uid| index.save_ref(path, uid));
        let bytes = serde_json::to_vec_pretty(&doc)?;
        ensure!(bytes.len() <= 8 * 1024 * 1024, "Документ превышает 8 МБ");
        Ok(bytes)
    }

    pub fn record(&self, id: &str) -> Option<&Record> {
        self.records.iter().find(|r| r.id == id)
    }

    /// Only display strings are translatable. Keys, record IDs, colours and paths
    /// are consumed by game logic and must stay identical across languages.
    fn visit_text(
        &mut self,
        root: &Path,
        path: &str,
        mut visit: impl FnMut(String, String, &mut String),
    ) {
        let id = crate::localization::asset_id(root, path);
        let prefix = format!("data/{id}");
        visit(
            format!("{prefix}/title"),
            "Название таблицы".into(),
            &mut self.title,
        );
        for field in &mut self.fields {
            let key = &field.key;
            visit(
                format!("{prefix}/field/{key}"),
                format!("Поле · {key}"),
                &mut field.label,
            );
            if !matches!(field.kind, Kind::Text | Kind::Multiline) {
                continue;
            }
            for record in &mut self.records {
                if let Some(Value::String(value)) = record.values.get_mut(key)
                    && !value.trim().is_empty()
                {
                    visit(
                        format!("{prefix}/row/{}/{key}", record.id),
                        format!("{} · {}", record.id, field.label),
                        value,
                    );
                }
            }
        }
    }

    pub fn translation_sources(&self, root: &Path, path: &str) -> Vec<crate::localization::Source> {
        let mut rows = Vec::new();
        self.clone().visit_text(root, path, |key, label, value| {
            rows.push(crate::localization::Source {
                kind: crate::localization::Kind::Data,
                key,
                path: path.into(),
                label,
                original: value.clone(),
            });
        });
        rows
    }

    /// Translate a presentation copy only. Keep the original document for editing and saving.
    pub fn localized(
        mut self,
        root: &Path,
        path: &str,
        locale: &crate::localization::Locale,
    ) -> Self {
        if !locale.is_source() {
            self.visit_text(root, path, |key, _, value| {
                let text = locale.text(&key, value);
                if text != value {
                    *value = text.to_owned();
                }
            });
        }
        self
    }

    pub fn visit_assets_mut(&mut self, mut visit: impl FnMut(&mut String, &mut Option<String>)) {
        for field in self.fields.iter().filter(|f| f.kind.is_asset()) {
            for row in &mut self.records {
                if let Some(Value::String(path)) = row.values.get_mut(&field.key)
                    && !path.is_empty()
                {
                    let mut uid = row.uids.remove(&field.key);
                    visit(path, &mut uid);
                    if let Some(uid) = uid {
                        row.uids.insert(field.key.clone(), uid);
                    }
                }
            }
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == VERSION, "Неподдерживаемая версия .dataset");
        ensure!(
            !self.title.trim().is_empty(),
            "Введите название набора данных"
        );
        let mut keys = HashSet::new();
        for f in &self.fields {
            ensure!(valid_key(&f.key), "Проверьте ключ поля «{}»", f.label);
            ensure!(keys.insert(&f.key), "Ключ поля «{}» уже занят", f.key);
            ensure!(
                !f.label.trim().is_empty(),
                "Введите название поля «{}»",
                f.key
            );
        }
        let mut ids = HashSet::new();
        for (i, row) in self.records.iter().enumerate() {
            ensure!(
                valid_key(&row.id),
                "Запись {}. Укажите ID без пробелов и спецсимволов",
                i + 1
            );
            ensure!(
                ids.insert(&row.id),
                "Запись {}. ID «{}» уже занят",
                i + 1,
                row.id
            );
            for key in row.values.keys() {
                ensure!(
                    keys.contains(key),
                    "Запись «{}». Неизвестное поле «{key}»",
                    row.id
                );
            }
            for (key, uid) in &row.uids {
                ensure!(
                    self.fields
                        .iter()
                        .any(|f| f.kind.is_asset() && f.key == *key)
                        && row.text(key).is_some_and(|s| !s.is_empty())
                        && uuid::Uuid::parse_str(uid).is_ok(),
                    "Запись «{}». Проверьте ссылку поля «{key}»",
                    row.id
                );
            }
            for f in &self.fields {
                let cell = row.values.get(&f.key);
                if f.required {
                    ensure!(
                        cell.is_some_and(|v| v.as_str().is_none_or(|s| !s.trim().is_empty())),
                        "Запись «{}». Заполните поле «{}»",
                        row.id,
                        f.label
                    );
                }
                if let Some(value) = cell {
                    ensure!(
                        f.kind.accepts(value),
                        "Запись «{}». Проверьте значение поля «{}»",
                        row.id,
                        f.label
                    );
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dataset_typed_records_are_portable_and_lookup_is_independent_of_order() {
        #[derive(serde::Deserialize)]
        struct Ability {
            damage: i32,
            cooldown: f32,
            passive: bool,
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut data = Dataset::new("Способности".into());
        data.fields = vec![
            Field::new("damage", "Урон", Kind::Integer),
            Field::new("cooldown", "Время", Kind::Number),
            Field::new("passive", "Пассивная", Kind::Bool),
            Field::new("tint", "Оттенок", Kind::Color),
        ];
        let mut row = Record {
            id: "dash".into(),
            ..Default::default()
        };
        row.set("damage", json!(14));
        row.set("cooldown", json!(0.75));
        row.set("passive", json!(false));
        row.set("tint", json!([120, 25, 255]));
        data.records.push(row.clone());
        row.id = "shield".into();
        row.set("damage", json!(0));
        data.records.insert(0, row);
        let path = Path::new("abilities.dataset");
        std::fs::write(root.join(path), data.bytes(root).unwrap()).unwrap();
        let loaded = Dataset::read(root, path).unwrap();
        assert_eq!(loaded, data);
        let ability: Ability = loaded.record("dash").unwrap().decode().unwrap();
        assert_eq!(ability.damage, 14);
        assert_eq!(ability.cooldown, 0.75);
        assert!(!ability.passive);
        assert!(loaded.record("other").is_none());
    }

    #[test]
    fn dataset_rejects_invalid_keys_types_and_references() {
        let mut data = Dataset::new("Набор".into());
        let row = Record {
            id: "one".into(),
            ..Default::default()
        };
        data.records = vec![row.clone(), row];
        assert!(data.validate().is_err());
        data.records.pop();
        data.fields[0].required = true;
        assert!(data.validate().is_err());
        data.records[0].set("name", json!("Слово"));
        assert!(data.validate().is_ok());
        for value in [
            json!("../icon.png"),
            json!("C:/icon.png"),
            json!("item.glb"),
            json!(42),
        ] {
            data.records[0].set("image", value);
            assert!(data.validate().is_err());
        }
        data.records[0].set("image", json!("icons/icon.png"));
        data.fields.push(data.fields[0].clone());
        assert!(data.validate().is_err());
        assert!(!Kind::Color.accepts(&json!([0, 1, 256])));
        assert!(!Kind::Integer.accepts(&json!(0.1)));
        assert!(!Kind::Asset.accepts(&json!("sub/../oops")));
    }
}
