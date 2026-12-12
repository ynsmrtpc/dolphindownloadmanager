import {
  DetectedMedia,
  DownloadFilterInput,
  ExtensionSettings,
  MediaCategory,
  MediaFormat,
} from './types';

export interface MediaClassification {
  format: MediaFormat;
  mediaType: MediaCategory;
  filename: string;
  quality?: string;
  canonicalUrl: string;
  sizeBytes?: number;
  contentType?: string;
}

const MIME_TO_EXTENSION: Record<string, string> = {
  'application/zip': 'zip',
  'application/x-zip-compressed': 'zip',
  'application/x-rar-compressed': 'rar',
  'application/vnd.rar': 'rar',
  'application/x-7z-compressed': '7z',
  'application/x-tar': 'tar',
  'application/gzip': 'gz',
  'application/x-gzip': 'gz',
  'application/x-bzip2': 'bz2',
  'application/x-xz': 'xz',
  'application/x-msdownload': 'exe',
  'application/vnd.microsoft.portable-executable': 'exe',
  'application/x-msi': 'msi',
  'application/x-apple-diskimage': 'dmg',
  'application/vnd.debian.binary-package': 'deb',
  'application/x-rpm': 'rpm',
  'application/x-iso9660-image': 'iso',
  'application/pdf': 'pdf',
  'application/vnd.android.package-archive': 'apk',
  'application/x-bittorrent': 'torrent',
  'video/mp4': 'mp4',
  'video/x-matroska': 'mkv',
  'video/webm': 'webm',
  'video/quicktime': 'mov',
  'video/x-msvideo': 'avi',
  'audio/mpeg': 'mp3',
  'audio/flac': 'flac',
  'audio/wav': 'wav',
  'audio/x-wav': 'wav',
  'audio/aac': 'aac',
  'audio/ogg': 'ogg',
  'audio/mp4': 'm4a',
  'audio/opus': 'opus',
};

const SEGMENT_EXTENSIONS = new Set(['ts', 'm4s', 'cmfv', 'cmfa']);
const MIN_DIRECT_VIDEO_BYTES = 64 * 1024;
const MIN_DIRECT_AUDIO_BYTES = 32 * 1024;

export function isHttpUrl(rawUrl: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    return parsed.protocol === 'http:' || parsed.protocol === 'https:';
  } catch {
    return false;
  }
}

export function normalizeUrlForDedup(rawUrl: string): string {
  try {
    const parsed = new URL(rawUrl);
    parsed.hash = '';
    if (
      (parsed.protocol === 'http:' && parsed.port === '80') ||
      (parsed.protocol === 'https:' && parsed.port === '443')
    ) {
      parsed.port = '';
    }
    return parsed.toString();
  } catch {
    return rawUrl.split('#')[0] ?? rawUrl;
  }
}

export function extractExtensionFromPath(pathOrName: string): string | null {
  const cleaned = pathOrName.trim().split('?')[0]?.split('#')[0] ?? '';
  const basename = cleaned.split(/[/\\]/).pop() ?? '';
  if (!basename || !basename.includes('.')) {
    return null;
  }
  const lastDot = basename.lastIndexOf('.');
  if (lastDot <= 0 || lastDot === basename.length - 1) {
    return null;
  }
  const ext = basename.slice(lastDot + 1).toLowerCase();
  if (!/^[a-z0-9]{1,12}$/.test(ext)) {
    return null;
  }
  return ext;
}

export function extractExtension(url: string, filename?: string): string | null {
  if (filename) {
    const fromFilename = extractExtensionFromPath(filename);
    if (fromFilename) {
      return fromFilename;
    }
  }
  try {
    const parsed = new URL(url);
    return extractExtensionFromPath(parsed.pathname);
  } catch {
    return extractExtensionFromPath(url);
  }
}

