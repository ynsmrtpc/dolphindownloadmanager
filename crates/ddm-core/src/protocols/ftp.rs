//! Cross-platform pure-async FTP client over `tokio::net::TcpStream`.
//!
//! Supports anonymous and credentialed logins, binary mode (`TYPE I`),
//! size and modification-time probing (`SIZE`, `MDTM`), passive transfers
//! (`EPSV` with automatic fallback to `PASV`), byte-offset resume (`REST`),
//! streaming file downloads with progress callbacks, and `CancellationToken`.

use crate::error::{DdmError, DdmResult};
use crate::models::AuthConfig;
use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;
use url::Url;

const DEFAULT_FTP_PORT: u16 = 21;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const IO_CHUNK_SIZE: usize = 64 * 1024;

/// Metadata discovered by probing a remote FTP file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FtpFileInfo {
    pub remote_path: String,
    pub size: Option<u64>,
    pub last_modified: Option<DateTime<Utc>>,
    pub resumable: bool,
}

/// Live progress update emitted while streaming an FTP download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FtpProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: u64,
}

/// Callback invoked periodically during FTP file transfers.
pub type FtpProgressCallback = Arc<dyn Fn(FtpProgress) + Send + Sync>;

/// Options controlling an FTP probe or download operation.
#[derive(Clone)]
pub struct FtpOptions {
    pub auth: Option<AuthConfig>,
    pub connect_timeout: Duration,
    pub io_timeout: Duration,
    pub offset: u64,
    pub progress_callback: Option<FtpProgressCallback>,
}

impl Default for FtpOptions {
    fn default() -> Self {
        Self {
            auth: None,
            connect_timeout: DEFAULT_TIMEOUT,
            io_timeout: DEFAULT_TIMEOUT,
            offset: 0,
            progress_callback: None,
        }
    }
}

/// Result returned after completing an FTP download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FtpDownloadResult {
    pub bytes_written: u64,
    pub total_bytes: Option<u64>,
    pub resumed_from: u64,
}

#[derive(Debug, Clone)]
struct FtpTarget {
    host: String,
    port: u16,
    username: String,
    password: String,
    remote_path: String,
}

impl FtpTarget {
    fn parse(raw_url: &str, auth_override: Option<&AuthConfig>) -> DdmResult<Self> {
        let parsed = Url::parse(raw_url.trim())?;
        if !parsed.scheme().eq_ignore_ascii_case("ftp") {
            return Err(DdmError::ProtocolUnsupported(format!(
                "expected ftp:// URL, got {}",
                parsed.scheme()
            )));
        }

        let host = parsed
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| DdmError::InvalidInput("FTP URL is missing host".to_string()))?
            .to_string();
        let port = parsed.port().unwrap_or(DEFAULT_FTP_PORT);

        let (username, password) = match auth_override {
            Some(AuthConfig::Basic { username, password })
            | Some(AuthConfig::Digest { username, password }) => {
                (username.clone(), password.clone())
            }
            None => {
                let user = if parsed.username().is_empty() {
                    "anonymous".to_string()
                } else {
                    percent_decode(parsed.username())
                };
                let pass = parsed
                    .password()
                    .map(percent_decode)
                    .unwrap_or_else(|| "ddm@example.com".to_string());
                (user, pass)
            }
        };

        let raw_path = parsed.path();
        if raw_path.is_empty() || raw_path == "/" {
            return Err(DdmError::InvalidInput(
                "FTP URL is missing remote file path".to_string(),
            ));
        }

        // Preserve explicit `%2F` absolute root prefix per RFC 1738, otherwise
        // strip the single URL separator `/` so paths are relative to FTP home.
        let remote_path = if raw_path.starts_with("/%2F") || raw_path.starts_with("/%2f") {
            percent_decode(&raw_path[1..])
        } else {
            percent_decode(raw_path.strip_prefix('/').unwrap_or(raw_path))
        };

        if remote_path.is_empty() {
            return Err(DdmError::InvalidInput(
                "FTP URL is missing remote file path".to_string(),
            ));
        }

        Ok(Self {
            host,
            port,
            username,
            password,
            remote_path,
        })
    }
}

/// Async FTP control-channel client.
pub struct FtpClient {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    peer_ip: IpAddr,
    io_timeout: Duration,
}

