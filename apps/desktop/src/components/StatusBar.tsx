import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import { formatSpeed, isActiveStatus } from "../utils/format";

export function StatusBar() {
  const lang = useDdmStore((s) => s.lang);
  const tasks = useDdmStore((s) => s.tasks);
  const progressByTask = useDdmStore((s) => s.progressByTask);
  const globalLimit = useDdmStore((s) => s.settings?.global_speed_limit_bps ?? null);
  const appInfo = useDdmStore((s) => s.appInfo);
  const openModal = useDdmStore((s) => s.openModal);

  const dict = getDict(lang);

  let activeTasks = 0;
  let activeConnections = 0;
  let totalSpeed = 0;

  for (const t of tasks) {
    if (isActiveStatus(t.status)) {
      activeTasks++;
      const snap = progressByTask[t.id];
      totalSpeed += snap?.speed_bps ?? 0;
      activeConnections += snap?.active_segments ?? t.max_segments;
    }
  }

  return (
    <footer className="flex h-7 shrink-0 items-center justify-between gap-3 border-t border-[var(--border-hairline)] bg-[var(--bg-sidebar)] px-3 text-[11px] text-[var(--text-muted)] select-none">
      {/* Left: Hairline-separated tabular readouts */}
      <div className="flex min-w-0 items-center gap-3">
        <div className="flex items-center gap-1.5">
          <span>{dict.statusBar.totalSpeed}:</span>
          <span
            className={`tabular-nums font-medium ${
              totalSpeed > 0
                ? "text-[var(--accent-fg)]"
                : "text-[var(--text-primary)]"
            }`}
          >
            {formatSpeed(totalSpeed)}
          </span>
        </div>

        <span className="h-3 w-px bg-[var(--border-hairline)]" />

        <div className="flex items-center gap-1.5">
          <span>{dict.statusBar.activeLabel}:</span>
          <span className="tabular-nums font-medium text-[var(--text-primary)]">
            {activeTasks}
          </span>
          {activeConnections > 0 && (
            <span className="hidden tabular-nums text-[var(--text-muted)] sm:inline">
              ({activeConnections})
            </span>
          )}
        </div>

        <span className="hidden h-3 w-px bg-[var(--border-hairline)] md:inline-block" />

        <button
          type="button"
          onClick={() => openModal({ type: "settings", tab: "connection" })}
          title={dict.toolbar.speedLimit}
          className="hidden items-center gap-1.5 transition hover:text-[var(--text-primary)] md:inline-flex"
        >
          <span>{dict.statusBar.globalCap}:</span>
          <span
            className={`tabular-nums font-medium ${
              globalLimit
                ? "text-[var(--accent-fg)]"
                : "text-[var(--text-primary)]"
            }`}
          >
            {globalLimit ? formatSpeed(globalLimit) : dict.statusBar.unlimited}
          </span>
        </button>
      </div>

      {/* Right: Static-dot Bridge & FFmpeg status */}
      <div className="flex shrink-0 items-center gap-3">
        <button
          type="button"
          onClick={() => openModal({ type: "settings", tab: "browser" })}
          title={appInfo?.http_bridge_addr ?? "127.0.0.1:17420"}
          className="inline-flex items-center gap-1.5 transition hover:text-[var(--text-primary)]"
        >
          <span
            className={`h-1.5 w-1.5 rounded-full ${
              appInfo?.bridge_running
                ? "bg-[var(--status-success)]"
                : "bg-[var(--text-faint)]"
            }`}
          />
          <span>
            {appInfo?.bridge_running
              ? dict.statusBar.bridgeConnected
              : dict.statusBar.bridgeOffline}
          </span>
        </button>

        <span className="h-3 w-px bg-[var(--border-hairline)]" />

        <button
          type="button"
          onClick={() => openModal({ type: "settings", tab: "post" })}
          title={dict.settingsModal.post.ffmpegDetected}
          className="inline-flex items-center gap-1.5 transition hover:text-[var(--text-primary)]"
        >
          <span
            className={`h-1.5 w-1.5 rounded-full ${
              appInfo?.ffmpeg_available
                ? "bg-[var(--status-success)]"
                : "bg-[var(--status-warning)]"
            }`}
          />
          <span>
            {appInfo?.ffmpeg_available
              ? dict.statusBar.ffmpegReady
              : dict.statusBar.ffmpegMissing}
          </span>
        </button>
      </div>
    </footer>
  );
}
