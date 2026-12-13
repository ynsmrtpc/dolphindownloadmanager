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

/// Returns `true` for internal DDM metadata headers (`x-ddm-*`) that must never be sent over the wire.
pub(crate) fn is_internal_header(name: &str) -> bool {
    name.trim().to_ascii_lowercase().starts_with("x-ddm-")
}

/// Strips `\r`, `\n`, control characters, and non-visible-ASCII bytes so dirty browser
/// header values never cause `http::HeaderValue` / `reqwest` builder failures.
pub(crate) fn sanitize_header_value(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c == '\t' || (' '..='~').contains(&c))
        .collect::<String>()
        .trim()
        .to_string()
}

fn percent_encode_non_ascii(input: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b == b'\t' || (0x20..=0x7E).contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Validates or percent-encodes a `Referer` header value so non-ASCII URLs/paths remain valid.
pub(crate) fn sanitize_referer_value(raw: &str) -> Option<HeaderValue> {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !c.is_ascii_control())
        .collect::<String>()
        .trim()
        .to_string();
    if cleaned.is_empty() {
        return None;
    }

    if let Ok(val) = HeaderValue::from_str(&cleaned) {
        return Some(val);
    }

    let candidate = Url::parse(&cleaned)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| cleaned.clone());
    let encoded = percent_encode_non_ascii(&candidate);
    match HeaderValue::from_str(&encoded) {
        Ok(val) => Some(val),
        Err(e) => {
            tracing::warn!(error = %e, "skipping invalid Referer header value");
            None
        }
    }
}

/// Sanitizes custom `User-Agent` strings, falling back to `fallback` if empty or invalid.
pub(crate) fn sanitize_user_agent(user_agent: Option<&str>, fallback: &str) -> HeaderValue {
    if let Some(raw) = user_agent {
        let sanitized = sanitize_header_value(raw);
        if !sanitized.is_empty() {
            if let Ok(val) = HeaderValue::from_str(&sanitized) {
                return val;
            }
            tracing::warn!("invalid User-Agent header value; falling back to default");
        } else if !raw.trim().is_empty() {
            tracing::warn!("User-Agent header had no valid ASCII characters; falling back to default");
        }
    }
    HeaderValue::from_str(fallback).unwrap_or_else(|_| {
        HeaderValue::from_static(concat!("DolphinDownloadManager/", env!("CARGO_PKG_VERSION")))
    })
}

/// Builds a sanitized `HeaderMap` for outgoing HTTP requests, filtering internal `x-ddm-*`
/// headers and sanitizing/skipping invalid or non-ASCII values instead of failing requests.
pub(crate) fn build_sanitized_header_map(
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
    referer: Option<&str>,
) -> HeaderMap {
    let mut map = HeaderMap::new();

    for (k, v) in headers {
        let trimmed_key = k.trim();
        if trimmed_key.is_empty() || is_internal_header(trimmed_key) {
            continue;
        }
        let Ok(name) = HeaderName::from_bytes(trimmed_key.as_bytes()) else {
            tracing::warn!(header = %k, "skipping invalid HTTP header name");
            continue;
        };
        if name == REFERER {
            if let Some(val) = sanitize_referer_value(v) {
                map.insert(REFERER, val);
            }
            continue;
        }
        let sanitized = sanitize_header_value(v);
        if sanitized.is_empty() && !v.trim().is_empty() {
            tracing::warn!(
                header = %trimmed_key,
                "skipping HTTP header whose value had no valid ASCII characters"
            );
            continue;
        }
        match HeaderValue::from_str(&sanitized) {
            Ok(val) => {
                map.insert(name, val);
            }
            Err(e) => {
                tracing::warn!(header = %trimmed_key, error = %e, "skipping invalid HTTP header value");
            }
        }
    }

    if let Some(cookie_str) = cookies {
        let sanitized = sanitize_header_value(cookie_str);
        if !sanitized.is_empty() {
            match HeaderValue::from_str(&sanitized) {
                Ok(val) => {
                    map.insert(COOKIE, val);
                }
                Err(e) => {
                    tracing::warn!(error = %e, "skipping invalid Cookie header value");
                }
            }
        } else if !cookie_str.trim().is_empty() {
            tracing::warn!("skipping Cookie header whose value had no valid ASCII characters");
        }
    }

    if let Some(ref_str) = referer {
        if let Some(val) = sanitize_referer_value(ref_str) {
            map.insert(REFERER, val);
        }
    }

    map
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
    let default_headers = build_sanitized_header_map(headers, cookies, referer);
    let ua = sanitize_user_agent(
        user_agent,
        concat!("DolphinDownloadManager/", env!("CARGO_PKG_VERSION")),
    );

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

    #[test]
    fn sanitizes_headers_filters_internal_and_percent_encodes_referer() {
        let mut headers = HashMap::new();
        headers.insert("X-DDM-Quality".to_string(), "1080p MP4 · Turkish".to_string());
        headers.insert("x-ddm-media-type".to_string(), "hls".to_string());
        headers.insert("X-Custom".to_string(), "abc\r\n·def\t123".to_string());
        headers.insert("Invalid Header Name".to_string(), "value".to_string());
        headers.insert("X-Only-Unicode".to_string(), "·ığşöç".to_string());

        let map = build_sanitized_header_map(
            &headers,
            Some("sid=123; note=türkçe\r\n"),
            Some("https://example.com/izle/türkçe-bölüm?q=1080p · HD"),
        );

        assert!(map.get("x-ddm-quality").is_none());
        assert!(map.get("x-ddm-media-type").is_none());
        assert!(map.get("x-only-unicode").is_none());
        assert_eq!(map.get("x-custom").unwrap().to_str().unwrap(), "abcdef\t123");
        assert_eq!(map.get(COOKIE).unwrap().to_str().unwrap(), "sid=123; note=trke");

        let referer_val = map.get(REFERER).unwrap().to_str().unwrap();
        assert!(referer_val.starts_with("https://example.com/izle/t%C3%BCrk%C3%A7e"));
        assert!(referer_val.is_ascii());

        let ua = sanitize_user_agent(Some("DDM\r\n · Agent"), "Fallback/1.0");
        assert_eq!(ua.to_str().unwrap(), "DDM  Agent");
        let ua_fallback = sanitize_user_agent(Some("·ığşöç"), "Fallback/1.0");
        assert_eq!(ua_fallback.to_str().unwrap(), "Fallback/1.0");

        let client = build_http_client(
            None,
            Some("DDM-UA · Türkçe\r\n"),
            5,
            &headers,
            Some("cookie=ok·val\n"),
            Some("https://example.com/sayfa/türkçe"),
        );
        assert!(client.is_ok(), "build_http_client must not fail on dirty headers");
    }
}
