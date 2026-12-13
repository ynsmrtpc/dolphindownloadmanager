import { useEffect, useMemo, useState } from "react";
import {
  Clock,
  FileDown,
  Loader2,
  Play,
  X,
} from "lucide-react";
import { closeCurrentWindow, ddmApi } from "../api/tauri";
import { getDict } from "../i18n";
import type {
  BrowserDownloadPayload,
  Category,
  DownloadQueue,
  ProbeInfoDto,
  Protocol,
  UiLang,
} from "../types/ddm";
import {
  buildDefaultRequest,
  formatBytes,
  getExtension,
  inferCategoryId,
} from "../utils/format";
import { initWindowTheme } from "../utils/theme";
import { DolphinLogo } from "./ui/DolphinLogo";

function getSavedLang(): UiLang {
  if (typeof window === "undefined") return "tr";
  return window.localStorage.getItem("ddm_ui_lang") === "en" ? "en" : "tr";
}

function isYtdlpUrl(rawUrl: string): boolean {
  try {
    const u = new URL(rawUrl.trim());
    if (u.protocol !== "http:" && u.protocol !== "https:") return false;
    const host = u.hostname.toLowerCase().replace(/^(www\.|m\.)/, "");
    const path = u.pathname.toLowerCase();
    if (host === "youtube.com") {
      return (
        path === "/watch" ||
        path.startsWith("/watch/") ||
        path.startsWith("/shorts/") ||
        path === "/shorts" ||
        path.startsWith("/live/")
      );
    }
    if (host === "music.youtube.com") {
      return path === "/watch" || path.startsWith("/watch/");
    }
    if (host === "youtu.be") {
      return path.replace(/^\/+|\/+$/g, "").length > 1;
    }
    if (host === "vimeo.com" || host === "player.vimeo.com") {
      const trimmed = path.replace(/^\/+|\/+$/g, "");
      return trimmed.length > 0 && !trimmed.includes(".");
    }
    if (host === "tiktok.com") {
      return path.replace(/^\/+|\/+$/g, "").length > 1;
    }
    if (host === "twitch.tv") {
      return path.startsWith("/videos/") && path.length > "/videos/".length;
    }
    return false;
  } catch {
    return false;
  }
}

function resolveProtocolFromMediaType(
  mediaType: string | null | undefined,
): Protocol | null {
  const mt = mediaType?.trim().toLowerCase();
  if (!mt) return null;
  if (
    mt === "hls" ||
    mt === "m3u8" ||
    mt === "m3u" ||
    mt === "application/vnd.apple.mpegurl" ||
    mt === "application/x-mpegurl" ||
    mt === "audio/mpegurl" ||
    mt === "audio/x-mpegurl"
  ) {
    return "hls";
  }
  if (mt === "dash" || mt === "mpd" || mt === "application/dash+xml") {
    return "dash";
  }
  return null;
}

function normalizeStreamingFilename(name: string, protocol: Protocol | null): string {
  const trimmed = name.trim();
  if (!trimmed) return trimmed;
  if (protocol !== "hls" && protocol !== "dash") return trimmed;
  const lower = trimmed.toLowerCase();
  for (const ext of [".m3u8", ".m3u", ".mpd", ".txt"]) {
    if (lower.endsWith(ext)) {
      const stem = trimmed.slice(0, trimmed.length - ext.length).replace(/\.+$/, "");
      return stem ? `${stem}.mp4` : "video.mp4";
    }
  }
  if (!trimmed.includes(".")) {
    return `${trimmed}.mp4`;
  }
  return trimmed;
}

