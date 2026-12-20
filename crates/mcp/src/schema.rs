use serde_json::{Value, json};

pub fn tools() -> Value {
    json!([
        {
            "name": "scene_open",
            "description": "Load a scene, room or the embedded triangle into a fresh offscreen \
                session. Use .scene/.sceneb for scenes. Import old JSON scenes in the editor. JSON \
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
