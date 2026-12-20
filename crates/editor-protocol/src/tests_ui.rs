use super::{Button, CaptureTarget};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Coordinates are logical points. Prefer a semantic target ID from ui_inspect.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Aim {
    Id(String),
    Point([f32; 2]),
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Hover {
        target: Aim,
    },
    Press {
        target: Aim,
        button: Option<Button>,
    },
    Move {
        target: Aim,
    },
    Release {
        target: Aim,
        button: Option<Button>,
    },
    Click {
        target: Aim,
        button: Option<Button>,
    },
    Drag {
        from: Aim,
        to: Aim,
        frames: Option<u32>,
        button: Option<Button>,
    },
    Scroll {
        target: Aim,
        delta: [f32; 2],
    },
    /// Examples: Enter, F, Ctrl+Space, Shift+Tab. Omit down to press and release.
    Key {
        key: String,
        down: Option<bool>,
    },
    Text {
        text: String,
    },
    WaitFor {
        target: Option<String>,
        visible: Option<bool>,
        frames: Option<u32>,
        timeout_ms: Option<u32>,
    },
    Assert {
        target: String,
        visible: Option<bool>,
        enabled: Option<bool>,
        rect: Option<[f32; 4]>,
        hovered: Option<bool>,
        pressed: Option<bool>,
    },
    Capture {
        target: CaptureTarget,
        camera_id: Option<u64>,
        label: Option<String>,
    },
}