function deriveInitialFilename(payload: BrowserDownloadPayload): string {
  const mediaProtocol = resolveProtocolFromMediaType(payload.media_type);
  const ytdlpMode =
    payload.media_type?.trim().toLowerCase() === "ytdlp" || isYtdlpUrl(payload.url);
  const explicit = payload.filename?.trim();
  if (explicit) return normalizeStreamingFilename(explicit, mediaProtocol);

  const extFromUrlOrMedia = (() => {
    if (ytdlpMode) {
      return payload.quality?.trim().toLowerCase() === "audio" ? "m4a" : "mp4";
    }
    if (mediaProtocol === "hls" || mediaProtocol === "dash") {
      return "mp4";
    }
    try {
      const u = new URL(payload.url);
      const last = u.pathname.split("/").filter(Boolean).pop() ?? "";
      const ext = getExtension(last);
      if (ext === "m3u8" || ext === "m3u" || ext === "mpd") return "mp4";
      if (ext && !["php", "html", "htm", "asp", "aspx", "jsp"].includes(ext)) {
        return ext;
      }
    } catch {
      // ignore invalid url
    }
    const mt = payload.media_type?.trim().toLowerCase();
    if (mt === "video" || mt === "mp4" || mt === "video/mp4") {
      return "mp4";
    }
    if (mt === "webm" || mt === "video/webm") return "webm";
    if (mt === "audio" || mt === "m4a" || mt === "audio/mp4") return "m4a";
    if (mt === "mp3" || mt === "audio/mpeg") return "mp3";
    return "";
  })();

  const title = payload.page_title
    ?.replace(/[/\\:*?"<>|]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (title) {
    const clipped = title.slice(0, 120).trim();
    if (extFromUrlOrMedia && !clipped.toLowerCase().endsWith(`.${extFromUrlOrMedia}`)) {
      return `${clipped}.${extFromUrlOrMedia}`;
    }
    return clipped;
  }

  try {
    const u = new URL(payload.url);
    const raw = u.pathname.split("/").filter(Boolean).pop() || "download.bin";
    if (ytdlpMode) {
      return payload.quality?.trim().toLowerCase() === "audio" ? "audio.m4a" : "video.mp4";
    }
    return normalizeStreamingFilename(raw, mediaProtocol);
  } catch {
    return ytdlpMode || mediaProtocol ? "video.mp4" : "download.bin";
  }
}

function inferCategoryFromPayload(
  filename: string,
  mediaType: string | null | undefined,
  categories: Category[],
  quality?: string | null,
): string | null {
  const byName = inferCategoryId(filename, categories);
  const defaultCatId = categories.find((c) => c.is_default)?.id ?? null;
  if (byName && byName !== defaultCatId) return byName;

  const mt = mediaType?.trim().toLowerCase();
  if (mt === "ytdlp") {
    const targetId = quality?.trim().toLowerCase() === "audio" ? "music" : "video";
    const matched = categories.find((c) => c.id === targetId);
    if (matched) return matched.id;
  }
  if (mt && ["hls", "dash", "video", "mp4", "webm", "mkv", "video/mp4", "video/webm"].includes(mt)) {
    const vid = categories.find((c) => c.id === "video");
    if (vid) return vid.id;
  }
  if (mt && ["audio", "mp3", "m4a", "audio/mpeg", "audio/mp4"].includes(mt)) {
    const mus = categories.find((c) => c.id === "music");
    if (mus) return mus.id;
  }
  return byName;
}

function getProtocolBadgeLabel(
  probeInfo: ProbeInfoDto | null,
  payload: BrowserDownloadPayload | null,
  filename: string,
): string {
  if (
    payload?.media_type?.trim().toLowerCase() === "ytdlp" ||
    (payload?.url ? isYtdlpUrl(payload.url) : false)
  ) {
    return "YT-DLP";
  }
  const mediaProtocol = resolveProtocolFromMediaType(payload?.media_type);
  if (mediaProtocol === "hls" || probeInfo?.protocol === "hls") return "HLS";
  if (mediaProtocol === "dash" || probeInfo?.protocol === "dash") return "DASH";
  const mt = payload?.media_type?.trim().toUpperCase();
  if (mt && ["MP4", "WEBM", "MKV", "MP3", "M4A"].includes(mt)) {
    return mt;
  }
  const ext = getExtension(filename);
  if (ext === "m3u8" || ext === "m3u") return "HLS";
  if (ext === "mpd") return "DASH";
  if (ext) return ext.toUpperCase();
  return probeInfo?.protocol ? probeInfo.protocol.toUpperCase() : "HTTP";
}

export function StandaloneFileInfoWindow({
  token,
  initialPayload,
}: {
  token: string;
  initialPayload?: BrowserDownloadPayload | null;
}) {
  const lang = getSavedLang();
  const dict = getDict(lang);

  const [loading, setLoading] = useState(initialPayload === undefined);
  const [payload, setPayload] = useState<BrowserDownloadPayload | null>(
    initialPayload ?? null,
  );
  const [categories, setCategories] = useState<Category[]>([]);
  const [queues, setQueues] = useState<DownloadQueue[]>([]);

  const [url, setUrl] = useState(initialPayload?.url ?? "");
  const [filename, setFilename] = useState(
    initialPayload ? deriveInitialFilename(initialPayload) : "",
  );
  const [filenameEdited, setFilenameEdited] = useState(false);
  const [categoryId, setCategoryId] = useState("general");
  const [saveDir, setSaveDir] = useState("");
  const [saveDirEdited, setSaveDirEdited] = useState(false);
  const [queueId, setQueueId] = useState("main");
  const [maxSegments, setMaxSegments] = useState(8);

  const [probing, setProbing] = useState(false);
  const [probeInfo, setProbeInfo] = useState<ProbeInfoDto | null>(null);
  const [probeError, setProbeError] = useState(false);
  const [includeSubtitles, setIncludeSubtitles] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);

  // Sync light/dark theme with Main Window
  useEffect(() => {
    return initWindowTheme();
  }, []);

  // Load pending browser payload + metadata
  useEffect(() => {
    let cancelled = false;

    async function bootstrap() {
      try {
        const [fetchedPayload, cats, qs, settings] = await Promise.all([
          initialPayload !== undefined
            ? Promise.resolve(initialPayload)
            : ddmApi.takePendingBrowserDownload(token),
          ddmApi.listCategories(),
          ddmApi.listQueues(),
          ddmApi.getSettings(),
        ]);
        if (cancelled) return;

        setCategories(cats);
        setQueues(qs);
        setMaxSegments(settings.default_segments_per_download || 8);
        setQueueId(qs.find((q) => q.is_default)?.id ?? qs[0]?.id ?? "main");

        if (!fetchedPayload) {
          setPayload(null);
          setLoading(false);
          return;
        }

        const initialName = deriveInitialFilename(fetchedPayload);
        const inferredCatId =
          inferCategoryFromPayload(
            initialName,
            fetchedPayload.media_type,
            cats,
            fetchedPayload.quality,
          ) ??
          cats.find((c) => c.is_default)?.id ??
          cats[0]?.id ??
          "general";
        const matchedCat = cats.find((c) => c.id === inferredCatId);

        setPayload(fetchedPayload);
        setIncludeSubtitles(true);
        setUrl(fetchedPayload.url);
        setFilename(initialName);
        setCategoryId(inferredCatId);
        setSaveDir(matchedCat?.save_dir || settings.default_download_dir);
        setLoading(false);
      } catch (err) {
        if (!cancelled) {
          setSubmitError(String(err));
          setLoading(false);
        }
      }
    }

    void bootstrap();
    return () => {
      cancelled = true;
    };
  }, [token, initialPayload]);

  // Auto-probe URL for true size / range support / protocol (skip for yt-dlp pages)
  const isYtdlpMode = useMemo(
    () =>
      payload?.media_type?.trim().toLowerCase() === "ytdlp" ||
      isYtdlpUrl(url.trim()),
    [payload?.media_type, url],
  );

  useEffect(() => {
    const trimmed = url.trim();
    if (!trimmed || !/^https?:\/\/|^ftp:\/\//i.test(trimmed)) return;
    if (isYtdlpMode) {
      setProbing(false);
      setProbeInfo(null);
      setProbeError(false);
      return;
    }

    let cancelled = false;
    const timer = window.setTimeout(async () => {
      setProbing(true);
      setProbeError(false);
      try {
        const info = await ddmApi.probeUrl({
          url: trimmed,
          headers: payload?.headers ?? null,
          cookies: payload?.cookies ?? null,
          referer: payload?.referer ?? null,
        });
        if (cancelled) return;
        setProbeInfo(info);

        const hadExplicitTitleOrName = Boolean(
          payload?.filename?.trim() || payload?.page_title?.trim(),
        );
        if (!filenameEdited && !hadExplicitTitleOrName && info.filename) {
          const mediaProto =
            resolveProtocolFromMediaType(payload?.media_type) ??
            (info.protocol === "hls" || info.protocol === "dash" ? info.protocol : null);
          const normalized = normalizeStreamingFilename(info.filename, mediaProto);
          setFilename(normalized);
          const inferred = inferCategoryFromPayload(
            normalized,
            payload?.media_type,
            categories,
          );
          if (inferred) {
            setCategoryId(inferred);
            const cat = categories.find((c) => c.id === inferred);
            if (!saveDirEdited && cat?.save_dir) {
              setSaveDir(cat.save_dir);
            }
          }
        }
      } catch {
        if (!cancelled) {
          setProbeInfo(null);
          setProbeError(true);
        }
      } finally {
        if (!cancelled) setProbing(false);
      }
    }, 120);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [
    url,
    payload?.headers,
    payload?.cookies,
    payload?.referer,
    payload?.filename,
    payload?.page_title,
    payload?.media_type,
    filenameEdited,
    saveDirEdited,
    categories,
    isYtdlpMode,
  ]);

  const protocolLabel = useMemo(
    () => getProtocolBadgeLabel(probeInfo, payload, filename),
    [probeInfo, payload, filename],
  );
  const hasAudioTrack = Boolean(payload?.audio_url?.trim());
  const subtitleTracks = payload?.subtitles ?? [];
  const subtitleCount = subtitleTracks.length;

  const handleCategoryChange = (nextId: string) => {
    setCategoryId(nextId);
    const cat = categories.find((c) => c.id === nextId);
    if (!saveDirEdited && cat?.save_dir) {
      setSaveDir(cat.save_dir);
    }
  };

  const handleSubmit = async (startImmediately: boolean) => {
    const trimmedUrl = url.trim();
    if (!trimmedUrl || submitting) return;
    setSubmitting(true);
    setSubmitError(null);
    try {
      const explicitProtocol =
        resolveProtocolFromMediaType(payload?.media_type) ??
        (probeInfo?.protocol === "hls" || probeInfo?.protocol === "dash"
          ? probeInfo.protocol
          : null);
      const finalFilename = normalizeStreamingFilename(
        filename.trim(),
        explicitProtocol,
      );
      const headers: Record<string, string> = { ...(payload?.headers ?? {}) };
      if (payload?.quality?.trim()) {
        headers["X-DDM-Quality"] = payload.quality.trim();
      }
      if (payload?.media_type?.trim()) {
        headers["X-DDM-Media-Type"] = payload.media_type.trim();
      }
      const req = buildDefaultRequest(trimmedUrl, {
        protocol: explicitProtocol,
        audio_url: payload?.audio_url?.trim() || null,
        playlist_text: payload?.playlist_text?.trim() ? payload.playlist_text : null,
        audio_playlist_text: payload?.audio_playlist_text?.trim()
          ? payload.audio_playlist_text
          : null,
        subtitles:
          includeSubtitles && subtitleTracks.length > 0 ? subtitleTracks : [],
        filename: finalFilename || null,
        destination_dir: saveDir.trim() || null,
        category_id: categoryId || null,
        queue_id: queueId || null,
        max_segments: maxSegments,
        headers,
        cookies: payload?.cookies ?? null,
        referer: payload?.referer ?? null,
        user_agent: payload?.user_agent ?? null,
        start_immediately: startImmediately,
      });
      await ddmApi.addDownload(req, startImmediately);
      await closeCurrentWindow();
    } catch (err) {
      setSubmitError(String(err));
      setSubmitting(false);
    }
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        void closeCurrentWindow();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  if (loading) {
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-[var(--bg-canvas)] text-[var(--text-primary)]">
        <Loader2 className="h-5 w-5 animate-spin text-[var(--accent-fg)]" />
        <p className="mt-2.5 text-xs text-[var(--text-muted)]">
          {dict.fileInfoWindow.loading}
        </p>
      </div>
    );
  }

  if (!payload) {
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-[var(--bg-canvas)] p-6 text-center text-[var(--text-primary)]">
        <FileDown className="h-7 w-7 text-[var(--text-muted)]" />
        <h1 className="mt-3 text-sm font-semibold text-[var(--text-primary)]">
          {dict.fileInfoWindow.missingTitle}
        </h1>
        <p className="mt-1 max-w-xs text-xs text-[var(--text-muted)]">
          {dict.fileInfoWindow.missingDesc}
        </p>
        <button
          type="button"
          onClick={() => void closeCurrentWindow()}
          className="mt-4 h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-4 text-xs font-medium text-[var(--text-primary)] transition hover:bg-[var(--bg-surface-hover)]"
        >
          {dict.fileInfoWindow.close}
        </button>
      </div>
    );
  }

  const sourceChipText = payload.quality
    ? `${protocolLabel} · ${payload.quality}`
    : protocolLabel;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--bg-canvas)] text-[var(--text-primary)] select-none">
      {/* Clean Header (h-11) with max 2 restrained chips */}
      <header className="flex h-11 shrink-0 items-center justify-between border-b border-[var(--border-hairline)] bg-[var(--bg-sidebar)] px-4">
        <div className="flex items-center gap-2">
          <div className="flex h-[26px] w-[26px] items-center justify-center rounded-md bg-[var(--accent-subtle)] text-[var(--accent-fg)]">
            <DolphinLogo className="h-4 w-4" />
          </div>
          <h1 className="text-[13px] font-semibold text-[var(--text-primary)]">
            {dict.fileInfoWindow.headerTitle}
          </h1>
        </div>

        <div className="flex items-center gap-1.5">
          <span className="rounded border border-[var(--accent-border)] bg-[var(--accent-subtle)] px-2 py-0.5 text-[10px] font-semibold text-[var(--accent-fg)]">
            {sourceChipText}
          </span>
          <span className="rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-2 py-0.5 tabular-nums text-[10px] font-medium text-[var(--text-secondary)]">
            {probing ? "..." : formatBytes(probeInfo?.total_size)}
          </span>
        </div>
      </header>

      {/* Main Form Body */}
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void handleSubmit(true);
        }}
        className="flex min-h-0 flex-1 flex-col justify-between overflow-y-auto px-4 py-3.5"
      >
        <div className="space-y-2.5">
          {/* URL + Clean Inline Metadata Line */}
          <div>
            <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
              {dict.fileInfoWindow.urlLabel}
            </label>
            <input
              type="url"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              className="ddm-input font-mono text-[11px]"
            />

            <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--text-muted)]">
              {probing ? (
                <span className="inline-flex items-center gap-1 text-[var(--accent-fg)]">
                  <Loader2 className="h-3 w-3 animate-spin" />
                  {dict.fileInfoWindow.probing}
                </span>
              ) : probeInfo ? (
                <>
                  <span className="tabular-nums">
                    {formatBytes(probeInfo.total_size)}
                  </span>
                  <span>·</span>
                  <span
                    className={
                      probeInfo.supports_range
                        ? "text-[var(--status-success)]"
                        : "text-[var(--status-warning)]"
                    }
                  >
                    {probeInfo.supports_range
                      ? dict.fileInfoWindow.resumableYes
                      : dict.fileInfoWindow.resumableNo}
                  </span>
                </>
              ) : probeError ? (
                <span className="text-[var(--status-warning)]">
                  {dict.fileInfoWindow.probeFailed}
                </span>
              ) : isYtdlpMode ? (
                <span>{dict.fileInfoWindow.ytdlpReady}</span>
              ) : (
                <span>
                  {dict.fileInfoWindow.protocolLabel}: {protocolLabel}
                </span>
              )}

              {hasAudioTrack && (
                <>
                  <span>·</span>
                  <span className="text-[var(--accent-fg)]">
                    {protocolLabel === "HLS"
                      ? dict.fileInfoWindow.audioBadgeHls
                      : dict.fileInfoWindow.audioBadgeVideo}{" "}
                    ({dict.fileInfoWindow.audioAttachedNote})
                  </span>
                </>
              )}
            </div>
          </div>

          {/* File Name + Category */}
          <div className="grid grid-cols-3 gap-2.5">
            <div className="col-span-2">
              <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                {dict.fileInfoWindow.filenameLabel}
              </label>
              <input
                type="text"
                value={filename}
                onChange={(e) => {
                  setFilename(e.target.value);
                  setFilenameEdited(true);
                }}
                className="ddm-input"
              />
            </div>

            <div>
              <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                {dict.fileInfoWindow.categoryLabel}
              </label>
              <select
                value={categoryId}
                onChange={(e) => handleCategoryChange(e.target.value)}
                className="ddm-input"
              >
                {categories.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {/* Save To Path */}
          <div>
            <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
              {dict.fileInfoWindow.saveToLabel}
            </label>
            <input
              type="text"
              value={saveDir}
              onChange={(e) => {
                setSaveDir(e.target.value);
                setSaveDirEdited(true);
              }}
              className="ddm-input font-mono text-[11px]"
            />
          </div>

          {/* Connections (1-32) & Queue */}
          <div className="grid grid-cols-3 items-center gap-3">
            <div className="col-span-2">
              <div className="mb-1.5 flex items-center justify-between text-[11px] font-medium text-[var(--text-secondary)]">
                <span>{dict.fileInfoWindow.connectionsLabel}</span>
                <span className="tabular-nums font-semibold text-[var(--accent-fg)]">
                  {maxSegments}
                </span>
              </div>
              <input
                type="range"
                min={1}
                max={32}
                value={maxSegments}
                onChange={(e) => setMaxSegments(Number(e.target.value))}
                className="ddm-range"
              />
            </div>

            <div>
              <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                {dict.fileInfoWindow.queueLabel}
              </label>
              <select
                value={queueId}
                onChange={(e) => setQueueId(e.target.value)}
                className="ddm-input"
              >
                {queues.map((q) => (
                  <option key={q.id} value={q.id}>
                    {q.name}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {/* Calm Neutral Subtitle Opt-In Row */}
          {subtitleCount > 0 && (
            <label className="flex cursor-pointer items-center justify-between gap-2 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] px-3 py-2 text-[11px] text-[var(--text-primary)]">
              <span className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={includeSubtitles}
                  onChange={(e) => setIncludeSubtitles(e.target.checked)}
                  className="h-3.5 w-3.5 rounded accent-[var(--accent-solid)]"
                />
                <span>
                  {dict.fileInfoWindow.includeSubtitles}
                  {subtitleTracks.some((s) => s.language || s.label) && (
                    <span className="ml-1.5 text-[10px] text-[var(--text-muted)]">
                      (
                      {subtitleTracks
                        .map((s) => s.label || s.language)
                        .filter(Boolean)
                        .slice(0, 3)
                        .join(", ")}
                      {subtitleTracks.length > 3 ? "…" : ""})
                    </span>
                  )}
                </span>
              </span>
              <span className="shrink-0 rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--text-secondary)]">
                {dict.fileInfoWindow.subtitleBadge.replace(
                  "{count}",
                  String(subtitleCount),
                )}
              </span>
            </label>
          )}

          {submitError && (
            <div className="rounded-md border border-[var(--status-danger)]/30 bg-[var(--status-danger-bg)] px-3 py-1.5 text-[11px] text-[var(--status-danger)]">
              {submitError}
            </div>
          )}
        </div>

        {/* Aligned Footer */}
        <footer className="mt-3 flex shrink-0 items-center justify-end gap-2 border-t border-[var(--border-hairline)] pt-3">
          <button
            type="button"
            disabled={submitting}
            onClick={() => void closeCurrentWindow()}
            className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)] disabled:opacity-40"
          >
            <X className="h-3.5 w-3.5" />
            {dict.fileInfoWindow.cancel}
          </button>

          <button
            type="button"
            disabled={!url.trim() || submitting}
            onClick={() => void handleSubmit(false)}
            className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-primary)] transition hover:bg-[var(--bg-surface-hover)] disabled:opacity-40"
          >
            <Clock className="h-3.5 w-3.5" />
            {dict.fileInfoWindow.downloadLater}
          </button>

          <button
            type="submit"
            disabled={!url.trim() || submitting}
            className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white transition hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
          >
            {submitting ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Play className="h-3.5 w-3.5 fill-current" />
            )}
            {dict.fileInfoWindow.startDownload}
          </button>
        </footer>
      </form>
    </div>
  );
}
