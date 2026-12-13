import { create } from "zustand";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { ddmApi, isTauriRuntime } from "../api/tauri";
import { getDict } from "../i18n";
import type {
  AppInfoDto,
  AppSettings,
  Category,
  ChecksumAlgo,
  DownloadEvent,
  DownloadQueue,
  DownloadTask,
  GrabbedFile,
  GrabberConfig,
  ModalState,
  NewDownloadRequest,
  SidebarFilter,
  SortDirection,
  SortField,
  TaskProgressSnapshot,
  ToastMessage,
  UiLang,
  UiTheme,
} from "../types/ddm";
import { isActiveStatus } from "../utils/format";

const THEME_STORAGE_KEY = "ddm_ui_theme";
const LANG_STORAGE_KEY = "ddm_ui_lang";

function getInitialTheme(): UiTheme {
  if (typeof window === "undefined") return "dark";
  const saved = window.localStorage.getItem(THEME_STORAGE_KEY);
  return saved === "light" ? "light" : "dark";
}

function getInitialLang(): UiLang {
  if (typeof window === "undefined") return "tr";
  const saved = window.localStorage.getItem(LANG_STORAGE_KEY);
  return saved === "en" ? "en" : "tr";
}

function applyThemeToDom(theme: UiTheme) {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  if (theme === "dark") {
    root.classList.add("dark");
  } else {
    root.classList.remove("dark");
  }
}

export interface GrabberState {
  jobId: string | null;
  running: boolean;
  items: GrabbedFile[];
  error: string | null;
}

interface DdmStore {
  initialized: boolean;
  loading: boolean;
  tasks: DownloadTask[];
  progressByTask: Record<string, TaskProgressSnapshot>;
  taskSpeedHistory: Record<string, number[]>;
  globalSpeedHistory: number[];
  categories: Category[];
  queues: DownloadQueue[];
  activeQueues: Record<string, boolean>;
  settings: AppSettings | null;
  appInfo: AppInfoDto | null;

  theme: UiTheme;
  lang: UiLang;
  filter: SidebarFilter;
  searchQuery: string;
  sortField: SortField;
  sortDirection: SortDirection;
  selectedIds: string[];
  lastSelectedId: string | null;

  activeModal: ModalState | null;
  progressDialogTaskId: string | null;
  grabber: GrabberState;
  toasts: ToastMessage[];
  clipboardPromptUrl: string | null;

  init: () => Promise<() => void>;
  refreshAll: () => Promise<void>;
  setTheme: (theme: UiTheme) => void;
  toggleTheme: () => void;
  setLang: (lang: UiLang) => void;
  setFilter: (filter: SidebarFilter) => void;
  setSearchQuery: (q: string) => void;
  setSort: (field: SortField) => void;
  selectTask: (id: string, mode: "single" | "toggle" | "range", orderedVisibleIds: string[]) => void;
  selectAllVisible: (visibleIds: string[]) => void;
  clearSelection: () => void;

  openModal: (modal: ModalState | null) => void;
  openProgressDialog: (taskId: string | null) => void;
  dismissToast: (id: string) => void;
  pushToast: (toast: Omit<ToastMessage, "id">) => void;
  dismissClipboardPrompt: () => void;

  // Engine & DB Actions
  addDownload: (req: NewDownloadRequest, startImmediately: boolean) => Promise<DownloadTask | null>;
  startDownload: (id: string) => Promise<void>;
  pauseDownload: (id: string) => Promise<void>;
  resumeDownload: (id: string) => Promise<void>;
  pauseAll: () => Promise<void>;
  resumeAll: () => Promise<void>;
  cancelDownloads: (ids: string[], deleteFile: boolean) => Promise<void>;
  refreshDownloadUrl: (
    id: string,
    newUrl: string,
    headers?: Record<string, string> | null,
  ) => Promise<boolean>;
  verifyChecksum: (id: string, algo: ChecksumAlgo, expectedHex: string) => Promise<boolean | null>;
  setGlobalSpeedLimit: (limitBps: number | null) => Promise<void>;
  setTaskSpeedLimit: (id: string, limitBps: number | null) => Promise<void>;
  openFile: (path: string) => Promise<void>;
  openFolder: (path: string) => Promise<void>;

