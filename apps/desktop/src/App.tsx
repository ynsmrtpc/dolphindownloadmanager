import { useEffect } from "react";
import { AddDownloadModal } from "./components/AddDownloadModal";
import { BatchDownloadModal } from "./components/BatchDownloadModal";
import { DownloadTable } from "./components/DownloadTable";
import { ProgressDialog } from "./components/ProgressDialog";
import { RefreshUrlModal } from "./components/RefreshUrlModal";
import { SchedulerModal } from "./components/SchedulerModal";
import { SettingsModal } from "./components/SettingsModal";
import { Sidebar } from "./components/Sidebar";
import { SiteGrabberModal } from "./components/SiteGrabberModal";
import { StatusBar } from "./components/StatusBar";
import {
  ChecksumVerifyModal,
  TaskSpeedLimitModal,
} from "./components/TaskActionModals";
import { ToastContainer } from "./components/ToastContainer";
import { Toolbar } from "./components/Toolbar";
import { useDdmStore } from "./stores/useDdmStore";

export function App() {
  const init = useDdmStore((s) => s.init);
  const activeModal = useDdmStore((s) => s.activeModal);
  const openModal = useDdmStore((s) => s.openModal);

  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let disposed = false;

    init()
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          cleanup = fn;
        }
      })
      .catch((err) => {
        console.error("Failed to initialize Dolphin Download Manager UI:", err);
      });

    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [init]);

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--bg-canvas)] text-[var(--text-primary)]">
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <Sidebar />
        <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
          <Toolbar />
          <main className="flex min-h-0 flex-1 flex-col overflow-hidden">
            <DownloadTable />
          </main>
        </div>
      </div>

      <StatusBar />

      {/* Live Multi-Segment Download Dialog (Preview Fallback) */}
      <ProgressDialog />

      {/* Feature Modals */}
      {activeModal?.type === "add_download" && (
        <AddDownloadModal
          initialUrl={activeModal.initialUrl}
          onClose={() => openModal(null)}
        />
      )}
      {activeModal?.type === "batch_download" && (
        <BatchDownloadModal onClose={() => openModal(null)} />
      )}
      {activeModal?.type === "site_grabber" && (
        <SiteGrabberModal onClose={() => openModal(null)} />
      )}
      {activeModal?.type === "scheduler" && (
        <SchedulerModal
          initialQueueId={activeModal.queueId}
          onClose={() => openModal(null)}
        />
      )}
      {activeModal?.type === "refresh_url" && (
        <RefreshUrlModal
          taskId={activeModal.taskId}
          onClose={() => openModal(null)}
        />
      )}
      {activeModal?.type === "verify_checksum" && (
        <ChecksumVerifyModal
          taskId={activeModal.taskId}
          onClose={() => openModal(null)}
        />
      )}
      {activeModal?.type === "task_speed_limit" && (
        <TaskSpeedLimitModal
          taskId={activeModal.taskId}
          onClose={() => openModal(null)}
        />
      )}
      {activeModal?.type === "settings" && (
        <SettingsModal
          initialTab={activeModal.tab}
          onClose={() => openModal(null)}
        />
      )}

      <ToastContainer />
    </div>
  );
}

export default App;
