//! Shared IPC protocol, framing, Unix socket/Named Pipe transport, and localhost HTTP bridge.

pub mod error;
pub mod framing;
pub mod handler;
pub mod http;
pub mod transport;
pub mod types;

pub use error::{IpcError, IpcResult};
pub use framing::{
    read_frame, read_frame_sync, read_json_frame, read_json_frame_sync, write_frame,
    write_frame_sync, write_json_frame, write_json_frame_sync,
};
pub use handler::{dispatch_request, EngineIpcHandler, IpcHandler};
pub use http::LocalHttpBridge;
pub use transport::{default_socket_path, IpcClient, IpcServer, IpcServerConfig};
pub use types::{
    BrowserBatchPayload, BrowserDownloadPayload, IpcRequest, IpcResponse, StatusSummary, APP_NAME,
    APP_VERSION, DEFAULT_HTTP_BRIDGE_ADDR, DEFAULT_HTTP_BRIDGE_PORT, MAX_FRAME_SIZE,
    NATIVE_HOST_ID,
};
