import { useEffect, useState } from "react";
import {
  Activity,
  CheckCircle2,
  FolderOpen,
  Gauge,
  Pause,
  Play,
  ShieldCheck,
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
import { SegmentStatusLabel, StatusBadge } from "./ui/StatusBadge";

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
  const speed = isActiveStatus(task.status) ? snap?.speed_bps ?? 0 : 0;
  const eta = isActiveStatus(task.status) ? snap?.eta_seconds ?? null : null;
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
                  : isActiveStatus(task.status)
                    ? "active"
                    : "pending",
          },
        ];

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
  const svgW = 460;
  const svgH = 74;
  const graphPoints = paddedHistory.map((v, i) => {
    const x = (i / Math.max(1, paddedHistory.length - 1)) * svgW;
    const y = svgH - (v / peakSpeed) * (svgH - 8) - 4;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  const linePath = `M ${graphPoints.join(" L ")}`;
  const areaPath = `${linePath} L ${svgW},${svgH} L 0,${svgH} Z`;

  return (
    <ModalShell
      title={`${dict.progressDialog.title} — ${task.filename}`}
      subtitle={task.url}
      icon={<Activity className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-3xl"
      onClose={() => openProgressDialog(null)}
      footer={
        <div className="flex w-full flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            {task.status === "completed" ? (
              <>
                <button
                  type="button"
                  onClick={() =>
                    openFile(joinPath(task.destination_dir, task.filename))
                  }
                  className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-emerald-500"
                >
                  <CheckCircle2 className="h-3.5 w-3.5" />
                  {dict.progressDialog.openFile}
                </button>
                <button
                  type="button"
                  onClick={() =>
                    openFolder(joinPath(task.destination_dir, task.filename))
                  }
                  className="inline-flex items-center gap-1.5 rounded-lg border border-slate-300 px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  {dict.progressDialog.openFolder}
                </button>
              </>
            ) : isActiveStatus(task.status) ? (
              <button
                type="button"
                onClick={() => pauseDownload(task.id)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-amber-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-amber-500"
              >
                <Pause className="h-3.5 w-3.5" />
                {dict.progressDialog.pause}
              </button>
            ) : (
              <button
                type="button"
                onClick={() => resumeDownload(task.id)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-sky-500"
              >
                <Play className="h-3.5 w-3.5" />
                {dict.progressDialog.resume}
              </button>
            )}

            {task.status !== "completed" && (
              <button
                type="button"
                onClick={() => cancelDownloads([task.id], false)}
                className="inline-flex items-center gap-1.5 rounded-lg border border-rose-500/30 px-3 py-1.5 text-xs font-medium text-rose-600 hover:bg-rose-50 dark:text-rose-400 dark:hover:bg-rose-950/40"
              >
                <XCircle className="h-3.5 w-3.5" />
                {dict.progressDialog.cancel}
              </button>
            )}
          </div>

          <button
            type="button"
            onClick={() => openProgressDialog(null)}
            className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
          >
            {dict.progressDialog.hideWindow}
          </button>
        </div>
      }
    >
      <div className="space-y-4">
        {/* Status & Capability Badges + Overall Bar */}
        <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3.5 dark:border-slate-800 dark:bg-slate-950/70">
          <div className="mb-2.5 flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <StatusBadge status={task.status} dict={dict} />
              <span
                className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-medium ${
                  task.resumable
                    ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300"
                    : "border-amber-500/30 bg-amber-500/10 text-amber-700 dark:text-amber-300"
                }`}
              >
                <ShieldCheck className="h-3 w-3" />
                {dict.progressDialog.resumeCapability}:{" "}
                {task.resumable ? dict.progressDialog.yes : dict.progressDialog.no}
              </span>
            </div>
            <span className="font-mono text-sm font-bold text-sky-600 dark:text-sky-400">
              {percent.toFixed(2)}%
            </span>
          </div>

          <div className="h-3 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800">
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

          {/* Key Stats Grid */}
          <div className="mt-3 grid grid-cols-2 gap-3 text-xs sm:grid-cols-4">
            <StatCard
              label={dict.progressDialog.downloaded}
              value={`${formatBytes(downloaded)} / ${formatBytes(total)}`}
            />
            <StatCard
              label={dict.progressDialog.transferRate}
              value={formatSpeed(speed)}
              accent
            />
            <StatCard
              label={dict.progressDialog.timeLeft}
              value={formatEta(eta)}
            />
            <StatCard
              label={dict.progressDialog.activeConnections}
              value={`${snap?.active_segments ?? (isActiveStatus(task.status) ? task.max_segments : 0)} / ${task.max_segments}`}
            />
          </div>
        </div>

        {/* Live Multi-Segment Byte-Range Bar */}
        <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3.5 dark:border-slate-800 dark:bg-slate-950/70">
          <div className="mb-2 flex items-center justify-between text-xs font-semibold text-slate-700 dark:text-slate-200">
            <span>{dict.progressDialog.segmentMap}</span>
            <span className="font-mono text-[11px] font-normal text-slate-400">
              {segments.length} segments
            </span>
          </div>

          {/* Positional visual bar across total_bytes */}
          <div className="relative h-6 w-full overflow-hidden rounded-lg border border-slate-200 bg-slate-200/70 dark:border-slate-800 dark:bg-slate-900">
            {total && total > 0 ? (
              segments.map((seg) => {
                const segEnd = seg.end_byte ?? total - 1;
                const segSpan = Math.max(1, segEnd - seg.start_byte + 1);
                const leftPct = (seg.start_byte / total) * 100;
                const widthPct = (segSpan / total) * 100;
                const fillPct = Math.min(100, (seg.downloaded_bytes / segSpan) * 100);

                return (
                  <div
                    key={seg.segment_id}
                    title={`#${seg.index + 1}: ${formatBytes(seg.start_byte)}..${formatBytes(segEnd)} (${fillPct.toFixed(1)}%)`}
                    style={{
                      left: `${leftPct}%`,
                      width: `${widthPct}%`,
                    }}
                    className="absolute inset-y-0 border-r border-slate-300/70 dark:border-slate-800"
                  >
                    <div
                      style={{ width: `${fillPct}%` }}
                      className={`h-full transition-all duration-150 ${
                        seg.status === "completed"
                          ? "bg-emerald-500/85"
                          : seg.status === "failed"
                            ? "bg-rose-500/80"
                            : seg.status === "paused"
                              ? "bg-amber-500/75"
                              : "bg-sky-500/90"
                      }`}
                    />
                  </div>
                );
              })
            ) : (
              <div
                className="h-full bg-sky-500/80 transition-all"
                style={{ width: `${percent}%` }}
              />
            )}
          </div>

          {/* Per-Segment Mini Table */}
          <div className="mt-2.5 max-h-36 overflow-y-auto rounded-lg border border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900">
            <table className="w-full text-left text-[11px]">
              <thead className="sticky top-0 bg-slate-100 text-[10px] font-semibold text-slate-500 uppercase dark:bg-slate-800 dark:text-slate-400">
                <tr>
                  <th className="px-2.5 py-1.5">{dict.progressDialog.segmentNum}</th>
                  <th className="px-2.5 py-1.5">{dict.progressDialog.range}</th>
                  <th className="px-2.5 py-1.5 text-right">
                    {dict.progressDialog.segDownloaded}
                  </th>
                  <th className="px-2.5 py-1.5">{dict.progressDialog.segStatus}</th>
                  <th className="px-2.5 py-1.5 text-right">
                    {dict.progressDialog.segSpeed}
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
                {segments.map((seg) => {
                  const segTotal =
                    seg.end_byte !== null
                      ? seg.end_byte - seg.start_byte + 1
                      : null;
                  return (
                    <tr key={seg.segment_id}>
                      <td className="px-2.5 py-1 font-mono text-slate-600 dark:text-slate-300">
                        #{seg.index + 1}
                      </td>
                      <td className="px-2.5 py-1 font-mono text-slate-500 dark:text-slate-400">
                        {formatBytes(seg.start_byte)} –{" "}
                        {seg.end_byte !== null ? formatBytes(seg.end_byte) : "∞"}
                      </td>
                      <td className="px-2.5 py-1 text-right font-mono text-slate-700 dark:text-slate-300">
                        {formatBytes(seg.downloaded_bytes)}
                        {segTotal ? ` / ${formatBytes(segTotal)}` : ""}
                      </td>
                      <td className="px-2.5 py-1">
                        <SegmentStatusLabel status={seg.status} dict={dict} />
                      </td>
                      <td className="px-2.5 py-1 text-right font-mono text-sky-600 dark:text-sky-400">
                        {seg.speed_bps > 0 ? formatSpeed(seg.speed_bps) : "—"}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </div>

        {/* Speed Graph + Speed Limiter & Post Action */}
        <div className="grid gap-3 md:grid-cols-3">
          <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-3 md:col-span-2 dark:border-slate-800 dark:bg-slate-950/70">
            <div className="mb-1.5 flex items-center justify-between text-xs">
              <span className="font-semibold text-slate-700 dark:text-slate-200">
                {dict.progressDialog.speedGraph}
              </span>
              <span className="font-mono text-[11px] text-slate-400">
                Peak: {formatSpeed(peakSpeed)}
              </span>
            </div>
            <svg
              viewBox={`0 0 ${svgW} ${svgH}`}
              className="h-20 w-full rounded-lg border border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900"
              preserveAspectRatio="none"
            >
              <path d={areaPath} fill="rgba(14, 165, 233, 0.2)" />
              <path
                d={linePath}
                fill="none"
                stroke="rgb(14, 165, 233)"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
          </div>

          <div className="flex flex-col justify-between gap-2.5 rounded-xl border border-slate-200 bg-slate-50/70 p-3 dark:border-slate-800 dark:bg-slate-950/70">
            <div>
              <label className="mb-1 flex items-center gap-1.5 text-[11px] font-semibold text-slate-700 dark:text-slate-300">
                <Gauge className="h-3.5 w-3.5 text-sky-500" />
                {dict.progressDialog.speedLimiter} (KB/s)
              </label>
              <div className="flex gap-1.5">
                <input
                  type="number"
                  min={0}
                  value={speedKbInput}
                  onChange={(e) => setSpeedKbInput(e.target.value)}
                  placeholder="∞"
                  className="w-full rounded-md border border-slate-300 bg-white px-2 py-1 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100"
                />
                <button
                  type="button"
                  onClick={handleApplyTaskSpeed}
                  className="rounded-md bg-sky-600 px-2.5 py-1 text-xs font-medium text-white hover:bg-sky-500"
                >
                  {dict.toolbar.apply}
                </button>
              </div>
            </div>

            <div>
              <label className="mb-1 block text-[11px] font-semibold text-slate-700 dark:text-slate-300">
                {dict.progressDialog.postAction}
              </label>
              <select
                value={postActionKind}
                onChange={(e) =>
                  setPostActionKind(e.target.value as PostAction["kind"])
                }
                className="w-full rounded-md border border-slate-300 bg-white px-2 py-1 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100"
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
    </ModalShell>
  );
}

function StatCard({
  label,
  value,
  accent,
}: {
  label: string;
  value: string;
  accent?: boolean;
}) {
  return (
    <div className="rounded-lg border border-slate-200/80 bg-white px-2.5 py-2 dark:border-slate-800 dark:bg-slate-900">
      <div className="text-[10px] text-slate-500 dark:text-slate-400">{label}</div>
      <div
        className={`mt-0.5 truncate font-mono text-xs font-semibold ${
          accent
            ? "text-sky-600 dark:text-sky-400"
            : "text-slate-800 dark:text-slate-100"
        }`}
      >
        {value}
      </div>
    </div>
  );
}
