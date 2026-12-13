//! Minimal Model Context Protocol server for Astrae Engine.
//!
//! The server speaks newline-delimited JSON-RPC 2.0 on stdio and exposes the
//! engine through tools: open a scene or room, step the simulation, set the
//! camera, inject input, take screenshots and run scripted checks.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use astrae::headless::{self, Input, Keys, Kind, Script, Session, Step};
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

/// One MCP connection over stdio.
#[derive(Default)]
pub struct Server {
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
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {
                "name": "astrae-mcp",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "instructions": "Astrae Engine offscreen control. Call scene_open first, then \
                scene_state, input/step, camera_set and screenshot. Screenshots return both \
                a PNG image and a JSON state so movement can be verified visually.",
        })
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

    fn session(&self) -> Result<&Session> {
        self.session
            .as_ref()
            .context("no scene is open; call scene_open first")
    }

    fn session_mut(&mut self) -> Result<&mut Session> {
        self.session
            .as_mut()
            .context("no scene is open; call scene_open first")
    }

    fn scene_open(&mut self, args: &Value) -> Result<Value> {
        let path = PathBuf::from(string_arg(args, "path")?);
        let kind = Kind::parse(args.get("kind").and_then(Value::as_str).unwrap_or("auto"))?;
        let asset_root = args
            .get("asset_root")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let width = number_arg::<u32>(args, "width")?.unwrap_or(DEFAULT_WIDTH);
        let height = number_arg::<u32>(args, "height")?.unwrap_or((width * 9 / 16).max(1));
        let mut session = Session::new(width, height)?;
        session.load(&Input::file(kind, path), asset_root.as_deref())?;
        let state = session.state();
        self.session = Some(session);
        self.screenshots = 0;
        Ok(text_content(&state))
    }

    fn camera_set(&mut self, args: &Value) -> Result<Value> {
        let position = position_arg(args, "position")?;
        let yaw = number_arg::<f32>(args, "yaw_degrees")?;
        let pitch = number_arg::<f32>(args, "pitch_degrees")?;
        ensure!(
            position.is_some() || yaw.is_some() || pitch.is_some(),
            "camera_set needs position, yaw_degrees or pitch_degrees"
        );
        let session = self.session_mut()?;
        session.set_camera(position, yaw, pitch)?;
        Ok(text_content(&session.state()))
    }

    fn input(&mut self, args: &Value) -> Result<Value> {
        let mut step: Step = serde_json::from_value(args.clone())
            .context("input expects keys/ticks/turn/position fields")?;
        step.shot = None;
        step.validate()?;
        let session = self.session_mut()?;
        step.apply(session, None)?;
        Ok(text_content(&session.state()))
    }

    fn step(&mut self, args: &Value) -> Result<Value> {
        let ticks = number_arg::<usize>(args, "ticks")?.unwrap_or(1);
        ensure!(ticks <= 1_000_000, "too many ticks");
        let session = self.session_mut()?;
        session.step(Keys::default(), ticks);
        Ok(text_content(&session.state()))
    }

    fn screenshot(&mut self, args: &Value) -> Result<Value> {
        let path = match args.get("path").and_then(Value::as_str) {
            Some(path) => PathBuf::from(path),
            None => {
                self.screenshots += 1;
                let stamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_millis())
                    .unwrap_or_default();
                PathBuf::from("screenshots")
                    .join(format!("astrae-{stamp}-{:04}.png", self.screenshots))
            }
        };
        let width = number_arg::<u32>(args, "width")?;
        let height = number_arg::<u32>(args, "height")?;
        let session = self.session_mut()?;
        if width.is_some() || height.is_some() {
            session.resize(
                width.unwrap_or(session.width()),
                height.unwrap_or(session.height()),
            )?;
        }
        session.screenshot(&path)?;
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let payload = json!({
            "path": path.display().to_string(),
            "size": [session.width(), session.height()],
            "state": session.state(),
        });
        Ok(json!([
            {"type": "image", "data": base64(&bytes), "mimeType": "image/png"},
            {"type": "text", "text": serde_json::to_string_pretty(&payload)?},
        ]))
    }

    fn run_script(&mut self, args: &Value) -> Result<Value> {
        let path = PathBuf::from(string_arg(args, "path")?);
        let out = args
            .get("out")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("screenshots"));
        let script = Script::read(&path)?;
        let session = self.session_mut()?;
        let report = headless::run_script(session, &script, &out)?;
        Ok(text_content(&report))
    }

    fn scene_list(&mut self, args: &Value) -> Result<Value> {
        let dir = args
            .get("dir")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let files = list_sources(&dir, 4)?;
        Ok(text_content(&json!({
            "dir": dir.display().to_string(),
            "files": files,
        })))
    }
}

fn text_content(value: &Value) -> Value {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    json!([{"type": "text", "text": text}])
}

fn error_response(id: &Value, code: i64, message: String) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn string_arg(args: &Value, name: &str) -> Result<String> {
    args.get(name)
        .and_then(Value::as_str)
        .with_context(|| format!("missing string argument {name:?}"))
        .map(str::to_owned)
}

fn number_arg<T: serde::de::DeserializeOwned>(args: &Value, name: &str) -> Result<Option<T>> {
    let Some(value) = args.get(name).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    serde_json::from_value(value.clone())
        .map(Some)
        .with_context(|| format!("argument {name:?} has the wrong type"))
}

