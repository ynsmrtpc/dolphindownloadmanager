import { useEffect, useState } from "react";
import { Download, FileUp, Layers, Upload } from "lucide-react";
import { ddmApi } from "../api/tauri";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type { BatchPreviewDto } from "../types/ddm";
import { ModalShell } from "./ui/ModalShell";

export function BatchDownloadModal({ onClose }: { onClose: () => void }) {
  const lang = useDdmStore((s) => s.lang);
  const categories = useDdmStore((s) => s.categories);
  const queues = useDdmStore((s) => s.queues);
  const settings = useDdmStore((s) => s.settings);
  const addBatchDownloads = useDdmStore((s) => s.addBatchDownloads);
  const pushToast = useDdmStore((s) => s.pushToast);

  const dict = getDict(lang);

  const [tab, setTab] = useState<"wildcard" | "import">("wildcard");
  const [pattern, setPattern] = useState(
    "https://example.com/archive/part_[001-012].zip",
  );
  const [preview, setPreview] = useState<BatchPreviewDto | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);

  const [saveDir, setSaveDir] = useState(settings?.default_download_dir ?? "");
  const [categoryId, setCategoryId] = useState(
    categories.find((c) => c.is_default)?.id ?? categories[0]?.id ?? "general",
  );
  const [queueId, setQueueId] = useState(
    queues.find((q) => q.is_default)?.id ?? queues[0]?.id ?? "main",
  );
  const [startImmediately, setStartImmediately] = useState(true);

  const [importFormat, setImportFormat] = useState<"txt" | "ef2">("txt");
  const [importContent, setImportContent] = useState("");
  const [submitting, setSubmitting] = useState(false);

  // Live preview of wildcard pattern
  useEffect(() => {
    const trimmed = pattern.trim();
    if (!trimmed) {
      setPreview(null);
      setPreviewError(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(async () => {
      try {
        const res = await ddmApi.previewBatchWildcard(trimmed);
        if (!cancelled) {
          setPreview(res);
          setPreviewError(null);
        }
      } catch (err) {
        if (!cancelled) {
          setPreview(null);
          setPreviewError(String(err));
        }
      }
    }, 300);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [pattern]);

  const handleAddWildcard = async () => {
    if (!preview || preview.total_count === 0) return;
    setSubmitting(true);
    const urls = expandWildcardClient(pattern.trim(), preview.sample_urls);
    const added = await addBatchDownloads({
      urls,
      saveDir: saveDir.trim() || null,
      categoryId: categoryId || null,
      queueId: queueId || null,
      startImmediately,
    });
    setSubmitting(false);
    if (added > 0) onClose();
  };

  const handleImportAdd = async () => {
    if (!importContent.trim()) return;
    setSubmitting(true);
    try {
      const urls = await ddmApi.importUrlList(importContent, importFormat);
      if (urls.length > 0) {
        const added = await addBatchDownloads({
          urls,
          saveDir: saveDir.trim() || null,
          categoryId: categoryId || null,
          queueId: queueId || null,
          startImmediately,
        });
        if (added > 0) onClose();
      }
    } catch (err) {
      pushToast({
        kind: "error",
        title: dict.toasts.errorTitle,
        detail: String(err),
      });
    } finally {
      setSubmitting(false);
    }
  };

  const handleExport = async (format: "txt" | "ef2" | "json") => {
    try {
      const content = await ddmApi.exportUrlList(format);
      const blob = new Blob([content], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `ddm-export.${format}`;
      a.click();
      URL.revokeObjectURL(url);
    } catch (err) {
      pushToast({
        kind: "error",
        title: dict.toasts.errorTitle,
        detail: String(err),
      });
    }
  };

  const handleFileUpload = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;
    if (file.name.toLowerCase().endsWith(".ef2")) setImportFormat("ef2");
    else setImportFormat("txt");
    const reader = new FileReader();
    reader.onload = () => {
      setImportContent(String(reader.result ?? ""));
    };
    reader.readAsText(file);
  };

  return (
    <ModalShell
      title={dict.batchModal.title}
      icon={<Layers className="h-4 w-4" />}
      maxWidthClass="max-w-2xl"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
          >
            {dict.batchModal.close}
          </button>
          {tab === "wildcard" ? (
            <button
              type="button"
              disabled={!preview || preview.total_count === 0 || submitting}
              onClick={handleAddWildcard}
              className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
            >
              <Download className="h-3.5 w-3.5" />
              <span className="tabular-nums">
                {dict.batchModal.addBatch}
                {preview ? ` (${preview.total_count})` : ""}
              </span>
            </button>
          ) : (
            <button
              type="button"
              disabled={!importContent.trim() || submitting}
              onClick={handleImportAdd}
              className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
            >
              <Upload className="h-3.5 w-3.5" />
              {dict.batchModal.parseAndAdd}
            </button>
          )}
        </>
      }
    >
      <div className="space-y-3.5">
        {/* Segmented Tabs */}
        <div className="flex gap-1 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-1">
          <button
            type="button"
            onClick={() => setTab("wildcard")}
            className={`flex-1 rounded py-1 text-xs font-medium transition ${
              tab === "wildcard"
                ? "bg-[var(--bg-surface)] text-[var(--text-primary)] shadow-xs"
                : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            }`}
          >
            {dict.batchModal.tabWildcard}
          </button>
          <button
            type="button"
            onClick={() => setTab("import")}
            className={`flex-1 rounded py-1 text-xs font-medium transition ${
              tab === "import"
                ? "bg-[var(--bg-surface)] text-[var(--text-primary)] shadow-xs"
                : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
            }`}
          >
            {dict.batchModal.tabImportExport}
          </button>
        </div>

        {tab === "wildcard" ? (
          <div className="space-y-3">
            <div>
              <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                {dict.batchModal.patternLabel}
              </label>
              <input
                type="text"
                value={pattern}
                onChange={(e) => setPattern(e.target.value)}
                placeholder={dict.batchModal.patternPlaceholder}
                className="ddm-input font-mono text-[11px]"
              />
              <p className="mt-1 text-[11px] text-[var(--text-muted)]">
                {dict.batchModal.patternHint}
              </p>
            </div>

            {previewError && (
              <div className="rounded-md border border-[var(--status-danger)]/30 bg-[var(--status-danger-bg)] px-3 py-2 text-xs text-[var(--status-danger)]">
                {previewError}
              </div>
            )}

            {preview && (
              <div className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-3">
                <div className="mb-2 flex items-center justify-between text-xs">
                  <span className="font-medium text-[var(--text-secondary)]">
                    {dict.batchModal.sampleUrls}
                  </span>
                  <span className="tabular-nums text-[11px] font-semibold text-[var(--accent-fg)]">
                    {dict.batchModal.previewCount}: {preview.total_count}
                  </span>
                </div>
                <div className="max-h-32 space-y-1 overflow-y-auto font-mono text-[11px] text-[var(--text-secondary)]">
                  {preview.sample_urls.map((u, i) => (
                    <div key={i} className="truncate">
                      {u}
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        ) : (
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="text-xs font-medium text-[var(--text-secondary)]">
                  {dict.batchModal.importFormat}:
                </span>
                <select
                  value={importFormat}
                  onChange={(e) =>
                    setImportFormat(e.target.value as "txt" | "ef2")
                  }
                  className="ddm-input w-auto"
                >
                  <option value="txt">.txt (URL list)</option>
                  <option value="ef2">IDM .ef2</option>
                </select>
              </div>

              <label className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-primary)] hover:bg-[var(--bg-surface-hover)]">
                <FileUp className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                <span>{dict.batchModal.loadFile}</span>
                <input
                  type="file"
                  accept=".txt,.ef2"
                  onChange={handleFileUpload}
                  className="hidden"
                />
              </label>
            </div>

            <textarea
              rows={5}
              value={importContent}
              onChange={(e) => setImportContent(e.target.value)}
              placeholder={
                importFormat === "ef2"
                  ? "<\r\nhttps://example.com/file.zip\r\nreferer: https://example.com/\r\n>"
                  : "https://example.com/file1.zip\nhttps://example.com/file2.zip"
              }
              className="ddm-textarea font-mono text-[11px]"
            />

            <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] px-3 py-2">
              <span className="text-xs font-medium text-[var(--text-secondary)]">
                {dict.batchModal.exportTitle}
              </span>
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  onClick={() => handleExport("txt")}
                  className="h-7 rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-2.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-surface-hover)]"
                >
                  {dict.batchModal.exportTxt}
                </button>
                <button
                  type="button"
                  onClick={() => handleExport("ef2")}
                  className="h-7 rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-2.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-surface-hover)]"
                >
                  {dict.batchModal.exportEf2}
                </button>
                <button
                  type="button"
                  onClick={() => handleExport("json")}
                  className="h-7 rounded border border-[var(--border-control)] bg-[var(--bg-surface)] px-2.5 text-[11px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-surface-hover)]"
                >
                  {dict.batchModal.exportJson}
                </button>
              </div>
            </div>
          </div>
        )}

        {/* Shared Target Options */}
        <div className="grid gap-3 border-t border-[var(--border-hairline)] pt-3 sm:grid-cols-3">
          <div>
            <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
              {dict.batchModal.saveDir}
            </label>
            <input
              type="text"
              value={saveDir}
              onChange={(e) => setSaveDir(e.target.value)}
              className="ddm-input font-mono text-[11px]"
            />
          </div>
          <div>
            <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
              {dict.batchModal.category}
            </label>
            <select
              value={categoryId}
              onChange={(e) => setCategoryId(e.target.value)}
              className="ddm-input"
            >
              {categories.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
              {dict.batchModal.queue}
            </label>
            <select
              value={queueId}
              onChange={(e) => setQueueId(e.target.value)}
              className="ddm-input"
            >
              {queues.map((q) => (
                <option key={q.id} value={q.id}>
                  {q.name}
                </option>
              ))}
            </select>
          </div>
        </div>

        <label className="flex items-center gap-2 text-xs text-[var(--text-secondary)]">
          <input
            type="checkbox"
            checked={startImmediately}
            onChange={(e) => setStartImmediately(e.target.checked)}
            className="h-3.5 w-3.5 rounded accent-[var(--accent-solid)]"
          />
          <span>{dict.batchModal.startImmediately}</span>
        </label>
      </div>
    </ModalShell>
  );
}

function expandWildcardClient(pattern: string, fallback: string[]): string[] {
  const match = pattern.match(/\[([^\]]+)\]/);
  if (!match) return fallback.length > 0 ? fallback : [pattern];
  const token = match[1];
  const [rangePart, stepPart] = token.split(":");
  const step = stepPart ? Math.max(1, parseInt(stepPart, 10) || 1) : 1;
  const [startStr, endStr] = rangePart.split("-");
  if (!startStr || !endStr) return fallback;

  const vals: string[] = [];
  if (/^\d+$/.test(startStr) && /^\d+$/.test(endStr)) {
    const start = parseInt(startStr, 10);
    const end = parseInt(endStr, 10);
    const pad = startStr.length;
    for (let i = start; i <= end && vals.length < 10000; i += step) {
      vals.push(String(i).padStart(pad, "0"));
    }
  } else if (startStr.length === 1 && endStr.length === 1) {
    const s = startStr.charCodeAt(0);
    const e = endStr.charCodeAt(0);
    for (let c = s; c <= e && vals.length < 10000; c += step) {
      vals.push(String.fromCharCode(c));
    }
  }
  if (vals.length === 0) return fallback;
  const prefix = pattern.slice(0, match.index);
  const suffix = pattern.slice((match.index ?? 0) + match[0].length);
  const rest = expandWildcardClient(suffix, [""]);
  const out: string[] = [];
  for (const v of vals) {
    for (const r of rest) {
      out.push(`${prefix}${v}${r}`);
      if (out.length >= 10000) return out;
    }
  }
  return out;
}
