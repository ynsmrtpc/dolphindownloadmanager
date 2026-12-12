//! Lightweight async HTTP/1.1 localhost fallback bridge for browser extensions.

use crate::error::{IpcError, IpcResult};
use crate::handler::{dispatch_inner, IpcHandler};
use crate::types::{BrowserBatchPayload, BrowserDownloadPayload, IpcRequest, IpcResponse, MAX_FRAME_SIZE};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

const MAX_HEADER_BYTES: usize = 64 * 1024;

/// Localhost HTTP/1.1 server exposing `/api/v1/{ping,download,batch,status}` with CORS support.
pub struct LocalHttpBridge {
    listener: TcpListener,
    local_addr: SocketAddr,
    handler: Arc<dyn IpcHandler>,
}

impl LocalHttpBridge {
    /// Binds the HTTP bridge to `addr` (use `127.0.0.1:0` in tests to pick an ephemeral port).
    pub async fn bind(addr: SocketAddr, handler: Arc<dyn IpcHandler>) -> IpcResult<Self> {
        let listener = TcpListener::bind(addr).await?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
            handler,
        })
    }

    /// Returns the socket address this bridge is listening on.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Runs the accept loop until `cancel` is triggered.
    pub async fn serve(self, cancel: CancellationToken) -> IpcResult<()> {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    debug!("LocalHttpBridge shutting down");
                    return Ok(());
                }
                accept_res = self.listener.accept() => {
                    match accept_res {
                        Ok((stream, _peer)) => {
                            let handler = Arc::clone(&self.handler);
                            tokio::spawn(async move {
                                if let Err(err) = handle_http_connection(stream, handler).await {
                                    debug!("HTTP bridge connection error: {err}");
                                }
                            });
                        }
                        Err(err) => {
                            warn!("LocalHttpBridge accept error: {err}");
                        }
                    }
                }
            }
        }
    }

    /// Spawns the HTTP bridge onto the current Tokio runtime.
    pub fn spawn(self, cancel: CancellationToken) -> JoinHandle<IpcResult<()>> {
        tokio::spawn(self.serve(cancel))
    }
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    body: Vec<u8>,
}

async fn handle_http_connection(
    mut stream: TcpStream,
    handler: Arc<dyn IpcHandler>,
) -> IpcResult<()> {
    let req = match read_http_request(&mut stream).await {
        Ok(req) => req,
        Err(IpcError::UnexpectedEof) => return Ok(()),
        Err(err) => {
            let status = match &err {
                IpcError::FrameTooLarge { .. } => (413, "Payload Too Large"),
                _ => (400, "Bad Request"),
            };
            let body = serde_json::to_vec(&IpcResponse::error(err.to_string()))?;
            write_http_response(&mut stream, status.0, status.1, &body).await?;
            return Ok(());
        }
    };

    if req.method == "OPTIONS" {
        write_cors_preflight(&mut stream).await?;
        return Ok(());
    }

    let path = req.path.split('?').next().unwrap_or(&req.path);
    let (status_code, status_text, response) = match (req.method.as_str(), path) {
        ("GET", "/api/v1/ping") => execute_ipc(handler.as_ref(), IpcRequest::Ping).await,
        ("GET", "/api/v1/status") => execute_ipc(handler.as_ref(), IpcRequest::GetStatus).await,
        ("POST", "/api/v1/download") => {
            match serde_json::from_slice::<BrowserDownloadPayload>(&req.body) {
                Ok(payload) => {
                    execute_ipc(handler.as_ref(), IpcRequest::AddDownload { payload }).await
                }
                Err(err) => (
                    400,
                    "Bad Request",
                    IpcResponse::error(format!("invalid JSON body: {err}")),
                ),
            }
        }
        ("POST", "/api/v1/batch") => {
            match serde_json::from_slice::<BrowserBatchPayload>(&req.body) {
                Ok(payload) => execute_ipc(handler.as_ref(), IpcRequest::AddBatch { payload }).await,
                Err(err) => (
                    400,
                    "Bad Request",
                    IpcResponse::error(format!("invalid JSON body: {err}")),
                ),
            }
        }
        (_, "/api/v1/ping" | "/api/v1/status" | "/api/v1/download" | "/api/v1/batch") => (
            405,
            "Method Not Allowed",
            IpcResponse::error(format!("method {} not allowed for {path}", req.method)),
        ),
        _ => (
            404,
            "Not Found",
            IpcResponse::error(format!("unknown endpoint: {path}")),
        ),
    };

    let body = serde_json::to_vec(&response)?;
    write_http_response(&mut stream, status_code, status_text, &body).await?;
    Ok(())
}

