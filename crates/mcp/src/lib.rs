//! Minimal Model Context Protocol server for Astrae Engine.
//!
//! The server speaks newline-delimited JSON-RPC 2.0 on stdio and exposes the
//! engine through tools: open a scene or room, step the simulation, set the
//! camera, inject input, take screenshots and run scripted checks.

use anyhow::{Result, bail};
use astrae::headless::Session;
use serde_json::{Value, json};

/// Protocol revisions this server understands, newest first.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
/// Tool names advertised through `tools/list`, in schema order.
pub const TOOL_NAMES: [&str; 8] = [
    "scene_open",
    "scene_state",
    "camera_set",
    "input",
    "step",
    "screenshot",
    "run_script",
    "scene_list",
];
const DEFAULT_WIDTH: u32 = 1280;

mod editor;
mod music;
mod schema;
mod tools;

pub use schema::tools;
use tools::text_content;
pub use tools::{base64, list_sources};

/// One MCP connection over stdio.
#[derive(Default)]
pub struct Server {
    music: Option<music::Studio>,
    editor: Option<astrae_editor_ipc::Client>,
    session: Option<Session>,
    screenshots: usize,
}

struct Failure {
    code: i64,
    message: String,
}

type Outcome = std::result::Result<Value, Failure>;

impl Failure {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
        }
    }

    fn method_not_found(method: &str) -> Self {
        Self {
            code: -32601,
            message: format!("unknown method {method:?}"),
        }
    }
}

impl Server {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handle one JSON-RPC line. Returns the response line, if any.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let request: Value = match serde_json::from_str(line) {
            Ok(request) => request,
            Err(error) => {
                return Some(
                    error_response(&Value::Null, -32700, format!("invalid JSON: {error}"))
                        .to_string(),
                );
            }
        };
        self.handle(&request).map(|response| response.to_string())
    }

    fn handle(&mut self, request: &Value) -> Option<Value> {
        // Notifications carry no id and expect no response.
        let id = request.get("id")?.clone();
        if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error_response(
                &id,
                -32600,
                "expected JSON-RPC 2.0".to_owned(),
            ));
        }
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        match self.dispatch(&method, &params) {
            Ok(result) => Some(json!({"jsonrpc": "2.0", "id": id, "result": result})),
            Err(failure) => Some(error_response(&id, failure.code, failure.message)),
        }
    }

    fn dispatch(&mut self, method: &str, params: &Value) -> Outcome {
        match method {
            "initialize" => Ok(self.initialize(params)),
            "ping" => Ok(json!({})),
            "tools/list" if self.music.is_some() => Ok(json!({"tools":music::tools()})),
            "tools/list" if self.editor.is_some() => {
                Ok(json!({"tools":astrae_editor_protocol::tools()}))
            }
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => self.tools_call(params),
            "resources/list" => Ok(json!({"resources": []})),
            "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            "logging/setLevel" => Ok(json!({})),
            other => Err(Failure::method_not_found(other)),
        }
    }

    fn initialize(&self, params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(PROTOCOL_VERSIONS[0]);
        let version = if PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            PROTOCOL_VERSIONS[0]
        };
        let mut response = json!({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {
                "name": "astrae-mcp",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "instructions": "Astrae Engine offscreen control. Call scene_open first, then \
                scene_state, input/step, camera_set and screenshot. Screenshots return both \
                a PNG image and a JSON state so movement can be verified visually.",
        });
        if self.music.is_some() {
            response["serverInfo"]["name"] = json!("astrae-music-mcp");
            response["instructions"] = json!(
                "Compose instrumental music in Rust. Use music_catalog and music_compose, edit the score or write your own, then music_preview and music_render. Rendering creates a new directory; music_read retrieves the editable score. No scene or audio device is required."
            );
        } else if self.editor.is_some() {
            response["serverInfo"]["name"] = json!("astrae-editor-mcp");
            response["instructions"] = json!(
                "Use editor_sessions then editor_state. Choose a session, read current revisions before writing, and use a unique request_id per change. Edits remain unsaved. Only save or change files when asked. Poll job_status until terminal. Tests use saved files by default. Use live only when asked to test the working window."
            );
        }
        response
    }

    fn tools_call(&mut self, params: &Value) -> Outcome {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::invalid_params("tools/call needs a tool name"))?
            .to_owned();
        let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
        let arguments = if arguments.is_null() {
            json!({})
        } else {
            arguments
        };
        if let Some(studio) = &self.music {
            return studio.call(&name, arguments);
        }
        if let Some(client) = self.editor.as_mut() {
            return editor::call(client, &name, arguments).map_err(Failure::invalid_params);
        }
        if !TOOL_NAMES.contains(&name.as_str()) {
            return Err(Failure::invalid_params(format!("unknown tool {name:?}")));
        }
        Ok(match self.call(&name, &arguments) {
            Ok(content) => json!({"content": content, "isError": false}),
            Err(error) => json!({
                "content": [{"type": "text", "text": format!("{error:#}")}],
                "isError": true,
            }),
        })
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        match name {
            "scene_open" => self.scene_open(args),
            "scene_state" => {
                let session = self.session()?;
                Ok(text_content(&session.state()))
            }
            "camera_set" => self.camera_set(args),
            "input" => self.input(args),
            "step" => self.step(args),
            "screenshot" => self.screenshot(args),
            "run_script" => self.run_script(args),
            "scene_list" => self.scene_list(args),
            other => bail!("unknown tool {other:?}"),
        }
    }
}

