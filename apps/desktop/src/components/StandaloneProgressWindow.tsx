import { useEffect, useState } from "react";
import {
  AlertCircle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  File,
  FolderOpen,
  Gauge,
  Loader2,
  Pause,
  Play,
  RefreshCw,
  X,
} from "lucide-react";
import {
  closeCurrentWindow,
  ddmApi,
  resizeCurrentWindow,
  setCurrentWindowTitle,
} from "../api/tauri";
import { getDict } from "../i18n";
import type {
  DownloadTask,
  PostAction,
  SegmentProgress,
  TaskProgressSnapshot,
  UiLang,
} from "../types/ddm";
import {
  formatBytes,
  formatEta,
  formatSpeed,
  isActiveStatus,
  joinPath,
} from "../utils/format";
import { initWindowTheme } from "../utils/theme";
import { SegmentStatusLabel } from "./ui/StatusBadge";

function getSavedLang(): UiLang {
  if (typeof window === "undefined") return "tr";
  return window.localStorage.getItem("ddm_ui_lang") === "en" ? "en" : "tr";
}

function getHost(rawUrl: string): string {
  try {
    return new URL(rawUrl).hostname;
  } catch {
    return rawUrl;
  }
}

export function StandaloneProgressWindow({
  taskId,
  initialTask,
  initialDetailsOpen = false,
}: {
  taskId: string;
  initialTask?: DownloadTask | null;
  initialDetailsOpen?: boolean;
}) {
  const lang = getSavedLang();
  const dict = getDict(lang);

  const [loading, setLoading] = useState(initialTask === undefined);
  const [task, setTask] = useState<DownloadTask | null>(initialTask ?? null);
  const [snap, setSnap] = useState<TaskProgressSnapshot | undefined>(undefined);
  const [speedHistory, setSpeedHistory] = useState<number[]>([]);
  const [detailsOpen, setDetailsOpen] = useState(initialDetailsOpen);
  const [speedKbInput, setSpeedKbInput] = useState(
    initialTask?.speed_limit_bps
      ? String(Math.round(initialTask.speed_limit_bps / 1024))
      : "",
  );
  const [postActionKind, setPostActionKind] = useState<PostAction["kind"]>(
    initialTask?.post_action?.kind ?? "none",
  );
  const [refreshOpen, setRefreshOpen] = useState(false);
  const [refreshUrlInput, setRefreshUrlInput] = useState("");
  const [busyAction, setBusyAction] = useState(false);

  // Sync light/dark theme with Main Window
  useEffect(() => {
    return initWindowTheme();
  }, []);

  // Fetch task + subscribe to live ddm://event updates
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    async function init() {
      try {
        const fetched =
          initialTask !== undefined ? initialTask : await ddmApi.getDownload(taskId);
        if (disposed) return;
        setTask(fetched);
        if (fetched?.speed_limit_bps) {
          setSpeedKbInput(String(Math.round(fetched.speed_limit_bps / 1024)));
        }
        if (fetched?.post_action?.kind) {
          setPostActionKind(fetched.post_action.kind);
        }
        setLoading(false);
      } catch {
        if (!disposed) {
          setTask(null);
          setLoading(false);
        }
      }

      unlisten = await ddmApi.listenDownloadEvents((event) => {
        if (disposed) return;
        const applySnap = (s: TaskProgressSnapshot) => {
          setSnap(s);
          setSpeedHistory((prev) => [...prev.slice(-59), s.speed_bps]);
          setTask((prev) =>
            prev
              ? {
                  ...prev,
                  downloaded_bytes: s.downloaded_bytes,
                  total_bytes: s.total_bytes ?? prev.total_bytes,
                  status: s.status,
                }
              : prev,
          );
        };

        switch (event.type) {
          case "progress": {
            if (event.task_id === taskId) {
              const { type: _t, ...snapshot } = event;
              applySnap(snapshot);
            }
            break;
          }
          case "progress_batch": {
            const match = event.snapshots.find((s) => s.task_id === taskId);
            if (match) applySnap(match);
            break;
          }
          case "status_changed": {
            if (event.task_id === taskId) {
              setTask((prev) =>
                prev ? { ...prev, status: event.new_status } : prev,
              );
              setSnap((prev) =>
                prev
                  ? {
                      ...prev,
                      status: event.new_status,
                      speed_bps: isActiveStatus(event.new_status)
                        ? prev.speed_bps
                        : 0,
                    }
                  : prev,
              );
            }
            break;
          }
          case "task_completed": {
            if (event.task_id === taskId) {
              setTask((prev) =>
                prev
                  ? {
                      ...prev,
                      status: "completed",
                      downloaded_bytes: event.total_bytes,
                      total_bytes: prev.total_bytes ?? event.total_bytes,
                      completed_at: new Date().toISOString(),
                    }
                  : prev,
              );
              setSnap((prev) =>
                prev
                  ? {
                      ...prev,
                      status: "completed",
                      downloaded_bytes: event.total_bytes,
                      total_bytes: prev.total_bytes ?? event.total_bytes,
                      speed_bps: 0,
                      percent: 100,
                    }
                  : prev,
              );
            }
            break;
          }
          case "task_failed": {
            if (event.task_id === taskId) {
              setTask((prev) =>
                prev
                  ? {
                      ...prev,
                      status: "failed",
                      error_message: event.error,
                    }
                  : prev,
              );
              setSnap((prev) =>
                prev ? { ...prev, status: "failed", speed_bps: 0 } : prev,
              );
            }
            break;
          }
          case "task_removed": {
            if (event.task_id === taskId) {
              void closeCurrentWindow();
            }
            break;
          }
        }
      });

      if (disposed) {
        unlisten?.();
      }
    }

    void init();
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [taskId, initialTask]);

  const total = snap?.total_bytes ?? task?.total_bytes ?? null;
  const downloaded = snap?.downloaded_bytes ?? task?.downloaded_bytes ?? 0;
  const isActive = task ? isActiveStatus(task.status) : false;
  const speed = isActive ? snap?.speed_bps ?? 0 : 0;
  const eta = isActive ? snap?.eta_seconds ?? null : null;
  const percent =
    task?.status === "completed"
      ? 100
      : snap?.percent !== undefined && snap?.percent !== null
        ? snap.percent
        : total && total > 0
          ? Math.min(100, (downloaded / total) * 100)
          : 0;

  // Live OS Window Title updates
  useEffect(() => {
    if (!task) return;
    let nextTitle: string;
    if (task.status === "completed") {
      nextTitle = `${dict.progressWindow.completedPrefix} — ${task.filename}`;
    } else if (task.status === "failed") {
      nextTitle = `${dict.progressWindow.failedPrefix} — ${task.filename}`;
    } else if (task.status === "paused") {
      nextTitle = `${dict.progressWindow.pausedPrefix} (${Math.round(percent)}%) — ${task.filename} — Dolphin Download Manager`;
    } else if (total && total > 0) {
      nextTitle = `${Math.round(percent)}% — ${task.filename} — Dolphin Download Manager`;
    } else {
      nextTitle = `${task.filename} — Dolphin Download Manager`;
    }
    void setCurrentWindowTitle(nextTitle);
  }, [
    task?.filename,
    task?.status,
    percent,
    total,
    dict.progressWindow.completedPrefix,
    dict.progressWindow.failedPrefix,
    dict.progressWindow.pausedPrefix,
  ]);

  if (loading) {
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-[var(--bg-canvas)] text-[var(--text-primary)]">
        <Loader2 className="h-5 w-5 animate-spin text-[var(--accent-fg)]" />
        <p className="mt-2.5 text-xs text-[var(--text-muted)]">
          {dict.progressWindow.loading}
        </p>
      </div>
    );
  }

  if (!task) {
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-[var(--bg-canvas)] p-6 text-center text-[var(--text-primary)]">
        <AlertCircle className="h-7 w-7 text-[var(--text-muted)]" />
        <p className="mt-3 text-xs text-[var(--text-secondary)]">
          {dict.progressWindow.notFound}
        </p>
        <button
          type="button"
          onClick={() => void closeCurrentWindow()}
          className="mt-4 h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-4 text-xs font-medium text-[var(--text-primary)] transition hover:bg-[var(--bg-surface-hover)]"
        >
          {dict.progressWindow.close}
        </button>
      </div>
    );
  }

  const segments: SegmentProgress[] =
    snap?.segments && snap.segments.length > 0
      ? snap.segments
      : [
          {
            segment_id: `${task.id}-fallback`,
            index: 0,
            start_byte: 0,
            end_byte: total ? Math.max(0, total - 1) : null,
            downloaded_bytes: downloaded,
            speed_bps: speed,
            status:
              task.status === "completed"
                ? "completed"
                : task.status === "paused"
                  ? "paused"
                  : isActive
                    ? "active"
                    : "pending",
          },
        ];

  const activeSegCount =
    snap?.active_segments ?? (isActive ? task.max_segments : 0);

  const toggleDetails = () => {
    const next = !detailsOpen;
    setDetailsOpen(next);
    void resizeCurrentWindow(500, next ? 496 : 268);
  };

  const handleApplySpeed = async () => {
    const val = Number(speedKbInput.trim());
    const limitBps =
      !speedKbInput.trim() || Number.isNaN(val) || val <= 0
        ? null
        : Math.round(val * 1024);
    await ddmApi.setTaskSpeedLimit(task.id, limitBps);
    setTask((prev) => (prev ? { ...prev, speed_limit_bps: limitBps } : prev));
  };

  const handleRefreshUrlSubmit = async () => {
    const trimmed = refreshUrlInput.trim();
    if (!trimmed) return;
    setBusyAction(true);
    try {
      const updated = await ddmApi.refreshDownloadUrl(task.id, trimmed, null);
      setTask(updated);
      setRefreshOpen(false);
      setRefreshUrlInput("");
    } finally {
      setBusyAction(false);
    }
  };

  const handlePause = async () => {
    setBusyAction(true);
    try {
      await ddmApi.pauseDownload(task.id);
    } finally {
      setBusyAction(false);
    }
  };

  const handleResume = async () => {
    setBusyAction(true);
    try {
      await ddmApi.resumeDownload(task.id);
    } finally {
      setBusyAction(false);
    }
  };

  const handleCancel = async () => {
    setBusyAction(true);
    try {
      await ddmApi.cancelDownload(task.id, false);
      await closeCurrentWindow();
    } finally {
      setBusyAction(false);
    }
  };

  const statusDotClass =
    task.status === "completed"
      ? "bg-[var(--status-success)]"
      : task.status === "failed"
        ? "bg-[var(--status-danger)]"
        : task.status === "paused"
          ? "bg-[var(--status-warning)]"
          : isActive
            ? "bg-[var(--accent-solid)]"
            : "bg-[var(--text-faint)]";

  // Speed SVG graph data
  const paddedHistory =
    speedHistory.length >= 60
      ? speedHistory.slice(-60)
      : [...new Array(60 - speedHistory.length).fill(0), ...speedHistory];
  const peakSpeed = Math.max(1024, ...paddedHistory);
  const svgW = 320;
  const svgH = 48;
  const graphPoints = paddedHistory.map((v, i) => {
    const x = (i / Math.max(1, paddedHistory.length - 1)) * svgW;
    const y = svgH - (v / peakSpeed) * (svgH - 6) - 3;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  const linePath = `M ${graphPoints.join(" L ")}`;
  const areaPath = `${linePath} L ${svgW},${svgH} L 0,${svgH} Z`;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--bg-canvas)] text-[var(--text-primary)] select-none">
      {/* Compact Header */}
      <header className="flex items-center justify-between gap-3 border-b border-[var(--border-hairline)] bg-[var(--bg-sidebar)] px-4 py-3">
        <div className="flex min-w-0 items-center gap-2.5">
          <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] text-[var(--text-secondary)]">
            {task.status === "completed" ? (
              <CheckCircle2 className="h-4 w-4 text-[var(--status-success)]" />
            ) : (
              <File className="h-4 w-4" />
            )}
          </div>
          <div className="min-w-0">
            <h1 className="truncate text-[14px] font-semibold leading-tight text-[var(--text-primary)]">
              {task.filename}
            </h1>
            <p
              title={task.url}
              className="mt-0.5 truncate text-[11px] text-[var(--text-muted)]"
            >
              {getHost(task.url)} · {task.protocol.toUpperCase()}
            </p>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-3">
          <div className="inline-flex items-center gap-1.5 text-[11px] font-medium text-[var(--text-secondary)]">
            <span className={`h-1.5 w-1.5 rounded-full ${statusDotClass}`} />
            <span>{dict.status[task.status]}</span>
          </div>
          <span className="tabular-nums text-base font-semibold text-[var(--text-primary)]">
            {percent.toFixed(1)}%
          </span>
        </div>
      </header>

      {/* Main Content */}
      <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3.5">
        {/* Conditional Compact Error Banner */}
        {task.status === "failed" && task.error_message && (
          <div className="rounded-md border border-[var(--status-danger)]/25 bg-[var(--status-danger-bg)] px-3 py-2 text-[11px] text-[var(--status-danger)]">
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-center gap-1.5">
                <AlertCircle className="h-3.5 w-3.5 shrink-0" />
                <span className="truncate">{task.error_message}</span>
              </div>
              <button
                type="button"
                onClick={() => {
                  setRefreshUrlInput(task.url);
                  setRefreshOpen((v) => !v);
                }}
                className="inline-flex shrink-0 items-center gap-1 rounded border border-[var(--status-danger)]/35 bg-[var(--bg-surface)] px-2 py-0.5 text-[11px] font-medium text-[var(--status-danger)] transition hover:bg-[var(--bg-surface-hover)]"
              >
                <RefreshCw className="h-3 w-3" />
                {dict.progressWindow.refreshAddress}
              </button>
            </div>

            {refreshOpen && (
              <div className="mt-2 flex gap-1.5">
                <input
                  type="url"
                  value={refreshUrlInput}
                  onChange={(e) => setRefreshUrlInput(e.target.value)}
                  placeholder="https://..."
                  className="ddm-input h-7 font-mono text-[11px]"
                />
                <button
                  type="button"
                  disabled={busyAction || !refreshUrlInput.trim()}
                  onClick={() => void handleRefreshUrlSubmit()}
                  className="h-7 shrink-0 rounded-md bg-[var(--accent-solid)] px-2.5 text-[11px] font-medium text-white hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
                >
                  {dict.toolbar.apply}
                </button>
              </div>
            )}
          </div>
        )}

        {/* ONE Unified Multi-Segment Progress Bar */}
        <div>
          <div className="relative h-2 w-full overflow-hidden rounded-full border border-[var(--border-hairline)] bg-[var(--bg-surface-hover)]">
            {total && total > 0 && task.status !== "completed" ? (
              segments.map((seg, idx) => {
                const segEnd = seg.end_byte ?? total - 1;
                const segSpan = Math.max(1, segEnd - seg.start_byte + 1);
                const leftPct = (seg.start_byte / total) * 100;
                const widthPct = (segSpan / total) * 100;
                const fillPct = Math.min(
                  100,
                  (seg.downloaded_bytes / segSpan) * 100,
                );
                const fillColor =
                  task.status === "failed" || seg.status === "failed"
                    ? "bg-[var(--status-danger)]"
                    : task.status === "paused" || seg.status === "paused"
                      ? "bg-[var(--status-warning)]"
                      : idx % 2 === 0
                        ? "bg-[var(--accent-solid)]"
                        : "bg-[var(--accent-fg)]";

                return (
                  <div
                    key={seg.segment_id}
                    title={`#${seg.index + 1}: ${formatBytes(seg.start_byte)}..${formatBytes(segEnd)} (${fillPct.toFixed(1)}%)`}
                    style={{
                      left: `${leftPct}%`,
                      width: `${widthPct}%`,
                    }}
                    className="absolute inset-y-0 border-r border-[var(--bg-canvas)] last:border-r-0"
                  >
                    <div
                      style={{ width: `${fillPct}%` }}
                      className={`h-full transition-all duration-150 ${fillColor}`}
                    />
                  </div>
                );
              })
            ) : (
              <div
                style={{ width: `${Math.max(0, Math.min(100, percent))}%` }}
                className={`h-full transition-all duration-150 ${
                  task.status === "completed"
                    ? "bg-[var(--status-success)]"
                    : task.status === "failed"
                      ? "bg-[var(--status-danger)]"
                      : task.status === "paused"
                        ? "bg-[var(--status-warning)]"
                        : "bg-[var(--accent-solid)]"
                }`}
              />
            )}
          </div>
        </div>

        {/* Clean 4-Column Tabular Telemetry Strip */}
        <div className="grid grid-cols-4 divide-x divide-[var(--border-hairline)] rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)]">
          <TelemetryCell
            label={dict.progressDialog.downloaded}
            value={
              total
                ? `${formatBytes(downloaded)} / ${formatBytes(total)}`
                : formatBytes(downloaded)
            }
          />
          <TelemetryCell
            label={dict.progressDialog.transferRate}
            value={formatSpeed(speed)}
            accent={speed > 0}
          />
          <TelemetryCell
            label={dict.progressDialog.timeLeft}
            value={formatEta(eta)}
          />
          <TelemetryCell
            label={dict.progressDialog.activeConnections}
            value={`${activeSegCount} / ${task.max_segments}`}
          />
        </div>

        {/* Expanded Details Drawer (ONLY when detailsOpen === true) */}
        {detailsOpen && (
          <div className="space-y-2.5 border-t border-[var(--border-hairline)] pt-2.5">
            {/* Per-connection compact table */}
            <div className="max-h-[120px] overflow-y-auto rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)]">
              <table className="w-full text-left text-[11px]">
                <thead className="sticky top-0 border-b border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] text-[10px] font-medium text-[var(--text-muted)]">
                  <tr>
                    <th className="px-2.5 py-1">{dict.progressWindow.connNum}</th>
                    <th className="px-2.5 py-1">{dict.progressDialog.range}</th>
                    <th className="px-2.5 py-1 text-right">
                      {dict.progressDialog.segDownloaded}
                    </th>
                    <th className="px-2.5 py-1">{dict.progressDialog.segStatus}</th>
                    <th className="px-2.5 py-1 text-right">
                      {dict.progressDialog.segSpeed}
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border-hairline)]">
                  {segments.map((seg) => {
                    const segTotal =
                      seg.end_byte !== null
                        ? seg.end_byte - seg.start_byte + 1
                        : null;
                    return (
                      <tr key={seg.segment_id}>
                        <td className="px-2.5 py-1 tabular-nums text-[var(--text-secondary)]">
                          #{seg.index + 1}
                        </td>
                        <td className="px-2.5 py-1 font-mono text-[10px] text-[var(--text-muted)]">
                          {formatBytes(seg.start_byte)} –{" "}
                          {seg.end_byte !== null ? formatBytes(seg.end_byte) : "∞"}
                        </td>
                        <td className="px-2.5 py-1 text-right tabular-nums text-[var(--text-primary)]">
                          {formatBytes(seg.downloaded_bytes)}
                          {segTotal ? ` / ${formatBytes(segTotal)}` : ""}
                        </td>
                        <td className="px-2.5 py-1">
                          <SegmentStatusLabel status={seg.status} dict={dict} />
                        </td>
                        <td className="px-2.5 py-1 text-right tabular-nums text-[var(--accent-fg)]">
                          {seg.speed_bps > 0 ? formatSpeed(seg.speed_bps) : "—"}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>

            {/* Minimal Speed Sparkline + Speed Limiter & Post-Action */}
            <div className="grid grid-cols-12 gap-2.5">
              <div className="col-span-5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-2">
                <div className="mb-1 flex items-center justify-between text-[10px] text-[var(--text-muted)]">
                  <span>{dict.progressDialog.speedGraph}</span>
                  <span className="tabular-nums">{formatSpeed(peakSpeed)}</span>
                </div>
                <svg
                  viewBox={`0 0 ${svgW} ${svgH}`}
                  className="h-11 w-full rounded bg-[var(--bg-surface)]"
                  preserveAspectRatio="none"
                >
                  <path d={areaPath} fill="var(--accent-subtle)" />
                  <path
                    d={linePath}
                    fill="none"
                    stroke="var(--accent-fg)"
                    strokeWidth="1.5"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                </svg>
              </div>

              <div className="col-span-7 grid grid-cols-2 gap-2 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-2">
                <div>
                  <label className="mb-1 flex items-center gap-1 text-[10px] text-[var(--text-muted)]">
                    <Gauge className="h-3 w-3" />
                    <span>{dict.progressDialog.speedLimiter} (KB/s)</span>
                  </label>
                  <div className="flex gap-1">
                    <input
                      type="number"
                      min={0}
                      value={speedKbInput}
                      onChange={(e) => setSpeedKbInput(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void handleApplySpeed();
                      }}
                      placeholder="∞"
                      className="ddm-input h-7 tabular-nums"
                    />
                    <button
                      type="button"
                      onClick={() => void handleApplySpeed()}
                      className="h-7 shrink-0 rounded-md bg-[var(--accent-solid)] px-2 text-[11px] font-medium text-white hover:bg-[var(--accent-solid-hover)]"
                    >
                      {dict.toolbar.apply}
                    </button>
                  </div>
                </div>

                <div>
                  <label className="mb-1 block text-[10px] text-[var(--text-muted)]">
                    {dict.progressDialog.postAction}
                  </label>
                  <select
                    value={postActionKind}
                    onChange={(e) =>
                      setPostActionKind(e.target.value as PostAction["kind"])
                    }
                    className="ddm-input h-7"
                  >
                    <option value="none">{dict.postActions.none}</option>
                    <option value="open_file">{dict.postActions.open_file}</option>
                    <option value="open_folder">{dict.postActions.open_folder}</option>
                    <option value="shutdown_system">
                      {dict.postActions.shutdown_system}
                    </option>
                    <option value="sleep_system">{dict.postActions.sleep_system}</option>
                    <option value="exit_app">{dict.postActions.exit_app}</option>
                  </select>
                </div>
              </div>
            </div>
          </div>
        )}
      </div>

      {/* Footer */}
      <footer className="flex shrink-0 items-center justify-between gap-2 border-t border-[var(--border-hairline)] bg-[var(--bg-sidebar)] px-4 py-2.5">
        <button
          type="button"
          onClick={toggleDetails}
          aria-expanded={detailsOpen}
          className="inline-flex h-8 items-center gap-1 rounded-md px-2 text-xs font-medium text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
        >
          <span>{dict.progressDialog.details}</span>
          {detailsOpen ? (
            <ChevronUp className="h-3.5 w-3.5" />
          ) : (
            <ChevronDown className="h-3.5 w-3.5" />
          )}
        </button>

        <div className="flex items-center gap-2">
          {task.status === "completed" ? (
            <>
              <button
                type="button"
                onClick={() =>
                  void ddmApi.openFolder(joinPath(task.destination_dir, task.filename))
                }
                className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-primary)] transition hover:bg-[var(--bg-surface-hover)]"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                {dict.progressDialog.openFolder}
              </button>
              <button
                type="button"
                onClick={() =>
                  void ddmApi.openFile(joinPath(task.destination_dir, task.filename))
                }
                className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white transition hover:bg-[var(--accent-solid-hover)]"
              >
                <CheckCircle2 className="h-3.5 w-3.5" />
                {dict.progressDialog.openFile}
              </button>
              <button
                type="button"
                onClick={() => void closeCurrentWindow()}
                className="inline-flex h-8 items-center gap-1 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
              >
                <X className="h-3.5 w-3.5" />
                {dict.progressWindow.close}
              </button>
            </>
          ) : (
            <>
              {isActive ? (
                <button
                  type="button"
                  disabled={busyAction}
                  onClick={() => void handlePause()}
                  className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-primary)] transition hover:bg-[var(--bg-surface-hover)] disabled:opacity-40"
                >
                  <Pause className="h-3.5 w-3.5" />
                  {dict.progressDialog.pause}
                </button>
              ) : (
                <button
                  type="button"
                  disabled={busyAction}
                  onClick={() => void handleResume()}
                  className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3 text-xs font-medium text-white transition hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
                >
                  <Play className="h-3.5 w-3.5 fill-current" />
                  {dict.progressDialog.resume}
                </button>
              )}
              <button
                type="button"
                disabled={busyAction}
                onClick={() => void handleCancel()}
                className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--status-danger)] transition hover:bg-[var(--status-danger-bg)] disabled:opacity-40"
              >
                {dict.progressDialog.cancel}
              </button>
              <button
                type="button"
                onClick={() => void closeCurrentWindow()}
                className="inline-flex h-8 items-center gap-1 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
              >
                {dict.progressDialog.hideWindow}
              </button>
            </>
          )}
        </div>
      </footer>
    </div>
  );
}

function TelemetryCell({
  label,
  value,
  accent,
}: {
  label: string;
  value: string;
  accent?: boolean;
}) {
  return (
    <div className="px-2.5 py-2">
      <div className="truncate text-[10px] text-[var(--text-muted)]">{label}</div>
      <div
        className={`mt-0.5 truncate tabular-nums text-xs font-semibold ${
          accent ? "text-[var(--accent-fg)]" : "text-[var(--text-primary)]"
        }`}
      >
        {value}
      </div>
    </div>
  );
}
