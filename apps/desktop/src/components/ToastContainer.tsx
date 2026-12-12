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
    <div className="pointer-events-none fixed right-4 bottom-10 z-50 flex w-80 flex-col gap-2">
      {clipboardPromptUrl && (
        <div className="pointer-events-auto flex items-start justify-between gap-2 rounded-xl border border-sky-500/40 bg-white p-3 shadow-xl dark:bg-slate-900">
          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold text-sky-600 dark:text-sky-400">
              {dict.toasts.clipboardDetected}
            </div>
            <div className="mt-0.5 truncate font-mono text-[11px] text-slate-600 dark:text-slate-300">
              {clipboardPromptUrl}
            </div>
            <div className="mt-2 flex gap-2">
              <button
                type="button"
                onClick={() => {
                  const u = clipboardPromptUrl;
                  dismissClipboardPrompt();
                  openModal({ type: "add_download", initialUrl: u });
                }}
                className="rounded-md bg-sky-600 px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-sky-500"
              >
                {dict.toasts.addFromClipboard}
              </button>
              <button
                type="button"
                onClick={dismissClipboardPrompt}
                className="rounded-md px-2 py-1 text-[11px] text-slate-500 hover:bg-slate-100 dark:hover:bg-slate-800"
              >
                {dict.addModal.cancel}
              </button>
            </div>
          </div>
          <button
            type="button"
            onClick={dismissClipboardPrompt}
            className="text-slate-400 hover:text-slate-600 dark:hover:text-slate-200"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {toasts.map((toast) => (
        <div
          key={toast.id}
          className="pointer-events-auto flex items-start gap-2.5 rounded-xl border border-slate-200 bg-white p-3 shadow-xl dark:border-slate-700 dark:bg-slate-900"
        >
          {toast.kind === "success" && (
            <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-emerald-500" />
          )}
          {toast.kind === "error" && (
            <XCircle className="mt-0.5 h-4 w-4 shrink-0 text-rose-500" />
          )}
          {toast.kind === "warning" && (
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-500" />
          )}
          {toast.kind === "info" && (
            <Info className="mt-0.5 h-4 w-4 shrink-0 text-sky-500" />
          )}

          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold text-slate-900 dark:text-slate-100">
              {toast.title}
            </div>
            {toast.detail && (
              <div className="mt-0.5 truncate text-[11px] text-slate-500 dark:text-slate-400">
                {toast.detail}
              </div>
            )}
          </div>

          <button
            type="button"
            onClick={() => dismissToast(toast.id)}
            className="text-slate-400 hover:text-slate-600 dark:hover:text-slate-200"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
