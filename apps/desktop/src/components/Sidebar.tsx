import type { ReactNode } from "react";
import {
  Activity,
  Archive,
  CheckCircle2,
  Clock,
  Download,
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
  Waves,
} from "lucide-react";
import { isTauriRuntime } from "../api/tauri";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import {
  isActiveStatus,
  isCompletedStatus,
  isUnfinishedStatus,
} from "../utils/format";

function CategoryIcon({ icon }: { icon: string | null }) {
  switch (icon) {
    case "archive":
      return <Archive className="h-3.5 w-3.5 text-amber-500" />;
    case "file-text":
      return <FileText className="h-3.5 w-3.5 text-sky-500" />;
    case "music":
      return <Music className="h-3.5 w-3.5 text-pink-500" />;
    case "package":
      return <Package className="h-3.5 w-3.5 text-violet-500" />;
    case "film":
      return <Film className="h-3.5 w-3.5 text-cyan-500" />;
    default:
      return <Folder className="h-3.5 w-3.5 text-slate-400" />;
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
    <aside className="flex w-60 shrink-0 flex-col border-r border-slate-200 bg-slate-50/70 select-none dark:border-slate-800 dark:bg-slate-900/60">
      {/* Dolphin Brand Header */}
      <div className="flex items-center justify-between border-b border-slate-200 px-3.5 py-3 dark:border-slate-800">
        <div className="flex items-center gap-2.5">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-gradient-to-br from-sky-500 to-cyan-600 text-white shadow-sm shadow-sky-500/25">
            <Waves className="h-4.5 w-4.5" />
          </div>
          <div className="min-w-0">
            <div className="text-xs font-bold tracking-tight text-slate-900 dark:text-slate-100">
              Dolphin DM
            </div>
            <div className="text-[10px] font-medium text-sky-600 dark:text-sky-400">
              {isTauriRuntime() ? "Desktop Engine" : dict.app.previewMode}
            </div>
          </div>
        </div>
      </div>

      <div className="flex-1 space-y-5 overflow-y-auto px-2.5 py-3">
        {/* Smart Views */}
        <div>
          <div className="mb-1.5 px-2 text-[10px] font-semibold tracking-wider text-slate-400 uppercase dark:text-slate-500">
            {dict.sidebar.views}
          </div>
          <div className="space-y-0.5">
            <SidebarItem
              active={isViewActive("all")}
              icon={<Layers className="h-3.5 w-3.5 text-sky-500" />}
              label={dict.sidebar.allDownloads}
              count={allCount}
              onClick={() => setFilter({ kind: "view", view: "all" })}
            />
            <SidebarItem
              active={isViewActive("active")}
              icon={<Activity className="h-3.5 w-3.5 text-emerald-500" />}
              label={dict.sidebar.active}
              count={activeCount}
              highlight={activeCount > 0}
              onClick={() => setFilter({ kind: "view", view: "active" })}
            />
            <SidebarItem
              active={isViewActive("completed")}
              icon={<CheckCircle2 className="h-3.5 w-3.5 text-teal-500" />}
              label={dict.sidebar.completed}
              count={completedCount}
              onClick={() => setFilter({ kind: "view", view: "completed" })}
            />
            <SidebarItem
              active={isViewActive("unfinished")}
              icon={<Clock className="h-3.5 w-3.5 text-amber-500" />}
              label={dict.sidebar.unfinished}
              count={unfinishedCount}
              onClick={() => setFilter({ kind: "view", view: "unfinished" })}
            />
          </div>
        </div>

        {/* Categories */}
        <div>
          <div className="mb-1.5 flex items-center justify-between px-2">
            <span className="text-[10px] font-semibold tracking-wider text-slate-400 uppercase dark:text-slate-500">
              {dict.sidebar.categories}
            </span>
            <button
              type="button"
              onClick={() => openModal({ type: "settings", tab: "categories" })}
              className="text-[10px] font-medium text-sky-600 hover:underline dark:text-sky-400"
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
          <div className="mb-1.5 flex items-center justify-between px-2">
            <span className="text-[10px] font-semibold tracking-wider text-slate-400 uppercase dark:text-slate-500">
              {dict.sidebar.queues}
            </span>
            <button
              type="button"
              onClick={() => openModal({ type: "scheduler" })}
              className="text-[10px] font-medium text-sky-600 hover:underline dark:text-sky-400"
              title={dict.toolbar.scheduler}
            >
              <ListOrdered className="h-3 w-3" />
            </button>
          </div>
          <div className="space-y-1">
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
                  className={`group flex items-center justify-between rounded-lg px-2.5 py-1.5 text-xs transition ${
                    isSelected
                      ? "bg-sky-500/15 font-medium text-sky-700 dark:bg-sky-500/20 dark:text-sky-300"
                      : "text-slate-700 hover:bg-slate-200/70 dark:text-slate-300 dark:hover:bg-slate-800/70"
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => setFilter({ kind: "queue", queueId: q.id })}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left"
                  >
                    <span
                      className={`h-2 w-2 shrink-0 rounded-full ${
                        isRunning
                          ? "animate-pulse bg-emerald-500"
                          : "bg-slate-400 dark:bg-slate-600"
                      }`}
                      title={isRunning ? dict.sidebar.running : dict.sidebar.idle}
                    />
                    <span className="truncate">{q.name}</span>
                  </button>

                  <div className="flex items-center gap-1">
                    <span className="rounded-full bg-slate-200/70 px-1.5 py-0.5 text-[10px] font-medium text-slate-600 dark:bg-slate-800 dark:text-slate-400">
                      {count}
                    </span>
                    {isRunning ? (
                      <button
                        type="button"
                        onClick={() => stopQueue(q.id)}
                        title={dict.sidebar.stopQueue}
                        className="rounded p-1 text-amber-500 hover:bg-amber-500/15"
                      >
                        <Square className="h-3 w-3 fill-current" />
                      </button>
                    ) : (
                      <button
                        type="button"
                        onClick={() => startQueue(q.id)}
                        title={dict.sidebar.startQueue}
                        className="rounded p-1 text-emerald-500 opacity-75 hover:bg-emerald-500/15 group-hover:opacity-100"
                      >
                        <Play className="h-3 w-3 fill-current" />
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>

      {/* Subtle footer tip */}
      <div className="border-t border-slate-200 px-3 py-2 text-[10px] text-slate-400 dark:border-slate-800 dark:text-slate-500">
        <div className="flex items-center gap-1.5">
          <Download className="h-3 w-3 text-sky-500" />
          <span>Multi-Segment Work-Stealing</span>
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
      className={`flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-xs transition ${
        active
          ? "bg-sky-500/15 font-semibold text-sky-700 dark:bg-sky-500/20 dark:text-sky-300"
          : "text-slate-700 hover:bg-slate-200/70 dark:text-slate-300 dark:hover:bg-slate-800/70"
      }`}
    >
      <span className="flex min-w-0 items-center gap-2">
        <span className="shrink-0">{icon}</span>
        <span className="truncate">{label}</span>
      </span>
      <span
        className={`rounded-full px-1.5 py-0.5 text-[10px] font-semibold ${
          highlight
            ? "bg-sky-500/20 text-sky-600 dark:text-sky-300"
            : "bg-slate-200/70 text-slate-600 dark:bg-slate-800 dark:text-slate-400"
        }`}
      >
        {count}
      </span>
    </button>
  );
}
