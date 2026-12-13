import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import type {
  AppInfoDto,
  AppSettings,
  BatchPreviewDto,
  BrowserDownloadPayload,
  BrowserIntegrationStatusDto,
  Category,
  ChecksumAlgo,
  ClipboardUrlPayload,
  DownloadEvent,
  DownloadQueue,
  DownloadTask,
  GrabbedFile,
  GrabberConfig,
  GrabberDonePayload,
  GrabberItemPayload,
  NewDownloadRequest,
  ProbeInfoDto,
  SegmentProgress,
  TaskProgressSnapshot,
} from "../types/ddm";

export function isTauriRuntime(): boolean {
  if (typeof window === "undefined") return false;
  const win = window as unknown as Record<string, unknown>;
  return Boolean(win.__TAURI_INTERNALS__ || win.__TAURI__);
}

// ============================================================================
// Browser Preview Mock Engine (active only when running outside Tauri)
// ============================================================================

type MockListener<T> = (payload: T) => void;

class MockBackend {
  private tasks: DownloadTask[] = [];
  private categories: Category[] = [];
  private queues: DownloadQueue[] = [];
  private settings: AppSettings;
  private globalLimitBps: number | null = null;
  private activeGrabJobs = new Map<string, boolean>();
  private segmentProgress = new Map<string, SegmentProgress[]>();

  private eventListeners = new Set<MockListener<DownloadEvent>>();
  private grabItemListeners = new Set<MockListener<GrabberItemPayload>>();
  private grabDoneListeners = new Set<MockListener<GrabberDonePayload>>();
  private clipboardListeners = new Set<MockListener<ClipboardUrlPayload>>();
  private incomingListeners = new Set<MockListener<BrowserDownloadPayload>>();
  private pendingBrowserDownloads = new Map<string, BrowserDownloadPayload>();
  private tickerId: number | null = null;

