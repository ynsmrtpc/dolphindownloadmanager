//! Cross-platform local IPC server & client (Unix Domain Socket on Unix, Named Pipe / TCP loopback on Windows)
//! with optional HTTP fallback bridge integration.

use crate::error::{IpcError, IpcResult};
use crate::framing::{read_json_frame, write_json_frame};
use crate::handler::{dispatch_request, IpcHandler};
use crate::http::LocalHttpBridge;
use crate::types::{IpcRequest, IpcResponse, DEFAULT_HTTP_BRIDGE_ADDR, MAX_FRAME_SIZE};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

/// Default socket path for local IPC (`~/.cache/ddm/ddm.sock` or `$XDG_RUNTIME_DIR/ddm/ddm.sock` on Unix;
/// Windows Named Pipe path `\\.\pipe\dolphin-download-manager` on Windows).
pub fn default_socket_path() -> PathBuf {
    #[cfg(unix)]
    {
        dirs::runtime_dir()
            .or_else(dirs::cache_dir)
            .unwrap_or_else(std::env::temp_dir)
            .join("ddm")
            .join("ddm.sock")
    }
    #[cfg(windows)]
    {
        PathBuf::from(r"\\.\pipe\dolphin-download-manager")
    }
}

/// Configuration for [`IpcServer`].
#[derive(Debug, Clone)]
pub struct IpcServerConfig {
    pub socket_path: PathBuf,
    pub http_addr: Option<SocketAddr>,
}

impl Default for IpcServerConfig {
    fn default() -> Self {
        Self {
            socket_path: default_socket_path(),
            http_addr: DEFAULT_HTTP_BRIDGE_ADDR.parse().ok(),
        }
    }
}

/// Combined local IPC socket server and optional [`LocalHttpBridge`].
pub struct IpcServer {
    socket_path: PathBuf,
    #[cfg(unix)]
    unix_listener: tokio::net::UnixListener,
    http_bridge: Option<LocalHttpBridge>,
    handler: Arc<dyn IpcHandler>,
}

impl IpcServer {
    /// Binds the local IPC listener and optional HTTP fallback bridge.
    pub async fn bind(config: IpcServerConfig, handler: Arc<dyn IpcHandler>) -> IpcResult<Self> {
        #[cfg(unix)]
        let unix_listener = bind_unix_listener(&config.socket_path).await?;

        let http_bridge = match config.http_addr {
            Some(addr) => Some(LocalHttpBridge::bind(addr, Arc::clone(&handler)).await?),
            None => None,
        };

        Ok(Self {
            socket_path: config.socket_path,
            #[cfg(unix)]
            unix_listener,
            http_bridge,
            handler,
        })
    }

    /// Returns the local socket or pipe path.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Returns the bound HTTP fallback bridge address, if enabled.
    pub fn http_local_addr(&self) -> Option<SocketAddr> {
        self.http_bridge.as_ref().map(LocalHttpBridge::local_addr)
    }

    /// Serves local IPC connections and the optional HTTP bridge until `cancel` fires.
    pub async fn serve(mut self, cancel: CancellationToken) -> IpcResult<()> {
        let http_handle = self
            .http_bridge
            .take()
            .map(|bridge| bridge.spawn(cancel.clone()));

        let socket_res = self.serve_local_socket(cancel.clone()).await;

        if let Some(handle) = http_handle {
            match handle.await {
                Ok(res) => res?,
                Err(join_err) => {
                    return Err(IpcError::Unavailable(format!(
                        "HTTP bridge task panicked: {join_err}"
                    )));
                }
            }
        }

        socket_res
    }

    /// Spawns the IPC server onto the current Tokio runtime.
    pub fn spawn(self, cancel: CancellationToken) -> JoinHandle<IpcResult<()>> {
        tokio::spawn(self.serve(cancel))
    }