async fn execute_ipc(
    handler: &dyn IpcHandler,
    req: IpcRequest,
) -> (u16, &'static str, IpcResponse) {
    match dispatch_inner(handler, req).await {
        Ok(resp) => (200, "OK", resp),
        Err(IpcError::InvalidRequest(msg)) => (400, "Bad Request", IpcResponse::error(msg)),
        Err(err) => (
            500,
            "Internal Server Error",
            IpcResponse::error(err.to_string()),
        ),
    }
}

async fn read_http_request(stream: &mut TcpStream) -> IpcResult<ParsedHttpRequest> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let header_end;

    loop {
        if let Some(pos) = find_header_end(&buf) {
            header_end = pos;
            break;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err(IpcError::Http("HTTP headers exceed maximum size".into()));
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            if buf.is_empty() {
                return Err(IpcError::UnexpectedEof);
            }
            return Err(IpcError::Http("incomplete HTTP request headers".into()));
        }
        buf.extend_from_slice(&chunk[..n]);
    }

    let header_str = std::str::from_utf8(&buf[..header_end.0])
        .map_err(|_| IpcError::Http("HTTP headers are not valid UTF-8".into()))?;
    let mut lines = header_str.lines();
    let request_line = lines
        .next()
        .ok_or_else(|| IpcError::Http("missing HTTP request line".into()))?;

    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| IpcError::Http("missing HTTP method".into()))?
        .to_ascii_uppercase();
    let path = parts
        .next()
        .ok_or_else(|| IpcError::Http("missing HTTP request target".into()))?
        .to_string();
    let _version = parts
        .next()
        .ok_or_else(|| IpcError::Http("missing HTTP version".into()))?;

    let mut content_length: usize = 0;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = val
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| IpcError::Http("invalid Content-Length header".into()))?;
            }
        }
    }

    if content_length > MAX_FRAME_SIZE {
        return Err(IpcError::FrameTooLarge {
            size: content_length,
            max: MAX_FRAME_SIZE,
        });
    }

    let body_start = header_end.1;
    let mut body = Vec::with_capacity(content_length);
    if buf.len() > body_start {
        let already = (buf.len() - body_start).min(content_length);
        body.extend_from_slice(&buf[body_start..body_start + already]);
    }

    while body.len() < content_length {
        let remaining = content_length - body.len();
        let to_read = remaining.min(chunk.len());
        let n = stream.read(&mut chunk[..to_read]).await?;
        if n == 0 {
            return Err(IpcError::UnexpectedEof);
        }
        body.extend_from_slice(&chunk[..n]);
    }

    Ok(ParsedHttpRequest { method, path, body })
}

fn find_header_end(buf: &[u8]) -> Option<(usize, usize)> {
    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some((pos, pos + 4));
    }
    if let Some(pos) = buf.windows(2).position(|w| w == b"\n\n") {
        return Some((pos, pos + 2));
    }
    None
}

async fn write_cors_preflight(stream: &mut TcpStream) -> IpcResult<()> {
    let resp = concat!(
        "HTTP/1.1 204 No Content\r\n",
        "Access-Control-Allow-Origin: *\r\n",
        "Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n",
        "Access-Control-Allow-Headers: Content-Type, Authorization\r\n",
        "Access-Control-Max-Age: 86400\r\n",
        "Content-Length: 0\r\n",
        "Connection: close\r\n",
        "\r\n"
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

async fn write_http_response(
    stream: &mut TcpStream,
    status_code: u16,
    status_text: &str,
    body: &[u8],
) -> IpcResult<()> {
    let header = format!(
        "HTTP/1.1 {status_code} {status_text}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, Authorization\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\
         \r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    Ok(())
}
