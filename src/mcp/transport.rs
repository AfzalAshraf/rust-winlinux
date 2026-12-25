//! MCP transports: stdio (primary) and HTTP/SSE (optional).

use std::convert::Infallible;
use std::sync::Arc;

use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::error::Result;
use crate::mcp::server::McpServer;
use crate::mcp::types::{code, JsonRpcRequest, JsonRpcResponse};

/// Serve MCP over newline-delimited JSON-RPC on stdin/stdout.
pub async fn serve_stdio(server: Arc<McpServer>) -> Result<()> {
    let stdin = tokio::io::stdin();
    let reader = BufReader::new(stdin);
    let mut lines = reader.lines();

    let stdout = tokio::io::stdout();
    let mut out = tokio::io::BufWriter::new(stdout);

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<JsonRpcRequest>(trimmed) {
            Ok(request) => match server.handle_request(&request) {
                Some(response) => response,
                None => continue, // notification
            },
            Err(err) => JsonRpcResponse::error(
                None,
                code::PARSE_ERROR,
                format!("Parse error: {err}"),
            ),
        };

        write_response(&mut out, &response).await?;
    }

    Ok(())
}

async fn write_response<W: AsyncWriteExt + Unpin>(
    out: &mut W,
    response: &JsonRpcResponse,
) -> Result<()> {
    let mut line = serde_json::to_string(response)?;
    line.push('\n');
    out.write_all(line.as_bytes()).await?;
    out.flush().await?;
    Ok(())
}

/// Serve MCP over HTTP (`POST /mcp`) plus a lightweight SSE keep-alive stream.
pub async fn serve_http(server: Arc<McpServer>, bind: &str) -> Result<()> {
    let app = axum::Router::new()
        .route("/mcp", axum::routing::post(handle_http))
        .route("/health", axum::routing::get(handle_health))
        .route("/sse", axum::routing::get(handle_sse))
        .with_state(server);

    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!(bind, "MCP HTTP transport listening");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn handle_http(
    axum::extract::State(server): axum::extract::State<Arc<McpServer>>,
    Json(request): Json<JsonRpcRequest>,
) -> Response {
    match server.handle_request(&request) {
        Some(response) => Json(response).into_response(),
        None => axum::http::StatusCode::ACCEPTED.into_response(),
    }
}

async fn handle_health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn handle_sse() -> Sse<ReceiverStream<Result<Event, Infallible>>> {
    let (tx, rx) = mpsc::channel::<Result<Event, Infallible>>(16);

    tokio::spawn(async move {
        let ready = Event::default()
            .event("ready")
            .data("win-agent-sandbox");
        if tx.send(Ok(ready)).await.is_err() {
            return;
        }

        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(15));
        loop {
            ticker.tick().await;
            if tx.send(Ok(Event::default().comment("keep-alive"))).await.is_err() {
                break;
            }
        }
    });

    // The spawned task already emits periodic comment keep-alives, so the
    // response itself does not need an additional KeepAliveStream wrapper.
    Sse::new(ReceiverStream::new(rx))
}