  constructor() {
    const now = Date.now();
    const iso = (offsetMs: number) => new Date(now + offsetMs).toISOString();

    this.settings = {
      default_download_dir: "/Users/yunus/Downloads",
      temp_dir: "/Users/yunus/Library/Caches/ddm/segments",
      max_concurrent_downloads: 4,
      default_segments_per_download: 8,
      global_speed_limit_bps: null,
      duplicate_policy: "auto_rename",
      proxy: { kind: "system" },
      user_agent: "DolphinDownloadManager/0.1.0",
      connect_timeout_secs: 30,
      max_retries: 5,
      retry_delay_secs: 3,
      verify_checksums: true,
      clipboard_monitoring: true,
      minimize_to_tray: true,
      start_on_boot: false,
      ffmpeg_path: "/opt/homebrew/bin/ffmpeg",
    };

    this.categories = [
      {
        id: "compressed",
        name: "Compressed",
        extensions: ["zip", "rar", "7z", "tar", "gz", "iso", "dmg"],
        save_dir: "/Users/yunus/Downloads/Compressed",
        icon: "archive",
        is_default: false,
      },
      {
        id: "documents",
        name: "Documents",
        extensions: ["pdf", "doc", "docx", "xlsx", "txt", "md", "epub"],
        save_dir: "/Users/yunus/Downloads/Documents",
        icon: "file-text",
        is_default: false,
      },
      {
        id: "music",
        name: "Music",
        extensions: ["mp3", "flac", "wav", "aac", "ogg", "m4a"],
        save_dir: "/Users/yunus/Downloads/Music",
        icon: "music",
        is_default: false,
      },
      {
        id: "programs",
        name: "Programs",
        extensions: ["exe", "msi", "pkg", "deb", "rpm", "appimage", "apk"],
        save_dir: "/Users/yunus/Downloads/Programs",
        icon: "package",
        is_default: false,
      },
      {
        id: "video",
        name: "Video",
        extensions: ["mp4", "mkv", "webm", "avi", "mov", "m4v", "ts"],
        save_dir: "/Users/yunus/Downloads/Video",
        icon: "film",
        is_default: false,
      },
      {
        id: "general",
        name: "General",
        extensions: [],
        save_dir: "/Users/yunus/Downloads",
        icon: "folder",
        is_default: true,
      },
    ];

    this.queues = [
      {
        id: "main",
        name: "Main Queue",
        max_concurrent: 4,
        speed_limit_bps: null,
        schedule: {
          enabled: false,
          start_time: null,
          stop_time: null,
          days_of_week: [1, 2, 3, 4, 5, 6, 7],
          start_on_launch: false,
        },
        post_action: { kind: "none" },
        is_default: true,
        created_at: iso(-86400_000),
      },
      {
        id: "sync",
        name: "Nightly Sync",
        max_concurrent: 2,
        speed_limit_bps: 5 * 1024 * 1024,
        schedule: {
          enabled: true,
          start_time: "02:00:00",
          stop_time: "07:00:00",
          days_of_week: [1, 2, 3, 4, 5],
          start_on_launch: false,
        },
        post_action: { kind: "sleep_system" },
        is_default: false,
        created_at: iso(-43200_000),
      },
    ];

    const t1Id = "11111111-1111-4111-8111-111111111111";
    const t2Id = "22222222-2222-4222-8222-222222222222";
    const t3Id = "33333333-3333-4333-8333-333333333333";
    const t4Id = "44444444-4444-4444-8444-444444444444";
    const t5Id = "55555555-5555-4555-8555-555555555555";

    const t1Total = 1_240_000_000;
    const t2Total = 420_000_000;

    this.tasks = [
      {
        id: t1Id,
        url: "https://releases.ubuntu.com/24.04/ubuntu-24.04.2-desktop-amd64.iso",
        final_url: null,
        filename: "ubuntu-24.04.2-desktop-amd64.iso",
        destination_dir: "/Users/yunus/Downloads/Compressed",
        protocol: "https",
        status: "downloading",
        total_bytes: t1Total,
        downloaded_bytes: 545_600_000,
        resumable: true,
        max_segments: 8,
        etag: '"67ab12-49e8a800"',
        last_modified: "Thu, 20 Feb 2025 14:22:00 GMT",
        mime_type: "application/x-iso9660-image",
        category_id: "compressed",
        queue_id: "main",
        speed_limit_bps: null,
        headers: {},
        cookies: null,
        referer: "https://ubuntu.com/download/desktop",
        user_agent: null,
        auth: null,
        proxy: null,
        expected_checksum: null,
        checksum_algo: "sha256",
        post_action: { kind: "none" },
        error_message: null,
        retry_count: 0,
        created_at: iso(-180_000),
        updated_at: iso(-1_000),
        completed_at: null,
      },
      {
        id: t2Id,
        url: "https://cdn.dolphin-media.example/streams/nature_4k_hdr.m3u8",
        final_url: null,
        filename: "nature_4k_hdr.mp4",
        destination_dir: "/Users/yunus/Downloads/Video",
        protocol: "hls",
        status: "downloading",
        total_bytes: t2Total,
        downloaded_bytes: 168_000_000,
        resumable: true,
        max_segments: 6,
        etag: null,
        last_modified: null,
        mime_type: "application/vnd.apple.mpegurl",
        category_id: "video",
        queue_id: "main",
        speed_limit_bps: null,
        headers: {},
        cookies: null,
        referer: null,
        user_agent: null,
        auth: null,
        proxy: null,
        expected_checksum: null,
        checksum_algo: null,
        post_action: { kind: "none" },
        error_message: null,
        retry_count: 0,
        created_at: iso(-120_000),
        updated_at: iso(-1_000),
        completed_at: null,
      },
      {
        id: t3Id,
        url: "https://github.com/rust-lang/rust/archive/refs/tags/1.86.0.tar.gz",
        final_url: null,
        filename: "rust-1.86.0-src.tar.gz",
        destination_dir: "/Users/yunus/Downloads/Compressed",
        protocol: "https",
        status: "paused",
        total_bytes: 285_400_000,
        downloaded_bytes: 112_800_000,
        resumable: true,
        max_segments: 8,
        etag: '"rust-186"',
        last_modified: null,
        mime_type: "application/gzip",
        category_id: "compressed",
        queue_id: "main",
        speed_limit_bps: 2_097_152,
        headers: {},
        cookies: null,
        referer: "https://github.com/rust-lang/rust/releases",
        user_agent: null,
        auth: null,
        proxy: null,
        expected_checksum: null,
        checksum_algo: "sha256",
        post_action: { kind: "none" },
        error_message: null,
        retry_count: 0,
        created_at: iso(-900_000),
        updated_at: iso(-300_000),
        completed_at: null,
      },
      {
        id: t4Id,
        url: "https://ftp.gnu.org/gnu/gcc/gcc-14.2.0/gcc-14.2.0.tar.xz",
        final_url: null,
        filename: "gcc-14.2.0.tar.xz",
        destination_dir: "/Users/yunus/Downloads/Compressed",
        protocol: "ftp",
        status: "queued",
        total_bytes: 92_300_000,
        downloaded_bytes: 0,
        resumable: true,
        max_segments: 1,
        etag: null,
        last_modified: null,
        mime_type: "application/x-xz",
        category_id: "compressed",
        queue_id: "sync",
        speed_limit_bps: null,
        headers: {},
        cookies: null,
        referer: null,
        user_agent: null,
        auth: null,
        proxy: null,
        expected_checksum: null,
        checksum_algo: null,
        post_action: { kind: "none" },
        error_message: null,
        retry_count: 0,
        created_at: iso(-600_000),
        updated_at: iso(-600_000),
        completed_at: null,
      },
      {
        id: t5Id,
        url: "https://doc.rust-lang.org/nightly/reference/rust-reference.pdf",
        final_url: null,
        filename: "rust-reference-manual.pdf",
        destination_dir: "/Users/yunus/Downloads/Documents",
        protocol: "https",
        status: "completed",
        total_bytes: 18_450_000,
        downloaded_bytes: 18_450_000,
        resumable: true,
        max_segments: 4,
        etag: '"pdf-ref"',
        last_modified: null,
        mime_type: "application/pdf",
        category_id: "documents",
        queue_id: "main",
        speed_limit_bps: null,
        headers: {},
        cookies: null,
        referer: null,
        user_agent: null,
        auth: null,
        proxy: null,
        expected_checksum: "e3b0c44298fc1c149afbf4c8996fb924",
        checksum_algo: "sha256",
        post_action: { kind: "none" },
        error_message: null,
        retry_count: 0,
        created_at: iso(-3_600_000),
        updated_at: iso(-3_500_000),
        completed_at: iso(-3_500_000),
      },
    ];

    this.initSegmentsForTask(this.tasks[0], 0.44);
    this.initSegmentsForTask(this.tasks[1], 0.4);
    this.initSegmentsForTask(this.tasks[2], 0.395);
    this.startTicker();
  }

