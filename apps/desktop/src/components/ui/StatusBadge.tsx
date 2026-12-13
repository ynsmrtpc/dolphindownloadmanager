import type { TranslationDict } from "../../i18n";
import type { DownloadStatus, SegmentStatus } from "../../types/ddm";

const STATUS_DOTS: Record<DownloadStatus, string> = {
  pending: "bg-[var(--text-faint)]",
  queued: "bg-[var(--text-faint)]",
  connecting: "bg-[var(--accent-solid)]",
  downloading: "bg-[var(--accent-solid)]",
  paused: "bg-[var(--status-warning)]",
  merging: "bg-[var(--accent-fg)]",
  verifying: "bg-[var(--accent-fg)]",
  completed: "bg-[var(--status-success)]",
  failed: "bg-[var(--status-danger)]",
  cancelled: "bg-[var(--text-faint)]",
};

const STATUS_TEXT: Record<DownloadStatus, string> = {
  pending: "text-[var(--text-muted)]",
  queued: "text-[var(--text-secondary)]",
  connecting: "text-[var(--accent-fg)]",
  downloading: "text-[var(--accent-fg)]",
  paused: "text-[var(--status-warning)]",
  merging: "text-[var(--accent-fg)]",
  verifying: "text-[var(--accent-fg)]",
  completed: "text-[var(--status-success)]",
  failed: "text-[var(--status-danger)]",
  cancelled: "text-[var(--text-muted)]",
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
      className={`inline-flex items-center gap-1.5 text-[11px] font-medium leading-tight ${STATUS_TEXT[status]}`}
    >
      <span className={`h-1.5 w-1.5 rounded-full ${STATUS_DOTS[status]}`} />
      <span>{dict.status[status]}</span>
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
  pending: "text-[var(--text-muted)]",
  active: "text-[var(--accent-fg)] font-medium",
  paused: "text-[var(--status-warning)]",
  completed: "text-[var(--status-success)]",
  failed: "text-[var(--status-danger)]",
};

export function SegmentStatusLabel({
  status,
  dict,
}: {
  status: SegmentStatus;
  dict: TranslationDict;
}) {
  return <span className={`text-[11px] ${SEG_STYLES[status]}`}>{dict.status[SEG_LABELS[status]]}</span>;
}