impl FtpClient {
    /// Connects to an FTP server, authenticates, and switches to binary mode (`TYPE I`).
    pub async fn connect(
        host: &str,
        port: u16,
        username: &str,
        password: &str,
        connect_timeout: Duration,
        io_timeout: Duration,
    ) -> DdmResult<Self> {
        let stream = tokio::time::timeout(connect_timeout, TcpStream::connect((host, port)))
            .await
            .map_err(|_| DdmError::Timeout(format!("FTP connect timed out to {host}:{port}")))??;

        let peer_ip = stream.peer_addr()?.ip();
        let (read_half, write_half) = stream.into_split();

        let mut client = Self {
            reader: BufReader::new(read_half),
            writer: write_half,
            peer_ip,
            io_timeout,
        };

        let (code, msg) = client.read_response().await?;
        if code == 120 {
            let (code2, msg2) = client.read_response().await?;
            if code2 != 220 {
                return Err(ftp_proto_err(code2, &msg2));
            }
        } else if code != 220 {
            return Err(ftp_proto_err(code, &msg));
        }

        client.login(username, password).await?;
        client.set_binary_mode().await?;
        Ok(client)
    }

    async fn login(&mut self, username: &str, password: &str) -> DdmResult<()> {
        let (code, msg) = self.command(&format!("USER {username}")).await?;
        match code {
            230 | 202 => Ok(()),
            331 | 332 => {
                let (pcode, pmsg) = self.command(&format!("PASS {password}")).await?;
                match pcode {
                    230 | 202 => Ok(()),
                    430 | 530 => Err(DdmError::AuthRequired(format!(
                        "FTP login failed ({pcode}): {pmsg}"
                    ))),
                    _ => Err(ftp_proto_err(pcode, &pmsg)),
                }
            }
            430 | 530 => Err(DdmError::AuthRequired(format!(
                "FTP login rejected ({code}): {msg}"
            ))),
            _ => Err(ftp_proto_err(code, &msg)),
        }
    }

    async fn set_binary_mode(&mut self) -> DdmResult<()> {
        let (code, msg) = self.command("TYPE I").await?;
        if code == 200 {
            Ok(())
        } else {
            Err(ftp_proto_err(code, &msg))
        }
    }

    /// Probes file size (`SIZE`), modification timestamp (`MDTM`), and `REST` resume support.
    pub async fn probe_file(&mut self, remote_path: &str) -> DdmResult<FtpFileInfo> {
        let size = match self.command(&format!("SIZE {remote_path}")).await? {
            (213, msg) => msg.trim().parse::<u64>().ok(),
            _ => None,
        };

        let last_modified = match self.command(&format!("MDTM {remote_path}")).await? {
            (213, msg) => parse_mdtm(msg.trim()),
            _ => None,
        };

        let resumable = matches!(self.command("REST 0").await?, (350, _));

        Ok(FtpFileInfo {
            remote_path: remote_path.to_string(),
            size,
            last_modified,
            resumable,
        })
    }

    /// Opens a passive data connection using `EPSV` first and falling back to `PASV`.
    pub async fn enter_passive_mode(&mut self) -> DdmResult<TcpStream> {
        if let Ok((229, msg)) = self.command("EPSV").await {
            if let Some(port) = parse_epsv_port(&msg) {
                let addr = SocketAddr::new(self.peer_ip, port);
                return tokio::time::timeout(self.io_timeout, TcpStream::connect(addr))
                    .await
                    .map_err(|_| DdmError::Timeout("FTP EPSV data connect timed out".to_string()))?
                    .map_err(DdmError::Io);
            }
        }

        let (code, msg) = self.command("PASV").await?;
        if code != 227 {
            return Err(ftp_proto_err(code, &msg));
        }

        let (ip, port) = parse_pasv_addr(&msg, self.peer_ip).ok_or_else(|| {
            DdmError::Io(std::io::Error::new(
                ErrorKind::InvalidData,
                format!("malformed PASV response: {msg}"),
            ))
        })?;

        let addr = SocketAddr::new(ip, port);
        tokio::time::timeout(self.io_timeout, TcpStream::connect(addr))
            .await
            .map_err(|_| DdmError::Timeout("FTP PASV data connect timed out".to_string()))?
            .map_err(DdmError::Io)
    }