  private initSegmentsForTask(task: DownloadTask, initialRatio = 0) {
    const total = task.total_bytes ?? 100_000_000;
    const count = Math.max(1, task.max_segments);
    const chunk = Math.floor(total / count);
    const segs: SegmentProgress[] = [];
    for (let i = 0; i < count; i++) {
      const start = i * chunk;
      const end = i === count - 1 ? total - 1 : (i + 1) * chunk - 1;
      const len = end - start + 1;
      // Vary fill slightly so work-stealing multi-segment bar looks realistic
      const jitter = i % 3 === 0 ? 1.0 : i % 2 === 0 ? 0.55 : 0.25;
      const done =
        task.status === "completed"
          ? len
          : Math.min(len, Math.floor(len * initialRatio * jitter));
      segs.push({
        segment_id: `${task.id}-seg-${i}`,
        index: i,
        start_byte: start,
        end_byte: end,
        downloaded_bytes: done,
        speed_bps:
          task.status === "downloading" ? 1_200_000 + i * 320_000 : 0,
        status:
          done >= len
            ? "completed"
            : task.status === "paused"
              ? "paused"
              : task.status === "downloading"
                ? "active"
                : "pending",
      });
    }
    this.segmentProgress.set(task.id, segs);
  }

  private startTicker() {
    if (this.tickerId !== null || typeof window === "undefined") return;
    this.tickerId = window.setInterval(() => {
      const nowIso = new Date().toISOString();
      for (const task of this.tasks) {
        if (task.status !== "downloading") continue;
        const segs = this.segmentProgress.get(task.id) ?? [];
        const total = task.total_bytes ?? 100_000_000;
        const capBps =
          task.speed_limit_bps ??
          this.globalLimitBps ??
          (task.protocol === "hls" ? 9_500_000 : 18_500_000);
        const tickBudget = Math.floor(capBps / 5); // 200ms tick

        let activeSegs = segs.filter((s) => s.status === "active");
        if (activeSegs.length === 0) {
          const pending = segs.find((s) => s.status === "pending");
          if (pending) {
            pending.status = "active";
            activeSegs = [pending];
          }
        }

        const perSegBudget =
          activeSegs.length > 0 ? Math.max(1024, Math.floor(tickBudget / activeSegs.length)) : 0;

        let taskSpeed = 0;
        for (const seg of segs) {
          if (seg.status !== "active") {
            seg.speed_bps = 0;
            continue;
          }
          const segLen = (seg.end_byte ?? total - 1) - seg.start_byte + 1;
          const factor = 0.75 + Math.random() * 0.5;
          const step = Math.min(segLen - seg.downloaded_bytes, Math.floor(perSegBudget * factor));
          seg.downloaded_bytes += step;
          seg.speed_bps = step * 5;
          taskSpeed += seg.speed_bps;
          if (seg.downloaded_bytes >= segLen) {
            seg.status = "completed";
            seg.speed_bps = 0;
          }
        }

        const totalDownloaded = segs.reduce((acc, s) => acc + s.downloaded_bytes, 0);
        task.downloaded_bytes = Math.min(total, totalDownloaded);
        task.updated_at = nowIso;

        const remaining = Math.max(0, total - task.downloaded_bytes);
        const eta = taskSpeed > 0 ? Math.ceil(remaining / taskSpeed) : null;
        const percent = total > 0 ? Math.min(100, (task.downloaded_bytes / total) * 100) : null;

        const snapshot: TaskProgressSnapshot = {
          task_id: task.id,
          status: task.status,
          downloaded_bytes: task.downloaded_bytes,
          total_bytes: task.total_bytes,
          speed_bps: taskSpeed,
          eta_seconds: eta,
          percent,
          active_segments: segs.filter((s) => s.status === "active").length,
          segments: segs.map((s) => ({ ...s })),
          timestamp: nowIso,
        };

        this.emitEvent({ type: "progress", ...snapshot });

        if (task.downloaded_bytes >= total) {
          const oldStatus = task.status;
          task.status = "completed";
          task.completed_at = nowIso;
          this.emitEvent({
            type: "status_changed",
            task_id: task.id,
            old_status: oldStatus,
            new_status: "completed",
          });
          this.emitEvent({
            type: "task_completed",
            task_id: task.id,
            output_path: `${task.destination_dir}/${task.filename}`,
            total_bytes: total,
          });
        }
      }
    }, 200);
  }

  private emitEvent(ev: DownloadEvent) {
    this.eventListeners.forEach((cb) => cb(ev));
  }

  onEvent(cb: MockListener<DownloadEvent>): UnlistenFn {
    this.eventListeners.add(cb);
    return () => this.eventListeners.delete(cb);
  }

  onGrabItem(cb: MockListener<GrabberItemPayload>): UnlistenFn {
    this.grabItemListeners.add(cb);
    return () => this.grabItemListeners.delete(cb);
  }

  onGrabDone(cb: MockListener<GrabberDonePayload>): UnlistenFn {
    this.grabDoneListeners.add(cb);
    return () => this.grabDoneListeners.delete(cb);
  }

  onClipboardUrl(cb: MockListener<ClipboardUrlPayload>): UnlistenFn {
    this.clipboardListeners.add(cb);
    return () => this.clipboardListeners.delete(cb);
  }

  onIncomingDownload(cb: MockListener<BrowserDownloadPayload>): UnlistenFn {
    this.incomingListeners.add(cb);
    return () => this.incomingListeners.delete(cb);
  }