fn error_response(id: &Value, code: i64, message: String) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    fn call(server: &mut Server, line: Value) -> Value {
        let response = server
            .handle_line(&line.to_string())
            .expect("a request expects a response");
        serde_json::from_str(&response).unwrap()
    }

    fn room_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ai-tests/room/room.json")
    }

    #[test]
    fn initialize_negotiates_a_known_protocol() {
        let mut server = Server::new();
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": {"protocolVersion": "2024-11-05"}}),
        );
        assert_eq!(response["result"]["protocolVersion"], "2024-11-05");
        assert!(response["result"]["capabilities"]["tools"].is_object());
        assert_eq!(response["result"]["serverInfo"]["name"], "astrae-mcp");
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 2, "method": "initialize",
                   "params": {"protocolVersion": "1999-01-01"}}),
        );
        assert_eq!(response["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
    }

    #[test]
    fn tools_list_covers_the_documented_tools() {
        let mut server = Server::new();
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
        );
        let tools = response["result"]["tools"].as_array().unwrap();
        let names: Vec<_> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, TOOL_NAMES);
        for tool in tools {
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert!(
                tool["description"]
                    .as_str()
                    .is_some_and(|text| !text.is_empty())
            );
        }
    }

    #[test]
    fn ping_and_empty_capability_lists_are_supported() {
        let mut server = Server::new();
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}),
        );
        assert_eq!(response["result"], json!({}));
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 2, "method": "resources/list"}),
        );
        assert_eq!(response["result"]["resources"], json!([]));
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 3, "method": "prompts/list"}),
        );
        assert_eq!(response["result"]["prompts"], json!([]));
    }

    #[test]
    fn notifications_and_parse_errors() {
        let mut server = Server::new();
        assert!(
            server
                .handle_line(
                    &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string()
                )
                .is_none()
        );
        let response: Value = serde_json::from_str(&server.handle_line("{").unwrap()).unwrap();
        assert_eq!(response["error"]["code"], -32700);
        let response: Value = serde_json::from_str(
            &server
                .handle_line(&json!({"jsonrpc": "2.0", "id": 9, "method": "nope"}).to_string())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(response["error"]["code"], -32601);
    }

    #[test]
    fn room_can_be_opened_stepped_and_inspected() {
        let mut server = Server::new();
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": "scene_open",
                              "arguments": {"path": room_path().to_string_lossy()}}}),
        );
        assert_eq!(response["result"]["isError"], false, "{response}");
        assert!(
            response["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("\"mode\": \"play\"")
        );
        // Walk into the closed door, then aim at the button and press E.
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                   "params": {"name": "input", "arguments": {"keys": ["W"], "ticks": 140}}}),
        );
        assert_eq!(response["result"]["isError"], false, "{response}");
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                   "params": {"name": "input",
                              "arguments": {"keys": ["E"], "ticks": 1, "turn": [85.0, 0.0]}}}),
        );
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        let state: Value = serde_json::from_str(text).unwrap();
        assert_eq!(state["room"]["door"]["open"], true, "{state}");
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
                   "params": {"name": "step", "arguments": {"ticks": 65}}}),
        );
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        let state: Value = serde_json::from_str(text).unwrap();
        assert!(
            state["room"]["door"]["height"].as_f64().unwrap() > 2.0,
            "{state}"
        );
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
                   "params": {"name": "scene_state", "arguments": {}}}),
        );
        assert_eq!(response["result"]["isError"], false);
        assert!(
            response["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("room")
        );
    }

    #[test]
    fn tool_errors_are_reported_as_content() {
        let mut server = Server::new();
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": "scene_state", "arguments": {}}}),
        );
        assert_eq!(response["result"]["isError"], true);
        assert!(
            response["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("scene_open")
        );
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                   "params": {"name": "scene_open", "arguments": {"path": "does-not-exist.json"}}}),
        );
        assert_eq!(response["result"]["isError"], true);
        let response = call(
            &mut server,
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                   "params": {"name": "unknown_tool", "arguments": {}}}),
        );
        assert_eq!(response["error"]["code"], -32602);
    }

    #[test]
    fn failed_open_leaves_the_previous_session_active() {
        let mut server = Server::new();
        server.scene_open(&json!({"path": room_path()})).unwrap();
        let before = server.session().unwrap().state();
        assert!(
            server
                .scene_open(&json!({"path": room_path(), "width": u32::MAX}))
                .is_err()
        );
        let missing = room_path().with_extension("missing.json");
        assert!(server.scene_open(&json!({"path": missing})).is_err());
        assert_eq!(server.session().unwrap().state(), before);
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0x00, 0x10]), "/wAQ");
    }

    #[test]
    fn sources_are_listed_recursively() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let files = list_sources(&root.join("ai-tests"), 3).unwrap();
        assert!(files.iter().any(|file| file.ends_with("room.json")));
        assert!(files.iter().any(|file| file.ends_with("door.json")));
    }
}
