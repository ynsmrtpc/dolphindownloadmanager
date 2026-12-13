import type { DownloadStatus, NewDownloadRequest, UiLang } from "../types/ddm";

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || Number.isNaN(bytes)) {
    return "—";
  }
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const k = 1024;
  const i = Math.min(Math.floor(Math.log(bytes) / Math.log(k)), units.length - 1);
  const val = bytes / Math.pow(k, i);
  return `${val >= 100 || i === 0 ? val.toFixed(0) : val.toFixed(val >= 10 ? 1 : 2)} ${units[i]}`;
}

export function formatSpeed(bps: number | null | undefined): string {
  if (!bps || bps <= 0) return "0 B/s";
  return `${formatBytes(bps)}/s`;
}

export function formatEta(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined || seconds < 0 || !Number.isFinite(seconds)) {
    return "—";
  }
  if (seconds < 60) {
    return `${Math.ceil(seconds)}s`;
  }
  const mins = Math.floor(seconds / 60);
  const secs = Math.floor(seconds % 60);
  if (mins < 60) {
    return `${mins}m ${secs}s`;
  }
  const hrs = Math.floor(mins / 60);
  const remMins = mins % 60;
  return `${hrs}h ${remMins}m`;
}

export function formatDate(iso: string, lang: UiLang): string {
  try {
    const d = new Date(iso);
    return new Intl.DateTimeFormat(lang === "tr" ? "tr-TR" : "en-US", {
      month: "short",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    }).format(d);
  } catch {
    return iso;
  }
}

export function isActiveStatus(status: DownloadStatus): boolean {
  return (
    status === "connecting" ||
    status === "downloading" ||
    status === "merging" ||
    status === "verifying"
  );
}

export function isUnfinishedStatus(status: DownloadStatus): boolean {
  return status !== "completed" && status !== "cancelled";
}

export function isCompletedStatus(status: DownloadStatus): boolean {
  return status === "completed";
}

export function joinPath(dir: string, filename: string): string {
  const cleanDir = dir.replace(/[\\/]+$/, "");
  const sep = cleanDir.includes("\\") ? "\\" : "/";
  return `${cleanDir}${sep}${filename}`;
}

export function getExtension(filename: string): string {
  const idx = filename.lastIndexOf(".");
  if (idx <= 0 || idx === filename.length - 1) return "";
  return filename.slice(idx + 1).toLowerCase();
}

export function inferCategoryId(
  filename: string,
  categories: { id: string; extensions: string[]; is_default: boolean }[],
): string | null {
  const ext = getExtension(filename);
  if (ext) {
    const matched = categories.find((c) =>
      c.extensions.some((e) => e.toLowerCase().replace(/^\./, "") === ext),
    );
    if (matched) return matched.id;
  }
  const def = categories.find((c) => c.is_default);
  return def ? def.id : categories[0]?.id ?? null;
}

export function buildDefaultRequest(
  url: string,
  overrides: Partial<NewDownloadRequest> = {},
): NewDownloadRequest {
  return {
    url,
    protocol: null,
    audio_url: null,
    playlist_text: null,
    audio_playlist_text: null,
    subtitles: [],
    filename: null,
    destination_dir: null,
    category_id: null,
    queue_id: null,
    max_segments: null,
    speed_limit_bps: null,
    headers: {},
    cookies: null,
    referer: null,
    user_agent: null,
    auth: null,
    proxy: null,
    expected_checksum: null,
    checksum_algo: null,
    post_action: null,
    duplicate_policy: null,
    start_immediately: true,
    ...overrides,
  };
}

export function normalizeTimeForRust(hhmm: string | null): string | null {
  if (!hhmm || !hhmm.trim()) return null;
  const parts = hhmm.trim().split(":");
  if (parts.length === 2) {
    return `${parts[0].padStart(2, "0")}:${parts[1].padStart(2, "0")}:00`;
  }
  if (parts.length === 3) {
    return `${parts[0].padStart(2, "0")}:${parts[1].padStart(2, "0")}:${parts[2].padStart(2, "0")}`;
  }
  return null;
}

export function timeInputFromRust(naiveTime: string | null): string {
  if (!naiveTime) return "";
  return naiveTime.slice(0, 5);
}
