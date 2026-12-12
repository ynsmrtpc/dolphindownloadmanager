import { useEffect, useRef, useState } from "react";
import {
  CalendarClock,
  Gauge,
  Globe,
  Languages,
  Layers,
  Moon,
  Pause,
  PauseCircle,
  Play,
  Plus,
  Search,
  Settings,
  Sun,
  Trash2,
  X,
} from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import { formatSpeed, isActiveStatus } from "../utils/format";

const SPEED_PRESETS_KB = [
  { label: "512 KB/s", bps: 512 * 1024 },
  { label: "1 MB/s", bps: 1024 * 1024 },
  { label: "5 MB/s", bps: 5 * 1024 * 1024 },
  { label: "10 MB/s", bps: 10 * 1024 * 1024 },
  { label: "25 MB/s", bps: 25 * 1024 * 1024 },
];

export function Toolbar() {
  const lang = useDdmStore((s) => s.lang);
  const theme = useDdmStore((s) => s.theme);
  const tasks = useDdmStore((s) => s.tasks);
  const selectedIds = useDdmStore((s) => s.selectedIds);
  const searchQuery = useDdmStore((s) => s.searchQuery);
  const globalLimit = useDdmStore((s) => s.settings?.global_speed_limit_bps ?? null);

  const openModal = useDdmStore((s) => s.openModal);
  const resumeDownload = useDdmStore((s) => s.resumeDownload);
  const pauseDownload = useDdmStore((s) => s.pauseDownload);
  const pauseAll = useDdmStore((s) => s.pauseAll);
  const cancelDownloads = useDdmStore((s) => s.cancelDownloads);
  const setGlobalSpeedLimit = useDdmStore((s) => s.setGlobalSpeedLimit);
  const setSearchQuery = useDdmStore((s) => s.setSearchQuery);
  const toggleTheme = useDdmStore((s) => s.toggleTheme);
  const setLang = useDdmStore((s) => s.setLang);

  const dict = getDict(lang);

  const [speedOpen, setSpeedOpen] = useState(false);
  const [customKb, setCustomKb] = useState(
    globalLimit ? String(Math.round(globalLimit / 1024)) : "",
  );
  const popoverRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setCustomKb(globalLimit ? String(Math.round(globalLimit / 1024)) : "");
  }, [globalLimit]);

  useEffect(() => {
    if (!speedOpen) return;
    const handleClick = (e: MouseEvent) => {
      if (popoverRef.current && !popoverRef.current.contains(e.target as Node)) {
        setSpeedOpen(false);
      }
    };
    window.addEventListener("mousedown", handleClick);
    return () => window.removeEventListener("mousedown", handleClick);
  }, [speedOpen]);

  const selectedTasks = tasks.filter((t) => selectedIds.includes(t.id));
  const canResume = selectedTasks.some(
    (t) =>
      t.status === "paused" ||
      t.status === "queued" ||
      t.status === "pending" ||
      t.status === "failed",
  );
  const canPause = selectedTasks.some((t) => isActiveStatus(t.status));
  const hasAnyActive = tasks.some((t) => isActiveStatus(t.status));

  const handleResumeSelected = async () => {
    for (const t of selectedTasks) {
      if (!isActiveStatus(t.status) && t.status !== "completed") {
        await resumeDownload(t.id);
      }
    }
  };

  const handlePauseSelected = async () => {
    for (const t of selectedTasks) {
      if (isActiveStatus(t.status)) {
        await pauseDownload(t.id);
      }
    }
  };

  const handleDeleteSelected = async () => {
    if (selectedIds.length === 0) return;
    await cancelDownloads(selectedIds, false);
  };

  const handleApplyCustomSpeed = async () => {
    const val = Number(customKb.trim());
    if (!customKb.trim() || Number.isNaN(val) || val <= 0) {
      await setGlobalSpeedLimit(null);
    } else {
      await setGlobalSpeedLimit(Math.round(val * 1024));
    }
    setSpeedOpen(false);
  };

  return (
    <header className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-200 bg-white px-3 py-2 dark:border-slate-800 dark:bg-slate-900">
      {/* Primary Actions */}
      <div className="flex flex-wrap items-center gap-1">
        <button
          type="button"
          onClick={() => openModal({ type: "add_download" })}
          className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-3 py-1.5 text-xs font-semibold text-white shadow-xs transition hover:bg-sky-500 active:scale-[0.98]"
          title="Cmd/Ctrl + N"
        >
          <Plus className="h-4 w-4" />
          <span>{dict.toolbar.addUrl}</span>
        </button>

        <div className="mx-1 h-5 w-px bg-slate-200 dark:bg-slate-800" />

        <ToolbarButton
          icon={<Play className="h-3.5 w-3.5 text-emerald-500" />}
          label={dict.toolbar.resume}
          disabled={!canResume}
          onClick={handleResumeSelected}
        />
        <ToolbarButton
          icon={<Pause className="h-3.5 w-3.5 text-amber-500" />}
          label={dict.toolbar.pause}
          disabled={!canPause}
          onClick={handlePauseSelected}
        />
        <ToolbarButton
          icon={<PauseCircle className="h-3.5 w-3.5 text-amber-400" />}
          label={dict.toolbar.pauseAll}
          disabled={!hasAnyActive}
          onClick={() => pauseAll()}
        />
        <ToolbarButton
          icon={<Trash2 className="h-3.5 w-3.5 text-rose-500" />}
          label={dict.toolbar.delete}
          disabled={selectedIds.length === 0}
          onClick={handleDeleteSelected}
        />

        <div className="mx-1 h-5 w-px bg-slate-200 dark:bg-slate-800" />

        {/* Global Speed Limiter Popover */}
        <div className="relative" ref={popoverRef}>
          <button
            type="button"
            onClick={() => setSpeedOpen((v) => !v)}
            className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-xs font-medium transition ${
              globalLimit
                ? "border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-300"
                : "border-transparent text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
            }`}
          >
            <Gauge className="h-3.5 w-3.5 text-sky-500" />
            <span>
              {globalLimit ? formatSpeed(globalLimit) : dict.toolbar.speedLimit}
            </span>
          </button>

          {speedOpen && (
            <div className="absolute left-0 top-full z-40 mt-1.5 w-60 rounded-xl border border-slate-200 bg-white p-3 shadow-xl dark:border-slate-700 dark:bg-slate-900">
              <div className="mb-2 flex items-center justify-between">
                <span className="text-xs font-semibold text-slate-800 dark:text-slate-200">
                  {dict.toolbar.speedLimit}
                </span>
                <button
                  type="button"
                  onClick={async () => {
                    await setGlobalSpeedLimit(null);
                    setSpeedOpen(false);
                  }}
                  className={`rounded px-2 py-0.5 text-[11px] font-medium ${
                    !globalLimit
                      ? "bg-sky-600 text-white"
                      : "bg-slate-100 text-slate-600 hover:bg-slate-200 dark:bg-slate-800 dark:text-slate-300"
                  }`}
                >
                  {dict.toolbar.unlimited}
                </button>
              </div>

              <div className="grid grid-cols-2 gap-1.5">
                {SPEED_PRESETS_KB.map((preset) => (
                  <button
                    key={preset.label}
                    type="button"
                    onClick={async () => {
                      await setGlobalSpeedLimit(preset.bps);
                      setSpeedOpen(false);
                    }}
                    className={`rounded-md border px-2 py-1 text-xs transition ${
                      globalLimit === preset.bps
                        ? "border-sky-500 bg-sky-500/15 font-semibold text-sky-600 dark:text-sky-300"
                        : "border-slate-200 text-slate-700 hover:bg-slate-50 dark:border-slate-800 dark:text-slate-300 dark:hover:bg-slate-800"
                    }`}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>

              <div className="mt-2.5 border-t border-slate-200 pt-2.5 dark:border-slate-800">
                <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                  {dict.toolbar.customSpeed}
                </label>
                <div className="flex gap-1.5">
                  <input
                    type="number"
                    min={0}
                    value={customKb}
                    onChange={(e) => setCustomKb(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") handleApplyCustomSpeed();
                    }}
                    placeholder="2048"
                    className="w-full rounded-md border border-slate-300 bg-white px-2 py-1 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
                  />
                  <button
                    type="button"
                    onClick={handleApplyCustomSpeed}
                    className="rounded-md bg-sky-600 px-2.5 py-1 text-xs font-medium text-white hover:bg-sky-500"
                  >
                    {dict.toolbar.apply}
                  </button>
                </div>
              </div>
            </div>
          )}
        </div>

        <ToolbarButton
          icon={<Layers className="h-3.5 w-3.5 text-cyan-500" />}
          label={dict.toolbar.batch}
          onClick={() => openModal({ type: "batch_download" })}
        />
        <ToolbarButton
          icon={<Globe className="h-3.5 w-3.5 text-indigo-500" />}
          label={dict.toolbar.grabber}
          onClick={() => openModal({ type: "site_grabber" })}
        />
        <ToolbarButton
          icon={<CalendarClock className="h-3.5 w-3.5 text-teal-500" />}
          label={dict.toolbar.scheduler}
          onClick={() => openModal({ type: "scheduler" })}
        />
        <ToolbarButton
          icon={<Settings className="h-3.5 w-3.5 text-slate-400" />}
          label={dict.toolbar.settings}
          onClick={() => openModal({ type: "settings" })}
        />
      </div>

      {/* Right side: Search + Theme + Lang */}
      <div className="flex items-center gap-2">
        <div className="relative">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
          <input
            type="text"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder={dict.toolbar.searchPlaceholder}
            className="w-52 rounded-lg border border-slate-200 bg-slate-50 py-1.5 pl-8 pr-7 text-xs text-slate-900 placeholder-slate-400 outline-none transition focus:w-64 focus:border-sky-500 focus:bg-white dark:border-slate-800 dark:bg-slate-950 dark:text-slate-100 dark:placeholder-slate-500 dark:focus:bg-slate-950"
          />
          {searchQuery && (
            <button
              type="button"
              onClick={() => setSearchQuery("")}
              className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-600 dark:hover:text-slate-200"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>

        <button
          type="button"
          onClick={toggleTheme}
          title={dict.toolbar.toggleTheme}
          className="rounded-lg border border-slate-200 bg-slate-50 p-1.5 text-slate-600 transition hover:bg-slate-100 dark:border-slate-800 dark:bg-slate-950 dark:text-slate-300 dark:hover:bg-slate-800"
        >
          {theme === "dark" ? (
            <Sun className="h-4 w-4 text-amber-400" />
          ) : (
            <Moon className="h-4 w-4 text-slate-700" />
          )}
        </button>

        <button
          type="button"
          onClick={() => setLang(lang === "tr" ? "en" : "tr")}
          title={dict.toolbar.language}
          className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-slate-50 px-2 py-1.5 text-xs font-semibold text-slate-700 transition hover:bg-slate-100 dark:border-slate-800 dark:bg-slate-950 dark:text-slate-200 dark:hover:bg-slate-800"
        >
          <Languages className="h-3.5 w-3.5 text-sky-500" />
          <span>{lang.toUpperCase()}</span>
        </button>
      </div>
    </header>
  );
}

function ToolbarButton({
  icon,
  label,
  disabled,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs font-medium text-slate-700 transition hover:bg-slate-100 disabled:cursor-not-allowed disabled:opacity-40 dark:text-slate-200 dark:hover:bg-slate-800"
    >
      {icon}
      <span className="hidden xl:inline">{label}</span>
    </button>
  );
}
