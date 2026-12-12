//! Real-time terminal progress rendering and byte/speed/ETA formatting helpers.

use ddm_core::protocols::hls::HlsProgress;
use ddm_core::TaskProgressSnapshot;
use std::io::{IsTerminal, Write};

/// Formats byte counts into compact human-readable units.
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Formats throughput in bytes/sec into a readable transfer rate.
pub fn format_speed(bps: u64) -> String {
    format!("{}/s", format_bytes(bps))
}

/// Formats remaining seconds into `MM:SS` or `Hh Mm`.
pub fn format_eta(eta_seconds: Option<u64>) -> String {
    match eta_seconds {
        None => "--:--".to_string(),
        Some(secs) if secs >= 3600 => {
            let h = secs / 3600;
            let m = (secs % 3600) / 60;
            format!("{h}h {m:02}m")
        }
        Some(secs) => {
            let m = secs / 60;
            let s = secs % 60;
            format!("{m:02}:{s:02}")
        }
    }
}

/// Renders an ASCII progress bar `[=====>    ]` for a percentage `0.0..=100.0`.
pub fn render_progress_bar(percent: Option<f64>, width: usize) -> String {
    let width = width.max(4);
    let Some(pct) = percent else {
        return format!("[{:width$}]", "...");
    };
    let clamped = pct.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    let mut bar = String::with_capacity(width + 2);
    bar.push('[');
    for idx in 0..width {
        if idx < filled {
            bar.push('=');
        } else if idx == filled && filled < width {
            bar.push('>');
        } else {
            bar.push(' ');
        }
    }
    bar.push(']');
    bar
}

/// Formats a single-line terminal status display for a [`TaskProgressSnapshot`].
pub fn format_progress_line(snap: &TaskProgressSnapshot, filename: &str) -> String {
    let bar = render_progress_bar(snap.percent, 22);
    let pct_str = snap
        .percent
        .map(|p| format!("{p:5.1}%"))
        .unwrap_or_else(|| "  ?  %".to_string());
    let size_str = match snap.total_bytes {
        Some(total) => format!("{}/{}", format_bytes(snap.downloaded_bytes), format_bytes(total)),
        None => format_bytes(snap.downloaded_bytes),
    };
    let speed_str = format_speed(snap.speed_bps);
    let eta_str = format_eta(snap.eta_seconds);
    let seg_label = if snap.active_segments == 1 {
        "1 seg".to_string()
    } else {
        format!("{} segs", snap.active_segments)
    };

    let display_name = truncate_name(filename, 24);
    format!(
        "{display_name} {bar} {pct_str} | {size_str} | {speed_str} | {seg_label} | ETA {eta_str}"
    )
}

/// Formats a single-line progress display for HLS segment downloading.
pub fn format_hls_progress_line(progress: &HlsProgress, label: &str) -> String {
    let pct = if progress.total_segments > 0 {
        Some((progress.completed_segments as f64 / progress.total_segments as f64) * 100.0)
    } else {
        None
    };
    let bar = render_progress_bar(pct, 22);
    let pct_str = pct
        .map(|p| format!("{p:5.1}%"))
        .unwrap_or_else(|| "  ?  %".to_string());

    format!(
        "{} {bar} {pct_str} | {}/{} segs | {} | {}",
        truncate_name(label, 24),
        progress.completed_segments,
        progress.total_segments,
        format_bytes(progress.downloaded_bytes),
        format_speed(progress.speed_bps)
    )
}

fn truncate_name(name: &str, max_chars: usize) -> String {
    let count = name.chars().count();
    if count <= max_chars {
        format!("{name:<width$}", width = max_chars)
    } else if max_chars <= 3 {
        name.chars().take(max_chars).collect()
    } else {
        let mut s: String = name.chars().take(max_chars - 3).collect();
        s.push_str("...");
        s
    }
}

/// Prints a live updating progress line (overwriting the current line on TTY).
pub struct ProgressPrinter {
    is_tty: bool,
    last_len: usize,
}

impl ProgressPrinter {
    pub fn new() -> Self {
        Self {
            is_tty: std::io::stdout().is_terminal(),
            last_len: 0,
        }
    }

    pub fn update(&mut self, line: &str) {
        let mut out = std::io::stdout().lock();
        if self.is_tty {
            let pad = self.last_len.saturating_sub(line.len());
            let _ = write!(out, "\r{line}{}", " ".repeat(pad));
            let _ = out.flush();
            self.last_len = line.len();
        } else {
            let _ = writeln!(out, "{line}");
        }
    }

    pub fn finish(&mut self) {
        if self.is_tty && self.last_len > 0 {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out);
            let _ = out.flush();
            self.last_len = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use ddm_core::DownloadStatus;
    use uuid::Uuid;

    #[test]
    fn formats_bytes_speed_eta_and_snapshot() {
        assert_eq!(format_bytes(500), "500 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.00 MB");
        assert_eq!(format_speed(1024 * 1024), "1.00 MB/s");
        assert_eq!(format_eta(None), "--:--");
        assert_eq!(format_eta(Some(65)), "01:05");
        assert_eq!(format_eta(Some(3665)), "1h 01m");

        let snap = TaskProgressSnapshot {
            task_id: Uuid::new_v4(),
            status: DownloadStatus::Downloading,
            downloaded_bytes: 512 * 1024,
            total_bytes: Some(1024 * 1024),
            speed_bps: 256 * 1024,
            eta_seconds: Some(2),
            percent: Some(50.0),
            active_segments: 8,
            segments: Vec::new(),
            timestamp: Utc::now(),
        };

        let line = format_progress_line(&snap, "ubuntu.iso");
        assert!(line.contains("50.0%"));
        assert!(line.contains("8 segs"));
        assert!(line.contains("256.0 KB/s"));
        assert!(line.contains("ETA 00:02"));
    }
}
