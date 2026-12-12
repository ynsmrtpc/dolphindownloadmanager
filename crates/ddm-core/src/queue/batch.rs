//! Batch URL wildcard expansion and import/export formats (`.txt`, IDM `.ef2`, JSON backup).

use crate::error::{DdmError, DdmResult};
use crate::models::{Category, DownloadQueue, DownloadTask, NewDownloadRequest};
use crate::storage::Database;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use url::Url;

/// Default safety cap on the number of URLs produced by wildcard Cartesian expansion.
pub const DEFAULT_MAX_BATCH_URLS: usize = 10_000;

/// Current JSON backup format version.
pub const BACKUP_FORMAT_VERSION: u32 = 1;

/// Single imported or exported batch download item with optional HTTP metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchEntry {
    pub url: String,
    pub cookie: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub filename: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    pub queue_id: Option<String>,
    pub destination_dir: Option<PathBuf>,
}

impl BatchEntry {
    /// Creates a minimal [`BatchEntry`] targeting `url`.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            cookie: None,
            referer: None,
            user_agent: None,
            filename: None,
            headers: HashMap::new(),
            queue_id: None,
            destination_dir: None,
        }
    }

    /// Converts a persisted [`DownloadTask`] into a portable [`BatchEntry`].
    pub fn from_task(task: &DownloadTask) -> Self {
        Self {
            url: task.url.clone(),
            cookie: task.cookies.clone(),
            referer: task.referer.clone(),
            user_agent: task.user_agent.clone(),
            filename: Some(task.filename.clone()),
            headers: task.headers.clone(),
            queue_id: task.queue_id.clone(),
            destination_dir: Some(task.destination_dir.clone()),
        }
    }

    /// Converts this batch entry into a [`NewDownloadRequest`].
    pub fn into_request(self, start_immediately: bool) -> NewDownloadRequest {
        let mut req = NewDownloadRequest::new(self.url);
        req.filename = self.filename;
        req.destination_dir = self.destination_dir;
        req.queue_id = self.queue_id;
        req.headers = self.headers;
        req.cookies = self.cookie;
        req.referer = self.referer;
        req.user_agent = self.user_agent;
        req.start_immediately = start_immediately;
        req
    }
}

/// Complete JSON backup snapshot of queues, categories, and download tasks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueBackup {
    pub version: u32,
    pub exported_at: DateTime<Utc>,
    pub categories: Vec<Category>,
    pub queues: Vec<DownloadQueue>,
    pub tasks: Vec<DownloadTask>,
}

#[derive(Debug, Clone)]
enum PatternSegment {
    Literal(String),
    Values(Vec<String>),
}

/// Returns the number of URLs that [`expand_wildcard_url`] would produce without allocating them.
pub fn preview_wildcard_count(pattern: &str) -> DdmResult<usize> {
    let segments = parse_wildcard_segments(pattern)?;
    compute_cartesian_count(&segments, usize::MAX)
}

/// Expands an IDM-style wildcard URL pattern using [`DEFAULT_MAX_BATCH_URLS`] as the safety cap.
///
/// Supported wildcard forms:
/// - Numeric ranges with optional zero-padding: `[001-050]`, `[1-10]`
/// - Numeric ranges with step: `[1-100:2]`, `[001-050:5]`
/// - Alphabetic ranges (matching case, optional step): `[a-z]`, `[A-F]`, `[a-z:2]`
/// - Multiple wildcards expanded as a Cartesian product in left-to-right order.
pub fn expand_wildcard_url(pattern: &str) -> DdmResult<Vec<String>> {
    expand_wildcard_url_with_limit(pattern, DEFAULT_MAX_BATCH_URLS)
}

/// Expands an IDM-style wildcard URL pattern, enforcing a custom maximum URL limit.
pub fn expand_wildcard_url_with_limit(pattern: &str, max_urls: usize) -> DdmResult<Vec<String>> {
    if max_urls == 0 {
        return Err(DdmError::InvalidInput(
            "max_urls must be greater than 0".to_string(),
        ));
    }

    let segments = parse_wildcard_segments(pattern)?;
    let total = compute_cartesian_count(&segments, max_urls)?;

    let mut results = vec![String::new()];
    results.reserve(total.saturating_sub(1));

    for segment in segments {
        match segment {
            PatternSegment::Literal(lit) => {
                for url in &mut results {
                    url.push_str(&lit);
                }
            }
            PatternSegment::Values(vals) => {
                let mut next = Vec::with_capacity(results.len() * vals.len());
                for prefix in &results {
                    for val in &vals {
                        let mut combined = String::with_capacity(prefix.len() + val.len());
                        combined.push_str(prefix);
                        combined.push_str(val);
                        next.push(combined);
                    }
                }
                results = next;
            }
        }
    }

    Ok(results)
}