    /// Downloads `remote_path` to `dest_path`, optionally resuming from `offset`.
    pub async fn download_file(
        &mut self,
        remote_path: &str,
        dest_path: &Path,
        offset: u64,
        progress_cb: Option<&FtpProgressCallback>,
        cancel_token: &CancellationToken,
    ) -> DdmResult<FtpDownloadResult> {
        if cancel_token.is_cancelled() {
            return Err(DdmError::Cancelled);
        }

        let info = self.probe_file(remote_path).await?;
        if let Some(total) = info.size {
            if offset > 0 && offset == total {
                return Ok(FtpDownloadResult {
                    bytes_written: total,
                    total_bytes: Some(total),
                    resumed_from: offset,
                });
            }
        }

        let mut data_stream = self.enter_passive_mode().await?;

        if offset > 0 {
            let (rcode, rmsg) = self.command(&format!("REST {offset}")).await?;
            if rcode != 350 {
                return Err(DdmError::InvalidState {
                    expected: "350 Restart ok".to_string(),
                    actual: format!("{rcode} {rmsg}"),
                });
            }
        }

        let (code, msg) = self.command(&format!("RETR {remote_path}")).await?;
        match code {
            125 | 150 => {}
            550 => {
                return Err(DdmError::NotFound {
                    entity: "ftp_file",
                    id: remote_path.to_string(),
                });
            }
            530 => return Err(DdmError::AuthRequired(msg)),
            _ => return Err(ftp_proto_err(code, &msg)),
        }

        if let Some(parent) = dest_path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }

        let mut file = if offset > 0 {
            let mut f = tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .open(dest_path)
                .await?;
            f.set_len(offset).await?;
            f.seek(std::io::SeekFrom::Start(offset)).await?;
            f
        } else {
            tokio::fs::File::create(dest_path).await?
        };

        let mut buf = vec![0u8; IO_CHUNK_SIZE];
        let mut downloaded = offset;
        let started = Instant::now();
        let mut last_emit = Instant::now();

        loop {
            let read_res = tokio::select! {
                _ = cancel_token.cancelled() => {
                    drop(data_stream);
                    let _ = file.flush().await;
                    return Err(DdmError::Cancelled);
                }
                res = tokio::time::timeout(self.io_timeout, data_stream.read(&mut buf)) => {
                    res.map_err(|_| DdmError::Timeout("FTP data read timed out".to_string()))?
                }
            };

            let n = read_res?;
            if n == 0 {
                break;
            }

            file.write_all(&buf[..n]).await?;
            downloaded += n as u64;

            if let Some(cb) = progress_cb {
                if last_emit.elapsed() >= Duration::from_millis(100) {
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    let speed_bps = ((downloaded - offset) as f64 / elapsed) as u64;
                    cb(FtpProgress {
                        downloaded_bytes: downloaded,
                        total_bytes: info.size,
                        speed_bps,
                    });
                    last_emit = Instant::now();
                }
            }
        }

        file.flush().await?;
        drop(data_stream);

        let (done_code, done_msg) = self.read_response().await?;
        if done_code != 226 && done_code != 250 {
            return Err(ftp_proto_err(done_code, &done_msg));
        }

        if let Some(cb) = progress_cb {
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let speed_bps = ((downloaded - offset) as f64 / elapsed) as u64;
            cb(FtpProgress {
                downloaded_bytes: downloaded,
                total_bytes: info.size,
                speed_bps,
            });
        }

        Ok(FtpDownloadResult {
            bytes_written: downloaded,
            total_bytes: info.size,
            resumed_from: offset,
        })
    }

    /// Sends `QUIT` to close the FTP session cleanly.
    pub async fn quit(mut self) {
        let _ = self.command("QUIT").await;
    }

    async fn command(&mut self, cmd: &str) -> DdmResult<(u16, String)> {
        let line = format!("{cmd}\r\n");
        tokio::time::timeout(self.io_timeout, self.writer.write_all(line.as_bytes()))
            .await
            .map_err(|_| DdmError::Timeout(format!("FTP command write timed out: {cmd}")))??;
        tokio::time::timeout(self.io_timeout, self.writer.flush())
            .await
            .map_err(|_| DdmError::Timeout("FTP command flush timed out".to_string()))??;

        self.read_response().await
    }

    async fn read_response(&mut self) -> DdmResult<(u16, String)> {
        let first_line = self.read_line().await?;
        if first_line.len() < 3 {
            return Err(DdmError::Io(std::io::Error::new(
                ErrorKind::InvalidData,
                format!("invalid FTP response line: {first_line}"),
            )));
        }

        let code: u16 = first_line[..3].parse().map_err(|_| {
            DdmError::Io(std::io::Error::new(
                ErrorKind::InvalidData,
                format!("non-numeric FTP status code: {first_line}"),
            ))
        })?;

        let is_multiline = first_line.as_bytes().get(3) == Some(&b'-');
        if !is_multiline {
            let msg = first_line.get(4..).unwrap_or("").trim().to_string();
            return Ok((code, msg));
        }

        let prefix = format!("{code:03} ");
        let mut messages = vec![first_line.get(4..).unwrap_or("").trim().to_string()];
        loop {
            let next = self.read_line().await?;
            if next.starts_with(&prefix) {
                messages.push(next.get(4..).unwrap_or("").trim().to_string());
                break;
            }
            messages.push(next.trim().to_string());
        }

        Ok((code, messages.join("\n")))
    }

    async fn read_line(&mut self) -> DdmResult<String> {
        let mut line = String::new();
        let n = tokio::time::timeout(self.io_timeout, self.reader.read_line(&mut line))
            .await
            .map_err(|_| DdmError::Timeout("FTP control read timed out".to_string()))??;
        if n == 0 {
            return Err(DdmError::Io(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "FTP server closed control connection",
            )));
        }
        Ok(line.trim_end_matches(&['\r', '\n'][..]).to_string())
    }
}

