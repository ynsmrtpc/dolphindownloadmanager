import { Activity, Film, Gauge, PlugZap, Wifi } from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import { formatSpeed, isActiveStatus } from "../utils/format";

export function StatusBar() {
  const lang = useDdmStore((s) => s.lang);
  const tasks = useDdmStore((s) => s.tasks);
  const progressByTask = useDdmStore((s) => s.progressByTask);
  const globalSpeedHistory = useDdmStore((s) => s.globalSpeedHistory);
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

  // Build SVG sparkline path from globalSpeedHistory (60 points)
  const maxVal = Math.max(1024, ...globalSpeedHistory);
  const width = 96;
  const height = 20;
  const pts = globalSpeedHistory.map((val, idx) => {
    const x = (idx / Math.max(1, globalSpeedHistory.length - 1)) * width;
    const y = height - (val / maxVal) * (height - 3) - 1.5;
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });
  const linePath = `M ${pts.join(" L ")}`;
  const areaPath = `${linePath} L ${width},${height} L 0,${height} Z`;

  return (
    <footer className="flex flex-wrap items-center justify-between gap-3 border-t border-slate-200 bg-slate-50 px-3.5 py-1.5 text-[11px] text-slate-600 dark:border-slate-800 dark:bg-slate-900 dark:text-slate-400">
      <div className="flex items-center gap-4">
        {/* Live Total Speed + Sparkline */}
        <div className="flex items-center gap-2">
          <Activity className="h-3.5 w-3.5 text-sky-500" />
          <span className="text-slate-500 dark:text-slate-400">
            {dict.statusBar.totalSpeed}:
          </span>
          <span className="min-w-[72px] font-mono font-semibold text-sky-600 dark:text-sky-400">
            {formatSpeed(totalSpeed)}
          </span>
          <svg
            width={width}
            height={height}
            viewBox={`0 0 ${width} ${height}`}
            className="hidden overflow-visible rounded bg-slate-200/60 sm:block dark:bg-slate-950/80"
          >
            <path d={areaPath} fill="rgba(14, 165, 233, 0.18)" />
            <path
              d={linePath}
              fill="none"
              stroke="rgb(14, 165, 233)"
              strokeWidth="1.5"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        </div>

        <div className="h-3.5 w-px bg-slate-200 dark:bg-slate-800" />

        {/* Active Tasks & Connections */}
        <div className="flex items-center gap-1.5">
          <Wifi className="h-3.5 w-3.5 text-emerald-500" />
          <span>
            {dict.statusBar.activeTasks}:{" "}
            <strong className="font-mono text-slate-800 dark:text-slate-200">
              {activeTasks}
            </strong>
          </span>
          <span className="text-slate-300 dark:text-slate-700">•</span>
          <span>
            {dict.statusBar.activeConnections}:{" "}
            <strong className="font-mono text-slate-800 dark:text-slate-200">
              {activeConnections}
            </strong>
          </span>
        </div>

        {/* Global Speed Cap Pill */}
        <button
          type="button"
          onClick={() => openModal({ type: "settings", tab: "connection" })}
          className={`hidden items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-medium transition md:inline-flex ${
            globalLimit
              ? "border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-300"
              : "border-slate-200 bg-white text-slate-500 hover:border-slate-300 dark:border-slate-800 dark:bg-slate-950 dark:text-slate-400"
          }`}
        >
          <Gauge className="h-3 w-3" />
          <span>
            {dict.statusBar.globalCap}:{" "}
            {globalLimit ? formatSpeed(globalLimit) : dict.statusBar.unlimited}
          </span>
        </button>
      </div>

      {/* Right badges: Browser Bridge & FFmpeg */}
      <div className="flex items-center gap-2.5">
        <button
          type="button"
          onClick={() => openModal({ type: "settings", tab: "browser" })}
          className="inline-flex items-center gap-1.5 rounded-full border border-slate-200 bg-white px-2.5 py-0.5 text-[10px] font-medium transition hover:border-sky-500/50 dark:border-slate-800 dark:bg-slate-950"
        >
          <PlugZap
            className={`h-3 w-3 ${
              appInfo?.bridge_running ? "text-emerald-500" : "text-slate-400"
            }`}
          />
          <span>
            {appInfo?.bridge_running
              ? `${dict.statusBar.bridgeConnected} (${appInfo.http_bridge_addr})`
              : dict.statusBar.bridgeOffline}
          </span>
        </button>

        <button
          type="button"
          onClick={() => openModal({ type: "settings", tab: "post" })}
          className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 text-[10px] font-medium ${
            appInfo?.ffmpeg_available
              ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300"
              : "border-amber-500/30 bg-amber-500/10 text-amber-700 dark:text-amber-300"
          }`}
        >
          <Film className="h-3 w-3" />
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