  async takePendingBrowserDownload(token: string): Promise<BrowserDownloadPayload | null> {
    const trimmed = token.trim();
    if (!trimmed || trimmed === "missing") return null;
    const stored = this.pendingBrowserDownloads.get(trimmed);
    if (stored) {
      this.pendingBrowserDownloads.delete(trimmed);
      return { ...stored };
    }
    return {
      url: "https://cdn.dolphin-media.example/streams/sample-1080p.mp4",
      filename: "sample-1080p.mp4",
      referer: "https://dolphin-media.example/watch",
      user_agent: "Mozilla/5.0",
      cookies: null,
      headers: {},
      media_type: "mp4",
      quality: "1080p",
      show_dialog: true,
      page_title: "Sample 1080p Video",
    };
  }

  async listDownloads(): Promise<DownloadTask[]> {
    return this.tasks.map((t) => ({ ...t }));
  }

  async getDownload(id: string): Promise<DownloadTask> {
    const found = this.tasks.find((t) => t.id === id);
    if (!found) throw new Error(`Task not found: ${id}`);
    return { ...found };
  }

  async probeUrl(url: string): Promise<ProbeInfoDto> {
    await new Promise((r) => setTimeout(r, 250));
    const parsed = new URL(url);
    const seg = parsed.pathname.split("/").filter(Boolean).pop() || "download.bin";
    const lower = seg.toLowerCase();
    const protocol = lower.endsWith(".m3u8")
      ? "hls"
      : lower.endsWith(".mpd")
        ? "dash"
        : parsed.protocol.startsWith("ftp")
          ? "ftp"
          : "https";
    return {
      url,
      final_url: url,
      filename: seg,
      total_size: protocol === "hls" ? null : 148_920_320,
      supports_range: protocol !== "hls",
      content_type: lower.endsWith(".pdf")
        ? "application/pdf"
        : lower.endsWith(".mp4")
          ? "video/mp4"
          : "application/octet-stream",
      protocol,
      etag: '"mock-etag-9281"',
    };
  }

  async addDownload(request: NewDownloadRequest, startImmediately: boolean): Promise<DownloadTask> {
    const now = new Date().toISOString();
    let filename = request.filename?.trim() || "";
    if (!filename) {
      try {
        const u = new URL(request.url);
        filename = u.pathname.split("/").filter(Boolean).pop() || "download.bin";
      } catch {
        filename = "download.bin";
      }
    }
    const lower = filename.toLowerCase();
    const protocol =
      request.protocol ??
      (lower.endsWith(".m3u8")
        ? "hls"
        : lower.endsWith(".mpd")
          ? "dash"
          : request.url.startsWith("ftp://")
            ? "ftp"
            : "https");

    const task: DownloadTask = {
      id: crypto.randomUUID(),
      url: request.url,
      audio_url: request.audio_url ?? null,
      final_url: null,
      filename,
      destination_dir: request.destination_dir || this.settings.default_download_dir,
      protocol,
      status: startImmediately ? "downloading" : "queued",
      total_bytes: 185_000_000,
      downloaded_bytes: 0,
      resumable: true,
      max_segments: request.max_segments ?? this.settings.default_segments_per_download,
      etag: null,
      last_modified: null,
      mime_type: null,
      category_id: request.category_id ?? "general",
      queue_id: request.queue_id ?? "main",
      speed_limit_bps: request.speed_limit_bps,
      headers: request.headers ?? {},
      cookies: request.cookies,
      referer: request.referer,
      user_agent: request.user_agent,
      auth: request.auth,
      proxy: request.proxy,
      expected_checksum: request.expected_checksum,
      checksum_algo: request.checksum_algo,
      post_action: request.post_action ?? { kind: "none" },
      error_message: null,
      retry_count: 0,
      created_at: now,
      updated_at: now,
      completed_at: null,
    };
    this.tasks.unshift(task);
    this.initSegmentsForTask(task, 0);
    this.emitEvent({ type: "task_added", task: { ...task } });
    return { ...task };
  }

  async startOrResume(id: string): Promise<void> {
    const task = this.tasks.find((t) => t.id === id);
    if (!task || task.status === "completed") return;
    const old = task.status;
    task.status = "downloading";
    const segs = this.segmentProgress.get(task.id) ?? [];
    segs.forEach((s) => {
      if (s.status === "paused" || s.status === "pending") s.status = "active";
    });
    this.emitEvent({ type: "status_changed", task_id: id, old_status: old, new_status: "downloading" });
  }

  async pause(id: string): Promise<void> {
    const task = this.tasks.find((t) => t.id === id);
    if (!task) return;
    const old = task.status;
    task.status = "paused";
    const segs = this.segmentProgress.get(task.id) ?? [];
    segs.forEach((s) => {
      if (s.status === "active") {
        s.status = "paused";
        s.speed_bps = 0;
      }
    });
    this.emitEvent({ type: "status_changed", task_id: id, old_status: old, new_status: "paused" });
  }

  async pauseAll(): Promise<number> {
    let count = 0;
    for (const t of this.tasks) {
      if (t.status === "downloading" || t.status === "connecting") {
        await this.pause(t.id);
        count++;
      }
    }
    return count;
  }

  async resumeAll(): Promise<number> {
    let count = 0;
    for (const t of this.tasks) {
      if (t.status === "paused" || t.status === "queued" || t.status === "pending") {
        await this.startOrResume(t.id);
        count++;
      }
    }
    return count;
  }

  async cancel(id: string): Promise<void> {
    this.tasks = this.tasks.filter((t) => t.id !== id);
    this.segmentProgress.delete(id);
    this.emitEvent({ type: "task_removed", task_id: id });
  }

