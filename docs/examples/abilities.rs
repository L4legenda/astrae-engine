//! Copy this file to src/abilities.rs and declare `mod abilities;` in the game.
use anyhow::Result;
use astrae_assets::dataset::Dataset;
use serde::Deserialize;
use std::{collections::HashMap, path::Path};

#[derive(Debug, Deserialize)]
pub struct Ability {
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub damage: i64,
    #[serde(default)]
    pub cost: i64,
    #[serde(default)]
    pub cooldown: f32,
    #[serde(default)]
    pub passive: bool,
}

/// Load once when entering the game. The stable record ID is the lookup key.
pub fn load(assets: &Path) -> Result<HashMap<String, Ability>> {
    let data = Dataset::read(assets, Path::new("abilities.dataset"))?;
    data.records
        .into_iter()
        .map(|record| {
            let ability = record.decode::<Ability>()?;
            Ok((record.id, ability))
        })
        .collect()
}
