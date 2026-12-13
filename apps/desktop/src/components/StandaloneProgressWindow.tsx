import { useEffect, useState } from "react";
import {
  Activity,
  AlertCircle,
  CheckCircle2,
  FolderOpen,
  Gauge,
  Loader2,
  Pause,
  Play,
  ShieldCheck,
  X,
  XCircle,
} from "lucide-react";
import {
  closeCurrentWindow,
  ddmApi,
  setCurrentWindowTitle,
} from "../api/tauri";
import { getDict } from "../i18n";
import type {
  DownloadTask,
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
import { SegmentStatusLabel, StatusBadge } from "./ui/StatusBadge";

const SEGMENT_COLORS = [
  "bg-sky-500",
  "bg-cyan-400",
  "bg-indigo-500",
  "bg-teal-400",
  "bg-blue-500",
  "bg-violet-500",
  "bg-sky-400",
  "bg-cyan-500",
];

function getSavedLang(): UiLang {
  if (typeof window === "undefined") return "tr";
  return window.localStorage.getItem("ddm_ui_lang") === "en" ? "en" : "tr";
}

export function StandaloneProgressWindow({
  taskId,
  initialTask,
}: {
  taskId: string;
  initialTask?: DownloadTask | null;
}) {
  const lang = getSavedLang();
  const dict = getDict(lang);

  const [loading, setLoading] = useState(initialTask === undefined);
  const [task, setTask] = useState<DownloadTask | null>(initialTask ?? null);
  const [snap, setSnap] = useState<TaskProgressSnapshot | undefined>(undefined);
  const [speedHistory, setSpeedHistory] = useState<number[]>([]);
  const [speedKbInput, setSpeedKbInput] = useState(
    initialTask?.speed_limit_bps
      ? String(Math.round(initialTask.speed_limit_bps / 1024))
      : "",
  );
  const [busyAction, setBusyAction] = useState(false);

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
  const speed = task && isActiveStatus(task.status) ? snap?.speed_bps ?? 0 : 0;
  const eta = task && isActiveStatus(task.status) ? snap?.eta_seconds ?? null : null;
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
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-[#0b1120] text-slate-200">
        <Loader2 className="h-6 w-6 animate-spin text-sky-400" />
        <p className="mt-2.5 text-xs text-slate-400">{dict.progressWindow.loading}</p>
      </div>
    );
  }

  if (!task) {
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-[#0b1120] p-6 text-center text-slate-200">
        <AlertCircle className="h-8 w-8 text-slate-500" />
        <p className="mt-3 text-xs text-slate-300">{dict.progressWindow.notFound}</p>
        <button
          type="button"
          onClick={() => void closeCurrentWindow()}
          className="mt-4 rounded-lg border border-slate-700 bg-slate-800 px-4 py-1.5 text-xs font-medium text-slate-200 hover:bg-slate-700"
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
                  : isActiveStatus(task.status)
                    ? "active"
                    : "pending",
          },
        ];

  const handleApplySpeed = async () => {
    const val = Number(speedKbInput.trim());
    const limitBps =
      !speedKbInput.trim() || Number.isNaN(val) || val <= 0
        ? null
        : Math.round(val * 1024);
    await ddmApi.setTaskSpeedLimit(task.id, limitBps);
    setTask((prev) => (prev ? { ...prev, speed_limit_bps: limitBps } : prev));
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

  // Speed SVG graph data
  const paddedHistory =
    speedHistory.length >= 60
      ? speedHistory.slice(-60)
      : [...new Array(60 - speedHistory.length).fill(0), ...speedHistory];
  const peakSpeed = Math.max(1024, ...paddedHistory);
  const svgW = 420;
  const svgH = 62;
  const graphPoints = paddedHistory.map((v, i) => {
    const x = (i / Math.max(1, paddedHistory.length - 1)) * svgW;
    const y = svgH - (v / peakSpeed) * (svgH - 8) - 4;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  const linePath = `M ${graphPoints.join(" L ")}`;
  const areaPath = `${linePath} L ${svgW},${svgH} L 0,${svgH} Z`;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[#0b1120] text-slate-100 select-none">
      {/* Header */}
      <header className="flex items-center justify-between gap-3 border-b border-slate-800 bg-slate-900/90 px-4 py-2.5">
        <div className="flex min-w-0 items-center gap-2.5">
          <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-sky-500/15 text-sky-400">
            <Activity className="h-4 w-4" />
          </div>
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <h1 className="truncate text-xs font-semibold text-slate-100">
                {task.filename}
              </h1>
              <span className="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 text-[9px] font-bold tracking-wider text-slate-300 uppercase">
                {task.protocol}
              </span>
            </div>
            <p
              title={task.url}
              className="truncate font-mono text-[10px] text-slate-400"
            >
              {task.url}
            </p>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <StatusBadge status={task.status} dict={dict} />
          <span className="font-mono text-xs font-bold text-sky-400">
            {percent.toFixed(1)}%
          </span>
        </div>
      </header>

      {/* Main Content */}
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-3.5">
        {task.status === "failed" && task.error_message && (
          <div className="flex items-start gap-2 rounded-lg border border-rose-500/40 bg-rose-950/40 px-3 py-2 text-[11px] text-rose-200">
            <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
            <span className="break-all">{task.error_message}</span>
          </div>
        )}

        {/* Overall Progress + IDM Info Stats */}
        <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-3">
          <div className="h-2.5 w-full overflow-hidden rounded-full bg-slate-800">
            <div
              className={`h-full rounded-full transition-all duration-150 ${
                task.status === "completed"
                  ? "bg-emerald-500"
                  : task.status === "failed"
                    ? "bg-rose-500"
                    : "bg-gradient-to-r from-sky-500 via-cyan-400 to-sky-400"
              }`}
              style={{ width: `${Math.max(0, Math.min(100, percent))}%` }}
            />
          </div>

          <div className="mt-2.5 grid grid-cols-3 gap-2 text-[11px] sm:grid-cols-5">
            <InfoCell
              label={dict.progressWindow.fileSizeLabel}
              value={formatBytes(total)}
            />
            <InfoCell
              label={dict.progressWindow.downloadedLabel}
              value={formatBytes(downloaded)}
            />
            <InfoCell
              label={dict.progressWindow.transferRateLabel}
              value={formatSpeed(speed)}
              accent
            />
            <InfoCell
              label={dict.progressWindow.timeLeftLabel}
              value={formatEta(eta)}
            />
            <InfoCell
              label={dict.progressWindow.resumeCapabilityLabel}
              value={
                task.resumable ? dict.progressDialog.yes : dict.progressDialog.no
              }
              icon={<ShieldCheck className="h-3 w-3 text-emerald-400" />}
            />
          </div>
        </div>

        {/* Live Multi-Segment Colored Bar + Connections Table */}
        <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-3">
          <div className="mb-2 flex items-center justify-between text-[11px]">
            <span className="font-semibold text-slate-200">
              {dict.progressDialog.segmentMap}
            </span>
            <span className="font-mono text-[10px] text-slate-400">
              {snap?.active_segments ??
                (isActiveStatus(task.status) ? task.max_segments : 0)}{" "}
              / {task.max_segments}
            </span>
          </div>

          {/* Colored Segment Map */}
          <div className="relative h-5 w-full overflow-hidden rounded-md border border-slate-800 bg-slate-950">
            {total && total > 0 ? (
              segments.map((seg) => {
                const segEnd = seg.end_byte ?? total - 1;
                const segSpan = Math.max(1, segEnd - seg.start_byte + 1);
                const leftPct = (seg.start_byte / total) * 100;
                const widthPct = (segSpan / total) * 100;
                const fillPct = Math.min(
                  100,
                  (seg.downloaded_bytes / segSpan) * 100,
                );
                const activeColor =
                  SEGMENT_COLORS[seg.index % SEGMENT_COLORS.length];

                return (
                  <div
                    key={seg.segment_id}
                    title={`#${seg.index + 1}: ${formatBytes(seg.start_byte)}..${formatBytes(segEnd)} (${fillPct.toFixed(1)}%)`}
                    style={{
                      left: `${leftPct}%`,
                      width: `${widthPct}%`,
                    }}
                    className="absolute inset-y-0 border-r border-slate-900"
                  >
                    <div
                      style={{ width: `${fillPct}%` }}
                      className={`h-full transition-all duration-150 ${
                        seg.status === "completed"
                          ? "bg-emerald-500/90"
                          : seg.status === "failed"
                            ? "bg-rose-500/85"
                            : seg.status === "paused"
                              ? "bg-amber-500/80"
                              : activeColor
                      }`}
                    />
                  </div>
                );
              })
            ) : (
              <div
                className="h-full bg-sky-500/85 transition-all"
                style={{ width: `${percent}%` }}
              />
            )}
          </div>

          {/* Per-connection table */}
          <div className="mt-2 max-h-28 overflow-y-auto rounded-lg border border-slate-800 bg-slate-950">
            <table className="w-full text-left text-[11px]">
              <thead className="sticky top-0 bg-slate-800/90 text-[10px] font-semibold text-slate-400 uppercase">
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
              <tbody className="divide-y divide-slate-800/70">
                {segments.map((seg) => {
                  const segTotal =
                    seg.end_byte !== null
                      ? seg.end_byte - seg.start_byte + 1
                      : null;
                  return (
                    <tr key={seg.segment_id}>
                      <td className="px-2.5 py-1 font-mono text-slate-300">
                        #{seg.index + 1}
                      </td>
                      <td className="px-2.5 py-1 font-mono text-slate-400">
                        {formatBytes(seg.start_byte)} –{" "}
                        {seg.end_byte !== null ? formatBytes(seg.end_byte) : "∞"}
                      </td>
                      <td className="px-2.5 py-1 text-right font-mono text-slate-200">
                        {formatBytes(seg.downloaded_bytes)}
                        {segTotal ? ` / ${formatBytes(segTotal)}` : ""}
                      </td>
                      <td className="px-2.5 py-1">
                        <SegmentStatusLabel status={seg.status} dict={dict} />
                      </td>
                      <td className="px-2.5 py-1 text-right font-mono text-sky-400">
                        {seg.speed_bps > 0 ? formatSpeed(seg.speed_bps) : "—"}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>

        {/* Speed Graph + Inline Speed Limiter */}
        <div className="grid grid-cols-3 gap-2.5">
          <div className="col-span-2 rounded-xl border border-slate-800 bg-slate-900/70 p-2.5">
            <div className="mb-1 flex items-center justify-between text-[11px]">
              <span className="font-semibold text-slate-200">
                {dict.progressDialog.speedGraph}
              </span>
              <span className="font-mono text-[10px] text-slate-400">
                Peak: {formatSpeed(peakSpeed)}
              </span>
            </div>
            <svg
              viewBox={`0 0 ${svgW} ${svgH}`}
              className="h-14 w-full rounded-lg border border-slate-800 bg-slate-950"
              preserveAspectRatio="none"
            >
              <path d={areaPath} fill="rgba(14, 165, 233, 0.22)" />
              <path
                d={linePath}
                fill="none"
                stroke="rgb(56, 189, 248)"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
          </div>

          <div className="flex flex-col justify-center rounded-xl border border-slate-800 bg-slate-900/70 p-2.5">
            <label className="mb-1.5 flex items-center gap-1.5 text-[11px] font-semibold text-slate-300">
              <Gauge className="h-3.5 w-3.5 text-sky-400" />
              {dict.progressDialog.speedLimiter} (KB/s)
            </label>
            <div className="flex gap-1.5">
              <input
                type="number"
                min={0}
                value={speedKbInput}
                onChange={(e) => setSpeedKbInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void handleApplySpeed();
                }}
                placeholder="∞"
                className="w-full rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100 outline-none focus:border-sky-500"
              />
              <button
                type="button"
                onClick={() => void handleApplySpeed()}
                className="rounded-md bg-sky-600 px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-sky-500"
              >
                {dict.toolbar.apply}
              </button>
            </div>
          </div>
        </div>
      </div>

      {/* Footer Actions */}
      <footer className="flex items-center justify-between gap-2 border-t border-slate-800 bg-slate-900/90 px-4 py-2.5">
        <div className="flex items-center gap-2">
          {task.status === "completed" ? (
            <>
              <button
                type="button"
                onClick={() =>
                  void ddmApi.openFile(joinPath(task.destination_dir, task.filename))
                }
                className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-emerald-500"
              >
                <CheckCircle2 className="h-3.5 w-3.5" />
                {dict.progressDialog.openFile}
              </button>
              <button
                type="button"
                onClick={() =>
                  void ddmApi.openFolder(joinPath(task.destination_dir, task.filename))
                }
                className="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 bg-slate-800 px-3 py-1.5 text-xs font-medium text-slate-200 hover:bg-slate-700"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                {dict.progressDialog.openFolder}
              </button>
            </>
          ) : (
            <>
              {isActiveStatus(task.status) ? (
                <button
                  type="button"
                  disabled={busyAction}
                  onClick={() => void handlePause()}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-amber-600 px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-amber-500 disabled:opacity-40"
                >
                  <Pause className="h-3.5 w-3.5" />
                  {dict.progressDialog.pause}
                </button>
              ) : (
                <button
                  type="button"
                  disabled={busyAction}
                  onClick={() => void handleResume()}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-3.5 py-1.5 text-xs font-semibold text-white hover:bg-sky-500 disabled:opacity-40"
                >
                  <Play className="h-3.5 w-3.5 fill-current" />
                  {dict.progressDialog.resume}
                </button>
              )}
              <button
                type="button"
                disabled={busyAction}
                onClick={() => void handleCancel()}
                className="inline-flex items-center gap-1.5 rounded-lg border border-rose-500/35 px-3 py-1.5 text-xs font-medium text-rose-400 hover:bg-rose-950/40 disabled:opacity-40"
              >
                <XCircle className="h-3.5 w-3.5" />
                {dict.progressDialog.cancel}
              </button>
            </>
          )}
        </div>

        <button
          type="button"
          onClick={() => void closeCurrentWindow()}
          className="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-3.5 py-1.5 text-xs font-medium text-slate-300 hover:bg-slate-800"
        >
          <X className="h-3.5 w-3.5" />
          {task.status === "completed"
            ? dict.progressWindow.close
            : dict.progressDialog.hideWindow}
        </button>
      </footer>
    </div>
  );
}

function InfoCell({
  label,
  value,
  accent,
  icon,
}: {
  label: string;
  value: string;
  accent?: boolean;
  icon?: React.ReactNode;
}) {
  return (
    <div className="rounded-lg border border-slate-800 bg-slate-950/90 px-2.5 py-1.5">
      <div className="flex items-center gap-1 text-[10px] text-slate-400">
        {icon}
        <span className="truncate">{label}</span>
      </div>
      <div
        className={`mt-0.5 truncate font-mono text-xs font-semibold ${
          accent ? "text-sky-400" : "text-slate-100"
        }`}
      >
        {value}
      </div>
    </div>
  );
}