  async refreshUrl(id: string, newUrl: string, headers?: Record<string, string>): Promise<DownloadTask> {
    const task = this.tasks.find((t) => t.id === id);
    if (!task) throw new Error("Task not found");
    task.url = newUrl;
    if (headers) task.headers = { ...task.headers, ...headers };
    task.error_message = null;
    await this.startOrResume(id);
    return { ...task };
  }

  async verifyChecksum(id: string, _algo: ChecksumAlgo, expectedHex: string): Promise<boolean> {
    const task = this.tasks.find((t) => t.id === id);
    if (!task) return false;
    if (!task.expected_checksum) return expectedHex.trim().length >= 8;
    return task.expected_checksum.toLowerCase() === expectedHex.trim().toLowerCase();
  }

  async setGlobalSpeedLimit(limitBps: number | null): Promise<void> {
    this.globalLimitBps = limitBps;
    this.settings.global_speed_limit_bps = limitBps;
  }

  async setTaskSpeedLimit(id: string, limitBps: number | null): Promise<void> {
    const task = this.tasks.find((t) => t.id === id);
    if (task) task.speed_limit_bps = limitBps;
  }

  async listCategories(): Promise<Category[]> {
    return this.categories.map((c) => ({ ...c }));
  }

  async saveCategory(category: Category): Promise<Category> {
    const idx = this.categories.findIndex((c) => c.id === category.id);
    if (idx >= 0) this.categories[idx] = { ...category };
    else this.categories.push({ ...category });
    return { ...category };
  }

  async deleteCategory(id: string): Promise<void> {
    this.categories = this.categories.filter((c) => c.id !== id || c.is_default);
  }

  async getSettings(): Promise<AppSettings> {
    return { ...this.settings };
  }

  async saveSettings(settings: AppSettings): Promise<AppSettings> {
    this.settings = { ...settings };
    this.globalLimitBps = settings.global_speed_limit_bps;
    return { ...this.settings };
  }

  async listQueues(): Promise<DownloadQueue[]> {
    return this.queues.map((q) => ({ ...q }));
  }

  async saveQueue(queue: DownloadQueue): Promise<DownloadQueue> {
    const idx = this.queues.findIndex((q) => q.id === queue.id);
    if (idx >= 0) this.queues[idx] = { ...queue };
    else this.queues.push({ ...queue });
    return { ...queue };
  }

  async deleteQueue(id: string): Promise<void> {
    this.queues = this.queues.filter((q) => q.id !== id || q.is_default);
  }

  async startQueue(queueId: string): Promise<void> {
    this.emitEvent({ type: "queue_state_changed", queue_id: queueId, active: true });
    for (const t of this.tasks) {
      if (t.queue_id === queueId && (t.status === "queued" || t.status === "paused")) {
        await this.startOrResume(t.id);
      }
    }
  }

  async stopQueue(queueId: string): Promise<void> {
    this.emitEvent({ type: "queue_state_changed", queue_id: queueId, active: false });
    for (const t of this.tasks) {
      if (t.queue_id === queueId && t.status === "downloading") {
        await this.pause(t.id);
      }
    }
  }

  expandWildcard(pattern: string): string[] {
    const match = pattern.match(/\[([^\]]+)\]/);
    if (!match) return pattern.trim() ? [pattern.trim()] : [];
    const token = match[1];
    const [rangePart, stepPart] = token.split(":");
    const step = stepPart ? Math.max(1, parseInt(stepPart, 10) || 1) : 1;
    const [startStr, endStr] = rangePart.split("-");
    if (!startStr || !endStr) return [pattern];