fn position_arg(args: &Value, name: &str) -> Result<Option<[f32; 3]>> {
    let Some(value) = args.get(name).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let position: [f32; 3] = serde_json::from_value(value.clone())
        .with_context(|| format!("argument {name:?} expects [x, y, z]"))?;
    ensure!(
        position.into_iter().all(f32::is_finite),
        "argument {name:?} must be finite"
    );
    Ok(Some(position))
}

/// Recursively collect scene, room and JSON files under `dir`.
pub fn list_sources(dir: &Path, depth: usize) -> Result<Vec<String>> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<String>) -> Result<()> {
        if depth == 0 {
            return Ok(());
        }
        let entries =
            std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
            let path = entry.path();
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let file_type = entry
                .file_type()
                .with_context(|| format!("inspecting {}", path.display()))?;
            if file_type.is_dir() {
                walk(&path, depth - 1, out)?;
            } else if is_scene_file(&path) {
                out.push(path.display().to_string());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, depth, &mut files)?;
    files.sort();
    Ok(files)
}

/// Scene, packed-scene, room and flat-scene files the engine can open.
fn is_scene_file(path: &Path) -> bool {
    let name = path.to_string_lossy().to_ascii_lowercase();
    name.ends_with(".scene") || name.ends_with(".sceneb") || name.ends_with(".json")
}

/// Standard base64, used for MCP image content.
pub fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        let packed = (u32::from(chunk[0]) << 16) | (u32::from(second) << 8) | u32::from(third);
        out.push(TABLE[(packed >> 18) as usize & 63] as char);
        out.push(TABLE[(packed >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(packed >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[packed as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Tool schemas advertised through `tools/list`.
pub fn tools() -> Value {
    json!([
        {
            "name": "scene_open",
            "description": "Load a scene, room or the embedded triangle into a fresh offscreen \
                session. Native .scene/.sceneb and flat scene.json files load as scenes; JSON \
                rooms such as ai-tests/room/room.json are detected automatically. Returns the \
                session state.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Scene or room file path."},
                    "kind": {
                        "type": "string",
                        "enum": ["auto", "scene", "room"],
                        "description": "Force the source kind instead of auto-detecting it."
                    },
                    "asset_root": {"type": "string", "description": "Asset folder for native scenes."},
                    "width": {"type": "integer", "description": "Render width, default 1280."},
                    "height": {"type": "integer", "description": "Render height, default 720."}
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "scene_state",
            "description": "Return the current camera, render size, object counts and the room \
                door/button state.",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        },
        {
            "name": "camera_set",
            "description": "Set the camera position and/or absolute angles in degrees. Pitch is \
                clamped to +/-89 degrees.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "position": {
                        "type": "array",
                        "items": {"type": "number"},
                        "minItems": 3,
                        "maxItems": 3
                    },
                    "yaw_degrees": {"type": "number"},
                    "pitch_degrees": {"type": "number"}
                },
                "additionalProperties": false
            }
        },
        {
            "name": "input",
            "description": "Apply movement and interaction keys for N fixed 60 Hz ticks. In a \
                room, W/A/S/D walk, SHIFT runs and E presses the button; in a scene the camera \
                flies. `turn`: [yaw, pitch] degrees applied every tick; `position`: absolute \
                camera position applied first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "keys": {
                        "type": "array",
                        "items": {
                            "type": "string",
                            "enum": ["W", "A", "S", "D", "SPACE", "CTRL", "SHIFT", "E"]
                        },
                        "description": "Keys held during the step."
                    },
                    "ticks": {"type": "integer", "minimum": 1, "description": "Ticks to simulate, default 1."},
                    "turn": {
                        "type": "array",
                        "items": {"type": "number"},
                        "minItems": 2,
                        "maxItems": 2,
                        "description": "Yaw and pitch degrees per tick."
                    },
                    "position": {
                        "type": "array",
                        "items": {"type": "number"},
                        "minItems": 3,
                        "maxItems": 3,
                        "description": "Absolute camera position applied before stepping."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "step",
            "description": "Advance the simulation by N fixed 60 Hz ticks without input.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticks": {"type": "integer", "minimum": 1, "description": "Ticks to simulate, default 1."}
                },
                "additionalProperties": false
            }
        },
        {
            "name": "screenshot",
            "description": "Render the current frame, save it as a PNG and return the image plus \
                the JSON state. Without `path` the file goes to screenshots/.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "PNG output path."},
                    "width": {"type": "integer", "description": "Render width before capturing."},
                    "height": {"type": "integer", "description": "Render height before capturing."}
                },
                "additionalProperties": false
            }
        },
        {
            "name": "run_script",
            "description": "Run a JSON script file of steps against the current session. Steps \
                may save screenshots into the `out` folder. Same format as `astrae --headless \
                --script`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Script JSON path."},
                    "out": {"type": "string", "description": "Folder for script screenshots, default screenshots/."}
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "scene_list",
            "description": "List scene, room and JSON files under a directory so an agent can \
                discover what to open.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dir": {"type": "string", "description": "Folder to scan, default the current directory."}
                },
                "additionalProperties": false
            }
        }
    ])
}

#[cfg(test)]
mod tests {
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
