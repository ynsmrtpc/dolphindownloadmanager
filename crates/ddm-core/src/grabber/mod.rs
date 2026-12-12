//! Recursive web spider (IDM-style Site Grabber) using `reqwest` and `scraper`.

use crate::error::{DdmError, DdmResult};
use crate::models::NewDownloadRequest;
use futures::stream::{self, StreamExt};
use regex::Regex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, COOKIE, USER_AGENT};
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use url::Url;

/// Maximum allowed crawl depth for [`GrabberConfig::max_depth`].
pub const MAX_GRABBER_DEPTH: u8 = 5;

/// Configuration for [`SiteGrabber`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrabberConfig {
    pub start_url: String,
    /// Crawl depth from `start_url` (`0..=5`). Depth `0` inspects only `start_url`.
    pub max_depth: u8,
    pub same_domain_only: bool,
    pub include_subdomains: bool,
    /// Allowed file extensions (case-insensitive, with or without leading `.`). Empty allows all.
    pub allowed_extensions: Vec<String>,
    /// Regex patterns matched against normalized URLs to exclude from crawling and results.
    pub exclude_patterns: Vec<String>,
    /// Maximum number of [`GrabbedFile`] items to emit (`0` means unlimited).
    pub max_files: usize,
    /// Maximum concurrent HTTP page fetches per BFS depth level.
    pub concurrency: usize,
    pub headers: HashMap<String, String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub preserve_directory_structure: bool,
    pub timeout_secs: u64,
}

impl GrabberConfig {
    /// Creates a [`GrabberConfig`] with sensible defaults targeting `start_url`.
    pub fn new(start_url: impl Into<String>) -> Self {
        Self {
            start_url: start_url.into(),
            max_depth: 2,
            same_domain_only: true,
            include_subdomains: false,
            allowed_extensions: Vec::new(),
            exclude_patterns: Vec::new(),
            max_files: 1_000,
            concurrency: 4,
            headers: HashMap::new(),
            cookies: None,
            user_agent: None,
            preserve_directory_structure: true,
            timeout_secs: 30,
        }
    }

    /// Validates configuration values and compiles exclusion regexes.
    pub fn validate(&self) -> DdmResult<(Url, Vec<Regex>, HashSet<String>)> {
        if self.max_depth > MAX_GRABBER_DEPTH {
            return Err(DdmError::InvalidInput(format!(
                "max_depth ({}) must be in 0..={MAX_GRABBER_DEPTH}",
                self.max_depth
            )));
        }

        let start_url = Url::parse(&self.start_url)?;
        if !matches!(start_url.scheme(), "http" | "https") {
            return Err(DdmError::ProtocolUnsupported(format!(
                "site grabber requires http/https URL, got '{}'",
                start_url.scheme()
            )));
        }

        let mut exclude_regexes = Vec::with_capacity(self.exclude_patterns.len());
        for pat in &self.exclude_patterns {
            let re = Regex::new(pat).map_err(|e| {
                DdmError::InvalidInput(format!("invalid exclude_pattern regex '{pat}': {e}"))
            })?;
            exclude_regexes.push(re);
        }

        let allowed_exts = self
            .allowed_extensions
            .iter()
            .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|ext| !ext.is_empty())
            .collect();

        Ok((start_url, exclude_regexes, allowed_exts))
    }
}

/// A file or resource discovered by [`SiteGrabber`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrabbedFile {
    pub url: String,
    pub filename: String,
    pub relative_path: PathBuf,
    pub extension: Option<String>,
    pub depth: u8,
    pub source_tag: String,
    pub content_type: Option<String>,
    pub size_bytes: Option<u64>,
    pub referer: Option<String>,
}

impl GrabbedFile {
    /// Converts this discovered file into a [`NewDownloadRequest`].
    pub fn to_download_request(
        &self,
        config: &GrabberConfig,
        base_destination_dir: Option<&Path>,
        queue_id: Option<&str>,
    ) -> NewDownloadRequest {
        let mut req = NewDownloadRequest::new(self.url.clone());
        req.filename = Some(self.filename.clone());
        req.queue_id = queue_id.map(str::to_string);
        req.headers = config.headers.clone();
        req.cookies = config.cookies.clone();
        req.user_agent = config.user_agent.clone();
        req.referer = self.referer.clone();

        if let Some(base_dir) = base_destination_dir {
            let dest = if config.preserve_directory_structure {
                match self.relative_path.parent() {
                    Some(rel_parent) if !rel_parent.as_os_str().is_empty() => {
                        base_dir.join(rel_parent)
                    }
                    _ => base_dir.to_path_buf(),
                }
            } else {
                base_dir.to_path_buf()
            };
            req.destination_dir = Some(dest);
        }

        req
    }
}

