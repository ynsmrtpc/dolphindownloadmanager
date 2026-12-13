import { memo, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  Archive,
  ArrowDown,
  ArrowUp,
  CheckCircle2,
  ClipboardPaste,
  Copy,
  File,
  FileCode2,
  FileText,
  Film,
  FolderOpen,
  Gauge,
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
import { DolphinLogo } from "./ui/DolphinLogo";

function FileExtIcon({ filename }: { filename: string }) {
  const ext = getExtension(filename);
  const cls = "h-4 w-4 shrink-0 text-[var(--text-muted)]";
  if (["zip", "rar", "7z", "tar", "gz", "xz", "iso", "dmg"].includes(ext)) {
    return <Archive className={cls} />;
  }
  if (["mp4", "mkv", "webm", "avi", "mov", "m4v", "ts", "m3u8", "mpd"].includes(ext)) {
    return <Film className={cls} />;
  }
  if (["mp3", "flac", "wav", "aac", "ogg", "m4a"].includes(ext)) {
    return <Music className={cls} />;
  }
  if (["pdf", "doc", "docx", "xlsx", "txt", "md", "epub"].includes(ext)) {
    return <FileText className={cls} />;
  }
  if (["exe", "msi", "pkg", "deb", "rpm", "appimage", "apk"].includes(ext)) {
    return <Package className={cls} />;
  }
  if (["json", "js", "ts", "rs", "py", "html", "xml"].includes(ext)) {
    return <FileCode2 className={cls} />;
  }
  return <File className={cls} />;
}

function getHostname(rawUrl: string): string {
  try {
    return new URL(rawUrl).hostname;
  } catch {
    return rawUrl;
  }
}

function extractDropUrl(dt: DataTransfer | null): string | null {
  if (!dt) return null;
  const uriList = dt.getData("text/uri-list");
  const plain = dt.getData("text/plain");
  const candidate = (uriList || plain || "")
    .split(/\r?\n/)
    .map((l) => l.trim())
    .find((l) => l && !l.startsWith("#"));
  if (candidate && /^(https?|ftp):\/\//i.test(candidate)) {
    return candidate;
  }
  return null;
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
  const clearSelection = useDdmStore((s) => s.clearSelection);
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
  const [dragOver, setDragOver] = useState(false);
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
          return (
            ((snapA?.eta_seconds ?? Number.MAX_SAFE_INTEGER) -
              (snapB?.eta_seconds ?? Number.MAX_SAFE_INTEGER)) *
            dir
          );
        case "connections":
          return (
            ((snapA?.active_segments ?? a.max_segments) -
              (snapB?.active_segments ?? b.max_segments)) *
            dir
          );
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

  // Global keyboard shortcuts + Paste URL (⌘V)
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

    const onPaste = (e: ClipboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inInput =
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable);
      if (inInput || activeModal) return;

      const text = e.clipboardData?.getData("text/plain")?.trim() ?? "";
      if (/^(https?|ftp):\/\//i.test(text)) {
        e.preventDefault();
        openModal({ type: "add_download", initialUrl: text });
      }
    };

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("paste", onPaste);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("paste", onPaste);
    };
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

  const handlePasteFromClipboard = async () => {
    try {
      const text = (await navigator.clipboard.readText()).trim();
      if (/^(https?|ftp):\/\//i.test(text)) {
        openModal({ type: "add_download", initialUrl: text });
        return;
      }
    } catch {
      // Clipboard API may be restricted; fall back to blank Add Download dialog
    }
    openModal({ type: "add_download" });
  };

  const handleDragOver = (e: React.DragEvent) => {
    e.preventDefault();
    if (!dragOver) setDragOver(true);
  };

  const handleDragLeave = (e: React.DragEvent) => {
    if (e.currentTarget === e.target) {
      setDragOver(false);
    }
  };

  const handleDrop = (e: React.DragEvent) => {
    e.preventDefault();
    setDragOver(false);
    const url = extractDropUrl(e.dataTransfer);
    if (url) {
      openModal({ type: "add_download", initialUrl: url });
    }
  };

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
        className={`cursor-pointer select-none border-b border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] px-3 py-2 text-[11px] font-medium tracking-wide text-[var(--text-muted)] transition hover:text-[var(--text-primary)] ${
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
              <ArrowUp className="h-3 w-3 text-[var(--accent-fg)]" />
            ) : (
              <ArrowDown className="h-3 w-3 text-[var(--accent-fg)]" />
            ))}
        </span>
      </th>
    );
  };

  const selectedTasks = tasks.filter((t) => selectedIds.includes(t.id));
  const canResumeSelected = selectedTasks.some(
    (t) => !isActiveStatus(t.status) && t.status !== "completed",
  );
  const canPauseSelected = selectedTasks.some((t) => isActiveStatus(t.status));

  if (filteredTasks.length === 0) {
    return (
      <div
        onDragOver={handleDragOver}
        onDragLeave={handleDragLeave}
        onDrop={handleDrop}
        className="flex flex-1 flex-col items-center justify-center bg-[var(--bg-canvas)] p-8 text-center"
      >
        <div
          className={`flex w-full max-w-md flex-col items-center rounded-xl border border-dashed px-6 py-10 transition ${
            dragOver
              ? "border-[var(--accent-solid)] bg-[var(--accent-subtle)]"
              : "border-[var(--border-control)] bg-[var(--bg-surface-subtle)]"
          }`}
        >
          <div className="mb-3 flex h-11 w-11 items-center justify-center rounded-lg bg-[var(--accent-subtle)] text-[var(--accent-fg)]">
            <DolphinLogo className="h-6 w-6" />
          </div>
          <h3 className="text-[13px] font-semibold text-[var(--text-primary)]">
            {dragOver ? dict.table.dropHint : dict.table.emptyTitle}
          </h3>
          <p className="mt-1 max-w-sm text-xs text-[var(--text-muted)]">
            {dict.table.emptySubtitle}
          </p>
          <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
            <button
              type="button"
              onClick={() => openModal({ type: "add_download" })}
              className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white transition hover:bg-[var(--accent-solid-hover)]"
            >
              <Plus className="h-3.5 w-3.5" />
              <span>{dict.table.addFirst}</span>
            </button>
            <button
              type="button"
              onClick={() => void handlePasteFromClipboard()}
              title="⌘V"
              className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
            >
              <ClipboardPaste className="h-3.5 w-3.5" />
              <span>{dict.table.pasteFromClipboard}</span>
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
      className="relative flex min-h-0 flex-1 flex-col bg-[var(--bg-canvas)]"
    >
      {dragOver && (
        <div className="pointer-events-none absolute inset-3 z-20 flex items-center justify-center rounded-xl border-2 border-dashed border-[var(--accent-solid)] bg-[var(--accent-subtle)] backdrop-blur-[1px]">
          <div className="rounded-lg border border-[var(--border-control)] bg-[var(--bg-elevated)] px-4 py-2 text-xs font-medium text-[var(--accent-fg)] shadow-lg">
            {dict.table.dropHint}
          </div>
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-y-auto">
        <table className="w-full table-fixed border-collapse text-left">
          <thead className="sticky top-0 z-10">
            <tr>
              <SortHeader field="filename" label={dict.table.filename} widthClass="w-[42%]" />
              <SortHeader field="size" label={dict.table.size} align="right" widthClass="w-[13%]" />
              <SortHeader field="progress" label={dict.table.progress} widthClass="w-[21%]" />
              <SortHeader field="speed" label={dict.table.speedEta} align="right" widthClass="w-[12%]" />
              <th className="w-[12%] border-b border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] px-3 py-2 text-right text-[11px] font-medium tracking-wide text-[var(--text-muted)]">
                {dict.table.actions}
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-[var(--border-hairline)]">
            {filteredTasks.map((task) => (
              <DownloadRow
                key={task.id}
                task={task}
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
                  const menuWidth = 228;
                  const menuHeight = 350;
                  const x = Math.min(e.clientX, window.innerWidth - menuWidth - 8);
                  const y = Math.min(e.clientY, window.innerHeight - menuHeight - 8);
                  setContextMenu({ x, y, task });
                }}
                onTogglePause={() => {
                  if (isActiveStatus(task.status)) {
                    void pauseDownload(task.id);
                  } else if (task.status === "completed") {
                    void openFile(joinPath(task.destination_dir, task.filename));
                  } else {
                    void resumeDownload(task.id);
                  }
                }}
                onOpenProgress={() => openProgressDialog(task.id)}
                onOpenFolder={() =>
                  void openFolder(joinPath(task.destination_dir, task.filename))
                }
              />
            ))}
          </tbody>
        </table>
      </div>

      {/* Pinned Calm Multi-Select Footer Strip */}
      {selectedIds.length > 1 && (
        <div className="flex h-9 shrink-0 items-center justify-between border-t border-[var(--border-hairline)] bg-[var(--bg-sidebar)] px-3 text-xs">
          <span className="tabular-nums font-medium text-[var(--text-primary)]">
            {interpolate(dict.table.selectedCount, { count: selectedIds.length })}
          </span>
          <div className="flex items-center gap-1.5">
            {canResumeSelected && (
              <button
                type="button"
                onClick={() => {
                  selectedTasks.forEach((t) => {
                    if (!isActiveStatus(t.status) && t.status !== "completed") {
                      void resumeDownload(t.id);
                    }
                  });
                }}
                className="inline-flex h-6 items-center gap-1 rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-2 text-[11px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
              >
                <Play className="h-3 w-3" />
                {dict.toolbar.resume}
              </button>
            )}
            {canPauseSelected && (
              <button
                type="button"
                onClick={() => {
                  selectedTasks.forEach((t) => {
                    if (isActiveStatus(t.status)) {
                      void pauseDownload(t.id);
                    }
                  });
                }}
                className="inline-flex h-6 items-center gap-1 rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-2 text-[11px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
              >
                <Pause className="h-3 w-3" />
                {dict.toolbar.pause}
              </button>
            )}
            <button
              type="button"
              onClick={() => void cancelDownloads(selectedIds, false)}
              className="inline-flex h-6 items-center gap-1 rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-2 text-[11px] font-medium text-[var(--status-danger)] hover:bg-[var(--status-danger-bg)]"
            >
              <Trash2 className="h-3 w-3" />
              {dict.toolbar.delete}
            </button>
            <button
              type="button"
              onClick={clearSelection}
              className="ml-1 text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            >
              {dict.table.deselectAll}
            </button>
          </div>
        </div>
      )}

      {/* Right-Click Context Menu */}
      {contextMenu && (
        <div
          ref={menuRef}
          style={{ left: contextMenu.x, top: contextMenu.y }}
          className="fixed z-50 w-56 rounded-lg border border-[var(--border-control)] bg-[var(--bg-elevated)] p-1 shadow-xl"
        >
          {isActiveStatus(contextMenu.task.status) ? (
            <ContextItem
              icon={<Pause className="h-3.5 w-3.5" />}
              label={dict.contextMenu.pause}
              onClick={() => {
                pauseDownload(contextMenu.task.id);
                setContextMenu(null);
              }}
            />
          ) : (
            contextMenu.task.status !== "completed" && (
              <ContextItem
                icon={<Play className="h-3.5 w-3.5" />}
                label={dict.contextMenu.resume}
                onClick={() => {
                  resumeDownload(contextMenu.task.id);
                  setContextMenu(null);
                }}
              />
            )
          )}

          <ContextItem
            icon={<Activity className="h-3.5 w-3.5" />}
            label={dict.contextMenu.openProgress}
            onClick={() => {
              openProgressDialog(contextMenu.task.id);
              setContextMenu(null);
            }}
          />

          <div className="my-1 h-px bg-[var(--border-hairline)]" />

          <ContextItem
            icon={<CheckCircle2 className="h-3.5 w-3.5" />}
            label={dict.contextMenu.openFile}
            disabled={contextMenu.task.status !== "completed"}
            onClick={() => {
              openFile(joinPath(contextMenu.task.destination_dir, contextMenu.task.filename));
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<FolderOpen className="h-3.5 w-3.5" />}
            label={dict.contextMenu.openFolder}
            onClick={() => {
              openFolder(joinPath(contextMenu.task.destination_dir, contextMenu.task.filename));
              setContextMenu(null);
            }}
          />

          <div className="my-1 h-px bg-[var(--border-hairline)]" />

          <ContextItem
            icon={<RefreshCw className="h-3.5 w-3.5" />}
            label={dict.contextMenu.refreshUrl}
            onClick={() => {
              openModal({ type: "refresh_url", taskId: contextMenu.task.id });
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<Gauge className="h-3.5 w-3.5" />}
            label={dict.contextMenu.speedLimit}
            onClick={() => {
              openModal({ type: "task_speed_limit", taskId: contextMenu.task.id });
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<ShieldCheck className="h-3.5 w-3.5" />}
            label={dict.contextMenu.verifyChecksum}
            onClick={() => {
              openModal({ type: "verify_checksum", taskId: contextMenu.task.id });
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<Copy className="h-3.5 w-3.5" />}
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

          <div className="my-1 h-px bg-[var(--border-hairline)]" />

          <ContextItem
            icon={<Trash2 className="h-3.5 w-3.5" />}
            label={dict.contextMenu.deleteTask}
            danger
            onClick={() => {
              cancelDownloads([contextMenu.task.id], false);
              setContextMenu(null);
            }}
          />
          <ContextItem
            icon={<Trash2 className="h-3.5 w-3.5" />}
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
  selected,
  lang,
  onClick,
  onDoubleClick,
  onContextMenu,
  onTogglePause,
  onOpenProgress,
  onOpenFolder,
}: {
  task: DownloadTask;
  selected: boolean;
  lang: "tr" | "en";
  onClick: (e: React.MouseEvent) => void;
  onDoubleClick: () => void;
  onContextMenu: (e: React.MouseEvent) => void;
  onTogglePause: () => void;
  onOpenProgress: () => void;
  onOpenFolder: () => void;
}) {
  const snap = useDdmStore((s) => s.progressByTask[task.id]);
  const dict = getDict(lang);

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

  const host = getHostname(task.url);
  const partsText = interpolate(dict.table.partsCount, {
    count: snap?.active_segments && isActive ? snap.active_segments : task.max_segments,
  });

  const statusDotClass =
    task.status === "failed"
      ? "bg-[var(--status-danger)]"
      : task.status === "paused"
        ? "bg-[var(--status-warning)]"
        : isActive
          ? "bg-[var(--accent-solid)]"
          : "bg-[var(--text-faint)]";

  const barFillClass =
    task.status === "failed"
      ? "bg-[var(--status-danger)]"
      : task.status === "paused"
        ? "bg-[var(--status-warning)]"
        : isActive
          ? "bg-[var(--accent-solid)]"
          : "bg-[var(--text-faint)]";

  return (
    <tr
      onClick={onClick}
      onDoubleClick={onDoubleClick}
      onContextMenu={onContextMenu}
      className={`group cursor-pointer select-none text-xs transition-colors ${
        selected
          ? "bg-[var(--accent-subtle)]"
          : "hover:bg-[var(--bg-surface-hover)]"
      }`}
    >
      {/* 1. Dosya (42%) */}
      <td className="px-3 py-2.5">
        <div className="flex items-center gap-2.5">
          <FileExtIcon filename={task.filename} />
          <div className="min-w-0 flex-1">
            <div className="truncate text-[13px] font-medium text-[var(--text-primary)]">
              {task.filename}
            </div>
            {task.status === "failed" && task.error_message ? (
              <div
                title={task.error_message}
                className="truncate text-[11px] text-[var(--status-danger)]"
              >
                {task.error_message}
              </div>
            ) : (
              <div className="truncate text-[11px] text-[var(--text-muted)]">
                {host} · {task.protocol.toUpperCase()} · {partsText}
              </div>
            )}
          </div>
        </div>
      </td>

      {/* 2. Boyut (13%) */}
      <td className="px-3 py-2.5 text-right tabular-nums text-[12px] text-[var(--text-secondary)]">
        {total ? (
          <div>
            <div className="font-medium text-[var(--text-primary)]">
              {formatBytes(total)}
            </div>
            {task.status !== "completed" && downloaded > 0 && (
              <div className="text-[11px] text-[var(--text-muted)]">
                {formatBytes(downloaded)}
              </div>
            )}
          </div>
        ) : (
          <span className="text-[var(--text-muted)]">{dict.table.unknownSize}</span>
        )}
      </td>

      {/* 3. İlerleme (21%) */}
      <td className="px-3 py-2.5">
        {task.status === "completed" ? (
          <div className="flex items-center gap-1.5 text-[12px] font-medium text-[var(--status-success)]">
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
            <span>{dict.status.completed}</span>
          </div>
        ) : (
          <div>
            <div className="flex items-center justify-between gap-2 text-[11px]">
              <span className="inline-flex min-w-0 items-center gap-1.5 text-[var(--text-secondary)]">
                <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${statusDotClass}`} />
                <span className="truncate">{dict.status[task.status]}</span>
              </span>
              <span className="tabular-nums font-medium text-[var(--text-primary)]">
                {percent.toFixed(1)}%
              </span>
            </div>
            <div className="mt-1.5 h-1 w-full overflow-hidden rounded-full bg-[var(--border-hairline)]">
              <div
                className={`h-full rounded-full transition-all duration-150 ${barFillClass}`}
                style={{ width: `${Math.max(0, Math.min(100, percent))}%` }}
              />
            </div>
          </div>
        )}
      </td>

      {/* 4. Hız / Süre (12%) */}
      <td className="px-3 py-2.5 text-right tabular-nums text-[11px]">
        {isActive ? (
          <div>
            <div className="font-medium text-[var(--accent-fg)]">
              {speed > 0 ? formatSpeed(speed) : "—"}
            </div>
            <div className="text-[var(--text-muted)]">{formatEta(eta)}</div>
          </div>
        ) : (
          <span className="text-[var(--text-muted)]">
            {formatDate(task.completed_at ?? task.created_at, lang)}
          </span>
        )}
      </td>

      {/* 5. İşlemler (12%) */}
      <td className="px-3 py-2.5 text-right">
        <div
          className={`inline-flex items-center justify-end gap-0.5 transition-opacity ${
            selected
              ? "opacity-100"
              : "opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"
          }`}
        >
          {task.status === "completed" ? (
            <QuickActionBtn
              title={dict.contextMenu.openFile}
              onClick={(e) => {
                e.stopPropagation();
                onTogglePause();
              }}
            >
              <CheckCircle2 className="h-3.5 w-3.5" />
            </QuickActionBtn>
          ) : (
            <QuickActionBtn
              title={isActive ? dict.contextMenu.pause : dict.contextMenu.resume}
              onClick={(e) => {
                e.stopPropagation();
                onTogglePause();
              }}
            >
              {isActive ? (
                <Pause className="h-3.5 w-3.5" />
              ) : (
                <Play className="h-3.5 w-3.5" />
              )}
            </QuickActionBtn>
          )}
          <QuickActionBtn
            title={dict.contextMenu.openProgress}
            onClick={(e) => {
              e.stopPropagation();
              onOpenProgress();
            }}
          >
            <Activity className="h-3.5 w-3.5" />
          </QuickActionBtn>
          <QuickActionBtn
            title={dict.contextMenu.openFolder}
            onClick={(e) => {
              e.stopPropagation();
              onOpenFolder();
            }}
          >
            <FolderOpen className="h-3.5 w-3.5" />
          </QuickActionBtn>
        </div>
      </td>
    </tr>
  );
});

function QuickActionBtn({
  title,
  onClick,
  children,
}: {
  title: string;
  onClick: (e: React.MouseEvent) => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      title={title}
      onClick={onClick}
      className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-active)] hover:text-[var(--text-primary)]"
    >
      {children}
    </button>
  );
}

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
      className={`flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-xs transition disabled:cursor-not-allowed disabled:opacity-40 ${
        danger
          ? "text-[var(--status-danger)] hover:bg-[var(--status-danger-bg)]"
          : "text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
      }`}
    >
      <span className="shrink-0">{icon}</span>
      <span className="truncate">{label}</span>
    </button>
  );
}
