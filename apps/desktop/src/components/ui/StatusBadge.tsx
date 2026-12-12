import type { TranslationDict } from "../../i18n";
import type { DownloadStatus, SegmentStatus } from "../../types/ddm";

const STATUS_STYLES: Record<DownloadStatus, string> = {
  pending:
    "bg-slate-100 text-slate-600 border-slate-200 dark:bg-slate-800 dark:text-slate-300 dark:border-slate-700",
  queued:
    "bg-indigo-50 text-indigo-700 border-indigo-200 dark:bg-indigo-950/60 dark:text-indigo-300 dark:border-indigo-800/60",
  connecting:
    "bg-sky-50 text-sky-700 border-sky-200 dark:bg-sky-950/60 dark:text-sky-300 dark:border-sky-800/60",
  downloading:
    "bg-sky-500/15 text-sky-600 border-sky-500/30 dark:bg-sky-500/20 dark:text-sky-300 dark:border-sky-500/40",
  paused:
    "bg-amber-50 text-amber-700 border-amber-200 dark:bg-amber-950/50 dark:text-amber-300 dark:border-amber-800/50",
  merging:
    "bg-cyan-50 text-cyan-700 border-cyan-200 dark:bg-cyan-950/50 dark:text-cyan-300 dark:border-cyan-800/50",
  verifying:
    "bg-violet-50 text-violet-700 border-violet-200 dark:bg-violet-950/50 dark:text-violet-300 dark:border-violet-800/50",
  completed:
    "bg-emerald-50 text-emerald-700 border-emerald-200 dark:bg-emerald-950/50 dark:text-emerald-300 dark:border-emerald-800/50",
  failed:
    "bg-rose-50 text-rose-700 border-rose-200 dark:bg-rose-950/50 dark:text-rose-300 dark:border-rose-800/50",
  cancelled:
    "bg-zinc-100 text-zinc-500 border-zinc-200 dark:bg-zinc-800 dark:text-zinc-400 dark:border-zinc-700",
};

export function StatusBadge({
  status,
  dict,
}: {
  status: DownloadStatus;
  dict: TranslationDict;
}) {
  return (
    <span
      className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-medium leading-tight ${STATUS_STYLES[status]}`}
    >
      {status === "downloading" && (
        <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-sky-400" />
      )}
      {dict.status[status]}
    </span>
  );
}

const SEG_LABELS: Record<SegmentStatus, keyof TranslationDict["status"]> = {
  pending: "segPending",
  active: "segActive",
  paused: "segPaused",
  completed: "segCompleted",
  failed: "segFailed",
};

const SEG_STYLES: Record<SegmentStatus, string> = {
  pending: "text-slate-400",
  active: "text-sky-500 dark:text-sky-400 font-medium",
  paused: "text-amber-500 dark:text-amber-400",
  completed: "text-emerald-500 dark:text-emerald-400",
  failed: "text-rose-500 dark:text-rose-400",
};

export function SegmentStatusLabel({
  status,
  dict,
}: {
  status: SegmentStatus;
  dict: TranslationDict;
}) {
  return <span className={`text-xs ${SEG_STYLES[status]}`}>{dict.status[SEG_LABELS[status]]}</span>;
}
