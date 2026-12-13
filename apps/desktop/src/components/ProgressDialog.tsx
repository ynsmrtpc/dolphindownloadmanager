import { useEffect, useState } from "react";
import {
  Activity,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  FolderOpen,
  Gauge,
  Pause,
  Play,
  XCircle,
} from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type { PostAction, SegmentProgress } from "../types/ddm";
import {
  formatBytes,
  formatEta,
  formatSpeed,
  isActiveStatus,
  joinPath,
} from "../utils/format";
import { ModalShell } from "./ui/ModalShell";
import { SegmentStatusLabel } from "./ui/StatusBadge";

const EMPTY_SPEED_HISTORY: number[] = [];

export function ProgressDialog() {
  const taskId = useDdmStore((s) => s.progressDialogTaskId);
  const task = useDdmStore((s) =>
    taskId ? s.tasks.find((t) => t.id === taskId) ?? null : null,
  );
  const snap = useDdmStore((s) => (taskId ? s.progressByTask[taskId] : undefined));
  const speedHistory =
    useDdmStore((s) => (taskId ? s.taskSpeedHistory[taskId] : undefined)) ??
    EMPTY_SPEED_HISTORY;
  const lang = useDdmStore((s) => s.lang);

  const openProgressDialog = useDdmStore((s) => s.openProgressDialog);
  const pauseDownload = useDdmStore((s) => s.pauseDownload);
  const resumeDownload = useDdmStore((s) => s.resumeDownload);
  const cancelDownloads = useDdmStore((s) => s.cancelDownloads);
  const setTaskSpeedLimit = useDdmStore((s) => s.setTaskSpeedLimit);
  const openFile = useDdmStore((s) => s.openFile);
  const openFolder = useDdmStore((s) => s.openFolder);

  const dict = getDict(lang);

  const [detailsOpen, setDetailsOpen] = useState(false);
  const [speedKbInput, setSpeedKbInput] = useState("");
  const [postActionKind, setPostActionKind] = useState<PostAction["kind"]>("none");

  useEffect(() => {
    if (task) {
      setSpeedKbInput(
        task.speed_limit_bps ? String(Math.round(task.speed_limit_bps / 1024)) : "",
      );
      setPostActionKind(task.post_action?.kind ?? "none");
    }
  }, [task?.id, task?.speed_limit_bps]);

  if (!taskId || !task) return null;

  const total = snap?.total_bytes ?? task.total_bytes;
  const downloaded = snap?.downloaded_bytes ?? task.downloaded_bytes;
  const isActive = isActiveStatus(task.status);
  const speed = isActive ? snap?.speed_bps ?? 0 : 0;
  const eta = isActive ? snap?.eta_seconds ?? null : null;
  const percent =
    task.status === "completed"
      ? 100
      : snap?.percent !== undefined && snap?.percent !== null
        ? snap.percent
        : total && total > 0
          ? Math.min(100, (downloaded / total) * 100)
          : 0;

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

  const handleApplyTaskSpeed = async () => {
    const val = Number(speedKbInput.trim());
    if (!speedKbInput.trim() || Number.isNaN(val) || val <= 0) {
      await setTaskSpeedLimit(task.id, null);
    } else {
      await setTaskSpeedLimit(task.id, Math.round(val * 1024));
    }
  };

  // Speed SVG graph data
  const paddedHistory =
    speedHistory.length >= 60
      ? speedHistory.slice(-60)
      : [...new Array(60 - speedHistory.length).fill(0), ...speedHistory];
  const peakSpeed = Math.max(1024, ...paddedHistory);
  const svgW = 360;
  const svgH = 54;
  const graphPoints = paddedHistory.map((v, i) => {
    const x = (i / Math.max(1, paddedHistory.length - 1)) * svgW;
    const y = svgH - (v / peakSpeed) * (svgH - 6) - 3;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  const linePath = `M ${graphPoints.join(" L ")}`;
  const areaPath = `${linePath} L ${svgW},${svgH} L 0,${svgH} Z`;

  return (
    <ModalShell
      title={task.filename}
      subtitle={`${dict.status[task.status]} · ${percent.toFixed(1)}%`}
      icon={<Activity className="h-4 w-4" />}
      maxWidthClass="max-w-xl"
      onClose={() => openProgressDialog(null)}
      footer={
        <div className="flex w-full flex-wrap items-center justify-between gap-2">
          <button
            type="button"
            onClick={() => setDetailsOpen((v) => !v)}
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
                    openFolder(joinPath(task.destination_dir, task.filename))
                  }
                  className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--bg-surface-hover)]"
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  {dict.progressDialog.openFolder}
                </button>
                <button
                  type="button"
                  onClick={() =>
                    openFile(joinPath(task.destination_dir, task.filename))
                  }
                  className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)]"
                >
                  <CheckCircle2 className="h-3.5 w-3.5" />
                  {dict.progressDialog.openFile}
                </button>
              </>
            ) : isActive ? (
              <button
                type="button"
                onClick={() => pauseDownload(task.id)}
                className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--bg-surface-hover)]"
              >
                <Pause className="h-3.5 w-3.5" />
                {dict.progressDialog.pause}
              </button>
            ) : (
              <button
                type="button"
                onClick={() => resumeDownload(task.id)}
                className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)]"
              >
                <Play className="h-3.5 w-3.5 fill-current" />
                {dict.progressDialog.resume}
              </button>
            )}

            {task.status !== "completed" && (
              <button
                type="button"
                onClick={() => cancelDownloads([task.id], false)}
                className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--status-danger)] hover:bg-[var(--status-danger-bg)]"
              >
                <XCircle className="h-3.5 w-3.5" />
                {dict.progressDialog.cancel}
              </button>
            )}

            <button
              type="button"
              onClick={() => openProgressDialog(null)}
              className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
            >
              {dict.progressDialog.hideWindow}
            </button>
          </div>
        </div>
      }
    >
      <div className="space-y-3">
        {/* Unified Multi-Segment Bar */}
        <div className="relative h-2 w-full overflow-hidden rounded-full border border-[var(--border-hairline)] bg-[var(--bg-surface-hover)]">
          {total && total > 0 && task.status !== "completed" ? (
            segments.map((seg, idx) => {
              const segEnd = seg.end_byte ?? total - 1;
              const segSpan = Math.max(1, segEnd - seg.start_byte + 1);
              const leftPct = (seg.start_byte / total) * 100;
              const widthPct = (segSpan / total) * 100;
              const fillPct = Math.min(100, (seg.downloaded_bytes / segSpan) * 100);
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
                  style={{ left: `${leftPct}%`, width: `${widthPct}%` }}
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

        {/* 4-Column Tabular Telemetry Strip */}
        <div className="grid grid-cols-4 divide-x divide-[var(--border-hairline)] rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)]">
          <StatCell
            label={dict.progressDialog.downloaded}
            value={
              total
                ? `${formatBytes(downloaded)} / ${formatBytes(total)}`
                : formatBytes(downloaded)
            }
          />
          <StatCell
            label={dict.progressDialog.transferRate}
            value={formatSpeed(speed)}
            accent={speed > 0}
          />
          <StatCell
            label={dict.progressDialog.timeLeft}
            value={formatEta(eta)}
          />
          <StatCell
            label={dict.progressDialog.activeConnections}
            value={`${activeSegCount} / ${task.max_segments}`}
          />
        </div>

        {detailsOpen && (
          <div className="space-y-3 border-t border-[var(--border-hairline)] pt-3">
            <div className="max-h-32 overflow-y-auto rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)]">
              <table className="w-full text-left text-[11px]">
                <thead className="sticky top-0 border-b border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] text-[10px] font-medium text-[var(--text-muted)]">
                  <tr>
                    <th className="px-2.5 py-1">{dict.progressDialog.segmentNum}</th>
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

            <div className="grid gap-2.5 sm:grid-cols-12">
              <div className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-2.5 sm:col-span-6">
                <div className="mb-1 flex items-center justify-between text-[10px] text-[var(--text-muted)]">
                  <span>{dict.progressDialog.speedGraph}</span>
                  <span className="tabular-nums">{formatSpeed(peakSpeed)}</span>
                </div>
                <svg
                  viewBox={`0 0 ${svgW} ${svgH}`}
                  className="h-12 w-full rounded bg-[var(--bg-surface)]"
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

              <div className="flex flex-col justify-between gap-2 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-2.5 sm:col-span-6">
                <div>
                  <label className="mb-1 flex items-center gap-1 text-[10px] text-[var(--text-muted)]">
                    <Gauge className="h-3 w-3" />
                    <span>{dict.progressDialog.speedLimiter} (KB/s)</span>
                  </label>
                  <div className="flex gap-1.5">
                    <input
                      type="number"
                      min={0}
                      value={speedKbInput}
                      onChange={(e) => setSpeedKbInput(e.target.value)}
                      placeholder="∞"
                      className="ddm-input h-7 tabular-nums"
                    />
                    <button
                      type="button"
                      onClick={handleApplyTaskSpeed}
                      className="h-7 shrink-0 rounded-md bg-[var(--accent-solid)] px-2.5 text-[11px] font-medium text-white hover:bg-[var(--accent-solid-hover)]"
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
    </ModalShell>
  );
}

function StatCell({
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
