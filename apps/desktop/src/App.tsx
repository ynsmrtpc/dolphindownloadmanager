import { Download } from "lucide-react";
import { create } from "zustand";

interface AppStore {
  statusText: string;
  setStatusText: (text: string) => void;
}

const useAppStore = create<AppStore>((set) => ({
  statusText: "Ready",
  setStatusText: (statusText) => set({ statusText }),
}));

export function App() {
  const statusText = useAppStore((s) => s.statusText);

  return (
    <main className="flex min-h-screen flex-col items-center justify-center gap-4 bg-slate-950 p-6 text-slate-100">
      <div className="flex items-center gap-3 rounded-xl border border-slate-800 bg-slate-900/70 px-6 py-4 shadow-lg">
        <Download className="h-7 w-7 text-sky-400" />
        <div>
          <h1 className="text-xl font-semibold tracking-tight">
            Dolphin Download Manager
          </h1>
          <p className="text-sm text-slate-400">Workspace skeleton · {statusText}</p>
        </div>
      </div>
    </main>
  );
}

export default App;
