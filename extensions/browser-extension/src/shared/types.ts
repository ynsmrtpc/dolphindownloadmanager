export type BypassKey = 'Alt' | 'Control' | 'Shift';

export type MediaFormat = 'HLS' | 'DASH' | 'MP4' | 'WEBM' | 'MKV' | 'AUDIO' | 'OTHER';

export type MediaCategory = 'hls' | 'dash' | 'video' | 'audio' | 'ytdlp';

export type SubtitleFormat = 'vtt' | 'srt' | 'ass' | 'hls';

export interface SubtitleTrack {
  url: string;
  label?: string;
  language?: string;
  format?: SubtitleFormat;
  content?: string;
}

export const DEFAULT_INTERCEPTED_EXTENSIONS: readonly string[] = [
  'zip',
  'rar',
  '7z',
  'tar',
  'gz',
  'bz2',
  'xz',
  'zst',
  'exe',
  'msi',
  'dmg',
  'pkg',
  'deb',
  'rpm',
  'AppImage',
  'iso',
  'img',
  'pdf',
  'mp4',
  'mkv',
  'webm',
  'mov',
  'avi',
  'wmv',
  'flv',
  'm4v',
  'mp3',
  'flac',
  'wav',
  'aac',
  'ogg',
  'm4a',
  'opus',
  'apk',
  'ipa',
  'bin',
  'torrent',
];

export interface ExtensionSettings {
  enabled: boolean;
  interceptExtensions: string[];
  minFileSizeKb: number;
  excludedDomains: string[];
  bypassKey: BypassKey;
  showVideoPanel: boolean;
  httpBridgePort: number;
}

export const DEFAULT_SETTINGS: ExtensionSettings = {
  enabled: true,
  interceptExtensions: [...DEFAULT_INTERCEPTED_EXTENSIONS],
  minFileSizeKb: 0,
  excludedDomains: [],
  bypassKey: 'Alt',
  showVideoPanel: true,
  httpBridgePort: 17420,
};

export interface DetectedMedia {
  id: string;
  url: string;
  canonicalUrl: string;
  filename: string;
  displayLabel?: string;
  format: MediaFormat;
  mediaType: MediaCategory;
  contentType?: string;
  sizeBytes?: number;
  isEstimatedSize?: boolean;
  quality?: string;
  resolution?: string;
  bandwidth?: number;
  durationSeconds?: number;
  audioUrl?: string;
  audioLabel?: string;
  parentMasterUrl?: string;
  referer?: string;
  requestHeaders?: Record<string, string>;
  playlistText?: string;
  audioPlaylistText?: string;
  pageTitle?: string;
  subtitles?: SubtitleTrack[];
  isSegment?: boolean;
  frameId?: number;
  tabId: number;
  detectedAt: number;
}

export interface DownloadPayload {
  url: string;
  filename?: string;
  referer?: string;
  user_agent?: string;
  cookies?: string;
  headers?: Record<string, string>;
  audio_url?: string;
  media_type?: MediaCategory | string;
  quality?: string;
  show_dialog?: boolean;
  page_title?: string;
  playlist_text?: string;
  audio_playlist_text?: string;
  subtitles?: SubtitleTrack[];
}

export type NativeMessageRequest =
  | { type: 'ping' }
  | { type: 'add_download'; payload: DownloadPayload }
  | { type: 'add_batch'; payload: { items: DownloadPayload[] } }
  | { type: 'get_status' };

export type BridgeTransport = 'native' | 'http' | 'none';

export interface DdmStatusSnapshot {
  version?: string;
  activeDownloads: number;
  totalSpeedBps: number;
}

export interface BridgeResponse<T = unknown> {
  ok: boolean;
  transport: BridgeTransport;
  data?: T;
  error?: string;
}

export interface DownloadFilterInput {
  url: string;
  finalUrl?: string;
  filename?: string;
  mime?: string;
  fileSize?: number;
  totalBytes?: number;
  referrer?: string;
  byExtensionId?: string;
}

export interface PageLinkItem {
  url: string;
  filename?: string;
  text?: string;
}

export type ExtRuntimeMessage =
  | { type: 'bypass_state'; held: boolean }
  | { type: 'get_content_init' }
  | { type: 'media_updated'; media: DetectedMedia[]; hasSubframeVideo?: boolean }
  | { type: 'settings_updated'; settings: ExtensionSettings }
  | { type: 'download_media'; media: DetectedMedia }
  | {
      type: 'page_media_detected';
      url: string;
      contentType?: string;
      contentLength?: number;
      contentRange?: string;
      source?: string;
      pageTitle?: string;
    }
  | {
      type: 'hls_manifest_detected';
      url: string;
      text: string;
      pageTitle?: string;
    }
  | {
      type: 'youtube_page_detected';
      url: string;
      pageTitle?: string;
    }
  | {
      type: 'subtitle_detected';
      url: string;
      label?: string;
      language?: string;
      format?: SubtitleFormat;
      content?: string;
    }
  | { type: 'frame_video_state'; hasVideo: boolean }
  | { type: 'collect_page_links' }
  | { type: 'get_tab_media'; tabId?: number }
  | { type: 'get_bridge_status' }
  | { type: 'get_settings' }
  | { type: 'update_settings'; patch: Partial<ExtensionSettings> };