/// Expands a wildcard URL pattern directly into [`BatchEntry`] items.
pub fn expand_wildcard_entries(pattern: &str) -> DdmResult<Vec<BatchEntry>> {
    Ok(expand_wildcard_url(pattern)?
        .into_iter()
        .map(BatchEntry::new)
        .collect())
}

fn compute_cartesian_count(segments: &[PatternSegment], max_urls: usize) -> DdmResult<usize> {
    let mut total: usize = 1;
    for seg in segments {
        if let PatternSegment::Values(vals) = seg {
            total = total.checked_mul(vals.len()).ok_or_else(|| {
                DdmError::InvalidInput(format!(
                    "expanded URL count overflows and exceeds safety cap ({max_urls})"
                ))
            })?;
            if total > max_urls {
                return Err(DdmError::InvalidInput(format!(
                    "expanded URL count ({total}) exceeds safety cap ({max_urls})"
                )));
            }
        }
    }
    Ok(total)
}

fn parse_wildcard_segments(pattern: &str) -> DdmResult<Vec<PatternSegment>> {
    if pattern.trim().is_empty() {
        return Err(DdmError::InvalidInput(
            "wildcard URL pattern must not be empty".to_string(),
        ));
    }

    let authority_range = find_authority_byte_range(pattern);
    let mut segments = Vec::new();
    let mut literal = String::new();
    let mut idx = 0;

    while idx < pattern.len() {
        let rest = &pattern[idx..];
        let ch = rest.chars().next().expect("idx < pattern.len()");
        let ch_len = ch.len_utf8();

        if ch == '[' {
            let close_rel = rest[1..].find(']').ok_or_else(|| {
                DdmError::InvalidInput(format!(
                    "unclosed `[` at byte offset {idx} in pattern '{pattern}'"
                ))
            })?;
            let close_idx = idx + 1 + close_rel;
            let inside = &pattern[idx + 1..close_idx];

            // Preserve literal IPv6 host literals such as `http://[::1]:8080/...`.
            let in_authority = authority_range
                .as_ref()
                .is_some_and(|r| idx >= r.start && close_idx < r.end);
            if in_authority && inside.contains(':') && !inside.contains('-') {
                literal.push_str(&pattern[idx..=close_idx]);
                idx = close_idx + 1;
                continue;
            }

            if !literal.is_empty() {
                segments.push(PatternSegment::Literal(std::mem::take(&mut literal)));
            }

            let values = expand_range_expression(inside)?;
            segments.push(PatternSegment::Values(values));
            idx = close_idx + 1;
        } else if ch == ']' {
            return Err(DdmError::InvalidInput(format!(
                "unmatched `]` at byte offset {idx} in pattern '{pattern}'"
            )));
        } else {
            literal.push(ch);
            idx += ch_len;
        }
    }

    if !literal.is_empty() {
        segments.push(PatternSegment::Literal(literal));
    }

    Ok(segments)
}

fn find_authority_byte_range(pattern: &str) -> Option<std::ops::Range<usize>> {
    let scheme_sep = pattern.find("://")?;
    let start = scheme_sep + 3;
    let end = pattern[start..]
        .find(['/', '?', '#'])
        .map(|rel| start + rel)
        .unwrap_or(pattern.len());
    Some(start..end)
}

