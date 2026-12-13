import type { ReactNode } from "react";
import {
  Activity,
  Archive,
  CheckCircle2,
  Clock,
  FileText,
  Film,
  Folder,
  FolderOpen,
  Layers,
  ListOrdered,
  Music,
  Package,
  Play,
  Square,
} from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import {
  isActiveStatus,
  isCompletedStatus,
  isUnfinishedStatus,
} from "../utils/format";
import { DolphinLogo } from "./ui/DolphinLogo";

function CategoryIcon({ icon }: { icon: string | null }) {
  switch (icon) {
    case "archive":
      return <Archive className="h-3.5 w-3.5" />;
    case "file-text":
      return <FileText className="h-3.5 w-3.5" />;
    case "music":
      return <Music className="h-3.5 w-3.5" />;
    case "package":
      return <Package className="h-3.5 w-3.5" />;
    case "film":
      return <Film className="h-3.5 w-3.5" />;
    default:
      return <Folder className="h-3.5 w-3.5" />;
  }
}

export function Sidebar() {
  const lang = useDdmStore((s) => s.lang);
  const tasks = useDdmStore((s) => s.tasks);
  const categories = useDdmStore((s) => s.categories);
  const queues = useDdmStore((s) => s.queues);
  const activeQueues = useDdmStore((s) => s.activeQueues);
  const filter = useDdmStore((s) => s.filter);

  const setFilter = useDdmStore((s) => s.setFilter);
  const startQueue = useDdmStore((s) => s.startQueue);
  const stopQueue = useDdmStore((s) => s.stopQueue);
  const openModal = useDdmStore((s) => s.openModal);

  const dict = getDict(lang);

  const allCount = tasks.length;
  const activeCount = tasks.filter((t) => isActiveStatus(t.status)).length;
  const completedCount = tasks.filter((t) => isCompletedStatus(t.status)).length;
  const unfinishedCount = tasks.filter((t) => isUnfinishedStatus(t.status)).length;

  const isViewActive = (view: "all" | "active" | "completed" | "unfinished") =>
    filter.kind === "view" && filter.view === view;

  return (
    <aside className="flex w-[220px] shrink-0 flex-col border-r border-[var(--border-hairline)] bg-[var(--bg-sidebar)] select-none">
      {/* Compact Brand Strip (44px aligned with Toolbar) */}
      <div className="flex h-11 shrink-0 items-center border-b border-[var(--border-hairline)] px-3">
        <div className="flex items-center gap-2.5">
          <div className="flex h-[26px] w-[26px] shrink-0 items-center justify-center rounded-md bg-[var(--accent-subtle)] text-[var(--accent-fg)]">
            <DolphinLogo className="h-4 w-4" />
          </div>
          <span className="truncate text-[13px] font-semibold tracking-tight text-[var(--text-primary)]">
            Dolphin DM
          </span>
        </div>
      </div>

      <div className="flex-1 space-y-5 overflow-y-auto px-2.5 py-3">
        {/* Smart Views */}
        <div>
          <div className="mb-1 px-2 text-[10px] font-semibold tracking-wider text-[var(--text-faint)] uppercase">
            {dict.sidebar.views}
          </div>
          <div className="space-y-0.5">
            <SidebarItem
              active={isViewActive("all")}
              icon={<Layers className="h-3.5 w-3.5" />}
              label={dict.sidebar.allDownloads}
              count={allCount}
              onClick={() => setFilter({ kind: "view", view: "all" })}
            />
            <SidebarItem
              active={isViewActive("active")}
              icon={<Activity className="h-3.5 w-3.5" />}
              label={dict.sidebar.active}
              count={activeCount}
              highlight={activeCount > 0}
              onClick={() => setFilter({ kind: "view", view: "active" })}
            />
            <SidebarItem
              active={isViewActive("completed")}
              icon={<CheckCircle2 className="h-3.5 w-3.5" />}
              label={dict.sidebar.completed}
              count={completedCount}
              onClick={() => setFilter({ kind: "view", view: "completed" })}
            />
            <SidebarItem
              active={isViewActive("unfinished")}
              icon={<Clock className="h-3.5 w-3.5" />}
              label={dict.sidebar.unfinished}
              count={unfinishedCount}
              onClick={() => setFilter({ kind: "view", view: "unfinished" })}
            />
          </div>
        </div>

        {/* Categories */}
        <div>
          <div className="mb-1 flex items-center justify-between px-2">
            <span className="text-[10px] font-semibold tracking-wider text-[var(--text-faint)] uppercase">
              {dict.sidebar.categories}
            </span>
            <button
              type="button"
              title={dict.settingsModal.tabs.categories}
              onClick={() => openModal({ type: "settings", tab: "categories" })}
              className="rounded p-0.5 text-[var(--text-muted)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
            >
              <FolderOpen className="h-3 w-3" />
            </button>
          </div>
          <div className="space-y-0.5">
            {categories.map((cat) => {
              const count = tasks.filter((t) => t.category_id === cat.id).length;
              const active =
                filter.kind === "category" && filter.categoryId === cat.id;
              return (
                <SidebarItem
                  key={cat.id}
                  active={active}
                  icon={<CategoryIcon icon={cat.icon} />}
                  label={cat.name}
                  count={count}
                  onClick={() =>
                    setFilter({ kind: "category", categoryId: cat.id })
                  }
                />
              );
            })}
          </div>
        </div>

        {/* Queues */}
        <div>
          <div className="mb-1 flex items-center justify-between px-2">
            <span className="text-[10px] font-semibold tracking-wider text-[var(--text-faint)] uppercase">
              {dict.sidebar.queues}
            </span>
            <button
              type="button"
              onClick={() => openModal({ type: "scheduler" })}
              className="rounded p-0.5 text-[var(--text-muted)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
              title={dict.toolbar.scheduler}
            >
              <ListOrdered className="h-3 w-3" />
            </button>
          </div>
          <div className="space-y-0.5">
            {queues.map((q) => {
              const count = tasks.filter((t) => t.queue_id === q.id).length;
              const isSelected =
                filter.kind === "queue" && filter.queueId === q.id;
              const isRunning =
                activeQueues[q.id] ??
                tasks.some((t) => t.queue_id === q.id && isActiveStatus(t.status));

              return (
                <div
                  key={q.id}
                  className={`group flex h-7 items-center justify-between rounded-md px-2 text-xs transition ${
                    isSelected
                      ? "bg-[var(--accent-subtle)] font-medium text-[var(--accent-fg)]"
                      : "text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => setFilter({ kind: "queue", queueId: q.id })}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left"
                  >
                    <span
                      className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                        isRunning
                          ? "bg-[var(--status-success)]"
                          : "bg-[var(--text-faint)]"
                      }`}
                      title={isRunning ? dict.sidebar.running : dict.sidebar.idle}
                    />
                    <span className="truncate">{q.name}</span>
                  </button>

                  <div className="flex items-center gap-1.5">
                    <span className="tabular-nums text-[11px] text-[var(--text-muted)]">
                      {count}
                    </span>
                    {isRunning ? (
                      <button
                        type="button"
                        onClick={() => stopQueue(q.id)}
                        title={dict.sidebar.stopQueue}
                        className="rounded p-0.5 text-[var(--text-muted)] transition hover:bg-[var(--bg-surface-active)] hover:text-[var(--text-primary)]"
                      >
                        <Square className="h-2.5 w-2.5 fill-current" />
                      </button>
                    ) : (
                      <button
                        type="button"
                        onClick={() => startQueue(q.id)}
                        title={dict.sidebar.startQueue}
                        className="rounded p-0.5 text-[var(--text-muted)] opacity-60 transition hover:bg-[var(--bg-surface-active)] hover:text-[var(--text-primary)] group-hover:opacity-100"
                      >
                        <Play className="h-2.5 w-2.5 fill-current" />
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </aside>
  );
}

function SidebarItem({
  active,
  icon,
  label,
  count,
  highlight,
  onClick,
}: {
  active: boolean;
  icon: ReactNode;
  label: string;
  count: number;
  highlight?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={`flex h-7 w-full items-center justify-between rounded-md px-2 text-xs transition ${
        active
          ? "bg-[var(--accent-subtle)] font-medium text-[var(--accent-fg)]"
          : "text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
      }`}
    >
      <span className="flex min-w-0 items-center gap-2">
        <span
          className={`shrink-0 ${
            active ? "text-[var(--accent-fg)]" : "text-[var(--text-muted)]"
          }`}
        >
          {icon}
        </span>
        <span className="truncate">{label}</span>
      </span>
      <span
        className={`tabular-nums text-[11px] ${
          highlight || active
            ? "font-medium text-[var(--accent-fg)]"
            : "text-[var(--text-muted)]"
        }`}
      >
        {count}
      </span>
    </button>
  );
}
