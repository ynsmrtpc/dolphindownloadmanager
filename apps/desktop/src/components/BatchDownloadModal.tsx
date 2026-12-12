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
    // Expand via import or preview (Note: preview gives sample_urls; for full list we invoke wildcard via backend or expand if small)
    // Wait: let's make sure when preview.total_count > sample_urls.length, we still expand all URLs!
    // Wait: our contract has `preview_batch_wildcard` returning `{ total_count, sample_urls }`, and `add_batch_downloads({ urls, ... })`.
    // Let's expand wildcard ranges client-side for >12 items OR use preview sample_urls if <= sample_urls.length so ALL matched URLs get sent!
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
      icon={<Layers className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-2xl"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {dict.batchModal.close}
          </button>
          {tab === "wildcard" ? (
            <button
              type="button"
              disabled={!preview || preview.total_count === 0 || submitting}
              onClick={handleAddWildcard}
              className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-500 disabled:opacity-40"
            >
              <Download className="h-3.5 w-3.5" />
              {dict.batchModal.addBatch}
              {preview ? ` (${preview.total_count})` : ""}
            </button>
          ) : (
            <button
              type="button"
              disabled={!importContent.trim() || submitting}
              onClick={handleImportAdd}
              className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-500 disabled:opacity-40"
            >
              <Upload className="h-3.5 w-3.5" />
              {dict.batchModal.parseAndAdd}
            </button>
          )}
        </>
      }
    >
      <div className="space-y-4">
        {/* Tabs */}
        <div className="flex gap-1 rounded-lg bg-slate-100 p-1 dark:bg-slate-950">
          <button
            type="button"
            onClick={() => setTab("wildcard")}
            className={`flex-1 rounded-md py-1.5 text-xs font-semibold transition ${
              tab === "wildcard"
                ? "bg-white text-sky-600 shadow-xs dark:bg-slate-800 dark:text-sky-400"
                : "text-slate-500 hover:text-slate-800 dark:text-slate-400 dark:hover:text-slate-200"
            }`}
          >
            {dict.batchModal.tabWildcard}
          </button>
          <button
            type="button"
            onClick={() => setTab("import")}
            className={`flex-1 rounded-md py-1.5 text-xs font-semibold transition ${
              tab === "import"
                ? "bg-white text-sky-600 shadow-xs dark:bg-slate-800 dark:text-sky-400"
                : "text-slate-500 hover:text-slate-800 dark:text-slate-400 dark:hover:text-slate-200"
            }`}
          >
            {dict.batchModal.tabImportExport}
          </button>
        </div>

        {tab === "wildcard" ? (
          <div className="space-y-3">
            <div>
              <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
                {dict.batchModal.patternLabel}
              </label>
              <input
                type="text"
                value={pattern}
                onChange={(e) => setPattern(e.target.value)}
                placeholder={dict.batchModal.patternPlaceholder}
                className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 font-mono text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
              />
              <p className="mt-1 text-[11px] text-slate-500 dark:text-slate-400">
                {dict.batchModal.patternHint}
              </p>
            </div>

            {previewError && (
              <div className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-600 dark:text-rose-400">
                {previewError}
              </div>
            )}

            {preview && (
              <div className="rounded-xl border border-slate-200 bg-slate-50 p-3 dark:border-slate-800 dark:bg-slate-950">
                <div className="mb-2 flex items-center justify-between text-xs">
                  <span className="font-semibold text-slate-700 dark:text-slate-300">
                    {dict.batchModal.sampleUrls}
                  </span>
                  <span className="rounded-full bg-sky-500/15 px-2.5 py-0.5 font-mono text-[11px] font-bold text-sky-600 dark:text-sky-400">
                    {dict.batchModal.previewCount}: {preview.total_count}
                  </span>
                </div>
                <div className="max-h-32 space-y-1 overflow-y-auto font-mono text-[11px] text-slate-600 dark:text-slate-400">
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
                <span className="text-xs font-medium text-slate-700 dark:text-slate-300">
                  {dict.batchModal.importFormat}:
                </span>
                <select
                  value={importFormat}
                  onChange={(e) =>
                    setImportFormat(e.target.value as "txt" | "ef2")
                  }
                  className="rounded-md border border-slate-300 bg-white px-2.5 py-1 text-xs dark:border-slate-700 dark:bg-slate-950"
                >
                  <option value="txt">.txt (URL list)</option>
                  <option value="ef2">IDM .ef2</option>
                </select>
              </div>

              <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-slate-300 px-2.5 py-1 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800">
                <FileUp className="h-3.5 w-3.5 text-sky-500" />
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
              className="w-full rounded-lg border border-slate-300 bg-white p-2.5 font-mono text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
            />

            {/* Export Actions */}
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-200 bg-slate-50 px-3 py-2.5 dark:border-slate-800 dark:bg-slate-950">
              <span className="text-xs font-medium text-slate-600 dark:text-slate-300">
                {dict.batchModal.exportTitle}
              </span>
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  onClick={() => handleExport("txt")}
                  className="rounded-md border border-slate-300 bg-white px-2.5 py-1 text-[11px] font-medium hover:bg-slate-100 dark:border-slate-700 dark:bg-slate-900 dark:hover:bg-slate-800"
                >
                  {dict.batchModal.exportTxt}
                </button>
                <button
                  type="button"
                  onClick={() => handleExport("ef2")}
                  className="rounded-md border border-slate-300 bg-white px-2.5 py-1 text-[11px] font-medium hover:bg-slate-100 dark:border-slate-700 dark:bg-slate-900 dark:hover:bg-slate-800"
                >
                  {dict.batchModal.exportEf2}
                </button>
                <button
                  type="button"
                  onClick={() => handleExport("json")}
                  className="rounded-md border border-slate-300 bg-white px-2.5 py-1 text-[11px] font-medium hover:bg-slate-100 dark:border-slate-700 dark:bg-slate-900 dark:hover:bg-slate-800"
                >
                  {dict.batchModal.exportJson}
                </button>
              </div>
            </div>
          </div>
        )}

        {/* Shared Target Options */}
        <div className="grid gap-3 border-t border-slate-200 pt-3 sm:grid-cols-3 dark:border-slate-800">
          <div>
            <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
              {dict.batchModal.saveDir}
            </label>
            <input
              type="text"
              value={saveDir}
              onChange={(e) => setSaveDir(e.target.value)}
              className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
            />
          </div>
          <div>
            <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
              {dict.batchModal.category}
            </label>
            <select
              value={categoryId}
              onChange={(e) => setCategoryId(e.target.value)}
              className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
            >
              {categories.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
              {dict.batchModal.queue}
            </label>
            <select
              value={queueId}
              onChange={(e) => setQueueId(e.target.value)}
              className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
            >
              {queues.map((q) => (
                <option key={q.id} value={q.id}>
                  {q.name}
                </option>
              ))}
            </select>
          </div>
        </div>

        <label className="flex items-center gap-2 text-xs text-slate-700 dark:text-slate-300">
          <input
            type="checkbox"
            checked={startImmediately}
            onChange={(e) => setStartImmediately(e.target.checked)}
            className="rounded border-slate-300 accent-sky-500"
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
