import { useMemo, useState } from "react";
import { Download, Globe, Loader2, Play, Search, Square } from "lucide-react";
import { getDict, interpolate } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type { GrabberConfig } from "../types/ddm";
import { formatBytes } from "../utils/format";
import { ModalShell } from "./ui/ModalShell";

const PRESETS = {
  images: ["png", "jpg", "jpeg", "gif", "webp", "svg"],
  videos: ["mp4", "mkv", "webm", "mov", "avi", "m4v"],
  docs: ["pdf", "doc", "docx", "xlsx", "pptx", "epub", "txt"],
  archives: ["zip", "rar", "7z", "tar", "gz", "xz", "iso"],
  audio: ["mp3", "flac", "wav", "aac", "ogg", "m4a"],
};

export function SiteGrabberModal({ onClose }: { onClose: () => void }) {
  const lang = useDdmStore((s) => s.lang);
  const grabber = useDdmStore((s) => s.grabber);
  const settings = useDdmStore((s) => s.settings);
  const startSiteGrab = useDdmStore((s) => s.startSiteGrab);
  const cancelSiteGrab = useDdmStore((s) => s.cancelSiteGrab);
  const addBatchDownloads = useDdmStore((s) => s.addBatchDownloads);

  const dict = getDict(lang);

  const [startUrl, setStartUrl] = useState("https://example.com/downloads/");
  const [maxDepth, setMaxDepth] = useState(2);
  const [sameDomainOnly, setSameDomainOnly] = useState(true);
  const [includeSubdomains, setIncludeSubdomains] = useState(false);
  const [preserveDirs, setPreserveDirs] = useState(true);
  const [extText, setExtText] = useState("pdf,zip,mp4,png");
  const [excludeText, setExcludeText] = useState("");
  const [resultFilter, setResultFilter] = useState("");
  const [selectedUrls, setSelectedUrls] = useState<string[]>([]);

  const filteredItems = useMemo(() => {
    const q = resultFilter.trim().toLowerCase();
    if (!q) return grabber.items;
    return grabber.items.filter(
      (item) =>
        item.filename.toLowerCase().includes(q) ||
        item.url.toLowerCase().includes(q) ||
        (item.extension ?? "").toLowerCase().includes(q),
    );
  }, [grabber.items, resultFilter]);

  const applyPreset = (exts: string[]) => {
    setExtText(exts.join(","));
  };

  const handleStartCrawl = async () => {
    const trimmed = startUrl.trim();
    if (!trimmed) return;
    setSelectedUrls([]);
    const allowed_extensions = extText
      .split(",")
      .map((s) => s.trim().replace(/^\./, "").toLowerCase())
      .filter(Boolean);
    const exclude_patterns = excludeText
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter(Boolean);

    const config: GrabberConfig = {
      start_url: trimmed,
      max_depth: maxDepth,
      same_domain_only: sameDomainOnly,
      include_subdomains: includeSubdomains,
      allowed_extensions,
      exclude_patterns,
      max_files: 1000,
      concurrency: 4,
      headers: {},
      cookies: null,
      user_agent: null,
      preserve_directory_structure: preserveDirs,
      timeout_secs: 30,
    };

    await startSiteGrab(config);
  };

  const toggleUrl = (url: string) => {
    setSelectedUrls((prev) =>
      prev.includes(url) ? prev.filter((u) => u !== url) : [...prev, url],
    );
  };

  const handleDownloadSelected = async () => {
    if (selectedUrls.length === 0) return;
    const count = await addBatchDownloads({
      urls: selectedUrls,
      saveDir: settings?.default_download_dir ?? null,
      categoryId: null,
      queueId: "main",
      startImmediately: true,
    });
    if (count > 0) onClose();
  };

  return (
    <ModalShell
      title={dict.grabberModal.title}
      icon={<Globe className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-4xl"
      onClose={() => {
        if (grabber.running) cancelSiteGrab();
        onClose();
      }}
      footer={
        <div className="flex w-full items-center justify-between">
          <span className="text-xs text-slate-500 dark:text-slate-400">
            {interpolate(dict.grabberModal.foundCount, {
              count: grabber.items.length,
            })}
            {grabber.error && (
              <span className="ml-2 text-rose-500">• {grabber.error}</span>
            )}
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => {
                if (grabber.running) cancelSiteGrab();
                onClose();
              }}
              className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
            >
              {dict.batchModal.close}
            </button>
            <button
              type="button"
              disabled={selectedUrls.length === 0}
              onClick={handleDownloadSelected}
              className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-500 disabled:opacity-40"
            >
              <Download className="h-3.5 w-3.5" />
              {interpolate(dict.grabberModal.downloadSelected, {
                count: selectedUrls.length,
              })}
            </button>
          </div>
        </div>
      }
    >
      <div className="space-y-4">
        {/* Crawl Form */}
        <div className="grid gap-3 rounded-xl border border-slate-200 bg-slate-50/70 p-3.5 md:grid-cols-12 dark:border-slate-800 dark:bg-slate-950/70">
          <div className="md:col-span-7">
            <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
              {dict.grabberModal.startUrl}
            </label>
            <input
              type="url"
              value={startUrl}
              onChange={(e) => setStartUrl(e.target.value)}
              className="w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
            />
          </div>

          <div className="md:col-span-3">
            <div className="mb-1 flex items-center justify-between text-xs font-medium text-slate-700 dark:text-slate-300">
              <span>{dict.grabberModal.maxDepth}</span>
              <span className="font-mono font-bold text-sky-500">{maxDepth}</span>
            </div>
            <input
              type="range"
              min={0}
              max={5}
              value={maxDepth}
              onChange={(e) => setMaxDepth(Number(e.target.value))}
              className="mt-1.5 w-full accent-sky-500"
            />
          </div>

          <div className="flex items-end md:col-span-2">
            {grabber.running ? (
              <button
                type="button"
                onClick={cancelSiteGrab}
                className="inline-flex w-full items-center justify-center gap-1.5 rounded-lg bg-rose-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-rose-500"
              >
                <Square className="h-3.5 w-3.5 fill-current" />
                {dict.grabberModal.stopCrawl}
              </button>
            ) : (
              <button
                type="button"
                onClick={handleStartCrawl}
                className="inline-flex w-full items-center justify-center gap-1.5 rounded-lg bg-sky-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-sky-500"
              >
                <Play className="h-3.5 w-3.5 fill-current" />
                {dict.grabberModal.startCrawl}
              </button>
            )}
          </div>

          {/* Checkboxes */}
          <div className="flex flex-wrap gap-4 text-xs text-slate-700 md:col-span-12 dark:text-slate-300">
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={sameDomainOnly}
                onChange={(e) => setSameDomainOnly(e.target.checked)}
                className="accent-sky-500"
              />
              {dict.grabberModal.sameDomain}
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={includeSubdomains}
                onChange={(e) => setIncludeSubdomains(e.target.checked)}
                className="accent-sky-500"
              />
              {dict.grabberModal.includeSubdomains}
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={preserveDirs}
                onChange={(e) => setPreserveDirs(e.target.checked)}
                className="accent-sky-500"
              />
              {dict.grabberModal.preserveDirs}
            </label>
          </div>

          {/* Extension Presets & Custom */}
          <div className="space-y-2 md:col-span-8">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-[11px] font-medium text-slate-500">
                {dict.grabberModal.presets}:
              </span>
              <PresetBtn
                label={dict.grabberModal.presetImages}
                onClick={() => applyPreset(PRESETS.images)}
              />
              <PresetBtn
                label={dict.grabberModal.presetVideos}
                onClick={() => applyPreset(PRESETS.videos)}
              />
              <PresetBtn
                label={dict.grabberModal.presetDocs}
                onClick={() => applyPreset(PRESETS.docs)}
              />
              <PresetBtn
                label={dict.grabberModal.presetArchives}
                onClick={() => applyPreset(PRESETS.archives)}
              />
              <PresetBtn
                label={dict.grabberModal.presetAudio}
                onClick={() => applyPreset(PRESETS.audio)}
              />
              <PresetBtn
                label={dict.grabberModal.presetAll}
                onClick={() => applyPreset([])}
              />
            </div>
            <input
              type="text"
              value={extText}
              onChange={(e) => setExtText(e.target.value)}
              placeholder={dict.grabberModal.customExt}
              className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
            />
          </div>

          <div className="md:col-span-4">
            <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
              {dict.grabberModal.excludeRegex}
            </label>
            <textarea
              rows={2}
              value={excludeText}
              onChange={(e) => setExcludeText(e.target.value)}
              placeholder="thumbnail|ads"
              className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
            />
          </div>
        </div>

        {/* Results Toolbar */}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="relative flex-1 sm:max-w-xs">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
            <input
              type="text"
              value={resultFilter}
              onChange={(e) => setResultFilter(e.target.value)}
              placeholder={dict.grabberModal.filterResults}
              className="w-full rounded-lg border border-slate-300 bg-white py-1.5 pl-8 pr-3 text-xs dark:border-slate-700 dark:bg-slate-950"
            />
          </div>

          <div className="flex items-center gap-2 text-xs">
            {grabber.running && (
              <span className="inline-flex items-center gap-1.5 text-sky-500">
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              </span>
            )}
            <button
              type="button"
              onClick={() => setSelectedUrls(filteredItems.map((i) => i.url))}
              className="rounded-md border border-slate-300 px-2.5 py-1 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              {dict.grabberModal.selectAll}
            </button>
            <button
              type="button"
              onClick={() => setSelectedUrls([])}
              className="rounded-md border border-slate-300 px-2.5 py-1 text-xs hover:bg-slate-100 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              {dict.grabberModal.deselectAll}
            </button>
          </div>
        </div>

        {/* Live Discovered Files List */}
        <div className="max-h-64 overflow-auto rounded-xl border border-slate-200 dark:border-slate-800">
          {filteredItems.length === 0 ? (
            <div className="p-8 text-center text-xs text-slate-400">
              {dict.grabberModal.noResults}
            </div>
          ) : (
            <table className="w-full text-left text-xs">
              <thead className="sticky top-0 bg-slate-100 text-[10px] font-semibold text-slate-500 uppercase dark:bg-slate-900 dark:text-slate-400">
                <tr>
                  <th className="w-8 px-3 py-2">
                    <input
                      type="checkbox"
                      checked={
                        filteredItems.length > 0 &&
                        filteredItems.every((i) => selectedUrls.includes(i.url))
                      }
                      onChange={(e) =>
                        setSelectedUrls(
                          e.target.checked ? filteredItems.map((i) => i.url) : [],
                        )
                      }
                      className="accent-sky-500"
                    />
                  </th>
                  <th className="px-3 py-2">{dict.grabberModal.colFile}</th>
                  <th className="px-3 py-2">{dict.grabberModal.colType}</th>
                  <th className="px-3 py-2 text-right">{dict.grabberModal.colSize}</th>
                  <th className="px-3 py-2 text-right">{dict.grabberModal.colDepth}</th>
                  <th className="px-3 py-2">{dict.grabberModal.colSource}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100 dark:divide-slate-900">
                {filteredItems.map((item) => {
                  const checked = selectedUrls.includes(item.url);
                  return (
                    <tr
                      key={item.url}
                      onClick={() => toggleUrl(item.url)}
                      className={`cursor-pointer transition ${
                        checked
                          ? "bg-sky-500/10"
                          : "hover:bg-slate-50 dark:hover:bg-slate-900/50"
                      }`}
                    >
                      <td className="px-3 py-2">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => {}}
                          className="accent-sky-500"
                        />
                      </td>
                      <td className="max-w-xs px-3 py-2">
                        <div className="truncate font-medium text-slate-800 dark:text-slate-100">
                          {item.filename}
                        </div>
                        <div className="truncate text-[10px] text-slate-400">
                          {item.url}
                        </div>
                      </td>
                      <td className="px-3 py-2 font-mono text-[11px] uppercase text-slate-500">
                        {item.extension ?? "—"}
                      </td>
                      <td className="px-3 py-2 text-right font-mono text-[11px] text-slate-600 dark:text-slate-300">
                        {formatBytes(item.size_bytes)}
                      </td>
                      <td className="px-3 py-2 text-right font-mono text-[11px] text-slate-500">
                        {item.depth}
                      </td>
                      <td className="px-3 py-2 font-mono text-[10px] text-slate-400">
                        &lt;{item.source_tag}&gt;
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </div>
      </div>
    </ModalShell>
  );
}

function PresetBtn({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="rounded-md border border-slate-300 bg-white px-2 py-0.5 text-[11px] font-medium text-slate-600 hover:border-sky-500 hover:text-sky-600 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-300 dark:hover:text-sky-400"
    >
      {label}
    </button>
  );
}
