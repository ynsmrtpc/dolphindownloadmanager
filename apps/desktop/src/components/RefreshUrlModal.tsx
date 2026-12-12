import { useState } from "react";
import { RefreshCw } from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import { ModalShell } from "./ui/ModalShell";

export function RefreshUrlModal({
  taskId,
  onClose,
}: {
  taskId: string;
  onClose: () => void;
}) {
  const lang = useDdmStore((s) => s.lang);
  const task = useDdmStore((s) => s.tasks.find((t) => t.id === taskId));
  const refreshDownloadUrl = useDdmStore((s) => s.refreshDownloadUrl);

  const dict = getDict(lang);

  const [newUrl, setNewUrl] = useState("");
  const [rawHeaders, setRawHeaders] = useState("");
  const [submitting, setSubmitting] = useState(false);

  if (!task) return null;

  const handleSubmit = async () => {
    if (!newUrl.trim()) return;
    setSubmitting(true);

    const headers: Record<string, string> = {};
    for (const line of rawHeaders.split(/\r?\n/)) {
      const idx = line.indexOf(":");
      if (idx > 0) {
        const k = line.slice(0, idx).trim();
        const v = line.slice(idx + 1).trim();
        if (k) headers[k] = v;
      }
    }

    const ok = await refreshDownloadUrl(
      task.id,
      newUrl.trim(),
      Object.keys(headers).length > 0 ? headers : null,
    );
    setSubmitting(false);
    if (ok) onClose();
  };

  return (
    <ModalShell
      title={dict.refreshModal.title}
      subtitle={dict.refreshModal.subtitle}
      icon={<RefreshCw className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-lg"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {dict.refreshModal.cancel}
          </button>
          <button
            type="button"
            disabled={!newUrl.trim() || submitting}
            onClick={handleSubmit}
            className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-500 disabled:opacity-40"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            {dict.refreshModal.submit}
          </button>
        </>
      }
    >
      <div className="space-y-3">
        <div className="rounded-lg border border-slate-200 bg-slate-50 p-3 text-xs dark:border-slate-800 dark:bg-slate-950">
          <div className="text-[11px] text-slate-500">
            {dict.refreshModal.currentFile}
          </div>
          <div className="font-semibold text-slate-800 dark:text-slate-100">
            {task.filename}
          </div>
          <div className="mt-1.5 text-[11px] text-slate-500">
            {dict.refreshModal.oldUrl}
          </div>
          <div className="truncate font-mono text-[11px] text-slate-500">
            {task.url}
          </div>
        </div>

        <div>
          <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
            {dict.refreshModal.newUrl}
          </label>
          <input
            type="url"
            autoFocus
            value={newUrl}
            onChange={(e) => setNewUrl(e.target.value)}
            placeholder="https://..."
            className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
          />
        </div>

        <div>
          <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
            {dict.refreshModal.headers}
          </label>
          <textarea
            rows={3}
            value={rawHeaders}
            onChange={(e) => setRawHeaders(e.target.value)}
            placeholder="Authorization: Bearer ..."
            className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 font-mono text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
          />
        </div>
      </div>
    </ModalShell>
  );
}