/// Probes an `ftp://` URL for file size, modification time, and resume capability.
pub async fn probe_ftp(url: &str, options: &FtpOptions) -> DdmResult<FtpFileInfo> {
    let target = FtpTarget::parse(url, options.auth.as_ref())?;
    let mut client = FtpClient::connect(
        &target.host,
        target.port,
        &target.username,
        &target.password,
        options.connect_timeout,
        options.io_timeout,
    )
    .await?;

    let info = client.probe_file(&target.remote_path).await;
    client.quit().await;
    info
}

/// Downloads an `ftp://` URL to `dest_path` using the given [`FtpOptions`].
pub async fn download_ftp(
    url: &str,
    dest_path: &Path,
    options: &FtpOptions,
    cancel_token: CancellationToken,
) -> DdmResult<FtpDownloadResult> {
    let target = FtpTarget::parse(url, options.auth.as_ref())?;
    let mut client = FtpClient::connect(
        &target.host,
        target.port,
        &target.username,
        &target.password,
        options.connect_timeout,
        options.io_timeout,
    )
    .await?;

    let result = client
        .download_file(
            &target.remote_path,
            dest_path,
            options.offset,
            options.progress_callback.as_ref(),
            &cancel_token,
        )
        .await;
    client.quit().await;
    result
}

fn ftp_proto_err(code: u16, msg: &str) -> DdmError {
    DdmError::Io(std::io::Error::new(
        ErrorKind::Other,
        format!("FTP error {code}: {msg}"),
    ))
}

fn parse_epsv_port(msg: &str) -> Option<u16> {
    let start = msg.find('(')?;
    let end = msg[start + 1..].find(')')? + start + 1;
    let inner = &msg[start + 1..end];
    let mut chars = inner.chars();
    let delim = chars.next()?;
    let parts: Vec<&str> = inner.split(delim).collect();
    // Format: |<net-prt>|<net-addr>|<tcp-port>| -> ["", "", "", "port", ""]
    if parts.len() >= 4 {
        parts[3].trim().parse::<u16>().ok()
    } else {
        None
    }
}

fn parse_pasv_addr(msg: &str, fallback_ip: IpAddr) -> Option<(IpAddr, u16)> {
    let start = msg.find('(')?;
    let end = msg[start + 1..].find(')')? + start + 1;
    let nums: Vec<u8> = msg[start + 1..end]
        .split(',')
        .filter_map(|s| s.trim().parse::<u8>().ok())
        .collect();
    if nums.len() != 6 {
        return None;
    }

    let ip = if nums[0] == 0 && nums[1] == 0 && nums[2] == 0 && nums[3] == 0 {
        fallback_ip
    } else {
        IpAddr::from([nums[0], nums[1], nums[2], nums[3]])
    };
    let port = (u16::from(nums[4]) << 8) | u16::from(nums[5]);
    Some((ip, port))
}

fn parse_mdtm(raw: &str) -> Option<DateTime<Utc>> {
    let main = raw.split('.').next()?;
    if main.len() != 14 {
        return None;
    }
    let naive = NaiveDateTime::parse_from_str(main, "%Y%m%d%H%M%S").ok()?;
    Some(DateTime::from_naive_utc_and_offset(naive, Utc))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
