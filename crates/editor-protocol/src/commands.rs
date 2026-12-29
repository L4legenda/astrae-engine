use super::*;
use schemars::{JsonSchema, schema_for};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Access {
    Discover,
    Read,
    Write,
    Job,
}

macro_rules! commands {
    ($($id:ident $name:literal $kind:ident $desc:literal { $($field:ident:$ty:ty),* $(,)? })+) => {
        $(
            #[derive(Clone,Debug,Serialize,Deserialize,JsonSchema)]
            #[serde(deny_unknown_fields)]
            pub struct $id { $(pub $field:$ty,)* }
        )+
        #[derive(Clone, Debug, Serialize, Deserialize)]
        pub enum Command { $($id($id)),+ }
        impl Command {
            pub fn name(&self) -> &'static str {
                match self { $(Self::$id(_) => $name),+ }
            }
            pub fn access(&self) -> Access {
                match self { $(Self::$id(_) => Access::$kind),+ }
            }
            pub fn parse(name: &str, fields: Value) -> Result<Self, String> {
                match name {
                    $($name => serde_json::from_value(fields).map(Self::$id).map_err(|e| format!("{}: {e}",name)),)+
                    _ => Err(format!("Unknown editor command: {name}")),
                }
            }
        }
        pub fn tools() -> Vec<Value> {
            vec![$(tool($name, $desc, Access::$kind, serde_json::to_value(schema_for!($id)).unwrap())),+]
        }
    };
}

fn tool(name: &str, description: &str, access: Access, mut schema: Value) -> Value {
    let map = schema.as_object_mut().unwrap();
    map.remove("$schema");
    map.remove("title");
    let mut common = Vec::new();
    if access != Access::Discover {
        common.push((
            "session_id",
            "ID returned by editor_sessions for this project.",
        ));
    }
    if matches!(access, Access::Write | Access::Job) {
        common.push((
            "request_id",
            if access == Access::Job {
                "Original request ID."
            } else {
                "Unique request ID. Reuse only when retrying the identical command."
            },
        ));
    }
    for (key, hint) in common {
        map.entry("properties").or_insert(json!({}))[key] = json!({"type":"string","description":hint,"minLength":1,"maxLength":96,"pattern":"^[a-zA-Z0-9_.:-]+$"});
        map.entry("required")
            .or_insert(json!([]))
            .as_array_mut()
            .unwrap()
            .push(json!(key));
    }
    json!({"name":name,"description":description,"inputSchema":schema})
}

