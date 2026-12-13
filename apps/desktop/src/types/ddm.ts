export type Protocol =
  | "http"
  | "https"
  | "ftp"
  | "ftps"
  | "sftp"
  | "hls"
  | "dash";

export type DownloadStatus =
  | "pending"
  | "queued"
  | "connecting"
  | "downloading"
  | "paused"
  | "merging"
  | "verifying"
  | "completed"
  | "failed"
  | "cancelled";

export type SegmentStatus =
  | "pending"
  | "active"
  | "paused"
  | "completed"
  | "failed";

export type AuthConfig =
  | { kind: "basic"; username: string; password: string }
  | { kind: "digest"; username: string; password: string };

export type ProxyConfig =
  | { kind: "none" }
  | { kind: "system" }
  | {
      kind: "http";
      host: string;
      port: number;
      username?: string | null;
      password?: string | null;
    }
  | {
      kind: "https";
      host: string;
      port: number;
      username?: string | null;
      password?: string | null;
    }
  | {
      kind: "socks5";
      host: string;
      port: number;
      username?: string | null;
      password?: string | null;
    };

export type ChecksumAlgo = "md5" | "sha1" | "sha256";

export type PostAction =
  | { kind: "none" }
  | { kind: "open_file" }
  | { kind: "open_folder" }
  | { kind: "run_command"; command: string; args: string[] }
  | { kind: "shutdown_system" }
  | { kind: "sleep_system" }
  | { kind: "exit_app" };

export type DuplicatePolicy = "auto_rename" | "overwrite" | "skip" | "prompt";

export interface DownloadTask {
  id: string;
  url: string;
  audio_url?: string | null;
  final_url: string | null;
  filename: string;
  destination_dir: string;
  protocol: Protocol;
  status: DownloadStatus;
  total_bytes: number | null;
  downloaded_bytes: number;
  resumable: boolean;
  max_segments: number;
  etag: string | null;
  last_modified: string | null;
  mime_type: string | null;
  category_id: string | null;
  queue_id: string | null;
  speed_limit_bps: number | null;
  headers: Record<string, string>;
  cookies: string | null;
  referer: string | null;
  user_agent: string | null;
  auth: AuthConfig | null;
  proxy: ProxyConfig | null;
  expected_checksum: string | null;
  checksum_algo: ChecksumAlgo | null;
  post_action: PostAction;
  error_message: string | null;
  retry_count: number;
  created_at: string;
  updated_at: string;
  completed_at: string | null;
}

export interface Category {
  id: string;
  name: string;
  extensions: string[];
  save_dir: string;
  icon: string | null;
  is_default: boolean;
}

export interface QueueSchedule {
  enabled: boolean;
  start_time: string | null;
  stop_time: string | null;
  days_of_week: number[];
  start_on_launch: boolean;
}

export interface DownloadQueue {
  id: string;
  name: string;
  max_concurrent: number;
  speed_limit_bps: number | null;
  schedule: QueueSchedule;
  post_action: PostAction;
  is_default: boolean;
  created_at: string;
}

export interface AppSettings {
  default_download_dir: string;
  temp_dir: string;
  max_concurrent_downloads: number;
  default_segments_per_download: number;
  global_speed_limit_bps: number | null;
  duplicate_policy: DuplicatePolicy;
  proxy: ProxyConfig;
  user_agent: string;
  connect_timeout_secs: number;
  max_retries: number;
  retry_delay_secs: number;
  verify_checksums: boolean;
  clipboard_monitoring: boolean;
  minimize_to_tray: boolean;
  start_on_boot: boolean;
  ffmpeg_path: string | null;
}

export interface SubtitleTrack {
  url: string;
  label?: string | null;
  language?: string | null;
  format?: string | null;
  content?: string | null;
}

export interface NewDownloadRequest {
  url: string;
  protocol?: Protocol | null;
  audio_url?: string | null;
  playlist_text?: string | null;
  audio_playlist_text?: string | null;
  subtitles?: SubtitleTrack[];
  filename: string | null;
  destination_dir: string | null;
  category_id: string | null;
  queue_id: string | null;
  max_segments: number | null;
  speed_limit_bps: number | null;
  headers: Record<string, string>;
  cookies: string | null;
  referer: string | null;
  user_agent: string | null;
  auth: AuthConfig | null;
  proxy: ProxyConfig | null;
  expected_checksum: string | null;
  checksum_algo: ChecksumAlgo | null;
  post_action: PostAction | null;
  duplicate_policy: DuplicatePolicy | null;
  start_immediately: boolean;
}