    let values: string[] = [];
    if (/^\d+$/.test(startStr) && /^\d+$/.test(endStr)) {
      const start = parseInt(startStr, 10);
      const end = parseInt(endStr, 10);
      const pad = startStr.length;
      for (let i = start; i <= end && values.length < 2000; i += step) {
        values.push(String(i).padStart(pad, "0"));
      }
    } else if (startStr.length === 1 && endStr.length === 1) {
      const s = startStr.charCodeAt(0);
      const e = endStr.charCodeAt(0);
      for (let c = s; c <= e && values.length < 2000; c += step) {
        values.push(String.fromCharCode(c));
      }
    }
    if (values.length === 0) return [pattern];
    const prefix = pattern.slice(0, match.index);
    const suffix = pattern.slice((match.index ?? 0) + match[0].length);
    const rest = this.expandWildcard(suffix);
    const out: string[] = [];
    for (const v of values) {
      for (const r of rest) {
        out.push(`${prefix}${v}${r}`);
        if (out.length >= 2000) return out;
      }
    }
    return out;
  }

  async previewBatchWildcard(pattern: string): Promise<BatchPreviewDto> {
    const urls = this.expandWildcard(pattern);
    return {
      total_count: urls.length,
      sample_urls: urls.slice(0, 12),
    };
  }

  async importUrlList(content: string, format: string): Promise<string[]> {
    if (format === "ef2") {
      const urls: string[] = [];
      const blocks = content.split("<");
      for (const b of blocks) {
        const lines = b
          .split(/\r?\n/)
          .map((l) => l.trim())
          .filter(Boolean);
        const firstUrl = lines.find((l) => /^https?:\/\//i.test(l) || /^ftp:\/\//i.test(l));
        if (firstUrl) urls.push(firstUrl);
      }
      return urls;
    }
    return content
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l && !l.startsWith("#"));
  }

  async exportUrlList(format: string): Promise<string> {
    if (format === "json") {
      return JSON.stringify(
        {
          version: 1,
          exported_at: new Date().toISOString(),
          categories: this.categories,
          queues: this.queues,
          tasks: this.tasks,
        },
        null,
        2,
      );
    }
    if (format === "ef2") {
      return this.tasks
        .map((t) => {
          const lines = ["<", t.url];
          if (t.cookies) lines.push(`cookie: ${t.cookies}`);
          if (t.referer) lines.push(`referer: ${t.referer}`);
          lines.push(">");
          return lines.join("\r\n");
        })
        .join("\r\n");
    }
    return this.tasks.map((t) => t.url).join("\n");
  }

  async startSiteGrab(config: GrabberConfig): Promise<string> {
    const jobId = `grab-${Date.now()}`;
    this.activeGrabJobs.set(jobId, true);
    const base = config.start_url.replace(/\/+$/, "");
    const mockSamples: GrabbedFile[] = [
      {
        url: `${base}/assets/hero-banner.png`,
        filename: "hero-banner.png",
        relative_path: "assets/hero-banner.png",
        extension: "png",
        depth: 0,
        source_tag: "img",
        content_type: "image/png",
        size_bytes: 1_842_000,
        referer: config.start_url,
      },
      {
        url: `${base}/docs/architecture-spec.pdf`,
        filename: "architecture-spec.pdf",
        relative_path: "docs/architecture-spec.pdf",
        extension: "pdf",
        depth: 1,
        source_tag: "a",
        content_type: "application/pdf",
        size_bytes: 4_510_200,
        referer: config.start_url,
      },
      {
        url: `${base}/media/intro-1080p.mp4`,
        filename: "intro-1080p.mp4",
        relative_path: "media/intro-1080p.mp4",
        extension: "mp4",
        depth: 1,
        source_tag: "video",
        content_type: "video/mp4",
        size_bytes: 38_920_000,
        referer: config.start_url,
      },
      {
        url: `${base}/releases/sdk-bundle-v2.zip`,
        filename: "sdk-bundle-v2.zip",
        relative_path: "releases/sdk-bundle-v2.zip",
        extension: "zip",
        depth: 2,
        source_tag: "a",
        content_type: "application/zip",
        size_bytes: 94_120_400,
        referer: config.start_url,
      },
      {
        url: `${base}/audio/theme-lossless.flac`,
        filename: "theme-lossless.flac",
        relative_path: "audio/theme-lossless.flac",
        extension: "flac",
        depth: 2,
        source_tag: "audio",
        content_type: "audio/flac",
        size_bytes: 27_400_000,
        referer: config.start_url,
      },
    ].filter((item) => {
      if (config.allowed_extensions.length === 0) return true;
      return item.extension ? config.allowed_extensions.includes(item.extension) : false;
    });

    (async () => {
      let emitted = 0;
      for (const file of mockSamples) {
        if (!this.activeGrabJobs.get(jobId)) break;
        await new Promise((r) => setTimeout(r, 220));
        if (!this.activeGrabJobs.get(jobId)) break;
        this.grabItemListeners.forEach((cb) => cb({ job_id: jobId, file }));
        emitted++;
      }
      this.activeGrabJobs.delete(jobId);
      this.grabDoneListeners.forEach((cb) =>
        cb({ job_id: jobId, total_found: emitted, error: null }),
      );
    })();

    return jobId;
  }

  async cancelSiteGrab(jobId: string): Promise<void> {
    this.activeGrabJobs.set(jobId, false);
  }

  async getAppInfo(): Promise<AppInfoDto> {
    return {
      version: "0.1.0",
      ipc_socket_path: "/tmp/ddm-ipc.sock",
      http_bridge_addr: "127.0.0.1:17420",
      bridge_running: true,
      ffmpeg_available: true,
      os: "macos",
    };
  }

  private installedBrowsers: string[] = ["chrome"];

  async getBrowserIntegrationStatus(): Promise<BrowserIntegrationStatusDto> {
    return {
      bridge_running: true,
      http_bridge_addr: "127.0.0.1:17420",
      native_host_binary: "/usr/local/bin/ddm-native-host",
      installed_browsers: [...this.installedBrowsers],
      extension_chrome_dir: "extensions/browser-extension/dist/chrome",
      extension_firefox_dir: "extensions/browser-extension/dist/firefox",
    };
  }

  async installNativeHost(_chromeExtensionIds: string[]): Promise<string[]> {
    this.installedBrowsers = ["chrome", "brave", "edge", "firefox"];
    return [...this.installedBrowsers];
  }

  async openExtensionFolder(browser: "chrome" | "firefox"): Promise<string> {
    return `extensions/browser-extension/dist/${browser}`;
  }
}

const mock = new MockBackend();
const pendingBrowserDownloadPromises = new Map<
  string,
  Promise<BrowserDownloadPayload | null>
>();

// ============================================================================
// Public Typed API Wrapper
// ============================================================================

export async function setCurrentWindowTitle(title: string): Promise<void> {
  if (!isTauriRuntime()) {
    if (typeof document !== "undefined") {
      document.title = title;
    }
    return;
  }
  await getCurrentWindow().setTitle(title);
}

export async function closeCurrentWindow(): Promise<void> {
  if (!isTauriRuntime()) {
    if (typeof window !== "undefined") {
      window.close();
    }
    return;
  }
  await getCurrentWindow().close();
}