/// Summary statistics returned when [`SiteGrabber::crawl`] completes or is cancelled.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GrabberStats {
    pub pages_crawled: usize,
    pub files_emitted: usize,
    pub urls_seen: usize,
    pub errors: usize,
    pub cancelled: bool,
}

/// Recursive HTML spider that discovers downloadable files and streams them over `mpsc`.
#[derive(Debug, Clone)]
pub struct SiteGrabber {
    config: GrabberConfig,
}

#[derive(Debug, Clone)]
struct ExtractedLink {
    url: Url,
    source_tag: &'static str,
    is_anchor: bool,
}

struct FetchOutcome {
    url: Url,
    content_type: Option<String>,
    size_bytes: Option<u64>,
    links: Vec<ExtractedLink>,
    is_html: bool,
    failed: bool,
}

impl SiteGrabber {
    /// Creates a new [`SiteGrabber`] with the given configuration.
    pub fn new(config: GrabberConfig) -> Self {
        Self { config }
    }

    /// Returns the grabber configuration.
    pub fn config(&self) -> &GrabberConfig {
        &self.config
    }

    /// Crawls starting from [`GrabberConfig::start_url`], streaming discovered [`GrabbedFile`]
    /// entries to `tx` until completion, `max_files`, channel closure, or `cancel`.
    pub async fn crawl(
        &self,
        tx: mpsc::Sender<GrabbedFile>,
        cancel: CancellationToken,
    ) -> DdmResult<GrabberStats> {
        let (mut start_url, exclude_regexes, allowed_exts) = self.config.validate()?;
        start_url.set_fragment(None);

        let start_host = start_url
            .host_str()
            .ok_or_else(|| DdmError::InvalidInput("start_url must contain a host".to_string()))?
            .to_ascii_lowercase();

        let client = Arc::new(build_http_client(&self.config)?);
        let concurrency = self.config.concurrency.max(1);

        let mut stats = GrabberStats::default();
        let mut crawled_pages: HashSet<String> = HashSet::new();
        let mut seen_urls: HashSet<String> = HashSet::new();
        let mut emitted_urls: HashSet<String> = HashSet::new();

        let start_key = start_url.as_str().to_string();
        if is_excluded(&start_key, &exclude_regexes) {
            return Ok(stats);
        }

        seen_urls.insert(start_key.clone());
        let mut frontier: Vec<(Url, Option<String>)> = vec![(start_url, None)];

        for depth in 0..=self.config.max_depth {
            if cancel.is_cancelled() || frontier.is_empty() || reached_max_files(&self.config, &stats)
            {
                break;
            }

            let mut to_fetch = Vec::new();
            for (url, referer) in frontier.drain(..) {
                let key = url.as_str().to_string();
                if crawled_pages.insert(key) {
                    to_fetch.push((url, depth, referer));
                }
            }

            if to_fetch.is_empty() {
                break;
            }

            let mut fetches = stream::iter(to_fetch.into_iter().map(|(url, _d, referer)| {
                let client = Arc::clone(&client);
                let cancel = cancel.clone();
                async move {
                    let outcome = fetch_and_extract(&client, url, &cancel).await;
                    (outcome, referer)
                }
            }))
            .buffer_unordered(concurrency);

            let mut next_frontier: Vec<(Url, Option<String>)> = Vec::new();

            loop {
                let next_item = tokio::select! {
                    _ = cancel.cancelled() => {
                        stats.cancelled = true;
                        break;
                    }
                    item = fetches.next() => item,
                };

                let Some((outcome, page_referer)) = next_item else {
                    break;
                };

                if outcome.failed {
                    stats.errors += 1;
                    continue;
                }

                stats.pages_crawled += 1;
                let page_url_str = outcome.url.as_str().to_string();

                if !outcome.is_html || allowed_exts.is_empty() {
                    if let Some(grabbed) = build_grabbed_file(
                        &outcome.url,
                        depth,
                        if depth == 0 { "root" } else { "a" },
                        outcome.content_type.clone(),
                        outcome.size_bytes,
                        page_referer.clone(),
                        &allowed_exts,
                    ) {
                        if emitted_urls.insert(page_url_str.clone()) {
                            if tx.send(grabbed).await.is_err() {
                                stats.cancelled = true;
                                break;
                            }
                            stats.files_emitted += 1;
                            if reached_max_files(&self.config, &stats) {
                                break;
                            }
                        }
                    }
                }

                if !outcome.is_html {
                    continue;
                }

                for link in outcome.links {
                    let link_str = link.url.as_str().to_string();

                    if !domain_matches(
                        &start_host,
                        link.url.host_str(),
                        self.config.same_domain_only,
                        self.config.include_subdomains,
                    ) {
                        continue;
                    }

                    if is_excluded(&link_str, &exclude_regexes) {
                        continue;
                    }

                    let is_first_seen = seen_urls.insert(link_str.clone());
                    if is_first_seen {
                        stats.urls_seen += 1;
                    }

                    let child_depth = depth.saturating_add(1);

                    // Decide whether an `<a href>` link should be queued as a potential HTML page
                    // for the next depth level, or emitted directly as a downloadable leaf file.
                    let should_spider = link.is_anchor
                        && child_depth <= self.config.max_depth
                        && !is_known_non_html_asset(&link.url);

                    if should_spider {
                        if !crawled_pages.contains(&link_str) {
                            next_frontier.push((link.url.clone(), Some(page_url_str.clone())));
                        }
                        // If no extension filter is set and we're at the final crawl depth,
                        // `next_frontier` will visit it at `child_depth <= max_depth`.
                    } else if let Some(grabbed) = build_grabbed_file(
                        &link.url,
                        child_depth,
                        link.source_tag,
                        None,
                        None,
                        Some(page_url_str.clone()),
                        &allowed_exts,
                    ) {
                        if emitted_urls.insert(link_str) {
                            if tx.send(grabbed).await.is_err() {
                                stats.cancelled = true;
                                break;
                            }
                            stats.files_emitted += 1;
                            if reached_max_files(&self.config, &stats) {
                                break;
                            }
                        }
                    }
                }

                if stats.cancelled || reached_max_files(&self.config, &stats) {
                    break;
                }
            }

            if stats.cancelled || reached_max_files(&self.config, &stats) {
                break;
            }

            frontier = next_frontier;
        }

        if cancel.is_cancelled() {
            stats.cancelled = true;
        }
        stats.urls_seen = seen_urls.len();

        Ok(stats)
    }