    #[cfg(unix)]
    async fn serve_local_socket(&self, cancel: CancellationToken) -> IpcResult<()> {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    debug!("Unix IPC listener shutting down");
                    let _ = std::fs::remove_file(&self.socket_path);
                    return Ok(());
                }
                accept_res = self.unix_listener.accept() => {
                    match accept_res {
                        Ok((stream, _addr)) => {
                            let handler = Arc::clone(&self.handler);
                            tokio::spawn(async move {
                                if let Err(err) = handle_framed_stream(stream, handler).await {
                                    debug!("Unix IPC client error: {err}");
                                }
                            });
                        }
                        Err(err) => {
                            warn!("Unix IPC accept error: {err}");
                        }
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    async fn serve_local_socket(&self, cancel: CancellationToken) -> IpcResult<()> {
        use tokio::net::windows::named_pipe::ServerOptions;

        let pipe_name = self.socket_path.to_string_lossy().into_owned();
        let mut server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&pipe_name)?;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    debug!("Windows Named Pipe IPC listener shutting down");
                    return Ok(());
                }
                connect_res = server.connect() => {
                    match connect_res {
                        Ok(()) => {
                            let connected = server;
                            server = ServerOptions::new().create(&pipe_name)?;
                            let handler = Arc::clone(&self.handler);
                            tokio::spawn(async move {
                                if let Err(err) = handle_framed_stream(connected, handler).await {
                                    debug!("Named pipe IPC client error: {err}");
                                }
                            });
                        }
                        Err(err) => {
                            warn!("Windows Named Pipe IPC connect error: {err}");
                        }
                    }
                }
            }
        }
    }
}

#[cfg(unix)]
async fn bind_unix_listener(path: &Path) -> IpcResult<tokio::net::UnixListener> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    if path.exists() {
        if tokio::net::UnixStream::connect(path).await.is_ok() {
            return Err(IpcError::Unavailable(format!(
                "IPC socket already active at {}",
                path.display()
            )));
        }
        let _ = tokio::fs::remove_file(path).await;
    }

    Ok(tokio::net::UnixListener::bind(path)?)
}

async fn handle_framed_stream<S>(mut stream: S, handler: Arc<dyn IpcHandler>) -> IpcResult<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let req: Option<IpcRequest> = match read_json_frame(&mut stream).await {
            Ok(req) => req,
            Err(IpcError::Json(err)) => {
                let resp = IpcResponse::error(format!("invalid JSON request: {err}"));
                write_json_frame(&mut stream, &resp).await?;
                continue;
            }
            Err(err) => return Err(err),
        };

        let Some(req) = req else {
            return Ok(());
        };

        let resp = dispatch_request(handler.as_ref(), req).await;
        write_json_frame(&mut stream, &resp).await?;
    }
}

/// Client for communicating with the running DDM desktop app over local IPC or HTTP fallback.
#[derive(Debug, Clone)]
pub struct IpcClient {
    socket_path: PathBuf,
    http_addr: Option<SocketAddr>,
    timeout: Duration,
}

impl Default for IpcClient {
    fn default() -> Self {
        Self::new()
    }
}

impl IpcClient {
    /// Creates a client targeting [`default_socket_path()`] and [`DEFAULT_HTTP_BRIDGE_ADDR`].
    pub fn new() -> Self {
        Self {
            socket_path: default_socket_path(),
            http_addr: DEFAULT_HTTP_BRIDGE_ADDR.parse().ok(),
            timeout: Duration::from_secs(5),
        }
    }

    /// Creates a client targeting a specific local socket / pipe path.
    pub fn with_socket(socket_path: impl Into<PathBuf>) -> Self {
        Self {
            socket_path: socket_path.into(),
            http_addr: DEFAULT_HTTP_BRIDGE_ADDR.parse().ok(),
            timeout: Duration::from_secs(5),
        }
    }

    /// Overrides the HTTP fallback bridge address.
    pub fn with_http_addr(mut self, addr: Option<SocketAddr>) -> Self {
        self.http_addr = addr;
        self
    }

    /// Overrides the request I/O timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sends an [`IpcRequest`] over the local Unix socket / Windows Named Pipe.
    pub async fn send(&self, req: &IpcRequest) -> IpcResult<IpcResponse> {
        tokio::time::timeout(self.timeout, self.send_local(req))
            .await
            .map_err(|_| IpcError::Unavailable("local IPC request timed out".into()))?
    }

