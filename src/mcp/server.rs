//! MCP JSON-RPC dispatcher: method routing and tool implementations.

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::config::{CaptureFormat, Config, Resolution};
use crate::error::{Error, Result};
use crate::mcp::tools::{tool_definitions, Action};
use crate::mcp::types::{code, JsonRpcRequest, JsonRpcResponse};
use crate::sandbox::session::{CreateSessionRequest, Session, SessionManager};
use crate::util::settle::wait_until_settled;
use crate::x11::capture::{capture, encode};
use crate::x11::input::{clamp_x, clamp_y, InputInjector};
use crate::x11::window::active_window_title;

/// A tool result rendered as MCP content blocks.
#[derive(Debug, Clone)]
pub enum ToolOutput {
    Text(String),
    Image {
        data: String,
        mime_type: String,
        caption: Option<String>,
    },
}

impl ToolOutput {
    pub fn to_content(&self) -> Vec<Value> {
        match self {
            Self::Text(text) => vec![json!({ "type": "text", "text": text })],
            Self::Image {
                data,
                mime_type,
                caption,
            } => vec![json!({
                "type": "image",
                "data": data,
                "mimeType": mime_type,
                "caption": caption,
            })],
        }
    }
}

/// The MCP server.
pub struct McpServer {
    manager: Arc<SessionManager>,
    config: Arc<Config>,
}

impl McpServer {
    pub fn new(manager: Arc<SessionManager>, config: Arc<Config>) -> Self {
        Self { manager, config }
    }

    /// Handle one JSON-RPC message. Returns `None` for notifications, which must
    /// not be answered.
    pub fn handle_request(&self, req: &JsonRpcRequest) -> Option<JsonRpcResponse> {
        let id = req.id.clone();

        if req.jsonrpc != "2.0" {
            return Some(JsonRpcResponse::error(
                id,
                code::INVALID_REQUEST,
                "Invalid Request: jsonrpc must be \"2.0\"",
            ));
        }
        if id.is_none() {
            return None;
        }

        let result: Result<Value> = match req.method.as_str() {
            "initialize" => self.initialize(),
            "ping" => Ok(json!({ "ok": true })),
            "tools/list" => Ok(json!({ "tools": tool_definitions() })),
            "tools/call" => self.tools_call(req.params.as_ref()),
            other => {
                return Some(JsonRpcResponse::error(
                    id,
                    code::METHOD_NOT_FOUND,
                    format!("Method not found: {other}"),
                ))
            }
        };

        match result {
            Ok(value) => Some(JsonRpcResponse::result(id, value)),
            Err(err) => {
                let error_code = match &err {
                    Error::Timeout(_)
                    | Error::Session(_)
                    | Error::Display(_)
                    | Error::Wine(_) => code::SERVER_ERROR,
                    _ => code::INTERNAL_ERROR,
                };
                Some(JsonRpcResponse::error(id, error_code, err.to_string()))
            }
        }
    }