    /// Convenience helper that runs [`SiteGrabber::crawl`] and collects all discovered files.
    pub async fn crawl_all(
        &self,
        cancel: CancellationToken,
    ) -> DdmResult<(Vec<GrabbedFile>, GrabberStats)> {
        let (tx, mut rx) = mpsc::channel(256);
        let collector = tokio::spawn(async move {
            let mut items = Vec::new();
            while let Some(item) = rx.recv().await {
                items.push(item);
            }
            items
        });

        let stats = self.crawl(tx, cancel).await?;
        let files = collector
            .await
            .map_err(|e| DdmError::Internal(format!("grabber collector panicked: {e}")))?;
        Ok((files, stats))
    }
}

/// Converts a slice of selected [`GrabbedFile`] items into [`NewDownloadRequest`] payloads.
pub fn grabbed_files_to_requests(
    files: &[GrabbedFile],
    config: &GrabberConfig,
    base_destination_dir: Option<&Path>,
    queue_id: Option<&str>,
) -> Vec<NewDownloadRequest> {
    files
        .iter()
        .map(|f| f.to_download_request(config, base_destination_dir, queue_id))
        .collect()
}

fn reached_max_files(config: &GrabberConfig, stats: &GrabberStats) -> bool {
    config.max_files > 0 && stats.files_emitted >= config.max_files
}

