//! Model Context Protocol (MCP) JSON-RPC 2.0 surface.

pub mod server;
pub mod tools;
pub mod transport;
pub mod types;

pub use server::McpServer;
pub use types::{JsonRpcError, JsonRpcRequest, JsonRpcResponse};