    fn initialize(&self) -> Result<Value> {
        Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "tools": { "listChanged": false }
            },
            "serverInfo": {
                "name": "win-agent-sandbox",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "instructions": "create_session launches a Windows .exe in an isolated display; \
                              observe_screen captures it; execute_action interacts with it; \
                              destroy_session performs zero-leak cleanup."
        }))
    }

    fn tools_call(&self, params: Option<&Value>) -> Result<Value> {
        let params = params
            .ok_or_else(|| Error::internal("tools/call requires a params object"))?;
        let call: ToolCall = serde_json::from_value(params.clone())
            .map_err(|err| Error::internal(format!("invalid tool call: {err}")))?;
        let output = self.call_tool(&call.name, call.arguments.as_ref())?;
        Ok(json!({
            "content": output.to_content(),
            "isError": false,
        }))
    }

    /// Dispatch a tool invocation.
    pub fn call_tool(&self, name: &str, args: Option<&Value>) -> Result<ToolOutput> {
        let args = args.cloned().unwrap_or_else(|| json!({}));
        match name {
            "create_session" => self.create_session(&args),
            "observe_screen" => self.observe_screen(&args),
            "execute_action" => self.execute_action(&args),
            "destroy_session" => self.destroy_session(&args),
            "list_sessions" => self.list_sessions(),
            "get_session_info" => self.get_session_info(&args),
            other => Err(Error::internal(format!("unknown tool: {other}"))),
        }
    }

    fn create_session(&self, args: &Value) -> Result<ToolOutput> {
        let parsed: CreateSessionArgs = parse_args(args)?;
        let request = CreateSessionRequest {
            exe_path: parsed.exe_path.into(),
            args: parsed.args,
            resolution: parsed.resolution.map(Into::into),
            env_vars: parsed.env_vars.into_iter().collect(),
            cwd: parsed.cwd.map(Into::into),
        };

        let session = self.manager.create(request)?;
        if parsed.settle {
            let frame = wait_until_settled(&session.x11, &self.config.settle)?;
            tracing::debug!(
                session_id = %session.id,
                hash = %frame.hash,
                "initial UI settle complete"
            );
        }

        Ok(ToolOutput::Text(
            serde_json::to_string_pretty(&session.summary())?,
        ))
    }

    fn observe_screen(&self, args: &Value) -> Result<ToolOutput> {
        let parsed: ObserveArgs = parse_args(args)?;
        let session = self.session(&parsed.session_id)?;
        session.touch();

        let frame = if parsed.settle {
            wait_until_settled(&session.x11, &self.config.settle)?
        } else {
            capture(&session.x11)?
        };

        let format = parsed
            .format
            .as_deref()
            .and_then(CaptureFormat::parse)
            .unwrap_or(self.config.capture.format);
        let scale = parsed
            .scale
            .unwrap_or(self.config.capture.default_scale)
            .clamp(0.1, self.config.capture.max_scale);
        let (bytes, mime_type) = encode(
            &frame,
            format,
            self.config.capture.jpeg_quality,
            scale,
        )?;

        let title = active_window_title(session.x11.connection(), session.x11.root)
            .unwrap_or_default();
        let caption = format!(
            "session={} size={}x{} hash={} window=\"{}\"",
            session.id, frame.width, frame.height, frame.hash, title
        );

        Ok(ToolOutput::Image {
            data: base64::engine::general_purpose::STANDARD.encode(&bytes),
            mime_type: mime_type.to_string(),
            caption: Some(caption),
        })
    }

    fn execute_action(&self, args: &Value) -> Result<ToolOutput> {
        let parsed: ExecuteArgs = parse_args(args)?;
        let session = self.session(&parsed.session_id)?;
        session.touch();

        self.perform_action(&session, &parsed.action)?;
        session.touch();

        let frame = if parsed.settle {
            wait_until_settled(&session.x11, &self.config.settle)?
        } else {
            capture(&session.x11)?
        };

        let (bytes, mime_type) = encode(
            &frame,
            self.config.capture.format,
            self.config.capture.jpeg_quality,
            self.config.capture.default_scale,
        )?;
        let caption = format!(
            "success=true size={}x{} hash={}",
            frame.width, frame.height, frame.hash
        );

        Ok(ToolOutput::Image {
            data: base64::engine::general_purpose::STANDARD.encode(&bytes),
            mime_type: mime_type.to_string(),
            caption: Some(caption),
        })
    }

    fn perform_action(&self, session: &Session, action: &Action) -> Result<()> {
        if let Action::WaitIdle { timeout_ms } = action {
            let mut settle = self.config.settle.clone();
            if let Some(timeout_ms) = timeout_ms {
                settle.timeout_ms = *timeout_ms;
            }
            let _ = wait_until_settled(&session.x11, &settle)?;
            return Ok(());
        }

        let injector = InputInjector::new(&session.x11)?;
        let width = session.x11.width;
        let height = session.x11.height;

        match action {
            Action::MouseMove { x, y } => {
                injector.mouse_move(clamp_x(*x, width), clamp_y(*y, height))
            }
            Action::MouseClick {
                x,
                y,
                button,
                double,
            } => injector.mouse_click(
                clamp_x(*x, width),
                clamp_y(*y, height),
                button.unwrap_or(1),
                double.unwrap_or(false),
            ),
            Action::MouseDrag {
                x1,
                y1,
                x2,
                y2,
                button,
                steps,
            } => injector.mouse_drag(
                clamp_x(*x1, width),
                clamp_y(*y1, height),
                clamp_x(*x2, width),
                clamp_y(*y2, height),
                button.unwrap_or(1),
                steps.unwrap_or(12),
            ),
            Action::KeyPress { key } => injector.type_key_spec(key),
            Action::TypeText { text } => injector.type_text(text),
            Action::WaitIdle { .. } => Ok(()),
        }
    }

    fn destroy_session(&self, args: &Value) -> Result<ToolOutput> {
        let parsed: SessionIdArgs = parse_args(args)?;
        let cleaned_up = self.manager.destroy(&parsed.session_id);
        Ok(ToolOutput::Text(
            json!({ "cleaned_up": cleaned_up }).to_string(),
        ))
    }

    fn list_sessions(&self) -> Result<ToolOutput> {
        Ok(ToolOutput::Text(serde_json::to_string_pretty(
            &self.manager.list(),
        )?))
    }

    fn get_session_info(&self, args: &Value) -> Result<ToolOutput> {
        let parsed: SessionIdArgs = parse_args(args)?;
        let session = self.session(&parsed.session_id)?;
        Ok(ToolOutput::Text(serde_json::to_string_pretty(
            &session.summary(),
        )?))
    }

    fn session(&self, id: &str) -> Result<Arc<Session>> {
        self.manager
            .get(id)
            .ok_or_else(|| Error::session(format!("unknown session id: {id}")))
    }
}

fn parse_args<T: DeserializeOwned>(args: &Value) -> Result<T> {
    serde_json::from_value(args.clone())
        .map_err(|err| Error::internal(format!("invalid arguments: {err}")))
}

#[derive(Debug, Deserialize)]
struct ToolCall {
    name: String,
    #[serde(default)]
    arguments: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ResolutionArg {
    width: u32,
    height: u32,
    #[serde(default)]
    depth: Option<u8>,
}

impl From<ResolutionArg> for Resolution {
    fn from(arg: ResolutionArg) -> Self {
        Self {
            width: arg.width,
            height: arg.height,
            depth: arg.depth.unwrap_or(24),
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct CreateSessionArgs {
    exe_path: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    resolution: Option<ResolutionArg>,
    #[serde(default)]
    env_vars: HashMap<String, String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default = "default_true")]
    settle: bool,
}

#[derive(Debug, Deserialize)]
struct ObserveArgs {
    session_id: String,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    scale: Option<f32>,
    #[serde(default = "default_true")]
    settle: bool,
}

#[derive(Debug, Deserialize)]
struct ExecuteArgs {
    session_id: String,
    action: Action,
    #[serde(default = "default_true")]
    settle: bool,
}

#[derive(Debug, Deserialize)]
struct SessionIdArgs {
    session_id: String,
}