  saveCategory: (category: Category) => Promise<void>;
  deleteCategory: (id: string) => Promise<void>;
  saveSettings: (settings: AppSettings) => Promise<void>;
  saveQueue: (queue: DownloadQueue) => Promise<void>;
  deleteQueue: (id: string) => Promise<void>;
  startQueue: (queueId: string) => Promise<void>;
  stopQueue: (queueId: string) => Promise<void>;

  addBatchDownloads: (params: {
    urls: string[];
    saveDir: string | null;
    categoryId: string | null;
    queueId: string | null;
    startImmediately: boolean;
  }) => Promise<number>;

  startSiteGrab: (config: GrabberConfig) => Promise<void>;
  cancelSiteGrab: () => Promise<void>;
  clearGrabberItems: () => void;

  handleDownloadEvent: (event: DownloadEvent) => void;
}

const initialTheme = getInitialTheme();
applyThemeToDom(initialTheme);

export const useDdmStore = create<DdmStore>((set, get) => ({
  initialized: false,
  loading: false,
  tasks: [],
  progressByTask: {},
  taskSpeedHistory: {},
  globalSpeedHistory: new Array(60).fill(0),
  categories: [],
  queues: [],
  activeQueues: {},
  settings: null,
  appInfo: null,

  theme: initialTheme,
  lang: getInitialLang(),
  filter: { kind: "view", view: "all" },
  searchQuery: "",
  sortField: "created_at",
  sortDirection: "desc",
  selectedIds: [],
  lastSelectedId: null,

  activeModal: null,
  progressDialogTaskId: null,
  grabber: {
    jobId: null,
    running: false,
    items: [],
    error: null,
  },
  toasts: [],
  clipboardPromptUrl: null,

  init: async () => {
    await get().refreshAll();
    const unlisteners: UnlistenFn[] = [];

    unlisteners.push(
      await ddmApi.listenDownloadEvents((ev) => {
        get().handleDownloadEvent(ev);
      }),
    );

    unlisteners.push(
      await ddmApi.listenGrabberItem(({ job_id, file }) => {
        set((state) => {
          if (state.grabber.jobId && state.grabber.jobId !== job_id) return state;
          return {
            grabber: {
              ...state.grabber,
              items: [...state.grabber.items, file],
            },
          };
        });
      }),
    );

    unlisteners.push(
      await ddmApi.listenGrabberDone(({ job_id, error }) => {
        set((state) => {
          if (state.grabber.jobId && state.grabber.jobId !== job_id) return state;
          return {
            grabber: {
              ...state.grabber,
              running: false,
              error,
            },
          };
        });
      }),
    );

    unlisteners.push(
      await ddmApi.listenClipboardUrl(({ url }) => {
        set({ clipboardPromptUrl: url });
      }),
    );

    // 500ms global throughput sampler for StatusBar sparkline
    const sparkTimer = window.setInterval(() => {
      const state = get();
      let totalSpeed = 0;
      for (const t of state.tasks) {
        if (isActiveStatus(t.status)) {
          totalSpeed += state.progressByTask[t.id]?.speed_bps ?? 0;
        }
      }
      set((s) => ({
        globalSpeedHistory: [...s.globalSpeedHistory.slice(1), totalSpeed],
      }));
    }, 500);

    set({ initialized: true });

    return () => {
      window.clearInterval(sparkTimer);
      unlisteners.forEach((fn) => fn());
    };
  },

  refreshAll: async () => {
    set({ loading: true });
    try {
      const [tasks, categories, queues, settings, appInfo] = await Promise.all([
        ddmApi.listDownloads(),
        ddmApi.listCategories(),
        ddmApi.listQueues(),
        ddmApi.getSettings(),
        ddmApi.getAppInfo(),
      ]);
      set({
        tasks: Array.isArray(tasks) ? tasks : [],
        categories: Array.isArray(categories) ? categories : [],
        queues: Array.isArray(queues) ? queues : [],
        settings: settings ?? null,
        appInfo: appInfo ?? null,
        loading: false,
      });
    } catch (err) {
      set({ loading: false });
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  setTheme: (theme) => {
    applyThemeToDom(theme);
    if (typeof window !== "undefined") {
      window.localStorage.setItem(THEME_STORAGE_KEY, theme);
    }
    set({ theme });
  },

  toggleTheme: () => {
    const next = get().theme === "dark" ? "light" : "dark";
    get().setTheme(next);
  },

  setLang: (lang) => {
    if (typeof window !== "undefined") {
      window.localStorage.setItem(LANG_STORAGE_KEY, lang);
    }
    set({ lang });
  },

  setFilter: (filter) => set({ filter }),
  setSearchQuery: (searchQuery) => set({ searchQuery }),

  setSort: (field) =>
    set((state) => {
      if (state.sortField === field) {
        return {
          sortDirection: state.sortDirection === "asc" ? "desc" : "asc",
        };
      }
      return {
        sortField: field,
        sortDirection: field === "created_at" ? "desc" : "asc",
      };
    }),

  selectTask: (id, mode, orderedVisibleIds) =>
    set((state) => {
      if (mode === "single") {
        return { selectedIds: [id], lastSelectedId: id };
      }
      if (mode === "toggle") {
        const exists = state.selectedIds.includes(id);
        const next = exists
          ? state.selectedIds.filter((x) => x !== id)
          : [...state.selectedIds, id];
        return { selectedIds: next, lastSelectedId: id };
      }
      // range
      const anchor = state.lastSelectedId ?? id;
      const startIdx = orderedVisibleIds.indexOf(anchor);
      const endIdx = orderedVisibleIds.indexOf(id);
      if (startIdx === -1 || endIdx === -1) {
        return { selectedIds: [id], lastSelectedId: id };
      }
      const [lo, hi] = startIdx < endIdx ? [startIdx, endIdx] : [endIdx, startIdx];
      return {
        selectedIds: orderedVisibleIds.slice(lo, hi + 1),
        lastSelectedId: id,
      };
    }),

  selectAllVisible: (visibleIds) => set({ selectedIds: [...visibleIds] }),
  clearSelection: () => set({ selectedIds: [], lastSelectedId: null }),

  openModal: (modal) => set({ activeModal: modal }),
  openProgressDialog: (progressDialogTaskId) => {
    if (progressDialogTaskId && isTauriRuntime()) {
      void ddmApi.openDownloadWindow(progressDialogTaskId).catch(() => {
        set({ progressDialogTaskId });
      });
      return;
    }
    set({ progressDialogTaskId });
  },
  dismissClipboardPrompt: () => set({ clipboardPromptUrl: null }),

  dismissToast: (id) =>
    set((state) => ({ toasts: state.toasts.filter((t) => t.id !== id) })),

  pushToast: (toast) => {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    set((state) => ({
      toasts: [...state.toasts.slice(-4), { ...toast, id }],
    }));
    if (typeof window !== "undefined") {
      window.setTimeout(() => {
        get().dismissToast(id);
      }, 4500);
    }
  },

  addDownload: async (req, startImmediately) => {
    try {
      const task = await ddmApi.addDownload(req, startImmediately);
      set((state) => {
        const exists = state.tasks.some((t) => t.id === task.id);
        return {
          tasks: exists
            ? state.tasks.map((t) => (t.id === task.id ? task : t))
            : [task, ...state.tasks],
        };
      });
      get().pushToast({
        kind: "success",
        title: getDict(get().lang).toasts.downloadAdded,
        detail: task.filename,
      });
      return task;
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
      return null;
    }
  },

  startDownload: async (id) => {
    try {
      await ddmApi.startDownload(id);
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  pauseDownload: async (id) => {
    try {
      await ddmApi.pauseDownload(id);
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  resumeDownload: async (id) => {
    try {
      await ddmApi.resumeDownload(id);
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  pauseAll: async () => {
    try {
      await ddmApi.pauseAll();
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  resumeAll: async () => {
    try {
      await ddmApi.resumeAll();
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  cancelDownloads: async (ids, deleteFile) => {
    try {
      await Promise.all(ids.map((id) => ddmApi.cancelDownload(id, deleteFile)));
      set((state) => ({
        tasks: state.tasks.filter((t) => !ids.includes(t.id)),
        selectedIds: state.selectedIds.filter((id) => !ids.includes(id)),
        progressDialogTaskId:
          state.progressDialogTaskId && ids.includes(state.progressDialogTaskId)
            ? null
            : state.progressDialogTaskId,
      }));
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  refreshDownloadUrl: async (id, newUrl, headers) => {
    try {
      const updated = await ddmApi.refreshDownloadUrl(id, newUrl, headers);
      set((state) => ({
        tasks: state.tasks.map((t) => (t.id === id ? updated : t)),
      }));
      get().pushToast({
        kind: "success",
        title: getDict(get().lang).toasts.urlRefreshed,
        detail: updated.filename,
      });
      return true;
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
      return false;
    }
  },

  verifyChecksum: async (id, algo, expectedHex) => {
    try {
      return await ddmApi.verifyDownloadChecksum(id, algo, expectedHex);
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
      return null;
    }
  },

  setGlobalSpeedLimit: async (limitBps) => {
    try {
      await ddmApi.setGlobalSpeedLimit(limitBps);
      set((state) => ({
        settings: state.settings
          ? { ...state.settings, global_speed_limit_bps: limitBps }
          : state.settings,
      }));
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  setTaskSpeedLimit: async (id, limitBps) => {
    try {
      await ddmApi.setTaskSpeedLimit(id, limitBps);
      set((state) => ({
        tasks: state.tasks.map((t) =>
          t.id === id ? { ...t, speed_limit_bps: limitBps } : t,
        ),
      }));
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  openFile: async (path) => {
    try {
      await ddmApi.openFile(path);
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  openFolder: async (path) => {
    try {
      await ddmApi.openFolder(path);
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  saveCategory: async (category) => {
    try {
      const saved = await ddmApi.saveCategory(category);
      set((state) => {
        const exists = state.categories.some((c) => c.id === saved.id);
        return {
          categories: exists
            ? state.categories.map((c) => (c.id === saved.id ? saved : c))
            : [...state.categories, saved],
        };
      });
      get().pushToast({
        kind: "success",
        title: getDict(get().lang).toasts.categorySaved,
        detail: saved.name,
      });
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  deleteCategory: async (id) => {
    try {
      await ddmApi.deleteCategory(id);
      set((state) => ({
        categories: state.categories.filter((c) => c.id !== id),
      }));
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  saveSettings: async (settings) => {
    try {
      const saved = await ddmApi.saveSettings(settings);
      set({ settings: saved });
      get().pushToast({
        kind: "success",
        title: getDict(get().lang).toasts.settingsSaved,
      });
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  saveQueue: async (queue) => {
    try {
      const saved = await ddmApi.saveQueue(queue);
      set((state) => {
        const exists = state.queues.some((q) => q.id === saved.id);
        return {
          queues: exists
            ? state.queues.map((q) => (q.id === saved.id ? saved : q))
            : [...state.queues, saved],
        };
      });
      get().pushToast({
        kind: "success",
        title: getDict(get().lang).toasts.queueSaved,
        detail: saved.name,
      });
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  deleteQueue: async (id) => {
    try {
      await ddmApi.deleteQueue(id);
      set((state) => ({
        queues: state.queues.filter((q) => q.id !== id),
      }));
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  startQueue: async (queueId) => {
    try {
      await ddmApi.startQueue(queueId);
      set((state) => ({
        activeQueues: { ...state.activeQueues, [queueId]: true },
      }));
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  stopQueue: async (queueId) => {
    try {
      await ddmApi.stopQueue(queueId);
      set((state) => ({
        activeQueues: { ...state.activeQueues, [queueId]: false },
      }));
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
    }
  },

  addBatchDownloads: async (params) => {
    try {
      const added = await ddmApi.addBatchDownloads(params);
      set((state) => {
        const existingIds = new Set(state.tasks.map((t) => t.id));
        const fresh = added.filter((t) => !existingIds.has(t.id));
        return { tasks: [...fresh, ...state.tasks] };
      });
      get().pushToast({
        kind: "success",
        title: getDict(get().lang).toasts.batchAdded.replace("{count}", String(added.length)),
      });
      return added.length;
    } catch (err) {
      get().pushToast({
        kind: "error",
        title: getDict(get().lang).toasts.errorTitle,
        detail: String(err),
      });
      return 0;
    }
  },

  startSiteGrab: async (config) => {
    set({
      grabber: {
        jobId: null,
        running: true,
        items: [],
        error: null,
      },
    });
    try {
      const jobId = await ddmApi.startSiteGrab(config);
      set((state) => ({
        grabber: {
          ...state.grabber,
          jobId,
        },
      }));
    } catch (err) {
      set((state) => ({
        grabber: {
          ...state.grabber,
          running: false,
          error: String(err),
        },
      }));
    }
  },

  cancelSiteGrab: async () => {
    const jobId = get().grabber.jobId;
    if (jobId) {
      await ddmApi.cancelSiteGrab(jobId);
    }
    set((state) => ({
      grabber: { ...state.grabber, running: false },
    }));
  },

  clearGrabberItems: () =>
    set({
      grabber: { jobId: null, running: false, items: [], error: null },
    }),

  handleDownloadEvent: (event) => {
    const dict = getDict(get().lang);

    const applySnapshots = (snapshots: TaskProgressSnapshot[]) => {
      if (snapshots.length === 0) return;
      set((state) => {
        const nextProgress = { ...state.progressByTask };
        const nextHistory = { ...state.taskSpeedHistory };
        let tasksChanged = false;
        const snapMap = new Map<string, TaskProgressSnapshot>();

        for (const snap of snapshots) {
          nextProgress[snap.task_id] = snap;
          const prevHist = nextHistory[snap.task_id] ?? [];
          nextHistory[snap.task_id] = [...prevHist.slice(-59), snap.speed_bps];
          snapMap.set(snap.task_id, snap);
        }

        const nextTasks = state.tasks.map((t) => {
          const s = snapMap.get(t.id);
          if (!s) return t;
          if (
            t.downloaded_bytes === s.downloaded_bytes &&
            t.total_bytes === s.total_bytes &&
            t.status === s.status
          ) {
            return t;
          }
          tasksChanged = true;
          return {
            ...t,
            downloaded_bytes: s.downloaded_bytes,
            total_bytes: s.total_bytes ?? t.total_bytes,
            status: s.status,
          };
        });

        return {
          progressByTask: nextProgress,
          taskSpeedHistory: nextHistory,
          tasks: tasksChanged ? nextTasks : state.tasks,
        };
      });
    };

    switch (event.type) {
      case "task_added": {
        set((state) => {
          const exists = state.tasks.some((t) => t.id === event.task.id);
          return {
            tasks: exists
              ? state.tasks.map((t) => (t.id === event.task.id ? event.task : t))
              : [event.task, ...state.tasks],
          };
        });
        break;
      }
      case "status_changed": {
        set((state) => {
          const prevSnap = state.progressByTask[event.task_id];
          return {
            tasks: state.tasks.map((t) =>
              t.id === event.task_id ? { ...t, status: event.new_status } : t,
            ),
            progressByTask: prevSnap
              ? {
                  ...state.progressByTask,
                  [event.task_id]: {
                    ...prevSnap,
                    status: event.new_status,
                    speed_bps: isActiveStatus(event.new_status) ? prevSnap.speed_bps : 0,
                  },
                }
              : state.progressByTask,
          };
        });
        break;
      }
      case "progress": {
        const { type: _ignored, ...snap } = event;
        applySnapshots([snap]);
        break;
      }
      case "progress_batch": {
        applySnapshots(event.snapshots);
        break;
      }
      case "task_completed": {
        const task = get().tasks.find((t) => t.id === event.task_id);
        set((state) => ({
          tasks: state.tasks.map((t) =>
            t.id === event.task_id
              ? {
                  ...t,
                  status: "completed",
                  downloaded_bytes: event.total_bytes,
                  total_bytes: t.total_bytes ?? event.total_bytes,
                  completed_at: new Date().toISOString(),
                }
              : t,
          ),
        }));
        get().pushToast({
          kind: "success",
          title: dict.toasts.taskCompleted,
          detail: task?.filename ?? event.output_path,
        });
        break;
      }
      case "task_failed": {
        const task = get().tasks.find((t) => t.id === event.task_id);
        set((state) => ({
          tasks: state.tasks.map((t) =>
            t.id === event.task_id
              ? { ...t, status: "failed", error_message: event.error }
              : t,
          ),
        }));
        get().pushToast({
          kind: "error",
          title: dict.toasts.taskFailed,
          detail: `${task?.filename ? `${task.filename}: ` : ""}${event.error}`,
        });
        break;
      }
      case "task_removed": {
        set((state) => ({
          tasks: state.tasks.filter((t) => t.id !== event.task_id),
          selectedIds: state.selectedIds.filter((id) => id !== event.task_id),
        }));
        break;
      }
      case "queue_state_changed": {
        set((state) => ({
          activeQueues: {
            ...state.activeQueues,
            [event.queue_id]: event.active,
          },
        }));
        break;
      }
    }
  },
}));