export interface SegmentProgress {
  segment_id: string;
  index: number;
  start_byte: number;
  end_byte: number | null;
  downloaded_bytes: number;
  speed_bps: number;
  status: SegmentStatus;
}

export interface TaskProgressSnapshot {
  task_id: string;
  status: DownloadStatus;
  downloaded_bytes: number;
  total_bytes: number | null;
  speed_bps: number;
  eta_seconds: number | null;
  percent: number | null;
  active_segments: number;
  segments: SegmentProgress[];
  timestamp: string;
}

export type DownloadEvent =
  | { type: "task_added"; task: DownloadTask }
  | {
      type: "status_changed";
      task_id: string;
      old_status: DownloadStatus;
      new_status: DownloadStatus;
    }
  | ({ type: "progress" } & TaskProgressSnapshot)
  | { type: "progress_batch"; snapshots: TaskProgressSnapshot[] }
  | {
      type: "task_completed";
      task_id: string;
      output_path: string;
      total_bytes: number;
    }
  | {
      type: "task_failed";
      task_id: string;
      error: string;
      retryable: boolean;
    }
  | { type: "task_removed"; task_id: string }
  | { type: "queue_state_changed"; queue_id: string; active: boolean };

export interface ProbeInfoDto {
  url: string;
  final_url: string;
  filename: string;
  total_size: number | null;
  supports_range: boolean;
  content_type: string | null;
  protocol: Protocol;
  etag: string | null;
}

export interface BatchPreviewDto {
  total_count: number;
  sample_urls: string[];
}

export interface GrabberConfig {
  start_url: string;
  max_depth: number;
  same_domain_only: boolean;
  include_subdomains: boolean;
  allowed_extensions: string[];
  exclude_patterns: string[];
  max_files: number;
  concurrency: number;
  headers: Record<string, string>;
  cookies: string | null;
  user_agent: string | null;
  preserve_directory_structure: boolean;
  timeout_secs: number;
}

export interface GrabbedFile {
  url: string;
  filename: string;
  relative_path: string;
  extension: string | null;
  depth: number;
  source_tag: string;
  content_type: string | null;
  size_bytes: number | null;
  referer: string | null;
}

export interface GrabberItemPayload {
  job_id: string;
  file: GrabbedFile;
}

export interface GrabberDonePayload {
  job_id: string;
  total_found: number;
  error: string | null;
}

export interface ClipboardUrlPayload {
  url: string;
}

export interface BrowserDownloadPayload {
  url: string;
  filename: string | null;
  referer: string | null;
  user_agent: string | null;
  cookies: string | null;
  headers: Record<string, string>;
  media_type: string | null;
  audio_url?: string | null;
  quality: string | null;
  show_dialog: boolean | null;
  page_title: string | null;
  playlist_text?: string | null;
  audio_playlist_text?: string | null;
  subtitles?: SubtitleTrack[] | null;
}

export interface AppInfoDto {
  version: string;
  ipc_socket_path: string;
  http_bridge_addr: string;
  bridge_running: boolean;
  ffmpeg_available: boolean;
  os: string;
}

export interface BrowserIntegrationStatusDto {
  bridge_running: boolean;
  http_bridge_addr: string;
  native_host_binary: string | null;
  installed_browsers: string[];
  extension_chrome_dir: string | null;
  extension_firefox_dir: string | null;
}

// UI-specific state types
export type UiTheme = "dark" | "light";
export type UiLang = "tr" | "en";

export type SidebarFilter =
  | { kind: "view"; view: "all" | "active" | "completed" | "unfinished" }
  | { kind: "category"; categoryId: string }
  | { kind: "queue"; queueId: string };

export type SortField =
  | "filename"
  | "size"
  | "progress"
  | "speed"
  | "eta"
  | "connections"
  | "category"
  | "created_at";

export type SortDirection = "asc" | "desc";

export type ModalState =
  | { type: "add_download"; initialUrl?: string }
  | { type: "batch_download" }
  | { type: "site_grabber" }
  | { type: "scheduler"; queueId?: string }
  | { type: "refresh_url"; taskId: string }
  | { type: "verify_checksum"; taskId: string }
  | { type: "task_speed_limit"; taskId: string }
  | { type: "settings"; tab?: "general" | "connection" | "categories" | "browser" | "post" };

export interface ToastMessage {
  id: string;
  kind: "info" | "success" | "warning" | "error";
  title: string;
  detail?: string;
}
