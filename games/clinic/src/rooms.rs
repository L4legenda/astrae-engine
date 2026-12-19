//! Rooms of the clinic and their entry/exit metadata.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Office,
    Corridor,
    Toilet,
}

impl Room {
    /// Preview snapshots have temporary filenames. The authoring metadata
    /// survives renames, so it takes priority over the display name and path.
    pub fn from_scene(scene: &bevy_scene_format::Scene, path: &std::path::Path) -> Option<Self> {
        let base = scene
            .settings
            .get("clinic.room.v1")
            .and_then(|v| v.get("base_asset"))
            .and_then(|v| v.as_str());
        let rooms = [Self::Office, Self::Corridor, Self::Toilet];
        rooms
            .into_iter()
            .find(|room| Some(room.asset()) == base)
            .or_else(|| {
                rooms.into_iter().find(|room| {
                    room.title() == scene.name
                        || match room {
                            Self::Office => scene.name.eq_ignore_ascii_case("office"),
                            Self::Corridor => scene.name.eq_ignore_ascii_case("corridor"),
                            Self::Toilet => scene.name.eq_ignore_ascii_case("toilet"),
                        }
                })
            })
            .or_else(|| {
                rooms
                    .into_iter()
                    .find(|room| path.file_name() == std::path::Path::new(room.asset()).file_name())
            })
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Office => "Кабинет",
            Self::Corridor => "Коридор",
            Self::Toilet => "Туалет",
        }
    }

    pub fn asset(self) -> &'static str {
        match self {
            Self::Office => "levels/doctor_office.scene",
            Self::Corridor => "levels/clinic_corridor.scene",
            Self::Toilet => "levels/clinic_toilet.scene",
        }
    }
}