    /// Sends an [`IpcRequest`] over the localhost HTTP bridge.
    pub async fn send_http(&self, req: &IpcRequest) -> IpcResult<IpcResponse> {
        let addr = self
            .http_addr
            .ok_or_else(|| IpcError::Unavailable("HTTP fallback address not configured".into()))?;
        tokio::time::timeout(self.timeout, send_http_request(addr, req))
            .await
            .map_err(|_| IpcError::Unavailable("HTTP bridge request timed out".into()))?
    }

    /// Tries local socket IPC first and falls back to the localhost HTTP bridge if unavailable.
    pub async fn send_with_fallback(&self, req: &IpcRequest) -> IpcResult<IpcResponse> {
        match self.send(req).await {
            Ok(resp) => Ok(resp),
            Err(local_err) => {
                if self.http_addr.is_some() {
                    match self.send_http(req).await {
                        Ok(resp) => Ok(resp),
                        Err(http_err) => Err(IpcError::Unavailable(format!(
                            "local IPC failed ({local_err}); HTTP fallback failed ({http_err})"
                        ))),
                    }
                } else {
                    Err(local_err)
                }
            }
        }
    }

    #[cfg(unix)]
    async fn send_local(&self, req: &IpcRequest) -> IpcResult<IpcResponse> {
        let mut stream = tokio::net::UnixStream::connect(&self.socket_path)
            .await
            .map_err(|e| {
                IpcError::Unavailable(format!(
                    "failed to connect to {}: {e}",
                    self.socket_path.display()
                ))
            })?;

        write_json_frame(&mut stream, req).await?;
        read_json_frame(&mut stream)
            .await?
            .ok_or(IpcError::UnexpectedEof)
    }

    #[cfg(windows)]
    async fn send_local(&self, req: &IpcRequest) -> IpcResult<IpcResponse> {
        use tokio::net::windows::named_pipe::ClientOptions;

        let pipe_name = self.socket_path.to_string_lossy().into_owned();
        let mut stream = ClientOptions::new().open(&pipe_name).map_err(|e| {
            IpcError::Unavailable(format!("failed to connect to {pipe_name}: {e}"))
        })?;

        write_json_frame(&mut stream, req).await?;
        read_json_frame(&mut stream)
            .await?
            .ok_or(IpcError::UnexpectedEof)
    }
}

async fn send_http_request(addr: SocketAddr, req: &IpcRequest) -> IpcResult<IpcResponse> {
    let mut stream = TcpStream::connect(addr)
        .await
        .map_err(|e| IpcError::Unavailable(format!("failed to connect to {addr}: {e}")))?;

    let (method, path, body): (&str, &str, Option<Vec<u8>>) = match req {
        IpcRequest::Ping => ("GET", "/api/v1/ping", None),
        IpcRequest::GetStatus => ("GET", "/api/v1/status", None),
        IpcRequest::AddDownload { payload } => {
            ("POST", "/api/v1/download", Some(serde_json::to_vec(payload)?))
        }
        IpcRequest::AddBatch { payload } => {
            ("POST", "/api/v1/batch", Some(serde_json::to_vec(payload)?))
        }
    };

    let raw_req = match &body {
        Some(bytes) => format!(
            "{method} {path} HTTP/1.1\r\n\
             Host: {addr}\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\
             \r\n",
            bytes.len()
        ),
        None => format!(
            "{method} {path} HTTP/1.1\r\n\
             Host: {addr}\r\n\
             Connection: close\r\n\
             \r\n"
        ),
    };

    stream.write_all(raw_req.as_bytes()).await?;
    if let Some(bytes) = body {
        stream.write_all(&bytes).await?;
    }
    stream.flush().await?;

    let mut raw_resp = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        if raw_resp.len() + n > MAX_FRAME_SIZE {
            return Err(IpcError::FrameTooLarge {
                size: raw_resp.len() + n,
                max: MAX_FRAME_SIZE,
            });
        }
        raw_resp.extend_from_slice(&chunk[..n]);
    }

    let split = raw_resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| IpcError::Http("invalid HTTP response from bridge".into()))?;
    let body_bytes = &raw_resp[split + 4..];
    Ok(serde_json::from_slice(body_bytes)?)
}
