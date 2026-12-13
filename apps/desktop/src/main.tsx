import { Component, StrictMode, type ErrorInfo, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { StandaloneFileInfoWindow } from "./components/StandaloneFileInfoWindow";
import { StandaloneProgressWindow } from "./components/StandaloneProgressWindow";
import { initWindowTheme } from "./utils/theme";
import "./index.css";

initWindowTheme();

interface ErrorBoundaryState {
  error: Error | null;
}

function formatErrorDetails(error: Error): string {
  const name = error.name || "Error";
  const message = error.message || "Unknown error";
  const header = `${name}: ${message}`;
  if (!error.stack) return header;
  return error.stack.startsWith(header)
    ? error.stack
    : `${header}\n\n${error.stack}`;
}

class ErrorBoundary extends Component<{ children: ReactNode }, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error("Uncaught UI error:", error, info.componentStack);
  }

  render() {
    if (this.state.error) {
      return (
        <div className="flex h-screen w-screen items-center justify-center bg-[var(--bg-canvas)] p-6 text-[var(--text-primary)]">
          <div className="w-full max-w-lg rounded-lg border border-[var(--border-control)] bg-[var(--bg-surface)] p-6 shadow-xl">
            <h1 className="text-base font-semibold text-[var(--status-danger)]">
              Dolphin Download Manager — Runtime Error
            </h1>
            <p className="mt-2 text-xs text-[var(--text-secondary)]">
              The interface encountered an unexpected error while rendering.
            </p>
            <pre className="mt-4 max-h-48 overflow-auto whitespace-pre-wrap break-words rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-3 font-mono text-xs text-[var(--status-danger)]">
              {formatErrorDetails(this.state.error)}
            </pre>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="mt-4 rounded-md bg-[var(--accent-solid)] px-4 py-1.5 text-xs font-medium text-white transition hover:bg-[var(--accent-solid-hover)]"
            >
              Reload Window
            </button>
          </div>
        </div>
      );
    }

    return this.props.children;
  }
}

const rootEl = document.getElementById("root");
if (!rootEl) {
  throw new Error("Root element #root not found");
}

function resolveWindowView(): ReactNode {
  const params = new URLSearchParams(window.location.search);
  const mode = params.get("window");

  if (mode === "file-info") {
    const token = params.get("token") ?? "";
    return <StandaloneFileInfoWindow token={token} />;
  }

  if (mode === "progress") {
    const taskId = params.get("taskId") ?? "";
    return <StandaloneProgressWindow taskId={taskId} />;
  }

  return <App />;
}

createRoot(rootEl).render(
  <StrictMode>
    <ErrorBoundary>{resolveWindowView()}</ErrorBoundary>
  </StrictMode>,
);
