//! Rooms of the clinic and their entry/exit metadata.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Office,
    Corridor,
    Toilet,
}

impl Room {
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