fn expand_range_expression(expr: &str) -> DdmResult<Vec<String>> {
    if expr.is_empty() {
        return Err(DdmError::InvalidInput(
            "empty wildcard range `[]` is invalid".to_string(),
        ));
    }
    if expr.contains('[') {
        return Err(DdmError::InvalidInput(format!(
            "nested `[` inside wildcard range `[{expr}]` is invalid"
        )));
    }

    let (range_part, step) = match expr.split_once(':') {
        Some((range, step_str)) => {
            if step_str.is_empty() || step_str.contains(':') {
                return Err(DdmError::InvalidInput(format!(
                    "invalid step specification in `[{expr}]`"
                )));
            }
            let parsed_step: usize = step_str.parse().map_err(|_| {
                DdmError::InvalidInput(format!(
                    "invalid numeric step '{step_str}' in `[{expr}]`"
                ))
            })?;
            if parsed_step == 0 {
                return Err(DdmError::InvalidInput(format!(
                    "step must be >= 1 in `[{expr}]`"
                )));
            }
            (range, parsed_step)
        }
        None => (expr, 1),
    };

    let (start_str, end_str) = range_part.split_once('-').ok_or_else(|| {
        DdmError::InvalidInput(format!(
            "wildcard range `[{expr}]` must use `start-end` syntax"
        ))
    })?;

    if start_str.is_empty() || end_str.is_empty() || end_str.contains('-') {
        return Err(DdmError::InvalidInput(format!(
            "invalid range bounds in `[{expr}]`"
        )));
    }

    let is_numeric = start_str.chars().all(|c| c.is_ascii_digit())
        && end_str.chars().all(|c| c.is_ascii_digit());

    if is_numeric {
        let start: u64 = start_str.parse().map_err(|_| {
            DdmError::InvalidInput(format!("invalid numeric start in `[{expr}]`"))
        })?;
        let end: u64 = end_str.parse().map_err(|_| {
            DdmError::InvalidInput(format!("invalid numeric end in `[{expr}]`"))
        })?;
        if start > end {
            return Err(DdmError::InvalidInput(format!(
                "numeric range start ({start}) must be <= end ({end}) in `[{expr}]`"
            )));
        }

        let zero_pad_width = if start_str.starts_with('0') && start_str.len() > 1 {
            start_str.len()
        } else if end_str.starts_with('0') && end_str.len() > 1 {
            end_str.len()
        } else {
            0
        };

        let mut out = Vec::new();
        let mut current = start;
        loop {
            if zero_pad_width > 0 {
                out.push(format!("{current:0zero_pad_width$}"));
            } else {
                out.push(current.to_string());
            }
            match current.checked_add(step as u64) {
                Some(next) if next <= end => current = next,
                _ => break,
            }
        }
        return Ok(out);
    }

    let mut start_chars = start_str.chars();
    let mut end_chars = end_str.chars();
    if let (Some(s_ch), None, Some(e_ch), None) = (
        start_chars.next(),
        start_chars.next(),
        end_chars.next(),
        end_chars.next(),
    ) {
        let both_lower = s_ch.is_ascii_lowercase() && e_ch.is_ascii_lowercase();
        let both_upper = s_ch.is_ascii_uppercase() && e_ch.is_ascii_uppercase();
        if !both_lower && !both_upper {
            return Err(DdmError::InvalidInput(format!(
                "alphabetic wildcard `[{expr}]` must use two lowercase or two uppercase ASCII letters"
            )));
        }
        if s_ch > e_ch {
            return Err(DdmError::InvalidInput(format!(
                "alphabetic range start ('{s_ch}') must be <= end ('{e_ch}') in `[{expr}]`"
            )));
        }

        let mut out = Vec::new();
        for code in ((s_ch as u8)..=(e_ch as u8)).step_by(step) {
            out.push((code as char).to_string());
        }
        return Ok(out);
    }

    Err(DdmError::InvalidInput(format!(
        "unsupported wildcard range expression `[{expr}]`"
    )))
}

// =============================================================================
// Plain text (.txt) URL list import/export
// =============================================================================

/// Parses a newline-separated plain text URL list, ignoring empty lines and `#` comments.
pub fn parse_txt_urls(content: &str) -> DdmResult<Vec<BatchEntry>> {
    let mut entries = Vec::new();
    for (line_no, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parsed = Url::parse(line).map_err(|e| {
            DdmError::InvalidInput(format!("invalid URL on line {}: {e}", line_no + 1))
        })?;
        entries.push(BatchEntry::new(parsed.to_string()));
    }
    Ok(entries)
}

/// Exports [`BatchEntry`] items as a newline-delimited plain text URL list.
pub fn export_txt_urls(entries: &[BatchEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        out.push_str(&entry.url);
        out.push('\n');
    }
    out
}

// =============================================================================
// IDM .ef2 import/export
// =============================================================================

/// Parses an IDM `.ef2` export file (`<\r\nURL\r\ncookie: ...\r\nreferer: ...\r\n>`).
pub fn parse_ef2(content: &str) -> DdmResult<Vec<BatchEntry>> {
    let mut entries = Vec::new();
    let mut current_block: Option<Vec<&str>> = None;

    for (idx, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        match current_block.as_mut() {
            None => {
                if line == "<" {
                    current_block = Some(Vec::new());
                } else {
                    return Err(DdmError::InvalidInput(format!(
                        "expected `<` to start .ef2 entry on line {}, found '{line}'",
                        idx + 1
                    )));
                }
            }
            Some(lines) => {
                if line == ">" {
                    let block_lines = current_block.take().unwrap_or_default();
                    entries.push(parse_ef2_block(&block_lines, idx + 1)?);
                } else {
                    lines.push(line);
                }
            }
        }
    }

    if current_block.is_some() {
        return Err(DdmError::InvalidInput(
            "unclosed `<` block at end of .ef2 file".to_string(),
        ));
    }

    Ok(entries)
}

