import { AlertTriangle, CheckCircle2, Info, X, XCircle } from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";

export function ToastContainer() {
  const toasts = useDdmStore((s) => s.toasts);
  const dismissToast = useDdmStore((s) => s.dismissToast);
  const clipboardPromptUrl = useDdmStore((s) => s.clipboardPromptUrl);
  const dismissClipboardPrompt = useDdmStore((s) => s.dismissClipboardPrompt);
  const openModal = useDdmStore((s) => s.openModal);
  const lang = useDdmStore((s) => s.lang);
  const dict = getDict(lang);

  return (
    <div className="pointer-events-none fixed right-3 bottom-9 z-50 flex w-80 flex-col gap-2">
      {clipboardPromptUrl && (
        <div className="pointer-events-auto flex items-start justify-between gap-2 rounded-lg border border-[var(--accent-border)] bg-[var(--bg-elevated)] p-3 shadow-lg">
          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold text-[var(--accent-fg)]">
              {dict.toasts.clipboardDetected}
            </div>
            <div className="mt-0.5 truncate font-mono text-[11px] text-[var(--text-secondary)]">
              {clipboardPromptUrl}
            </div>
            <div className="mt-2 flex gap-1.5">
              <button
                type="button"
                onClick={() => {
                  const u = clipboardPromptUrl;
                  dismissClipboardPrompt();
                  openModal({ type: "add_download", initialUrl: u });
                }}
                className="h-6 rounded bg-[var(--accent-solid)] px-2.5 text-[11px] font-medium text-white transition hover:bg-[var(--accent-solid-hover)]"
              >
                {dict.toasts.addFromClipboard}
              </button>
              <button
                type="button"
                onClick={dismissClipboardPrompt}
                className="h-6 rounded px-2 text-[11px] text-[var(--text-muted)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
              >
                {dict.addModal.cancel}
              </button>
            </div>
          </div>
          <button
            type="button"
            onClick={dismissClipboardPrompt}
            className="text-[var(--text-muted)] hover:text-[var(--text-primary)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {toasts.map((toast) => (
        <div
          key={toast.id}
          className="pointer-events-auto flex items-start gap-2.5 rounded-lg border border-[var(--border-control)] bg-[var(--bg-elevated)] p-3 shadow-lg"
        >
          {toast.kind === "success" && (
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-[var(--status-success)]" />
          )}
          {toast.kind === "error" && (
            <XCircle className="mt-0.5 h-4 w-4 shrink-0 text-[var(--status-danger)]" />
          )}
          {toast.kind === "warning" && (
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-[var(--status-warning)]" />
          )}
          {toast.kind === "info" && (
            <Info className="mt-0.5 h-4 w-4 shrink-0 text-[var(--accent-fg)]" />
          )}

          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold text-[var(--text-primary)]">
              {toast.title}
            </div>
            {toast.detail && (
              <div className="mt-0.5 truncate text-[11px] text-[var(--text-muted)]">
                {toast.detail}
              </div>
            )}
          </div>

          <button
            type="button"
            onClick={() => dismissToast(toast.id)}
            className="text-[var(--text-muted)] hover:text-[var(--text-primary)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