fn build_http_client(config: &GrabberConfig) -> DdmResult<reqwest::Client> {
    let mut header_map = HeaderMap::new();
    for (k, v) in &config.headers {
        let name = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
            DdmError::InvalidInput(format!("invalid header name '{k}': {e}"))
        })?;
        let value = HeaderValue::from_str(v).map_err(|e| {
            DdmError::InvalidInput(format!("invalid header value for '{k}': {e}"))
        })?;
        header_map.insert(name, value);
    }

    if let Some(cookies) = &config.cookies {
        let value = HeaderValue::from_str(cookies).map_err(|e| {
            DdmError::InvalidInput(format!("invalid cookie header value: {e}"))
        })?;
        header_map.insert(COOKIE, value);
    }

    let ua = config
        .user_agent
        .as_deref()
        .unwrap_or("DolphinDownloadManager-Grabber/0.1");
    header_map.insert(
        USER_AGENT,
        HeaderValue::from_str(ua)
            .map_err(|e| DdmError::InvalidInput(format!("invalid user-agent: {e}")))?,
    );

    let timeout = Duration::from_secs(config.timeout_secs.max(1));
    Ok(reqwest::Client::builder()
        .default_headers(header_map)
        .timeout(timeout)
        .build()?)
}

async fn fetch_and_extract(
    client: &reqwest::Client,
    url: Url,
    cancel: &CancellationToken,
) -> FetchOutcome {
    if cancel.is_cancelled() {
        return FetchOutcome {
            url,
            content_type: None,
            size_bytes: None,
            links: Vec::new(),
            is_html: false,
            failed: true,
        };
    }

    let resp = tokio::select! {
        _ = cancel.cancelled() => {
            return FetchOutcome {
                url,
                content_type: None,
                size_bytes: None,
                links: Vec::new(),
                is_html: false,
                failed: true,
            };
        }
        res = client.get(url.clone()).send() => res,
    };

    let resp = match resp {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            debug!(url = %url, status = %r.status(), "grabber skipped non-success response");
            return FetchOutcome {
                url,
                content_type: None,
                size_bytes: None,
                links: Vec::new(),
                is_html: false,
                failed: true,
            };
        }
        Err(err) => {
            warn!(url = %url, "grabber request failed: {err}");
            return FetchOutcome {
                url,
                content_type: None,
                size_bytes: None,
                links: Vec::new(),
                is_html: false,
                failed: true,
            };
        }
    };

    let final_url = {
        let mut u = resp.url().clone();
        u.set_fragment(None);
        u
    };
    let size_bytes = resp.content_length();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let is_html = content_type
        .as_deref()
        .map(|ct| {
            let ct_low = ct.to_ascii_lowercase();
            ct_low.contains("text/html") || ct_low.contains("application/xhtml+xml")
        })
        .unwrap_or_else(|| !is_known_non_html_asset(&final_url));

    if !is_html {
        return FetchOutcome {
            url: final_url,
            content_type,
            size_bytes,
            links: Vec::new(),
            is_html: false,
            failed: false,
        };
    }

    let body = match resp.text().await {
        Ok(text) => text,
        Err(err) => {
            warn!(url = %final_url, "failed to read HTML body: {err}");
            return FetchOutcome {
                url: final_url,
                content_type,
                size_bytes,
                links: Vec::new(),
                is_html: true,
                failed: true,
            };
        }
    };

    // Parse synchronously before any `.await` so `scraper::Html` never crosses await points.
    let links = extract_links_from_html(&body, &final_url);

    FetchOutcome {
        url: final_url,
        content_type,
        size_bytes,
        links,
        is_html: true,
        failed: false,
    }
}

