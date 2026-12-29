use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

macro_rules! values {
    ($($name:ident { $($item:ident),* })*) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
        #[serde(rename_all="snake_case")]
        pub enum $name { $($item),* }
    )*};
}
values! {
    History { Undo, Redo }
    AssetKind { Folder, Scene, Dialogue, Character, Dataset }
    Shading { Wire, Solid, Material, Rendered }
    Space { Local, World }
    PlayAction { Start, Status, Stop }
    SiblingPosition { Inside, Before, After, Root }
    SpecialTarget { Camera, Environment }
    NodeKind { Line, End, Jump }
    Lamp { Directional, Point, Spot, Rect }
    PreviewAction { Start, State, Advance, Choose, Restart, Stop }
    TestMode { Saved, Live }
    CaptureTarget { Window, Viewport, Camera }
    Button { Left, Right, Middle }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SceneTarget {
    Node(u64),
    Special(SpecialTarget),
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum SceneOp {
    AddNode {
        name: String,
        position: Option<[f32; 3]>,
    },
    AddModel {
        path: String,
        position: Option<[f32; 3]>,
    },
    AddInstance {
        path: String,
        position: Option<[f32; 3]>,
    },
    AddLight {
        name: String,
        kind: Lamp,
        position: Option<[f32; 3]>,
    },
    AddCamera {
        name: Option<String>,
        position: Option<[f32; 3]>,
    },
    Duplicate {
        node_id: u64,
    },
    Delete {
        node_id: u64,
    },
    Rename {
        node_id: u64,
        name: String,
    },
    SetTransform {
        node_id: u64,
        space: Space,
        translation: Option<[f32; 3]>,
        rotation_degrees: Option<[f32; 3]>,
        scale: Option<[f32; 3]>,
    },
    Reparent {
        node_id: u64,
        position: SiblingPosition,
        target_id: Option<u64>,
        keep_world: Option<bool>,
    },
    SetVisibility {
        node_id: u64,
        visible: bool,
    },
    SetCamera {
        node_id: Option<u64>,
        position: Option<[f32; 3]>,
        yaw_degrees: Option<f32>,
        pitch_degrees: Option<f32>,
        fov_degrees: Option<f32>,
        near: Option<f32>,
        far: Option<f32>,
        active: Option<bool>,
    },
    SetLight {
        node_id: Option<u64>,
        direction: Option<[f32; 3]>,
        color: Option<[f32; 3]>,
        intensity: Option<f32>,
        range: Option<f32>,
        shadows: Option<bool>,
        inner_angle_degrees: Option<f32>,
        outer_angle_degrees: Option<f32>,
        width: Option<f32>,
        height: Option<f32>,
    },
    SetEnvironment {
        ambient: Option<f32>,
        ambient_color: Option<[f32; 3]>,
        exposure: Option<f32>,
        intensity: Option<f32>,
        rotation_degrees: Option<f32>,
        background: Option<bool>,
        map: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum VariableValue {
    Flag(bool),
    Number(i64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Key {
    Index(u32),
    Name(String),
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    #[serde(default)]
    pub any: bool,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub variable: u64,
    /// eq, ne for flags. Integers also support lt, le, gt, ge.
    pub operator: String,
    pub value: VariableValue,
}

/// Node IDs and answer indices refer to the state before the whole batch.
/// A key denotes a node/answer created earlier in the same batch.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum DialogueOp {
    SetTitle {
        title: String,
    },
    AddNode {
        key: String,
        kind: NodeKind,
        position: [f32; 2],
        text: Option<String>,
        dialogue: Option<String>,
    },
    MoveNode {
        node_id: Key,
        position: [f32; 2],
    },
    DeleteNode {
        node_id: Key,
    },
    SetText {
        node_id: Key,
        text: String,
        format: Option<Value>,
        spans: Option<Vec<Value>>,
    },
    SetSpeaker {
        node_id: Key,
        speaker: Option<String>,
        portrait: Option<usize>,
    },
    SetJump {
        node_id: Key,
        dialogue: String,
    },
    AddAnswer {
        node_id: Key,
        key: String,
        text: String,
    },
    SetAnswer {
        node_id: Key,
        answer: Key,
        text: String,
    },
    MoveAnswer {
        node_id: Key,
        answer: Key,
        to: usize,
    },
    DeleteAnswer {
        node_id: Key,
        answer: Key,
    },
    SetCondition {
        node_id: Key,
        answer: Option<Key>,
        condition: Condition,
    },
    Link {
        node_id: Key,
        answer: Option<Key>,
        otherwise: Option<bool>,
        target: Option<Key>,
        dialogue: Option<String>,
    },
    Unlink {
        node_id: Key,
        answer: Option<Key>,
        otherwise: Option<bool>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum CharacterOp {
    SetName {
        name: String,
    },
    SetDescription {
        description: String,
    },
    AddPortrait {
        path: String,
        label: String,
    },
    SetPortrait {
        index: usize,
        path: Option<String>,
        label: Option<String>,
    },
    DeletePortrait {
        index: usize,
    },
    MovePortrait {
        index: usize,
        to: usize,
    },
}
