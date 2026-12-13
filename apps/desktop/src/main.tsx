import { Component, StrictMode, type ErrorInfo, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { StandaloneFileInfoWindow } from "./components/StandaloneFileInfoWindow";
import { StandaloneProgressWindow } from "./components/StandaloneProgressWindow";
import "./index.css";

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
        <div className="flex h-screen w-screen items-center justify-center bg-[#0b1120] p-6 text-slate-100">
          <div className="w-full max-w-lg rounded-xl border border-rose-500/40 bg-slate-900/90 p-6 shadow-2xl">
            <h1 className="text-lg font-semibold text-rose-400">
              Dolphin Download Manager — Runtime Error
            </h1>
            <p className="mt-2 text-sm text-slate-300">
              The interface encountered an unexpected error while rendering.
            </p>
            <pre className="mt-4 max-h-48 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-slate-950 p-3 text-xs text-rose-300">
              {formatErrorDetails(this.state.error)}
            </pre>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="mt-4 rounded-lg bg-sky-600 px-4 py-2 text-sm font-medium text-white hover:bg-sky-500"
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
