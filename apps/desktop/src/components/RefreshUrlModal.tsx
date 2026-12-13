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
      icon={<RefreshCw className="h-4 w-4" />}
      maxWidthClass="max-w-lg"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
          >
            {dict.refreshModal.cancel}
          </button>
          <button
            type="button"
            disabled={!newUrl.trim() || submitting}
            onClick={handleSubmit}
            className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            {dict.refreshModal.submit}
          </button>
        </>
      }
    >
      <div className="space-y-3">
        <div className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-3 text-xs">
          <div className="text-[11px] text-[var(--text-muted)]">
            {dict.refreshModal.currentFile}
          </div>
          <div className="font-medium text-[var(--text-primary)]">
            {task.filename}
          </div>
          <div className="mt-1.5 text-[11px] text-[var(--text-muted)]">
            {dict.refreshModal.oldUrl}
          </div>
          <div className="truncate font-mono text-[11px] text-[var(--text-secondary)]">
            {task.url}
          </div>
        </div>

        <div>
          <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
            {dict.refreshModal.newUrl}
          </label>
          <input
            type="url"
            autoFocus
            value={newUrl}
            onChange={(e) => setNewUrl(e.target.value)}
            placeholder="https://..."
            className="ddm-input font-mono text-[11px]"
          />
        </div>

        <div>
          <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
            {dict.refreshModal.headers}
          </label>
          <textarea
            rows={3}
            value={rawHeaders}
            onChange={(e) => setRawHeaders(e.target.value)}
            placeholder="Authorization: Bearer ..."
            className="ddm-textarea font-mono text-[11px]"
          />
        </div>
      </div>
    </ModalShell>
  );
}