function normalizePattern(rawPattern: string): string {
  let pattern = rawPattern.trim().toLowerCase();
  if (!pattern) return '';
  pattern = pattern.replace(/^https?:\/\//, '');
  pattern = pattern.split('/')[0] ?? '';
  pattern = pattern.split(':')[0] ?? '';
  return pattern;
}

export function matchesDomainPattern(hostname: string, rawPattern: string): boolean {
  const host = hostname.trim().toLowerCase();
  const pattern = normalizePattern(rawPattern);
  if (!host || !pattern) return false;

  if (pattern.startsWith('*.')) {
    const base = pattern.slice(2);
    if (!base) return false;
    return host.endsWith(`.${base}`);
  }

  if (pattern.startsWith('.')) {
    const base = pattern.slice(1);
    if (!base) return false;
    return host === base || host.endsWith(`.${base}`);
  }

  return host === pattern;
}

export function isDomainExcluded(url: string, excludedDomains: readonly string[]): boolean {
  if (!excludedDomains.length) return false;
  let hostname = '';
  try {
    hostname = new URL(url).hostname.toLowerCase();
  } catch {
    return false;
  }
  if (!hostname) return false;
  return excludedDomains.some((pattern) => matchesDomainPattern(hostname, pattern));
}

export function isExtensionAllowed(
  ext: string | null,
  allowedExtensions: readonly string[]
): boolean {
  if (!ext) return false;
  const target = ext.trim().toLowerCase().replace(/^\./, '');
  if (!target) return false;
  return allowedExtensions.some(
    (item) => item.trim().toLowerCase().replace(/^\./, '') === target
  );
}

export function isLocalBridgeUrl(rawUrl: string, bridgePort = 17420): boolean {
  try {
    const parsed = new URL(rawUrl);
    const isLoopback = parsed.hostname === '127.0.0.1' || parsed.hostname === 'localhost';
    return isLoopback && Number(parsed.port || '80') === bridgePort;
  } catch {
    return false;
  }
}

export function shouldInterceptDownload(
  item: DownloadFilterInput,
  settings: ExtensionSettings,
  bypassHeld: boolean
): boolean {
  if (!settings.enabled || bypassHeld) {
    return false;
  }

  const targetUrl = item.finalUrl || item.url;
  if (!targetUrl || !isHttpUrl(targetUrl)) {
    return false;
  }

  if (isLocalBridgeUrl(targetUrl, settings.httpBridgePort)) {
    return false;
  }

  if (isDomainExcluded(targetUrl, settings.excludedDomains)) {
    return false;
  }

  const knownSize =
    typeof item.fileSize === 'number' && item.fileSize > 0
      ? item.fileSize
      : typeof item.totalBytes === 'number' && item.totalBytes > 0
        ? item.totalBytes
        : undefined;

  if (settings.minFileSizeKb > 0 && knownSize !== undefined) {
    if (knownSize < settings.minFileSizeKb * 1024) {
      return false;
    }
  }

  const ext = extractExtension(targetUrl, item.filename);
  if (ext) {
    return isExtensionAllowed(ext, settings.interceptExtensions);
  }

  if (item.mime) {
    const baseMime = item.mime.split(';')[0]?.trim().toLowerCase() ?? '';
    const inferredExt = MIME_TO_EXTENSION[baseMime];
    if (inferredExt) {
      return isExtensionAllowed(inferredExt, settings.interceptExtensions);
    }
  }

  return false;
}

export function extractQualityHint(url: string, filename?: string): string | undefined {
  const haystack = `${filename ?? ''} ${url}`;
  const resMatch = haystack.match(/(?:^|[^0-9])(2160p|1440p|1080p|720p|480p|360p|240p|144p)(?:[^a-z0-9]|$)/i);
  if (resMatch?.[1]) {
    return resMatch[1].toLowerCase();
  }
  const fourKMatch = haystack.match(/(?:^|[^a-z0-9])(4k|uhd|fhd|hd)(?:[^a-z0-9]|$)/i);
  if (fourKMatch?.[1]) {
    return fourKMatch[1].toUpperCase();
  }
  return undefined;
}

export function deriveFilenameFromUrl(url: string, fallbackExt: string): string {
  try {
    const parsed = new URL(url);
    const segments = parsed.pathname.split('/').filter(Boolean);
    const last = segments.pop();
    if (last) {
      const decoded = decodeURIComponent(last);
      if (extractExtensionFromPath(decoded)) {
        return decoded;
      }
      return `${decoded}.${fallbackExt}`;
    }
  } catch {
    // ignore URL parse error
  }
  return `media.${fallbackExt}`;
}

export function parseContentDispositionFilename(headerValue?: string): string | undefined {
  if (!headerValue) return undefined;
  const starMatch = headerValue.match(/filename\*\s*=\s*(?:UTF-8''|utf-8'')?([^;\r\n]+)/i);
  if (starMatch?.[1]) {
    try {
      return decodeURIComponent(starMatch[1].trim().replace(/^["']|["']$/g, ''));
    } catch {
      return starMatch[1].trim().replace(/^["']|["']$/g, '');
    }
  }
  const normalMatch = headerValue.match(/filename\s*=\s*("([^"]+)"|([^;\r\n]+))/i);
  const raw = normalMatch?.[2] ?? normalMatch?.[3];
  return raw ? raw.trim() : undefined;
}

export function classifyMediaRequest(
  url: string,
  contentType?: string,
  contentLength?: number,
  filenameHint?: string
): MediaClassification | null {
  if (!isHttpUrl(url)) {
    return null;
  }

  const ext = extractExtension(url, filenameHint);
  const mime = contentType?.split(';')[0]?.trim().toLowerCase() ?? '';

  if (ext && SEGMENT_EXTENSIONS.has(ext)) {
    return null;
  }
  if (mime === 'video/mp2t' || mime === 'video/iso.segment') {
    return null;
  }

  const canonicalUrl = normalizeUrlForDedup(url);
  const sizeBytes =
    typeof contentLength === 'number' && Number.isFinite(contentLength) && contentLength > 0
      ? contentLength
      : undefined;

  // 1. HLS playlists
  if (
    ext === 'm3u8' ||
    mime === 'application/vnd.apple.mpegurl' ||
    mime === 'application/x-mpegurl' ||
    mime === 'audio/mpegurl' ||
    mime === 'audio/x-mpegurl'
  ) {
    const filename = filenameHint || deriveFilenameFromUrl(url, 'm3u8');
    return {
      format: 'HLS',
      mediaType: 'hls',
      filename,
      quality: extractQualityHint(url, filename) ?? 'Stream',
      canonicalUrl,
      sizeBytes,
      contentType: mime || undefined,
    };
  }

  // 2. DASH manifests
  if (ext === 'mpd' || mime === 'application/dash+xml') {
    const filename = filenameHint || deriveFilenameFromUrl(url, 'mpd');
    return {
      format: 'DASH',
      mediaType: 'dash',
      filename,
      quality: extractQualityHint(url, filename) ?? 'Stream',
      canonicalUrl,
      sizeBytes,
      contentType: mime || undefined,
    };
  }

  // 3. Direct video formats
  const isVideoExt =
    ext === 'mp4' ||
    ext === 'm4v' ||
    ext === 'webm' ||
    ext === 'mkv' ||
    ext === 'mov' ||
    ext === 'avi' ||
    ext === 'flv';
  const isVideoMime =
    mime.startsWith('video/') && mime !== 'video/mp2t' && mime !== 'video/iso.segment';

  if (isVideoExt || isVideoMime) {
    if (sizeBytes !== undefined && sizeBytes < MIN_DIRECT_VIDEO_BYTES) {
      return null;
    }
    let format: MediaFormat = 'OTHER';
    let fallbackExt = ext || 'mp4';
    if (ext === 'mp4' || ext === 'm4v' || mime === 'video/mp4') {
      format = 'MP4';
      fallbackExt = ext || 'mp4';
    } else if (ext === 'webm' || mime === 'video/webm') {
      format = 'WEBM';
      fallbackExt = 'webm';
    } else if (ext === 'mkv' || mime === 'video/x-matroska') {
      format = 'MKV';
      fallbackExt = 'mkv';
    }
    const filename = filenameHint || deriveFilenameFromUrl(url, fallbackExt);
    return {
      format,
      mediaType: 'video',
      filename,
      quality: extractQualityHint(url, filename),
      canonicalUrl,
      sizeBytes,
      contentType: mime || undefined,
    };
  }

  // 4. Direct audio formats
  const isAudioExt =
    ext === 'mp3' ||
    ext === 'm4a' ||
    ext === 'aac' ||
    ext === 'flac' ||
    ext === 'wav' ||
    ext === 'ogg' ||
    ext === 'opus';
  const isAudioMime = mime.startsWith('audio/');

  if (isAudioExt || isAudioMime) {
    if (sizeBytes !== undefined && sizeBytes < MIN_DIRECT_AUDIO_BYTES) {
      return null;
    }
    const fallbackExt = ext || MIME_TO_EXTENSION[mime] || 'mp3';
    const filename = filenameHint || deriveFilenameFromUrl(url, fallbackExt);
    return {
      format: 'AUDIO',
      mediaType: 'audio',
      filename,
      quality: extractQualityHint(url, filename) ?? 'Audio',
      canonicalUrl,
      sizeBytes,
      contentType: mime || undefined,
    };
  }

  return null;
}

export function deduplicateMediaList(
  existing: readonly DetectedMedia[],
  incoming: DetectedMedia,
  maxItems = 50
): DetectedMedia[] {
  const index = existing.findIndex((item) => item.canonicalUrl === incoming.canonicalUrl);
  if (index >= 0) {
    const prev = existing[index]!;
    const merged: DetectedMedia = {
      ...prev,
      ...incoming,
      sizeBytes: incoming.sizeBytes ?? prev.sizeBytes,
      quality: incoming.quality ?? prev.quality,
      contentType: incoming.contentType ?? prev.contentType,
      referer: incoming.referer ?? prev.referer,
      detectedAt: prev.detectedAt,
    };
    const next = [...existing];
    next[index] = merged;
    return next;
  }

  const next = [incoming, ...existing];
  if (next.length > maxItems) {
    return next.slice(0, maxItems);
  }
  return next;
}

export function formatBytes(bytes?: number): string {
  if (bytes === undefined || !Number.isFinite(bytes) || bytes <= 0) {
    return 'Stream';
  }
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let value = bytes;
  let unitIdx = 0;
  while (value >= 1024 && unitIdx < units.length - 1) {
    value /= 1024;
    unitIdx++;
  }
  const formatted = value >= 100 || unitIdx === 0 ? Math.round(value) : value.toFixed(1);
  return `${formatted} ${units[unitIdx]}`;
}

export function formatSpeed(bps?: number): string {
  if (bps === undefined || !Number.isFinite(bps) || bps <= 0) {
    return '0 B/s';
  }
  return `${formatBytes(bps)}/s`;
}
