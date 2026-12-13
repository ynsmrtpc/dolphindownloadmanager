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
      icon={<Globe className="h-4 w-4" />}
      maxWidthClass="max-w-4xl"
      onClose={() => {
        if (grabber.running) cancelSiteGrab();
        onClose();
      }}
      footer={
        <div className="flex w-full items-center justify-between">
          <span className="tabular-nums text-xs text-[var(--text-muted)]">
            {interpolate(dict.grabberModal.foundCount, {
              count: grabber.items.length,
            })}
            {grabber.error && (
              <span className="ml-2 text-[var(--status-danger)]">
                · {grabber.error}
              </span>
            )}
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => {
                if (grabber.running) cancelSiteGrab();
                onClose();
              }}
              className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
            >
              {dict.batchModal.close}
            </button>
            <button
              type="button"
              disabled={selectedUrls.length === 0}
              onClick={handleDownloadSelected}
              className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
            >
              <Download className="h-3.5 w-3.5" />
              <span className="tabular-nums">
                {interpolate(dict.grabberModal.downloadSelected, {
                  count: selectedUrls.length,
                })}
              </span>
            </button>
          </div>
        </div>
      }
    >
      <div className="space-y-3.5">
        {/* Crawl Form */}
        <div className="grid gap-3 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-3 md:grid-cols-12">
          <div className="md:col-span-7">
            <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
              {dict.grabberModal.startUrl}
            </label>
            <input
              type="url"
              value={startUrl}
              onChange={(e) => setStartUrl(e.target.value)}
              className="ddm-input font-mono text-[11px]"
            />
          </div>

          <div className="md:col-span-3">
            <div className="mb-1.5 flex items-center justify-between text-[11px] font-medium text-[var(--text-secondary)]">
              <span>{dict.grabberModal.maxDepth}</span>
              <span className="tabular-nums font-semibold text-[var(--accent-fg)]">
                {maxDepth}
              </span>
            </div>
            <input
              type="range"
              min={0}
              max={5}
              value={maxDepth}
              onChange={(e) => setMaxDepth(Number(e.target.value))}
              className="ddm-range mt-1.5"
            />
          </div>

          <div className="flex items-end md:col-span-2">
            {grabber.running ? (
              <button
                type="button"
                onClick={cancelSiteGrab}
                className="inline-flex h-8 w-full items-center justify-center gap-1.5 rounded-md bg-[var(--status-danger)] px-3 text-xs font-medium text-white hover:opacity-90"
              >
                <Square className="h-3.5 w-3.5 fill-current" />
                {dict.grabberModal.stopCrawl}
              </button>
            ) : (
              <button
                type="button"
                onClick={handleStartCrawl}
                className="inline-flex h-8 w-full items-center justify-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)]"
              >
                <Play className="h-3.5 w-3.5 fill-current" />
                {dict.grabberModal.startCrawl}
              </button>
            )}
          </div>

          <div className="flex flex-wrap gap-4 text-xs text-[var(--text-secondary)] md:col-span-12">
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={sameDomainOnly}
                onChange={(e) => setSameDomainOnly(e.target.checked)}
                className="accent-[var(--accent-solid)]"
              />
              {dict.grabberModal.sameDomain}
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={includeSubdomains}
                onChange={(e) => setIncludeSubdomains(e.target.checked)}
                className="accent-[var(--accent-solid)]"
              />
              {dict.grabberModal.includeSubdomains}
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={preserveDirs}
                onChange={(e) => setPreserveDirs(e.target.checked)}
                className="accent-[var(--accent-solid)]"
              />
              {dict.grabberModal.preserveDirs}
            </label>
          </div>

          <div className="space-y-2 md:col-span-8">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-[11px] font-medium text-[var(--text-muted)]">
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
              className="ddm-input font-mono text-[11px]"
            />
          </div>

          <div className="md:col-span-4">
            <label className="mb-1 block text-[11px] text-[var(--text-muted)]">
              {dict.grabberModal.excludeRegex}
            </label>
            <textarea
              rows={2}
              value={excludeText}
              onChange={(e) => setExcludeText(e.target.value)}
              placeholder="thumbnail|ads"
              className="ddm-textarea font-mono text-[11px]"
            />
          </div>
        </div>

        {/* Results Toolbar */}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="relative flex-1 sm:max-w-xs">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]" />
            <input
              type="text"
              value={resultFilter}
              onChange={(e) => setResultFilter(e.target.value)}
              placeholder={dict.grabberModal.filterResults}
              className="ddm-input pl-8"
            />
          </div>

          <div className="flex items-center gap-2 text-xs">
            {grabber.running && (
              <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--accent-fg)]" />
            )}
            <button
              type="button"
              onClick={() => setSelectedUrls(filteredItems.map((i) => i.url))}
              className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-2.5 text-xs text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
            >
              {dict.grabberModal.selectAll}
            </button>
            <button
              type="button"
              onClick={() => setSelectedUrls([])}
              className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-2.5 text-xs text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
            >
              {dict.grabberModal.deselectAll}
            </button>
          </div>
        </div>

        {/* Live Discovered Files List */}
        <div className="max-h-64 overflow-auto rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-surface)]">
          {filteredItems.length === 0 ? (
            <div className="p-8 text-center text-xs text-[var(--text-muted)]">
              {dict.grabberModal.noResults}
            </div>
          ) : (
            <table className="w-full text-left text-xs">
              <thead className="sticky top-0 border-b border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] text-[10px] font-medium text-[var(--text-muted)]">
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
                      className="accent-[var(--accent-solid)]"
                    />
                  </th>
                  <th className="px-3 py-2">{dict.grabberModal.colFile}</th>
                  <th className="px-3 py-2">{dict.grabberModal.colType}</th>
                  <th className="px-3 py-2 text-right">{dict.grabberModal.colSize}</th>
                  <th className="px-3 py-2 text-right">{dict.grabberModal.colDepth}</th>
                  <th className="px-3 py-2">{dict.grabberModal.colSource}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--border-hairline)]">
                {filteredItems.map((item) => {
                  const checked = selectedUrls.includes(item.url);
                  return (
                    <tr
                      key={item.url}
                      onClick={() => toggleUrl(item.url)}
                      className={`cursor-pointer transition ${
                        checked
                          ? "bg-[var(--accent-subtle)]"
                          : "hover:bg-[var(--bg-surface-hover)]"
                      }`}
                    >
                      <td className="px-3 py-2">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => {}}
                          className="accent-[var(--accent-solid)]"
                        />
                      </td>
                      <td className="max-w-xs px-3 py-2">
                        <div className="truncate font-medium text-[var(--text-primary)]">
                          {item.filename}
                        </div>
                        <div className="truncate font-mono text-[10px] text-[var(--text-muted)]">
                          {item.url}
                        </div>
                      </td>
                      <td className="px-3 py-2 font-mono text-[11px] uppercase text-[var(--text-secondary)]">
                        {item.extension ?? "—"}
                      </td>
                      <td className="px-3 py-2 text-right tabular-nums text-[11px] text-[var(--text-secondary)]">
                        {formatBytes(item.size_bytes)}
                      </td>
                      <td className="px-3 py-2 text-right tabular-nums text-[11px] text-[var(--text-muted)]">
                        {item.depth}
                      </td>
                      <td className="px-3 py-2 font-mono text-[10px] text-[var(--text-muted)]">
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
      className="rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-2 py-0.5 text-[11px] font-medium text-[var(--text-secondary)] transition hover:border-[var(--accent-border)] hover:text-[var(--accent-fg)]"
    >
      {label}
    </button>
  );
}
