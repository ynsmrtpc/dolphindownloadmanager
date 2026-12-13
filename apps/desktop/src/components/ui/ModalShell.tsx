import { useEffect, type ReactNode } from "react";
import { X } from "lucide-react";

interface ModalShellProps {
  title: string;
  subtitle?: string;
  icon?: ReactNode;
  maxWidthClass?: string;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
}

export function ModalShell({
  title,
  subtitle,
  icon,
  maxWidthClass = "max-w-2xl",
  onClose,
  children,
  footer,
}: ModalShellProps) {
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4 backdrop-blur-[2px]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        className={`flex max-h-[90vh] w-full ${maxWidthClass} flex-col overflow-hidden rounded-lg border border-[var(--border-control)] bg-[var(--bg-elevated)] shadow-2xl`}
      >
        <div className="flex items-center justify-between border-b border-[var(--border-hairline)] bg-[var(--bg-sidebar)] px-4 py-3">
          <div className="flex min-w-0 items-center gap-2.5">
            {icon && (
              <div className="shrink-0 text-[var(--text-secondary)]">{icon}</div>
            )}
            <div className="min-w-0">
              <h2 className="truncate text-[13px] font-semibold text-[var(--text-primary)]">
                {title}
              </h2>
              {subtitle && (
                <p className="truncate text-[11px] text-[var(--text-muted)]">
                  {subtitle}
                </p>
              )}
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--text-muted)] transition hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
            aria-label="Close"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 overflow-y-auto px-4 py-3.5">{children}</div>

        {footer && (
          <div className="flex items-center justify-end gap-2 border-t border-[var(--border-hairline)] bg-[var(--bg-sidebar)] px-4 py-2.5">
            {footer}
          </div>
        )}
      </div>
    </div>
  );
}