fn parse_ef2_block(lines: &[&str], end_line: usize) -> DdmResult<BatchEntry> {
    let first = lines.first().ok_or_else(|| {
        DdmError::InvalidInput(format!("empty `< >` block ending at line {end_line}"))
    })?;
    let parsed_url = Url::parse(first).map_err(|e| {
        DdmError::InvalidInput(format!(
            "invalid URL '{first}' in .ef2 block ending at line {end_line}: {e}"
        ))
    })?;

    let mut entry = BatchEntry::new(parsed_url.to_string());

    for &meta_line in &lines[1..] {
        let (key, val) = meta_line.split_once(':').ok_or_else(|| {
            DdmError::InvalidInput(format!(
                "invalid metadata line '{meta_line}' in .ef2 block ending at line {end_line}"
            ))
        })?;
        let key_norm = key.trim().to_ascii_lowercase();
        let value = val.trim().to_string();

        match key_norm.as_str() {
            "cookie" | "cookies" => entry.cookie = Some(value),
            "referer" | "referrer" => entry.referer = Some(value),
            "user-agent" => entry.user_agent = Some(value),
            "filename" => entry.filename = Some(value),
            _ => {
                entry.headers.insert(key.trim().to_string(), value);
            }
        }
    }

    Ok(entry)
}

/// Exports [`BatchEntry`] items in IDM `.ef2` format using CRLF line endings.
pub fn export_ef2(entries: &[BatchEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        out.push_str("<\r\n");
        out.push_str(&entry.url);
        out.push_str("\r\n");

        if let Some(cookie) = &entry.cookie {
            out.push_str("cookie: ");
            out.push_str(cookie);
            out.push_str("\r\n");
        }
        if let Some(referer) = &entry.referer {
            out.push_str("referer: ");
            out.push_str(referer);
            out.push_str("\r\n");
        }
        if let Some(ua) = &entry.user_agent {
            out.push_str("user-agent: ");
            out.push_str(ua);
            out.push_str("\r\n");
        }
        if let Some(filename) = &entry.filename {
            out.push_str("filename: ");
            out.push_str(filename);
            out.push_str("\r\n");
        }

        let mut extra_headers: Vec<(&String, &String)> = entry.headers.iter().collect();
        extra_headers.sort_by(|a, b| a.0.cmp(b.0));
        for (k, v) in extra_headers {
            out.push_str(k);
            out.push_str(": ");
            out.push_str(v);
            out.push_str("\r\n");
        }

        out.push_str(">\r\n");
    }
    out
}

// =============================================================================
// JSON backup import/export
// =============================================================================

/// Serializes a slice of [`BatchEntry`] items to pretty-printed JSON.
pub fn export_entries_json(entries: &[BatchEntry]) -> DdmResult<String> {
    Ok(serde_json::to_string_pretty(entries)?)
}

/// Deserializes [`BatchEntry`] items from JSON.
pub fn import_entries_json(json: &str) -> DdmResult<Vec<BatchEntry>> {
    Ok(serde_json::from_str(json)?)
}

/// Builds a [`QueueBackup`] snapshot from the SQLite database.
pub fn export_database_backup(db: &Database) -> DdmResult<QueueBackup> {
    Ok(QueueBackup {
        version: BACKUP_FORMAT_VERSION,
        exported_at: Utc::now(),
        categories: db.list_categories()?,
        queues: db.list_queues()?,
        tasks: db.list_downloads(None, None, None)?,
    })
}

/// Exports the full [`QueueBackup`] snapshot as pretty-printed JSON.
pub fn export_database_backup_json(db: &Database) -> DdmResult<String> {
    let backup = export_database_backup(db)?;
    Ok(serde_json::to_string_pretty(&backup)?)
}

/// Imports a [`QueueBackup`] JSON snapshot into `db`, inserting missing tasks and upserting
/// categories and queues.
pub fn import_database_backup_json(db: &Database, json: &str) -> DdmResult<QueueBackup> {
    let backup: QueueBackup = serde_json::from_str(json)?;
    if backup.version == 0 || backup.version > BACKUP_FORMAT_VERSION {
        return Err(DdmError::InvalidInput(format!(
            "unsupported backup version {}",
            backup.version
        )));
    }

    for category in &backup.categories {
        db.upsert_category(category)?;
    }
    for queue in &backup.queues {
        db.upsert_queue(queue)?;
    }
    for task in &backup.tasks {
        if db.get_download(task.id)?.is_some() {
            db.update_download(task)?;
        } else {
            db.insert_download(task)?;
        }
    }

    Ok(backup)
}