fn extract_links_from_html(html_body: &str, base_url: &Url) -> Vec<ExtractedLink> {
    let document = Html::parse_document(html_body);
    let mut links = Vec::new();

    let mut push_raw = |raw: &str, source_tag: &'static str, is_anchor: bool| {
        if let Some(url) = normalize_candidate_url(base_url, raw) {
            links.push(ExtractedLink {
                url,
                source_tag,
                is_anchor,
            });
        }
    };

    if let Ok(sel) = Selector::parse("a[href]") {
        for el in document.select(&sel) {
            if let Some(href) = el.value().attr("href") {
                push_raw(href, "a", true);
            }
        }
    }

    if let Ok(sel) = Selector::parse("img") {
        for el in document.select(&sel) {
            if let Some(src) = el.value().attr("src") {
                push_raw(src, "img", false);
            }
            if let Some(srcset) = el.value().attr("srcset") {
                for candidate in parse_srcset(srcset) {
                    push_raw(candidate, "img", false);
                }
            }
        }
    }

    if let Ok(sel) = Selector::parse("video[src]") {
        for el in document.select(&sel) {
            if let Some(src) = el.value().attr("src") {
                push_raw(src, "video", false);
            }
        }
    }

    if let Ok(sel) = Selector::parse("source") {
        for el in document.select(&sel) {
            if let Some(src) = el.value().attr("src") {
                push_raw(src, "source", false);
            }
            if let Some(srcset) = el.value().attr("srcset") {
                for candidate in parse_srcset(srcset) {
                    push_raw(candidate, "source", false);
                }
            }
        }
    }

    if let Ok(sel) = Selector::parse("audio[src]") {
        for el in document.select(&sel) {
            if let Some(src) = el.value().attr("src") {
                push_raw(src, "audio", false);
            }
        }
    }

    if let Ok(sel) = Selector::parse("link[href]") {
        for el in document.select(&sel) {
            if let Some(href) = el.value().attr("href") {
                push_raw(href, "link", false);
            }
        }
    }

    links
}

fn parse_srcset(srcset: &str) -> Vec<&str> {
    srcset
        .split(',')
        .filter_map(|part| part.split_whitespace().next())
        .filter(|s| !s.is_empty())
        .collect()
}

fn normalize_candidate_url(base: &Url, raw: &str) -> Option<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with("data:")
        || lower.starts_with("blob:")
    {
        return None;
    }

    let mut resolved = base.join(trimmed).ok()?;
    if !matches!(resolved.scheme(), "http" | "https") {
        return None;
    }
    resolved.set_fragment(None);
    Some(resolved)
}

fn domain_matches(
    start_host: &str,
    candidate_host: Option<&str>,
    same_domain_only: bool,
    include_subdomains: bool,
) -> bool {
    if !same_domain_only {
        return true;
    }
    let Some(host) = candidate_host else {
        return false;
    };
    let host_low = host.to_ascii_lowercase();
    if host_low == start_host {
        return true;
    }
    if include_subdomains {
        host_low.ends_with(&format!(".{start_host}"))
    } else {
        false
    }
}

fn is_excluded(url: &str, exclude_regexes: &[Regex]) -> bool {
    exclude_regexes.iter().any(|re| re.is_match(url))
}

fn extract_extension(url: &Url) -> Option<String> {
    Path::new(url.path())
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
}

fn is_known_non_html_asset(url: &Url) -> bool {
    let Some(ext) = extract_extension(url) else {
        return false;
    };
    !matches!(
        ext.as_str(),
        "html" | "htm" | "xhtml" | "php" | "asp" | "aspx" | "jsp" | "cgi"
    )
}

fn build_grabbed_file(
    url: &Url,
    depth: u8,
    source_tag: &str,
    content_type: Option<String>,
    size_bytes: Option<u64>,
    referer: Option<String>,
    allowed_exts: &HashSet<String>,
) -> Option<GrabbedFile> {
    let extension = extract_extension(url);
    if !allowed_exts.is_empty() {
        let ext_match = extension
            .as_deref()
            .is_some_and(|ext| allowed_exts.contains(ext));
        if !ext_match {
            return None;
        }
    }

    let relative_path = sanitize_relative_path(url);
    let filename = relative_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("index.html")
        .to_string();

    Some(GrabbedFile {
        url: url.as_str().to_string(),
        filename,
        relative_path,
        extension,
        depth,
        source_tag: source_tag.to_string(),
        content_type,
        size_bytes,
        referer,
    })
}

fn sanitize_relative_path(url: &Url) -> PathBuf {
    let raw = url.path().trim_start_matches('/');
    let mut clean = PathBuf::new();
    for comp in Path::new(raw).components() {
        if let Component::Normal(seg) = comp {
            clean.push(seg);
        }
    }
    if clean.as_os_str().is_empty() || url.path().ends_with('/') {
        clean.push("index.html");
    }
    clean
}
