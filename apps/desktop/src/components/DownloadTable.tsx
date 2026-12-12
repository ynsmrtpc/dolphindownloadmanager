import { memo, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  Archive,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  Copy,
  File,
  FileCode2,
  FileText,
  Film,
  FolderOpen,
  Gauge,
  Link2,
  Music,
  Package,
  Pause,
  Play,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { getDict, interpolate } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type { Category, DownloadTask, SortField } from "../types/ddm";
import {
  formatBytes,
  formatDate,
  formatEta,
  formatSpeed,
  getExtension,
  isActiveStatus,
  isCompletedStatus,
  isUnfinishedStatus,
  joinPath,
} from "../utils/format";
import { StatusBadge } from "./ui/StatusBadge";

function FileExtIcon({ filename }: { filename: string }) {
  const ext = getExtension(filename);
  if (["zip", "rar", "7z", "tar", "gz", "xz", "iso", "dmg"].includes(ext)) {
    return <Archive className="h-4 w-4 shrink-0 text-amber-500" />;
  }
  if (["mp4", "mkv", "webm", "avi", "mov", "m4v", "ts", "m3u8", "mpd"].includes(ext)) {
    return <Film className="h-4 w-4 shrink-0 text-cyan-500" />;
  }
  if (["mp3", "flac", "wav", "aac", "ogg", "m4a"].includes(ext)) {
    return <Music className="h-4 w-4 shrink-0 text-pink-500" />;
  }
  if (["pdf", "doc", "docx", "xlsx", "txt", "md", "epub"].includes(ext)) {
    return <FileText className="h-4 w-4 shrink-0 text-sky-500" />;
  }
  if (["exe", "msi", "pkg", "deb", "rpm", "appimage", "apk"].includes(ext)) {
    return <Package className="h-4 w-4 shrink-0 text-violet-500" />;
  }
  if (["json", "js", "ts", "rs", "py", "html", "xml"].includes(ext)) {
    return <FileCode2 className="h-4 w-4 shrink-0 text-emerald-500" />;
  }
  return <File className="h-4 w-4 shrink-0 text-slate-400" />;
}

interface ContextMenuState {
  x: number;
  y: number;
  task: DownloadTask;
}

export function DownloadTable() {
  const lang = useDdmStore((s) => s.lang);
  const tasks = useDdmStore((s) => s.tasks);
  const progressByTask = useDdmStore((s) => s.progressByTask);
  const categories = useDdmStore((s) => s.categories);
  const filter = useDdmStore((s) => s.filter);
  const searchQuery = useDdmStore((s) => s.searchQuery);
  const sortField = useDdmStore((s) => s.sortField);
  const sortDirection = useDdmStore((s) => s.sortDirection);
  const selectedIds = useDdmStore((s) => s.selectedIds);
  const activeModal = useDdmStore((s) => s.activeModal);

  const setSort = useDdmStore((s) => s.setSort);
  const selectTask = useDdmStore((s) => s.selectTask);
  const selectAllVisible = useDdmStore((s) => s.selectAllVisible);
  const openModal = useDdmStore((s) => s.openModal);
  const openProgressDialog = useDdmStore((s) => s.openProgressDialog);
  const resumeDownload = useDdmStore((s) => s.resumeDownload);
  const pauseDownload = useDdmStore((s) => s.pauseDownload);
  const cancelDownloads = useDdmStore((s) => s.cancelDownloads);
  const openFile = useDdmStore((s) => s.openFile);
  const openFolder = useDdmStore((s) => s.openFolder);
  const pushToast = useDdmStore((s) => s.pushToast);

  const dict = getDict(lang);
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const categoryMap = useMemo(() => {
    const map = new Map<string, Category>();
    for (const c of categories) map.set(c.id, c);
    return map;
  }, [categories]);

  const filteredTasks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const list = tasks.filter((t) => {
      if (filter.kind === "view") {
        if (filter.view === "active" && !isActiveStatus(t.status)) return false;
        if (filter.view === "completed" && !isCompletedStatus(t.status)) return false;
        if (filter.view === "unfinished" && !isUnfinishedStatus(t.status)) return false;
      } else if (filter.kind === "category") {
        if (t.category_id !== filter.categoryId) return false;
      } else if (filter.kind === "queue") {
        if (t.queue_id !== filter.queueId) return false;
      }

      if (q) {
        const catName = t.category_id ? categoryMap.get(t.category_id)?.name ?? "" : "";
        const hay = `${t.filename} ${t.url} ${catName} ${t.protocol}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });

    const dir = sortDirection === "asc" ? 1 : -1;
    return [...list].sort((a, b) => {
      const snapA = progressByTask[a.id];
      const snapB = progressByTask[b.id];
      switch (sortField) {
        case "filename":
          return a.filename.localeCompare(b.filename) * dir;
        case "size":
          return ((a.total_bytes ?? 0) - (b.total_bytes ?? 0)) * dir;
        case "progress": {
          const pctA =
            snapA?.percent ??
            (a.total_bytes ? (a.downloaded_bytes / a.total_bytes) * 100 : 0);
          const pctB =
            snapB?.percent ??
            (b.total_bytes ? (b.downloaded_bytes / b.total_bytes) * 100 : 0);
          return (pctA - pctB) * dir;
        }
        case "speed":
          return ((snapA?.speed_bps ?? 0) - (snapB?.speed_bps ?? 0)) * dir;
        case "eta":
          return ((snapA?.eta_seconds ?? Number.MAX_SAFE_INTEGER) - (snapB?.eta_seconds ?? Number.MAX_SAFE_INTEGER)) * dir;
        case "connections":
          return ((snapA?.active_segments ?? a.max_segments) - (snapB?.active_segments ?? b.max_segments)) * dir;
        case "category": {
          const ca = categoryMap.get(a.category_id ?? "")?.name ?? "";
          const cb = categoryMap.get(b.category_id ?? "")?.name ?? "";
          return ca.localeCompare(cb) * dir;
        }
        case "created_at":
        default:
          return (
            (new Date(a.created_at).getTime() - new Date(b.created_at).getTime()) *
            dir
          );
      }
    });
  }, [tasks, filter, searchQuery, sortField, sortDirection, categoryMap, progressByTask]);

  const orderedVisibleIds = useMemo(
    () => filteredTasks.map((t) => t.id),
    [filteredTasks],
  );

  // Close context menu on outside click / escape
  useEffect(() => {
    if (!contextMenu) return;
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setContextMenu(null);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setContextMenu(null);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [contextMenu]);

  // Global keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inInput =
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable);
      if (inInput || activeModal) return;

      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "n") {
        e.preventDefault();
        openModal({ type: "add_download" });
        return;
      }

      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        selectAllVisible(orderedVisibleIds);
        return;
      }

      if ((e.key === "Delete" || e.key === "Backspace") && selectedIds.length > 0) {
        e.preventDefault();
        cancelDownloads(selectedIds, false);
        return;
      }

      if (e.key === " " && selectedIds.length > 0) {
        e.preventDefault();
        const first = tasks.find((t) => t.id === selectedIds[0]);
        if (!first) return;
        if (isActiveStatus(first.status)) {
          selectedIds.forEach((id) => pauseDownload(id));
        } else {
          selectedIds.forEach((id) => resumeDownload(id));
        }
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    activeModal,
    selectedIds,
    orderedVisibleIds,
    tasks,
    openModal,
    selectAllVisible,
    cancelDownloads,
    pauseDownload,
    resumeDownload,
  ]);

  const SortHeader = ({
    field,
    label,
    align = "left",
    widthClass = "",
  }: {
    field: SortField;
    label: string;
    align?: "left" | "right";
    widthClass?: string;
  }) => {
    const isSorted = sortField === field;
    return (
      <th
        onClick={() => setSort(field)}
        className={`cursor-pointer select-none border-b border-slate-200 bg-slate-50/90 px-3 py-2 text-[11px] font-semibold tracking-wide text-slate-500 uppercase transition hover:text-slate-800 dark:border-slate-800 dark:bg-slate-900/90 dark:text-slate-400 dark:hover:text-slate-200 ${
          align === "right" ? "text-right" : "text-left"
        } ${widthClass}`}
      >
        <span
          className={`inline-flex items-center gap-1 ${
            align === "right" ? "flex-row-reverse" : ""
          }`}
        >
          <span>{label}</span>
          {isSorted &&
            (sortDirection === "asc" ? (
              <ArrowUp className="h-3 w-3 text-sky-500" />
            ) : (
              <ArrowDown className="h-3 w-3 text-sky-500" />
            ))}
        </span>
      </th>
    );
  };

  if (filteredTasks.length === 0) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center bg-white p-8 text-center dark:bg-slate-950">
        <div className="mb-3 rounded-2xl border border-slate-200 bg-slate-50 p-4 text-sky-500 dark:border-slate-800 dark:bg-slate-900">
          <Link2 className="h-8 w-8" />
        </div>
        <h3 className="text-sm font-semibold text-slate-800 dark:text-slate-200">
          {dict.table.emptyTitle}
        </h3>
        <p className="mt-1 max-w-sm text-xs text-slate-500 dark:text-slate-400">
          {dict.table.emptySubtitle}
        </p>
        <button
          type="button"
          onClick={() => openModal({ type: "add_download" })}
          className="mt-4 inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-3.5 py-2 text-xs font-semibold text-white shadow-xs transition hover:bg-sky-500"
        >
          <Plus className="h-4 w-4" />
          <span>{dict.table.addFirst}</span>
        </button>
      </div>
    );
  }

  return (
    <div className="relative flex-1 overflow-auto bg-white dark:bg-slate-950">
      <table className="w-full min-w-[820px] border-collapse text-left">
        <thead className="sticky top-0 z-10 backdrop-blur-xs">
          <tr>
            <SortHeader field="filename" label={dict.table.filename} widthClass="w-[30%]" />
            <SortHeader field="size" label={dict.table.size} align="right" widthClass="w-[10%]" />
            <SortHeader field="progress" label={dict.table.progress} widthClass="w-[22%]" />
            <SortHeader field="speed" label={dict.table.speed} align="right" widthClass="w-[10%]" />
            <SortHeader field="eta" label={dict.table.eta} align="right" widthClass="w-[8%]" />
            <SortHeader
              field="connections"
              label={dict.table.connections}
              align="right"
              widthClass="w-[6%]"
            />
            <SortHeader field="category" label={dict.table.category} widthClass="w-[7%]" />
            <SortHeader field="created_at" label={dict.table.added} align="right" widthClass="w-[7%]" />
          </tr>
        </thead>
        <tbody className="divide-y divide-slate-100 dark:divide-slate-900">
          {filteredTasks.map((task) => (
            <DownloadRow
              key={task.id}
              task={task}
              categoryName={
                task.category_id ? categoryMap.get(task.category_id)?.name ?? "—" : "—"
              }
              selected={selectedIds.includes(task.id)}
              lang={lang}
              onClick={(e) => {
                const mode = e.shiftKey
                  ? "range"
                  : e.metaKey || e.ctrlKey
                    ? "toggle"
                    : "single";
                selectTask(task.id, mode, orderedVisibleIds);
              }}
              onDoubleClick={() => {
                if (task.status === "completed") {
                  openFile(joinPath(task.destination_dir, task.filename));
                } else {
                  openProgressDialog(task.id);
                }
              }}
              onContextMenu={(e) => {
                e.preventDefault();
                if (!selectedIds.includes(task.id)) {
                  selectTask(task.id, "single", orderedVisibleIds);
                }
                const menuWidth = 235;
                const menuHeight = 365;
                const x = Math.min(e.clientX, window.innerWidth - menuWidth - 8);
                const y = Math.min(e.clientY, window.innerHeight - menuHeight - 8);
                setContextMenu({ x, y, task });
              }}
            />
          ))}
        </tbody>
      </table>

      {selectedIds.length > 1 && (
        <div className="sticky bottom-2 left-4 z-10 inline-flex items-center gap-2 rounded-full border border-sky-500/30 bg-slate-900/90 px-3 py-1 text-xs font-medium text-sky-300 shadow-lg backdrop-blur-xs">
          <span>
            {interpolate(dict.table.selectedCount, { count: selectedIds.length })}
          </span>
        </div>
      )}

      {/* Right-Click Context Menu */}
      {contextMenu && (
        <div
          ref={menuRef}
          style={{ left: contextMenu.x, top: contextMenu.y }}
          className="fixed z-50 w-56 rounded-xl border border-slate-200 bg-white p-1.5 shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        >
          {isActiveStatus(contextMenu.task.status) ? (
            <ContextItem
              icon={<Pause className="h-3.5 w-3.5 text-amber-500" />}
              label={dict.contextMenu.pause}
              onClick={() => {
                pauseDownload(contextMenu.task.id);
                setContextMenu(null);
              }}
            />
          ) : (
            contextMenu.task.status !== "completed" && (
              <ContextItem
                icon={<Play className="h-3.5 w-3.5 text-emerald-500" />}
                label={dict.contextMenu.resume}
                onClick={() => {
                  resumeDownload(contextMenu.task.id);
                  setContextMenu(null);
                }}
              />
            )
          )}

          <ContextItem
            icon={<Activity className="h-3.5 w-3.5 text-sky-500" />}
            label={dict.contextMenu.openProgress}
            onClick={() => {
              openProgressDialog(contextMenu.task.id);
              setContextMenu(null);
            }}
          />

          <div className="my-1 h-px bg-slate-100 dark:bg-slate-800" />

          <ContextItem
            icon={<CheckCircle2 className="h-3.5 w-3.5 text-teal-500" />}
            label={dict.contextMenu.openFile}
            disabled={contextMenu.task.status !== "completed"}
            onClick={() => {
              openFile(joinPath(contextMenu.task.destination_dir, contextMenu.task.filename));
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<FolderOpen className="h-3.5 w-3.5 text-amber-400" />}
            label={dict.contextMenu.openFolder}
            onClick={() => {
              openFolder(joinPath(contextMenu.task.destination_dir, contextMenu.task.filename));
              setContextMenu(null);
            }}
          />

          <div className="my-1 h-px bg-slate-100 dark:bg-slate-800" />

          <ContextItem
            icon={<RefreshCw className="h-3.5 w-3.5 text-cyan-500" />}
            label={dict.contextMenu.refreshUrl}
            onClick={() => {
              openModal({ type: "refresh_url", taskId: contextMenu.task.id });
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<Gauge className="h-3.5 w-3.5 text-indigo-400" />}
            label={dict.contextMenu.speedLimit}
            onClick={() => {
              openModal({ type: "task_speed_limit", taskId: contextMenu.task.id });
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<ShieldCheck className="h-3.5 w-3.5 text-violet-400" />}
            label={dict.contextMenu.verifyChecksum}
            onClick={() => {
              openModal({ type: "verify_checksum", taskId: contextMenu.task.id });
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<Copy className="h-3.5 w-3.5 text-slate-400" />}
            label={dict.contextMenu.copyUrl}
            onClick={async () => {
              try {
                await navigator.clipboard.writeText(contextMenu.task.url);
                pushToast({ kind: "info", title: dict.toasts.urlCopied });
              } catch {
                // ignore clipboard failure
              }
              setContextMenu(null);
            }}
          />

          <div className="my-1 h-px bg-slate-100 dark:bg-slate-800" />

          <ContextItem
            icon={<Trash2 className="h-3.5 w-3.5 text-rose-500" />}
            label={dict.contextMenu.deleteTask}
            danger
            onClick={() => {
              cancelDownloads([contextMenu.task.id], false);
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<Trash2 className="h-3.5 w-3.5 text-rose-600" />}
            label={dict.contextMenu.deleteWithFile}
            danger
            onClick={() => {
              cancelDownloads([contextMenu.task.id], true);
              setContextMenu(null);
            }}
          />
        </div>
      )}
    </div>
  );
}

const DownloadRow = memo(function DownloadRow({
  task,
  categoryName,
  selected,
  lang,
  onClick,
  onDoubleClick,
  onContextMenu,
}: {
  task: DownloadTask;
  categoryName: string;
  selected: boolean;
  lang: "tr" | "en";
  onClick: (e: React.MouseEvent) => void;
  onDoubleClick: () => void;
  onContextMenu: (e: React.MouseEvent) => void;
}) {
  const snap = useDdmStore((s) => s.progressByTask[task.id]);
  const dict = getDict(lang);

  const total = snap?.total_bytes ?? task.total_bytes;
  const downloaded = snap?.downloaded_bytes ?? task.downloaded_bytes;
  const speed = isActiveStatus(task.status) ? snap?.speed_bps ?? 0 : 0;
  const eta = isActiveStatus(task.status) ? snap?.eta_seconds ?? null : null;
  const activeConns = isActiveStatus(task.status)
    ? snap?.active_segments ?? task.max_segments
    : task.status === "completed"
      ? 0
      : task.max_segments;

  const percent =
    task.status === "completed"
      ? 100
      : snap?.percent !== undefined && snap?.percent !== null
        ? snap.percent
        : total && total > 0
          ? Math.min(100, (downloaded / total) * 100)
          : 0;

  return (
    <tr
      onClick={onClick}
      onDoubleClick={onDoubleClick}
      onContextMenu={onContextMenu}
      className={`cursor-pointer select-none text-xs transition-colors ${
        selected
          ? "bg-sky-500/12 dark:bg-sky-500/18"
          : "hover:bg-slate-50 dark:hover:bg-slate-900/60"
      }`}
    >
      {/* Filename + Protocol */}
      <td className="px-3 py-2.5">
        <div className="flex items-center gap-2.5">
          <FileExtIcon filename={task.filename} />
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5">
              <span className="truncate font-medium text-slate-900 dark:text-slate-100">
                {task.filename}
              </span>
              <span className="shrink-0 rounded bg-slate-100 px-1.5 py-0.5 text-[9px] font-bold tracking-wider text-slate-500 uppercase dark:bg-slate-800 dark:text-slate-400">
                {task.protocol}
              </span>
            </div>
            <div className="truncate text-[11px] text-slate-400 dark:text-slate-500">
              {task.url}
            </div>
          </div>
        </div>
      </td>

      {/* Size */}
      <td className="px-3 py-2.5 text-right font-mono text-[11px] text-slate-600 dark:text-slate-300">
        {total ? (
          <div>
            <div>{formatBytes(total)}</div>
            {task.status !== "completed" && downloaded > 0 && (
              <div className="text-[10px] text-slate-400">
                {formatBytes(downloaded)}
              </div>
            )}
          </div>
        ) : (
          <span className="text-slate-400">{dict.table.unknownSize}</span>
        )}
      </td>

      {/* Progress + Status */}
      <td className="px-3 py-2.5">
        <div className="flex items-center gap-2">
          <StatusBadge status={task.status} dict={dict} />
          <span className="ml-auto font-mono text-[11px] font-medium text-slate-600 dark:text-slate-300">
            {percent.toFixed(1)}%
          </span>
        </div>
        <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800">
          <div
            className={`h-full rounded-full transition-all duration-150 ${
              task.status === "completed"
                ? "bg-emerald-500"
                : task.status === "failed"
                  ? "bg-rose-500"
                  : task.status === "paused"
                    ? "bg-amber-500"
                    : "bg-gradient-to-r from-sky-500 to-cyan-400"
            }`}
            style={{ width: `${Math.max(0, Math.min(100, percent))}%` }}
          />
        </div>
      </td>

      {/* Speed */}
      <td className="px-3 py-2.5 text-right font-mono text-[11px] font-medium text-sky-600 dark:text-sky-400">
        {speed > 0 ? formatSpeed(speed) : <span className="text-slate-400">—</span>}
      </td>

      {/* ETA */}
      <td className="px-3 py-2.5 text-right font-mono text-[11px] text-slate-600 dark:text-slate-300">
        {formatEta(eta)}
      </td>

      {/* Connections */}
      <td className="px-3 py-2.5 text-right font-mono text-[11px] text-slate-600 dark:text-slate-400">
        {activeConns > 0 ? activeConns : "—"}
      </td>

      {/* Category */}
      <td className="px-3 py-2.5 text-[11px] text-slate-600 dark:text-slate-400">
        <span className="truncate">{categoryName}</span>
      </td>

      {/* Added */}
      <td className="px-3 py-2.5 text-right text-[11px] text-slate-500 dark:text-slate-400">
        {formatDate(task.created_at, lang)}
      </td>
    </tr>
  );
});

function ContextItem({
  icon,
  label,
  disabled,
  danger,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  disabled?: boolean;
  danger?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={`flex w-full items-center gap-2.5 rounded-lg px-2.5 py-1.5 text-left text-xs transition disabled:cursor-not-allowed disabled:opacity-40 ${
        danger
          ? "text-rose-600 hover:bg-rose-50 dark:text-rose-400 dark:hover:bg-rose-950/50"
          : "text-slate-700 hover:bg-slate-100 dark:text-slate-200 dark:hover:bg-slate-800"
      }`}
    >
      {icon}
      <span className="truncate">{label}</span>
    </button>
  );
}