export async function resizeCurrentWindow(width: number, height: number): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await getCurrentWindow().setSize(new LogicalSize(width, height));
  } catch {
    // ignore resize errors in environments without window control
  }
}

export const ddmApi = {
  async listDownloads(): Promise<DownloadTask[]> {
    if (!isTauriRuntime()) return mock.listDownloads();
    return invoke<DownloadTask[]>("list_downloads");
  },

  async getDownload(id: string): Promise<DownloadTask> {
    if (!isTauriRuntime()) return mock.getDownload(id);
    return invoke<DownloadTask>("get_download", { id });
  },

  async probeUrl(params: {
    url: string;
    headers?: Record<string, string> | null;
    cookies?: string | null;
    referer?: string | null;
  }): Promise<ProbeInfoDto> {
    if (!isTauriRuntime()) return mock.probeUrl(params.url);
    return invoke<ProbeInfoDto>("probe_url", {
      url: params.url,
      headers: params.headers ?? null,
      cookies: params.cookies ?? null,
      referer: params.referer ?? null,
    });
  },

  async addDownload(
    request: NewDownloadRequest,
    startImmediately: boolean,
  ): Promise<DownloadTask> {
    if (!isTauriRuntime()) return mock.addDownload(request, startImmediately);
    return invoke<DownloadTask>("add_download", {
      request,
      startImmediately,
    });
  },

  async startDownload(id: string): Promise<void> {
    if (!isTauriRuntime()) return mock.startOrResume(id);
    return invoke<void>("start_download", { id });
  },

  async pauseDownload(id: string): Promise<void> {
    if (!isTauriRuntime()) return mock.pause(id);
    return invoke<void>("pause_download", { id });
  },

  async resumeDownload(id: string): Promise<void> {
    if (!isTauriRuntime()) return mock.startOrResume(id);
    return invoke<void>("resume_download", { id });
  },

  async pauseAll(): Promise<number> {
    if (!isTauriRuntime()) return mock.pauseAll();
    return invoke<number>("pause_all");
  },

  async resumeAll(): Promise<number> {
    if (!isTauriRuntime()) return mock.resumeAll();
    return invoke<number>("resume_all");
  },

  async cancelDownload(id: string, deleteFile: boolean): Promise<void> {
    if (!isTauriRuntime()) return mock.cancel(id);
    return invoke<void>("cancel_download", { id, deleteFile });
  },

  async refreshDownloadUrl(
    id: string,
    newUrl: string,
    headers?: Record<string, string> | null,
  ): Promise<DownloadTask> {
    if (!isTauriRuntime()) return mock.refreshUrl(id, newUrl, headers ?? undefined);
    return invoke<DownloadTask>("refresh_download_url", {
      id,
      newUrl,
      headers: headers ?? null,
    });
  },

  async verifyDownloadChecksum(
    id: string,
    algo: ChecksumAlgo,
    expectedHex: string,
  ): Promise<boolean> {
    if (!isTauriRuntime()) return mock.verifyChecksum(id, algo, expectedHex);
    return invoke<boolean>("verify_download_checksum", {
      id,
      algo,
      expectedHex,
    });
  },

  async setGlobalSpeedLimit(limitBps: number | null): Promise<void> {
    if (!isTauriRuntime()) return mock.setGlobalSpeedLimit(limitBps);
    return invoke<void>("set_global_speed_limit", { limitBps });
  },

  async setTaskSpeedLimit(id: string, limitBps: number | null): Promise<void> {
    if (!isTauriRuntime()) return mock.setTaskSpeedLimit(id, limitBps);
    return invoke<void>("set_task_speed_limit", { id, limitBps });
  },

  async openFile(path: string): Promise<void> {
    if (!isTauriRuntime()) {
      console.info("[Mock] open_file:", path);
      return;
    }
    return invoke<void>("open_file", { path });
  },

  async openFolder(path: string): Promise<void> {
    if (!isTauriRuntime()) {
      console.info("[Mock] open_folder:", path);
      return;
    }
    return invoke<void>("open_folder", { path });
  },

  async listCategories(): Promise<Category[]> {
    if (!isTauriRuntime()) return mock.listCategories();
    return invoke<Category[]>("list_categories");
  },

  async saveCategory(category: Category): Promise<Category> {
    if (!isTauriRuntime()) return mock.saveCategory(category);
    return invoke<Category>("save_category", { category });
  },

  async deleteCategory(id: string): Promise<void> {
    if (!isTauriRuntime()) return mock.deleteCategory(id);
    return invoke<void>("delete_category", { id });
  },

  async getSettings(): Promise<AppSettings> {
    if (!isTauriRuntime()) return mock.getSettings();
    return invoke<AppSettings>("get_settings");
  },

  async saveSettings(settings: AppSettings): Promise<AppSettings> {
    if (!isTauriRuntime()) return mock.saveSettings(settings);
    return invoke<AppSettings>("save_settings", { settings });
  },

  async listQueues(): Promise<DownloadQueue[]> {
    if (!isTauriRuntime()) return mock.listQueues();
    return invoke<DownloadQueue[]>("list_queues");
  },

  async saveQueue(queue: DownloadQueue): Promise<DownloadQueue> {
    if (!isTauriRuntime()) return mock.saveQueue(queue);
    return invoke<DownloadQueue>("save_queue", { queue });
  },

  async deleteQueue(id: string): Promise<void> {
    if (!isTauriRuntime()) return mock.deleteQueue(id);
    return invoke<void>("delete_queue", { id });
  },

  async startQueue(queueId: string): Promise<void> {
    if (!isTauriRuntime()) return mock.startQueue(queueId);
    return invoke<void>("start_queue", { queueId });
  },

  async stopQueue(queueId: string): Promise<void> {
    if (!isTauriRuntime()) return mock.stopQueue(queueId);
    return invoke<void>("stop_queue", { queueId });
  },

  async previewBatchWildcard(pattern: string): Promise<BatchPreviewDto> {
    if (!isTauriRuntime()) return mock.previewBatchWildcard(pattern);
    return invoke<BatchPreviewDto>("preview_batch_wildcard", { pattern });
  },

  async addBatchDownloads(params: {
    urls: string[];
    saveDir: string | null;
    categoryId: string | null;
    queueId: string | null;
    startImmediately: boolean;
  }): Promise<DownloadTask[]> {
    if (!isTauriRuntime()) {
      const added: DownloadTask[] = [];
      for (const url of params.urls) {
        added.push(
          await mock.addDownload(
            {
              url,
              filename: null,
              destination_dir: params.saveDir,
              category_id: params.categoryId,
              queue_id: params.queueId,
              max_segments: null,
              speed_limit_bps: null,
              headers: {},
              cookies: null,
              referer: null,
              user_agent: null,
              auth: null,
              proxy: null,
              expected_checksum: null,
              checksum_algo: null,
              post_action: null,
              duplicate_policy: null,
              start_immediately: params.startImmediately,
            },
            params.startImmediately,
          ),
        );
      }
      return added;
    }
    return invoke<DownloadTask[]>("add_batch_downloads", {
      urls: params.urls,
      saveDir: params.saveDir,
      categoryId: params.categoryId,
      queueId: params.queueId,
      startImmediately: params.startImmediately,
    });
  },

  async importUrlList(content: string, format: "txt" | "ef2"): Promise<string[]> {
    if (!isTauriRuntime()) return mock.importUrlList(content, format);
    return invoke<string[]>("import_url_list", { content, format });
  },

  async exportUrlList(format: "txt" | "ef2" | "json"): Promise<string> {
    if (!isTauriRuntime()) return mock.exportUrlList(format);
    return invoke<string>("export_url_list", { format });
  },

  async startSiteGrab(config: GrabberConfig): Promise<string> {
    if (!isTauriRuntime()) return mock.startSiteGrab(config);
    return invoke<string>("start_site_grab", { config });
  },

  async cancelSiteGrab(jobId: string): Promise<void> {
    if (!isTauriRuntime()) return mock.cancelSiteGrab(jobId);
    return invoke<void>("cancel_site_grab", { jobId });
  },

  async getAppInfo(): Promise<AppInfoDto> {
    if (!isTauriRuntime()) return mock.getAppInfo();
    return invoke<AppInfoDto>("get_app_info");
  },

  async getBrowserIntegrationStatus(): Promise<BrowserIntegrationStatusDto> {
    if (!isTauriRuntime()) return mock.getBrowserIntegrationStatus();
    return invoke<BrowserIntegrationStatusDto>("get_browser_integration_status");
  },

  async installNativeHost(chromeExtensionIds: string[]): Promise<string[]> {
    if (!isTauriRuntime()) return mock.installNativeHost(chromeExtensionIds);
    return invoke<string[]>("install_native_host", { chromeExtensionIds });
  },

  async openExtensionFolder(browser: "chrome" | "firefox"): Promise<string> {
    if (!isTauriRuntime()) return mock.openExtensionFolder(browser);
    return invoke<string>("open_extension_folder", { browser });
  },

  async takePendingBrowserDownload(
    token: string,
  ): Promise<BrowserDownloadPayload | null> {
    if (!isTauriRuntime()) return mock.takePendingBrowserDownload(token);
    const trimmed = token.trim();
    if (!trimmed) return null;
    const existing = pendingBrowserDownloadPromises.get(trimmed);
    if (existing) return existing;
    const promise = invoke<BrowserDownloadPayload | null>(
      "take_pending_browser_download",
      { token: trimmed },
    );
    pendingBrowserDownloadPromises.set(trimmed, promise);
    return promise;
  },

  async openDownloadWindow(taskId: string): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("open_download_window", { taskId });
  },

  async listenDownloadEvents(
    handler: (event: DownloadEvent) => void,
  ): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return mock.onEvent(handler);
    return listen<DownloadEvent>("ddm://event", (e) => handler(e.payload));
  },

  async listenGrabberItem(
    handler: (payload: GrabberItemPayload) => void,
  ): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return mock.onGrabItem(handler);
    return listen<GrabberItemPayload>("ddm://grabber-item", (e) => handler(e.payload));
  },

  async listenGrabberDone(
    handler: (payload: GrabberDonePayload) => void,
  ): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return mock.onGrabDone(handler);
    return listen<GrabberDonePayload>("ddm://grabber-done", (e) => handler(e.payload));
  },

  async listenClipboardUrl(
    handler: (payload: ClipboardUrlPayload) => void,
  ): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return mock.onClipboardUrl(handler);
    return listen<ClipboardUrlPayload>("ddm://clipboard-url", (e) => handler(e.payload));
  },

  async listenIncomingDownload(
    handler: (payload: BrowserDownloadPayload) => void,
  ): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return mock.onIncomingDownload(handler);
    return listen<BrowserDownloadPayload>("ddm://incoming-download", (e) =>
      handler(e.payload),
    );
  },

  async listenOpenAddModal(handler: () => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<unknown>("ddm://open-add-modal", () => handler());
  },
};
