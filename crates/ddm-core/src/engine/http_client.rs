//! Configured reqwest HTTP/HTTPS client builder and URL metadata probing.

use crate::error::{DdmError, DdmResult};
use crate::models::{AuthConfig, ProxyConfig};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, COOKIE, RANGE, REFERER};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use url::Url;

/// Metadata discovered by probing a remote HTTP/HTTPS resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub url: String,
    pub final_url: String,
    pub total_size: Option<u64>,
    pub supports_range: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub mime_type: Option<String>,
    pub filename: String,
}

/// Builds a `reqwest::Client` configured for HTTP/1.1 + HTTP/2 (rustls),
/// proxy routing, timeouts, and default request headers.
pub fn build_http_client(
    proxy: Option<&ProxyConfig>,
    user_agent: Option<&str>,
    connect_timeout_secs: u64,
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
    referer: Option<&str>,
) -> DdmResult<Client> {
    let mut default_headers = HeaderMap::new();
    for (k, v) in headers {
        let name = HeaderName::from_bytes(k.trim().as_bytes()).map_err(|e| {
            DdmError::InvalidInput(format!("invalid header name '{k}': {e}"))
        })?;
        let val = HeaderValue::from_str(v).map_err(|e| {
            DdmError::InvalidInput(format!("invalid header value for '{k}': {e}"))
        })?;
        default_headers.insert(name, val);
    }

    if let Some(cookie_str) = cookies {
        if !cookie_str.trim().is_empty() {
            let val = HeaderValue::from_str(cookie_str.trim()).map_err(|e| {
                DdmError::InvalidInput(format!("invalid Cookie header value: {e}"))
            })?;
            default_headers.insert(COOKIE, val);
        }
    }

    if let Some(ref_str) = referer {
        if !ref_str.trim().is_empty() {
            let val = HeaderValue::from_str(ref_str.trim()).map_err(|e| {
                DdmError::InvalidInput(format!("invalid Referer header value: {e}"))
            })?;
            default_headers.insert(REFERER, val);
        }
    }

    let ua = user_agent
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(concat!("DolphinDownloadManager/", env!("CARGO_PKG_VERSION")));

    let mut builder = Client::builder()
        .use_rustls_tls()
        .connect_timeout(Duration::from_secs(connect_timeout_secs.max(1)))
        .user_agent(ua)
        .default_headers(default_headers)
        .redirect(reqwest::redirect::Policy::limited(10));

    match proxy.unwrap_or(&ProxyConfig::System) {
        ProxyConfig::None => {
            builder = builder.no_proxy();
        }
        ProxyConfig::System => {}
        ProxyConfig::Http {
            host,
            port,
            username,
            password,
        } => {
            let p = build_reqwest_proxy(
                &format!("http://{host}:{port}"),
                username.as_deref(),
                password.as_deref(),
            )?;
            builder = builder.proxy(p);
        }
        ProxyConfig::Https {
            host,
            port,
            username,
            password,
        } => {
            let p = build_reqwest_proxy(
                &format!("https://{host}:{port}"),
                username.as_deref(),
                password.as_deref(),
            )?;
            builder = builder.proxy(p);
        }
        ProxyConfig::Socks5 {
            host,
            port,
            username,
            password,
        } => {
            let p = build_reqwest_proxy(
                &format!("socks5h://{host}:{port}"),
                username.as_deref(),
                password.as_deref(),
            )?;
            builder = builder.proxy(p);
        }
    }

    builder.build().map_err(DdmError::from)
}

