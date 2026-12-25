//! MCP tool schemas and the action payload types they accept.

use serde::Deserialize;
use serde_json::{json, Value};

/// Return the `tools/list` payload.
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "create_session",
            "description": "Start an isolated Xvfb + Wine sandbox and launch a Windows .exe inside it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "exe_path": {
                        "type": "string",
                        "description": "Path to the Windows executable to run."
                    },
                    "args": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Command-line arguments passed to the executable."
                    },
                    "resolution": {
                        "type": "object",
                        "properties": {
                            "width": { "type": "integer", "minimum": 640, "maximum": 3840 },
                            "height": { "type": "integer", "minimum": 480, "maximum": 2160 },
                            "depth": { "type": "integer", "enum": [15, 16, 24, 32] }
                        },
                        "required": ["width", "height"]
                    },
                    "env_vars": {
                        "type": "object",
                        "additionalProperties": { "type": "string" },
                        "description": "Extra environment variables for the Windows process."
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Working directory for the Windows process."
                    },
                    "settle": {
                        "type": "boolean",
                        "description": "Wait for the UI to settle before returning.",
                        "default": true
                    }
                },
                "required": ["exe_path"]
            }
        }),
        json!({
            "name": "observe_screen",
            "description": "Capture the session's virtual display and return a base64 image plus the active window title.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "format": {
                        "type": "string",
                        "enum": ["jpeg", "png"],
                        "description": "Image encoding format (default: jpeg)."
                    },
                    "scale": {
                        "type": "number",
                        "minimum": 0.1,
                        "maximum": 1.0,
                        "description": "Downscale factor applied to the captured frame."
                    },
                    "settle": {
                        "type": "boolean",
                        "description": "Wait for two identical frames before capturing.",
                        "default": true
                    }
                },
                "required": ["session_id"]
            }
        }),
        json!({
            "name": "execute_action",
            "description": "Inject a mouse or keyboard action into the session, then return a screenshot of the result.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "action": {
                        "type": "object",
                        "description": "Action to perform.",
                        "oneOf": [
                            {
                                "type": "object",
                                "properties": {
                                    "type": { "const": "mouse_move" },
                                    "x": { "type": "integer" },
                                    "y": { "type": "integer" }
                                },
                                "required": ["type", "x", "y"]
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "type": { "const": "mouse_click" },
                                    "x": { "type": "integer" },
                                    "y": { "type": "integer" },
                                    "button": { "type": "integer", "enum": [1, 2, 3] },
                                    "double": { "type": "boolean" }
                                },
                                "required": ["type", "x", "y"]
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "type": { "const": "mouse_drag" },
                                    "x1": { "type": "integer" },
                                    "y1": { "type": "integer" },
                                    "x2": { "type": "integer" },
                                    "y2": { "type": "integer" },
                                    "button": { "type": "integer", "enum": [1, 2, 3] },
                                    "steps": { "type": "integer", "minimum": 1, "maximum": 200 }
                                },
                                "required": ["type", "x1", "y1", "x2", "y2"]
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "type": { "const": "key_press" },
                                    "key": {
                                        "type": "string",
                                        "description": "Key name (e.g. \"enter\", \"escape\", \"ctrl+s\") or a single character."
                                    }
                                },
                                "required": ["type", "key"]
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "type": { "const": "type_text" },
                                    "text": { "type": "string" }
                                },
                                "required": ["type", "text"]
                            },
                            {
                                "type": "object",
                                "properties": {
                                    "type": { "const": "wait_idle" },
                                    "timeout_ms": { "type": "integer", "minimum": 0 }
                                },
                                "required": ["type"]
                            }
                        ]
                    },
                    "settle": {
                        "type": "boolean",
                        "description": "Wait for the UI to settle before the after-action screenshot.",
                        "default": true
                    }
                },
                "required": ["session_id", "action"]
            }
        }),
        json!({
            "name": "destroy_session",
            "description": "Terminate the Windows process, wineserver, Xvfb and window manager, and delete the session prefix.",
            "inputSchema": {
                "type": "object",
                "properties": { "session_id": { "type": "string" } },
                "required": ["session_id"]
            }
        }),
        json!({
            "name": "list_sessions",
            "description": "List live sessions with their display, resolution and idle time.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "get_session_info",
            "description": "Return metadata about one session.",
            "inputSchema": {
                "type": "object",
                "properties": { "session_id": { "type": "string" } },
                "required": ["session_id"]
            }
        }),
    ]
}

/// A tagged action payload.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    MouseMove {
        x: i32,
        y: i32,
    },
    MouseClick {
        x: i32,
        y: i32,
        #[serde(default)]
        button: Option<u8>,
        #[serde(default)]
        double: Option<bool>,
    },
    MouseDrag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        #[serde(default)]
        button: Option<u8>,
        #[serde(default)]
        steps: Option<u32>,
    },
    KeyPress {
        key: String,
    },
    TypeText {
        text: String,
    },
    WaitIdle {
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
}
