import { useEffect, useRef, useState } from "react";
import {
  CalendarClock,
  Gauge,
  Globe,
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
  const searchInputRef = useRef<HTMLInputElement>(null);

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

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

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
    <header className="flex h-11 shrink-0 items-center justify-between gap-2 border-b border-[var(--border-hairline)] bg-[var(--bg-sidebar)] px-3 select-none">
      {/* Left: Primary CTA + Grouped Selection & Utility Actions */}
      <div className="flex min-w-0 items-center gap-1">
        <button
          type="button"
          onClick={() => openModal({ type: "add_download" })}
          title={`${dict.toolbar.addUrl} (⌘N)`}
          className="inline-flex h-[30px] shrink-0 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-2.5 text-xs font-medium text-white transition hover:bg-[var(--accent-solid-hover)]"
        >
          <Plus className="h-3.5 w-3.5" />
          <span>{dict.toolbar.addUrl}</span>
        </button>

        <div className="mx-1.5 h-4 w-px bg-[var(--border-hairline)]" />

        <ToolbarButton
          icon={<Play className="h-3.5 w-3.5" />}
          label={dict.toolbar.resume}
          title={dict.toolbar.resume}
          disabled={!canResume}
          onClick={handleResumeSelected}
        />
        <ToolbarButton
          icon={<Pause className="h-3.5 w-3.5" />}
          label={dict.toolbar.pause}
          title={dict.toolbar.pause}
          disabled={!canPause}
          onClick={handlePauseSelected}
        />
        <ToolbarButton
          icon={<PauseCircle className="h-3.5 w-3.5" />}
          label={dict.toolbar.pauseAll}
          title={dict.toolbar.pauseAll}
          disabled={!hasAnyActive}
          onClick={() => pauseAll()}
        />
        <ToolbarButton
          icon={<Trash2 className="h-3.5 w-3.5" />}
          label={dict.toolbar.delete}
          title={dict.toolbar.delete}
          disabled={selectedIds.length === 0}
          onClick={handleDeleteSelected}
        />

        <div className="mx-1.5 h-4 w-px bg-[var(--border-hairline)]" />

        {/* Global Speed Limiter Popover */}
        <div className="relative" ref={popoverRef}>
          <button
            type="button"
            title={dict.toolbar.speedLimit}
            onClick={() => setSpeedOpen((v) => !v)}
            className={`inline-flex h-[30px] items-center gap-1.5 rounded-md border px-2 text-xs font-medium transition ${
              globalLimit
                ? "border-[var(--accent-border)] bg-[var(--accent-subtle)] text-[var(--accent-fg)]"
                : "border-transparent text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
            }`}
          >
            <Gauge className="h-3.5 w-3.5" />
            <span className={globalLimit ? "tabular-nums" : "hidden xl:inline"}>
              {globalLimit ? formatSpeed(globalLimit) : dict.toolbar.speedLimit}
            </span>
          </button>

          {speedOpen && (
            <div className="absolute left-0 top-full z-40 mt-1.5 w-60 rounded-lg border border-[var(--border-control)] bg-[var(--bg-elevated)] p-3 shadow-xl">
              <div className="mb-2 flex items-center justify-between">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {dict.toolbar.speedLimit}
                </span>
                <button
                  type="button"
                  onClick={async () => {
                    await setGlobalSpeedLimit(null);
                    setSpeedOpen(false);
                  }}
                  className={`rounded px-2 py-0.5 text-[11px] font-medium transition ${
                    !globalLimit
                      ? "bg-[var(--accent-solid)] text-white"
                      : "bg-[var(--bg-surface-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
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
                    className={`rounded-md border px-2 py-1 text-xs tabular-nums transition ${
                      globalLimit === preset.bps
                        ? "border-[var(--accent-border)] bg-[var(--accent-subtle)] font-semibold text-[var(--accent-fg)]"
                        : "border-[var(--border-hairline)] text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>

              <div className="mt-2.5 border-t border-[var(--border-hairline)] pt-2.5">
                <label className="mb-1 block text-[11px] text-[var(--text-muted)]">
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
                    className="ddm-input tabular-nums"
                  />
                  <button
                    type="button"
                    onClick={handleApplyCustomSpeed}
                    className="h-8 shrink-0 rounded-md bg-[var(--accent-solid)] px-2.5 text-xs font-medium text-white transition hover:bg-[var(--accent-solid-hover)]"
                  >
                    {dict.toolbar.apply}
                  </button>
                </div>
              </div>
            </div>
          )}
        </div>

        <ToolbarButton
          icon={<Layers className="h-3.5 w-3.5" />}
          label={dict.toolbar.batch}
          title={dict.toolbar.batch}
          onClick={() => openModal({ type: "batch_download" })}
        />
        <ToolbarButton
          icon={<Globe className="h-3.5 w-3.5" />}
          label={dict.toolbar.grabber}
          title={dict.toolbar.grabber}
          onClick={() => openModal({ type: "site_grabber" })}
        />
        <ToolbarButton
          icon={<CalendarClock className="h-3.5 w-3.5" />}
          label={dict.toolbar.scheduler}
          title={dict.toolbar.scheduler}
          onClick={() => openModal({ type: "scheduler" })}
        />
      </div>

      {/* Right: Search (⌘F), Theme, Lang, Settings */}
      <div className="flex shrink-0 items-center gap-1.5">
        <div className="relative">
          <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]" />
          <input
            ref={searchInputRef}
            type="text"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder={dict.toolbar.searchPlaceholder}
            title={`${dict.toolbar.searchPlaceholder} (⌘F)`}
            className="h-[30px] w-44 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] pl-8 pr-7 text-xs text-[var(--text-primary)] placeholder-[var(--text-faint)] outline-none transition-all focus:w-56 focus:border-[var(--border-focus)]"
          />
          {searchQuery ? (
            <button
              type="button"
              onClick={() => setSearchQuery("")}
              title="Temizle"
              className="absolute right-2 top-1/2 -translate-y-1/2 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          ) : (
            <span className="pointer-events-none absolute right-2 top-1/2 hidden -translate-y-1/2 rounded border border-[var(--border-hairline)] px-1 text-[10px] text-[var(--text-faint)] sm:inline">
              ⌘F
            </span>
          )}
        </div>

        <button
          type="button"
          onClick={toggleTheme}
          title={dict.toolbar.toggleTheme}
          className="inline-flex h-[30px] w-[30px] items-center justify-center rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
        >
          {theme === "dark" ? (
            <Sun className="h-3.5 w-3.5" />
          ) : (
            <Moon className="h-3.5 w-3.5" />
          )}
        </button>

        <button
          type="button"
          onClick={() => setLang(lang === "tr" ? "en" : "tr")}
          title={dict.toolbar.language}
          className="inline-flex h-[30px] items-center justify-center rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-2 text-[11px] font-semibold text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
        >
          {lang.toUpperCase()}
        </button>

        <button
          type="button"
          onClick={() => openModal({ type: "settings" })}
          title={dict.toolbar.settings}
          className="inline-flex h-[30px] w-[30px] items-center justify-center rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
        >
          <Settings className="h-3.5 w-3.5" />
        </button>
      </div>
    </header>
  );
}

function ToolbarButton({
  icon,
  label,
  title,
  disabled,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  title: string;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      title={title}
      disabled={disabled}
      onClick={onClick}
      className="inline-flex h-[30px] items-center gap-1.5 rounded-md px-2 text-xs font-medium text-[var(--text-secondary)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)] disabled:cursor-not-allowed disabled:opacity-35"
    >
      <span className="shrink-0">{icon}</span>
      <span className="hidden xl:inline">{label}</span>
    </button>
  );
}