fn build_reqwest_proxy(
    proxy_url: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> DdmResult<reqwest::Proxy> {
    let mut proxy = reqwest::Proxy::all(proxy_url)
        .map_err(|e| DdmError::ProxyError(format!("invalid proxy '{proxy_url}': {e}")))?;
    if let Some(user) = username {
        proxy = proxy.basic_auth(user, password.unwrap_or(""));
    }
    Ok(proxy)
}

/// Applies optional authentication credentials to a [`RequestBuilder`].
pub fn apply_auth(builder: RequestBuilder, auth: Option<&AuthConfig>) -> RequestBuilder {
    match auth {
        Some(AuthConfig::Basic { username, password }) => {
            builder.basic_auth(username, Some(password))
        }
        Some(AuthConfig::Digest { username, password }) => {
            // Fallback to basic if digest challenge-response is not negotiated.
            builder.basic_auth(username, Some(password))
        }
        None => builder,
    }
}

/// Maps non-success HTTP status codes into structured [`DdmError`] values.
pub fn map_http_status_error(status: StatusCode) -> DdmError {
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::PROXY_AUTHENTICATION_REQUIRED {
        return DdmError::AuthRequired(format!(
            "server responded with HTTP {} {}",
            status.as_u16(),
            status.canonical_reason().unwrap_or("")
        ));
    }
    DdmError::HttpStatus {
        status: status.as_u16(),
        message: status
            .canonical_reason()
            .unwrap_or("HTTP error")
            .to_string(),
    }
}

/// Probes `url` using `HEAD` with automatic fallback to `GET` (`Range: bytes=0-0`)
/// to determine `total_size`, `supports_range`, `etag`, `last_modified`, and `filename`.
pub async fn probe_url(
    client: &Client,
    url: &str,
    auth: Option<&AuthConfig>,
) -> DdmResult<ProbeResult> {
    let parsed = Url::parse(url)?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(DdmError::ProtocolUnsupported(parsed.scheme().to_string()));
    }

    let head_resp = apply_auth(client.head(url), auth).send().await;
    match head_resp {
        Ok(resp) if resp.status().is_success() => {
            let final_url = resp.url().to_string();
            let headers = resp.headers();
            let accept_ranges = header_str(headers, "accept-ranges");
            let total_size = parse_content_length(headers);
            let etag = header_str(headers, "etag");
            let last_modified = header_str(headers, "last-modified");
            let mime_type = parse_mime_type(headers);
            let filename = resolve_filename(headers, &final_url);

            let explicit_range = accept_ranges
                .as_deref()
                .map(|v| v.trim().eq_ignore_ascii_case("bytes"));
            let explicit_none = accept_ranges
                .as_deref()
                .map(|v| v.trim().eq_ignore_ascii_case("none"));

            if explicit_range == Some(true) && total_size.is_some() {
                return Ok(ProbeResult {
                    url: url.to_string(),
                    final_url,
                    total_size,
                    supports_range: true,
                    etag,
                    last_modified,
                    mime_type,
                    filename,
                });
            }
            if explicit_none == Some(true) && total_size.is_some() {
                return Ok(ProbeResult {
                    url: url.to_string(),
                    final_url,
                    total_size,
                    supports_range: false,
                    etag,
                    last_modified,
                    mime_type,
                    filename,
                });
            }

            // HEAD omitted Accept-Ranges or Content-Length; probe with Range: bytes=0-0.
            drop(resp);
            if let Ok(range_probe) = probe_range_get(client, &final_url, url, auth).await {
                return Ok(range_probe);
            }

            Ok(ProbeResult {
                url: url.to_string(),
                final_url,
                total_size,
                supports_range: explicit_range.unwrap_or(false),
                etag,
                last_modified,
                mime_type,
                filename,
            })
        }
        Ok(resp) => {
            let status = resp.status();
            if status == StatusCode::UNAUTHORIZED
                || status == StatusCode::PROXY_AUTHENTICATION_REQUIRED
                || status == StatusCode::FORBIDDEN
                || status == StatusCode::NOT_FOUND
                || status == StatusCode::GONE
            {
                return Err(map_http_status_error(status));
            }
            // Method Not Allowed (405), Not Implemented (501), etc. -> fallback to GET Range 0-0
            drop(resp);
            probe_range_get(client, url, url, auth).await
        }
        Err(_) => probe_range_get(client, url, url, auth).await,
    }
}

async fn probe_range_get(
    client: &Client,
    target_url: &str,
    original_url: &str,
    auth: Option<&AuthConfig>,
) -> DdmResult<ProbeResult> {
    let resp = apply_auth(client.get(target_url).header(RANGE, "bytes=0-0"), auth)
        .send()
        .await?;
    let status = resp.status();
    let final_url = resp.url().to_string();
    let headers = resp.headers().clone();

    if status == StatusCode::PARTIAL_CONTENT {
        let total_size = parse_content_range_total(&headers).or_else(|| parse_content_length(&headers));
        return Ok(ProbeResult {
            url: original_url.to_string(),
            final_url: final_url.clone(),
            total_size,
            supports_range: true,
            etag: header_str(&headers, "etag"),
            last_modified: header_str(&headers, "last-modified"),
            mime_type: parse_mime_type(&headers),
            filename: resolve_filename(&headers, &final_url),
        });
    }

    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        let total_size = parse_content_range_total(&headers);
        if total_size.is_some() {
            return Ok(ProbeResult {
                url: original_url.to_string(),
                final_url: final_url.clone(),
                total_size,
                supports_range: false,
                etag: header_str(&headers, "etag"),
                last_modified: header_str(&headers, "last-modified"),
                mime_type: parse_mime_type(&headers),
                filename: resolve_filename(&headers, &final_url),
            });
        }
        return Err(map_http_status_error(status));
    }

    if status.is_success() {
        let total_size = parse_content_length(&headers);
        return Ok(ProbeResult {
            url: original_url.to_string(),
            final_url: final_url.clone(),
            total_size,
            supports_range: false,
            etag: header_str(&headers, "etag"),
            last_modified: header_str(&headers, "last-modified"),
            mime_type: parse_mime_type(&headers),
            filename: resolve_filename(&headers, &final_url),
        });
    }

    Err(map_http_status_error(status))
}

fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_content_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

fn parse_content_range_total(headers: &HeaderMap) -> Option<u64> {
    let raw = header_str(headers, "content-range")?;
    let (_, total_part) = raw.rsplit_once('/')?;
    let trimmed = total_part.trim();
    if trimmed == "*" {
        None
    } else {
        trimmed.parse::<u64>().ok()
    }
}

fn parse_mime_type(headers: &HeaderMap) -> Option<String> {
    let raw = header_str(headers, "content-type")?;
    let base = raw.split(';').next()?.trim().to_string();
    if base.is_empty() {
        None
    } else {
        Some(base)
    }
}

/// Extracts a safe filename from `Content-Disposition` (RFC 5987 / RFC 6266),
/// falling back to the URL path or `"download"`.
pub fn resolve_filename(headers: &HeaderMap, final_url: &str) -> String {
    if let Some(cd) = header_str(headers, "content-disposition") {
        if let Some(name) = parse_content_disposition_filename(&cd) {
            let safe = sanitize_filename(&name);
            if !safe.is_empty() {
                return safe;
            }
        }
    }

    filename_from_url(final_url)
}

/// Extracts a fallback filename from a URL's path component.
pub fn filename_from_url(raw_url: &str) -> String {
    if let Ok(parsed) = Url::parse(raw_url) {
        if let Some(segments) = parsed.path_segments() {
            if let Some(last) = segments.rev().find(|s| !s.is_empty()) {
                let decoded = percent_decode(last);
                let safe = sanitize_filename(&decoded);
                if !safe.is_empty() {
                    return safe;
                }
            }
        }
    }
    "download".to_string()
}

/// Parses `filename*=` (RFC 5987) and `filename=` parameters from a `Content-Disposition` header.
pub fn parse_content_disposition_filename(header_val: &str) -> Option<String> {
    let mut plain_filename: Option<String> = None;

    for part in header_val.split(';').skip(1) {
        let trimmed = part.trim();
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key_lower = key.trim().to_ascii_lowercase();
        let val = val.trim();

        if key_lower == "filename*" {
            // Format: charset'language'encoded-value (e.g. UTF-8''my%20file.zip)
            let unquoted = strip_quotes(val);
            let encoded = if let Some((_, rest)) = unquoted.split_once("''") {
                rest
            } else if let Some((_, rest)) = unquoted.rsplit_once('\'') {
                rest
            } else {
                unquoted
            };
            let decoded = percent_decode(encoded);
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        } else if key_lower == "filename" && plain_filename.is_none() {
            let unquoted = strip_quotes(val);
            let decoded = percent_decode(unquoted);
            if !decoded.trim().is_empty() {
                plain_filename = Some(decoded);
            }
        }
    }

    plain_filename
}

fn strip_quotes(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    }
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

/// Strips directory components and unsafe characters so filenames cannot escape `destination_dir`.
pub fn sanitize_filename(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let base = Path::new(&normalized)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();

    let cleaned: String = base
        .chars()
        .filter(|&c| !c.is_control() && c != '/' && c != '\\' && c != '\0')
        .collect();

    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        String::new()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc5987_and_standard_content_disposition() {
        let rfc = "attachment; filename=\"fallback.zip\"; filename*=UTF-8''Dolphin%20Release%20%28v1%29.zip";
        assert_eq!(
            parse_content_disposition_filename(rfc).as_deref(),
            Some("Dolphin Release (v1).zip")
        );

        let plain = "attachment; filename=\"../../evil/report.pdf\"";
        let mut map = HeaderMap::new();
        map.insert("content-disposition", HeaderValue::from_static(plain));
        assert_eq!(
            resolve_filename(&map, "https://example.com/other"),
            "report.pdf"
        );
    }

    #[test]
    fn extracts_filename_from_url() {
        assert_eq!(
            filename_from_url("https://cdn.example.com/files/ubuntu%2024.04.iso?token=abc"),
            "ubuntu 24.04.iso"
        );
        assert_eq!(filename_from_url("https://example.com/"), "download");
    }
}
