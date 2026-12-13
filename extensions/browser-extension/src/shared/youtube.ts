import { isVideoPlaybackUrl, sanitizeFilename } from './filters';
import { DetectedMedia, MediaFormat } from './types';

const YOUTUBE_ID_RE = /^[A-Za-z0-9_-]{6,20}$/;

interface YouTubeOptionSpec {
  quality: 'best' | '1080p' | '720p' | '480p' | 'audio';
  displayLabel: string;
  resolution: string;
  format: MediaFormat;
  buildFilename: (cleanTitle: string) => string;
}

const YOUTUBE_OPTIONS: readonly YouTubeOptionSpec[] = [
  {
    quality: 'best',
    displayLabel: 'En İyi Kalite (MP4)',
    resolution: 'En İyi',
    format: 'MP4',
    buildFilename: (title) => `${title}.mp4`,
  },
  {
    quality: '1080p',
    displayLabel: '1080p Full HD (MP4)',
    resolution: '1080p',
    format: 'MP4',
    buildFilename: (title) => `${title} (1080p).mp4`,
  },
  {
    quality: '720p',
    displayLabel: '720p HD (MP4)',
    resolution: '720p',
    format: 'MP4',
    buildFilename: (title) => `${title} (720p).mp4`,
  },
  {
    quality: '480p',
    displayLabel: '480p (MP4)',
    resolution: '480p',
    format: 'MP4',
    buildFilename: (title) => `${title} (480p).mp4`,
  },
  {
    quality: 'audio',
    displayLabel: 'Sadece Ses (M4A)',
    resolution: 'M4A',
    format: 'AUDIO',
    buildFilename: (title) => `${title}.m4a`,
  },
];

/** Returns true if hostname belongs to YouTube / YouTube Music / youtu.be. */
export function isYouTubeHost(hostname: string): boolean {
  const host = hostname.trim().toLowerCase();
  return (
    host === 'youtube.com' ||
    host.endsWith('.youtube.com') ||
    host === 'youtu.be' ||
    host === 'youtube-nocookie.com' ||
    host.endsWith('.youtube-nocookie.com')
  );
}

/** Returns true when the given HTTP(S) URL is on a YouTube domain. */
export function isYouTubePageUrl(rawUrl?: string): boolean {
  if (!rawUrl) return false;
  try {
    const parsed = new URL(rawUrl);
    return isYouTubeHost(parsed.hostname);
  } catch {
    return false;
  }
}

/** Extracts a valid YouTube video ID from watch, shorts, live, or youtu.be URLs. */
export function extractYouTubeVideoId(rawUrl?: string): string | null {
  if (!rawUrl) return null;
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return null;
  }

  const host = parsed.hostname.toLowerCase();
  if (!isYouTubeHost(host)) {
    return null;
  }

  if (host === 'youtu.be') {
    const seg = parsed.pathname.split('/').filter(Boolean)[0] ?? '';
    return YOUTUBE_ID_RE.test(seg) ? seg : null;
  }

  const path = parsed.pathname;
  if (path === '/watch' || path === '/watch/') {
    const v = parsed.searchParams.get('v')?.trim() ?? '';
    return YOUTUBE_ID_RE.test(v) ? v : null;
  }

  const pathMatch = path.match(/^\/(?:shorts|live)\/([A-Za-z0-9_-]{6,20})(?:\/|$)/);
  if (pathMatch?.[1] && YOUTUBE_ID_RE.test(pathMatch[1])) {
    return pathMatch[1];
  }

  return null;
}

/** Returns the canonical `https://www.youtube.com/watch?v=<id>` URL. */
export function canonicalYouTubeWatchUrl(videoId: string): string {
  return `https://www.youtube.com/watch?v=${videoId}`;
}

/** Strips notification counters and `- YouTube` suffix to produce a clean filename stem. */
export function cleanYouTubeTitle(rawTitle?: string): string {
  if (!rawTitle) return 'youtube_video';
  const stripped = rawTitle
    .replace(/^\(\d+\)\s+/, '')
    .replace(/\s*[-–|]\s*YouTube(?:\s+Music)?\s*$/i, '')
    .trim();

  if (!stripped || /^youtube(?:\s+music)?$/i.test(stripped)) {
    return 'youtube_video';
  }

  const safe = sanitizeFilename(stripped, 100);
  if (!safe || /^youtube(?:\s+music)?$/i.test(safe)) {
    return 'youtube_video';
  }
  return safe;
}

/** Returns true when a raw `googlevideo.com/videoplayback` request should be suppressed on YouTube. */
export function shouldSuppressVideoPlayback(opts: {
  mediaUrl: string;
  tabUrl?: string;
  referer?: string;
  documentUrl?: string;
  initiator?: string;
}): boolean {
  if (!isVideoPlaybackUrl(opts.mediaUrl)) {
    return false;
  }
  return (
    isYouTubePageUrl(opts.tabUrl) ||
    isYouTubePageUrl(opts.referer) ||
    isYouTubePageUrl(opts.documentUrl) ||
    isYouTubePageUrl(opts.initiator)
  );
}

/** Builds clean IDM-style yt-dlp download options for a YouTube video page. */
export function buildYouTubeMediaOptions(opts: {
  tabId: number;
  pageUrl: string;
  rawTitle?: string;
  referer?: string;
}): DetectedMedia[] {
  const videoId = extractYouTubeVideoId(opts.pageUrl);
  if (!videoId) return [];

  const cleanTitle = cleanYouTubeTitle(opts.rawTitle);
  const watchUrl = canonicalYouTubeWatchUrl(videoId);
  const now = Date.now();
  const referer = opts.referer || opts.pageUrl;

  return YOUTUBE_OPTIONS.map((spec) => ({
    id: `${opts.tabId}:ytdlp:${videoId}:${spec.quality}`,
    url: watchUrl,
    canonicalUrl: watchUrl,
    filename: spec.buildFilename(cleanTitle),
    displayLabel: spec.displayLabel,
    format: spec.format,
    mediaType: 'ytdlp',
    quality: spec.quality,
    resolution: spec.resolution,
    referer,
    pageTitle: cleanTitle,
    tabId: opts.tabId,
    detectedAt: now,
  }));
}

/** Replaces any stale YouTube/videoplayback entries with fresh options for the current YouTube URL. */
export function reconcileYouTubeTabMedia(opts: {
  tabId: number;
  pageUrl: string;
  rawTitle?: string;
  existingMedia: readonly DetectedMedia[];
  referer?: string;
}): DetectedMedia[] {
  const remaining = opts.existingMedia.filter(
    (item) => item.mediaType !== 'ytdlp' && !isVideoPlaybackUrl(item.url)
  );
  const ytOptions = buildYouTubeMediaOptions({
    tabId: opts.tabId,
    pageUrl: opts.pageUrl,
    rawTitle: opts.rawTitle,
    referer: opts.referer,
  });
  return ytOptions.length > 0 ? [...ytOptions, ...remaining] : remaining;
}