commands! {
    EditorSessions "editor_sessions" Discover "Find running editors for the configured project. Choose one session explicitly." {}
    EditorState "editor_state" Read "Read workspace tabs, committed draft revisions, selection, history, busy state and current test. Optional detail for one tab." { tab_id:Option<u64> }
    TabOpen "tab_open" Write "Open an asset-root-relative document or reuse its unsaved tab." { path:String }
    TabActivate "tab_activate" Write "Focus an existing tab." {tab_id:u64}
    TabClose "tab_close" Write "Close a clean tab. Set discard=true only on explicit instruction to discard unsaved changes." {tab_id:u64, expected_revision:u64,discard:Option<bool>}
    TabSave "tab_save" Write "Save one tab only on explicit request. New scenes and projections need a new .scene path." {tab_id:u64,expected_revision:u64,path:Option<String>}
    TabHistory "tab_history" Write "Undo or redo one document edit in the editor history." {tab_id:u64,expected_revision:u64,action:History}
    AssetList "asset_list" Read "List project assets with revisions. Use the returned cursor for another page." {folder:Option<String>,kind:Option<String>,query:Option<String>,cursor:Option<String>,limit:Option<u32>}
    AssetRefs "asset_refs" Read "Check dependencies on disk and in open drafts. Returns a version for move/trash." {path:String}
    AssetCreate "asset_create" Write "Create a named folder, scene, dialogue, character or dataset immediately. Never overwrites." {kind:AssetKind,path:String,title:Option<String>}
    AssetMove "asset_move" Write "Move or rename an asset or folder and update references on explicit instruction." {from:String,to:String,expected_asset_revision:String}
    AssetTrash "asset_trash" Write "Send one unused file to editor session trash on explicit instruction." {path:String,expected_asset_revision:String}
    AssetRestore "asset_restore" Write "Restore the most recent deletion by its exact ID before editor exit." {deletion_id:String}
    SceneTree "scene_tree" Read "Inspect scene nodes, hierarchy, visibility, camera and lights. Node IDs belong to this tab." {tab_id:u64,parent_id:Option<u64>,node_id:Option<u64>,query:Option<String>,cursor:Option<String>,limit:Option<u32>}
    SceneSelect "scene_select" Write "Select nodes by numeric ID, camera or environment, optionally focus. Empty targets clears selection." {tab_id:u64,expected_revision:u64,targets:Vec<SceneTarget>,focus:Option<bool>}
    SceneEdit "scene_edit" Write "Apply up to 128 operations as one undoable edit without saving. Rotations are XYZ degrees." {tab_id:u64,expected_revision:u64,ops:Vec<SceneOp>}
    SceneView "scene_view" Write "Change the active free view and shading without modifying the scene camera." {tab_id:u64,position:Option<[f32;3]>,target:Option<[f32;3]>,mode:Option<Shading>,focus:Option<u64>}
    ScenePlay "scene_play" Write "Start, query or stop the working editor's scene player (F5). Does not save the scene." {tab_id:u64,action:PlayAction,expected_revision:Option<u64>}
    DialogueGet "dialogue_get" Read "Inspect dialogue nodes, speakers, conditions, outputs and links by tab and revision." {tab_id:u64,node_id:Option<u32>,cursor:Option<String>,limit:Option<u32>}
    DialogueEdit "dialogue_edit" Write "Edit one dialogue in a single undo step. Named keys can refer to newly created nodes and answers in this batch." {tab_id:u64,expected_revision:u64,ops:Vec<DialogueOp>}
    DialogueValidate "dialogue_validate" Read "Validate an open graph by tab_id or a test graph by test_id and path." {tab_id:Option<u64>,test_id:Option<String>,path:Option<String>}
    CharacterGet "character_get" Read "Read name, description, and ordered portraits from a character tab." {tab_id:u64}
    CharacterEdit "character_edit" Write "Edit a character and its portrait list in memory without saving." {tab_id:u64,expected_revision:u64,ops:Vec<CharacterOp>}
    VariableList "variable_list" Read "Read saved project flags and integers with their catalog revision." {query:Option<String>}
    VariableCreate "variable_create" Write "Add a new flag or integer to the shared catalog on disk immediately." {name:String,default:VariableValue,expected_catalog_revision:String}
    VariableSave "variable_save" Write "Explicitly save a variable name or default value, retaining its ID." {variable_id:u64,expected_catalog_revision:String,name:Option<String>,default:Option<VariableValue>}
    TestStart "test_start" Write "Start a test. Default saved uses an isolated copy from disk. Only on explicit request use live with tab_id and expected_revision." {mode:Option<TestMode>,path:Option<String>,tab_id:Option<u64>,expected_revision:Option<u64>,width:Option<u32>,height:Option<u32>,scale:Option<f32>}
    DialoguePreview "dialogue_preview" Write "Drive F5 preview. Use only current choice IDs. Test values are local to this preview." {test_id:String,action:PreviewAction,values:Option<std::collections::BTreeMap<u64,VariableValue>>,choice_id:Option<String>}
    UiInspect "ui_inspect" Read "Read visible UI targets and their logical rectangles, frame ID, geometry and scale for this test." {test_id:String,query:Option<String>,area:Option<String>}
    UiRun "ui_run" Write "Run a bounded sequence of in-editor input, assertions, waits and captures. Coordinates are logical points from ui_inspect." {test_id:String,frame_id:u64,steps:Vec<Step>}
    Capture "capture" Write "Capture a fresh composited editor window, clean viewport or scene camera. Poll job_status for PNG and metadata." {test_id:String,target:CaptureTarget,camera_id:Option<u64>,after_frame:Option<u64>}
    TestEnd "test_end" Write "End the test, release input, stop its preview and return a report. Never transfer a background edit to the project." {test_id:String}
    JobStatus "job_status" Job "Read the stage or cached final result of the original request, including images." {}
    JobCancel "job_cancel" Job "Cancel remaining steps. Already committed changes stay in effect." {}
}

impl Command {
    pub fn test_id(&self) -> Option<&str> {
        match self {
            Self::UiInspect(a) => Some(&a.test_id),
            Self::UiRun(a) => Some(&a.test_id),
            Self::Capture(a) => Some(&a.test_id),
            Self::TestEnd(a) => Some(&a.test_id),
            Self::DialoguePreview(a) => Some(&a.test_id),
            Self::DialogueValidate(a) => a.test_id.as_deref(),
            _ => None,
        }
    }
}
