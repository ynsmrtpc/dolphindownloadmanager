import { mergeSubtitleTracks } from './subtitles';
import {
  DetectedMedia,
  DownloadFilterInput,
  ExtensionSettings,
  MediaCategory,
  MediaFormat,
} from './types';

export interface MediaClassification {
  url: string;
  format: MediaFormat;
  mediaType: MediaCategory;
  filename: string;
  quality?: string;
  canonicalUrl: string;
  sizeBytes?: number;
  contentType?: string;
  isSegment?: boolean;
}

export interface ClassifyMediaOptions {
  filenameHint?: string;
  contentRange?: string;
  pageTitle?: string;
  requestType?: string;
}

interface ItagDescriptor {
  quality: string;
  shortQuality: string;
  format: MediaFormat;
  mediaType: MediaCategory;
  ext: string;
}

const ITAG_MAP: Record<string, ItagDescriptor> = {
  // Muxed MP4
  '18': { quality: '360p MP4', shortQuality: '360p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '22': { quality: '720p MP4', shortQuality: '720p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '37': { quality: '1080p MP4', shortQuality: '1080p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '38': { quality: '2160p MP4', shortQuality: '2160p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  // Adaptive Video MP4 (H.264 / AV1)
  '160': { quality: '144p MP4', shortQuality: '144p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '133': { quality: '240p MP4', shortQuality: '240p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '134': { quality: '360p MP4', shortQuality: '360p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '135': { quality: '480p MP4', shortQuality: '480p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '136': { quality: '720p MP4', shortQuality: '720p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '137': { quality: '1080p MP4', shortQuality: '1080p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '298': { quality: '720p60 MP4', shortQuality: '720p60', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '299': { quality: '1080p60 MP4', shortQuality: '1080p60', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '264': { quality: '1440p MP4', shortQuality: '1440p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '266': { quality: '2160p MP4', shortQuality: '2160p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '394': { quality: '144p MP4', shortQuality: '144p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '395': { quality: '240p MP4', shortQuality: '240p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '396': { quality: '360p MP4', shortQuality: '360p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '397': { quality: '480p MP4', shortQuality: '480p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '398': { quality: '720p MP4', shortQuality: '720p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '399': { quality: '1080p MP4', shortQuality: '1080p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '400': { quality: '1440p MP4', shortQuality: '1440p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  '401': { quality: '2160p MP4', shortQuality: '2160p', format: 'MP4', mediaType: 'video', ext: 'mp4' },
  // Adaptive Video WebM (VP9)
  '43': { quality: '360p WebM', shortQuality: '360p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '44': { quality: '480p WebM', shortQuality: '480p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '45': { quality: '720p WebM', shortQuality: '720p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '46': { quality: '1080p WebM', shortQuality: '1080p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '278': { quality: '144p WebM', shortQuality: '144p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '242': { quality: '240p WebM', shortQuality: '240p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '243': { quality: '360p WebM', shortQuality: '360p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '244': { quality: '480p WebM', shortQuality: '480p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '247': { quality: '720p WebM', shortQuality: '720p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '248': { quality: '1080p WebM', shortQuality: '1080p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '271': { quality: '1440p WebM', shortQuality: '1440p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '313': { quality: '2160p WebM', shortQuality: '2160p', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '302': { quality: '720p60 WebM', shortQuality: '720p60', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '303': { quality: '1080p60 WebM', shortQuality: '1080p60', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '308': { quality: '1440p60 WebM', shortQuality: '1440p60', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  '315': { quality: '2160p60 WebM', shortQuality: '2160p60', format: 'WEBM', mediaType: 'video', ext: 'webm' },
  // Audio M4A / WebM
  '139': { quality: 'Audio M4A', shortQuality: 'Audio', format: 'AUDIO', mediaType: 'audio', ext: 'm4a' },
  '140': { quality: 'Audio M4A', shortQuality: 'Audio', format: 'AUDIO', mediaType: 'audio', ext: 'm4a' },
  '141': { quality: 'Audio M4A', shortQuality: 'Audio', format: 'AUDIO', mediaType: 'audio', ext: 'm4a' },
  '249': { quality: 'Audio WebM', shortQuality: 'Audio', format: 'AUDIO', mediaType: 'audio', ext: 'webm' },
  '250': { quality: 'Audio WebM', shortQuality: 'Audio', format: 'AUDIO', mediaType: 'audio', ext: 'webm' },
  '251': { quality: 'Audio WebM', shortQuality: 'Audio', format: 'AUDIO', mediaType: 'audio', ext: 'webm' },
};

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
  'video/x-flv': 'flv',
  'video/mp2t': 'ts',
  'audio/mpeg': 'mp3',
  'audio/flac': 'flac',
  'audio/wav': 'wav',
  'audio/x-wav': 'wav',
  'audio/aac': 'aac',
  'audio/ogg': 'ogg',
  'audio/mp4': 'm4a',
  'audio/opus': 'opus',
  'audio/webm': 'webm',
};

const SEGMENT_EXTENSIONS = new Set(['ts', 'm4s', 'cmfv', 'cmfa']);
const NON_MEDIA_EXTENSIONS = new Set([
  'zip', 'rar', '7z', 'tar', 'gz', 'bz2', 'xz', 'zst',
  'exe', 'msi', 'dmg', 'pkg', 'deb', 'rpm', 'appimage', 'iso', 'img', 'bin',
  'pdf', 'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'txt', 'csv',
  'apk', 'ipa', 'torrent',
  'js', 'mjs', 'cjs', 'css', 'html', 'htm', 'json', 'xml', 'wasm',
  'png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'ico', 'avif',
  'woff', 'woff2', 'ttf', 'otf', 'eot', 'vtt', 'srt', 'ass', 'key',
]);

const GENERIC_FILENAMES = new Set([
  'videoplayback',
  'video',
  'audio',
  'stream',
  'media',
  'master',
  'manifest',
  'playlist',
  'index',
  'chunklist',
  'play',
  'download',
  'file',
  'watch',
  'v',
]);

const VIDEOPLAYBACK_TRANSIENT_PARAMS = new Set(['range', 'rn', 'rbuf', 'ump', 'srfvp', 'alr']);
const MIN_DIRECT_VIDEO_BYTES = 64 * 1024;
const MIN_DIRECT_AUDIO_BYTES = 32 * 1024;
const MIN_OCTET_RANGE_VIDEO_BYTES = 1024 * 1024; // 1 MB
const MIN_STANDALONE_TS_BYTES = 2 * 1024 * 1024; // 2 MB

export function isHttpUrl(rawUrl: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    return parsed.protocol === 'http:' || parsed.protocol === 'https:';
  } catch {
    return false;
  }
}

export function isVideoPlaybackUrl(rawUrl: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    return (
      parsed.hostname.toLowerCase().endsWith('googlevideo.com') ||
      parsed.pathname.toLowerCase().includes('/videoplayback')
    );
  } catch {
    return /videoplayback/i.test(rawUrl);
  }
}

export function normalizeVideoPlaybackUrl(rawUrl: string): string {
  try {
    const parsed = new URL(rawUrl);
    if (
      parsed.hostname.toLowerCase().endsWith('googlevideo.com') ||
      parsed.pathname.toLowerCase().includes('/videoplayback')
    ) {
      const keysToDelete: string[] = [];
      parsed.searchParams.forEach((_val, key) => {
        if (VIDEOPLAYBACK_TRANSIENT_PARAMS.has(key.toLowerCase())) {
          keysToDelete.push(key);
        }
      });
      for (const key of keysToDelete) {
        parsed.searchParams.delete(key);
      }
    }
    return parsed.toString();
  } catch {
    return rawUrl;
  }
}

export function normalizeUrlForDedup(rawUrl: string): string {
  try {
    const cleaned = normalizeVideoPlaybackUrl(rawUrl);
    const parsed = new URL(cleaned);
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

export function parseContentRangeTotal(headerValue?: string): number | undefined {
  if (!headerValue) return undefined;
  const match = headerValue.trim().match(/^bytes\s+(?:\d+-\d+|\*)\s*\/\s*(\d+)$/i);
  if (!match?.[1]) return undefined;
  const total = Number.parseInt(match[1], 10);
  return Number.isFinite(total) && total > 0 ? total : undefined;
}

export function sanitizeFilename(rawTitle: string, maxLength = 120): string {
  const cleaned = rawTitle
    .replace(/[<>:"/\\|?*\x00-\x1f]+/g, ' ')
    .replace(/\s+/g, ' ')
    .replace(/^[\s.]+|[\s.]+$/g, '');
  if (!cleaned) return '';
  if (cleaned.length <= maxLength) return cleaned;
  return cleaned.slice(0, maxLength).replace(/[\s.]+$/g, '');
}

export function isGenericFilename(filename: string): boolean {
  const noExt = filename.replace(/\.[^./\\]+$/, '').trim().toLowerCase();
  if (!noExt) return true;
  if (GENERIC_FILENAMES.has(noExt)) return true;
  if (
    /^(?:sublist|chunklist|playlist|index|manifest|master|video|audio|stream)(?:[-_][a-z0-9]+)*$/i.test(
      noExt
    )
  ) {
    return true;
  }
  // Purely numeric IDs or long hex/UUID tokens
  if (/^\d{4,}$/.test(noExt)) return true;
  if (/^[0-9a-f]{24,}$/i.test(noExt)) return true;
  if (/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(noExt)) return true;
  return false;
}

export function ensureMp4Extension(filename: string): string {
  const trimmed = filename.trim();
  if (!trimmed) return 'video.mp4';
  if (/\.(?:txt|m3u8|m3u|mpd)$/i.test(trimmed)) {
    return trimmed.replace(/\.(?:txt|m3u8|m3u|mpd)$/i, '.mp4');
  }
  if (!extractExtensionFromPath(trimmed)) {
    return `${trimmed}.mp4`;
  }
  return trimmed;
}

function shortQualityTag(quality?: string): string | undefined {
  if (!quality) return undefined;
  const match = quality.match(/^(2160p60|1440p60|1080p60|720p60|4320p|2160p|1440p|1080p|720p|480p|360p|240p|144p|4K|UHD|FHD|HD|Audio)/i);
  return match?.[1] ?? undefined;
}

export function buildMediaFilename(opts: {
  pageTitle?: string;
  filenameHint?: string;
  url: string;
  fallbackExt: string;
  quality?: string;
  forcePageTitle?: boolean;
}): string {
  if (opts.filenameHint && !isGenericFilename(opts.filenameHint)) {
    return opts.filenameHint;
  }

  const derived = deriveFilenameFromUrl(opts.url, opts.fallbackExt);
  const sanitizedTitle = opts.pageTitle ? sanitizeFilename(opts.pageTitle) : '';

  if (sanitizedTitle && (opts.forcePageTitle || isGenericFilename(derived))) {
    const qTag = shortQualityTag(opts.quality);
    const suffix = qTag ? ` [${qTag}]` : '';
    return `${sanitizedTitle}${suffix}.${opts.fallbackExt}`;
  }

  return opts.filenameHint || derived;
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
  const resMatch = haystack.match(
    /(?:^|[^0-9])(4320p|2160p60|2160p|1440p60|1440p|1080p60|1080p|720p60|720p|480p|360p|240p|144p)(?:[^a-z0-9]|$)/i
  );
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

function isLikelySegmentChunk(url: string, ext: string | null, mime: string, sizeBytes?: number): boolean {
  if (mime === 'video/iso.segment') {
    return true;
  }
  if (ext === 'm4s' || ext === 'cmfv' || ext === 'cmfa') {
    return true;
  }
  if (ext === 'ts') {
    let pathname = url;
    try {
      pathname = new URL(url).pathname;
    } catch {
      // use raw url
    }
    const basename = pathname.split('/').pop() ?? '';
    if (
      /(?:^|[-_.])(seg|segment|frag|fragment|chunk|part|slice|sq|media|hls)[-_.]?\d+/i.test(basename) ||
      /[-_]\d{1,5}\.ts$/i.test(basename) ||
      /^\d+\.ts$/i.test(basename)
    ) {
      return true;
    }
    if (sizeBytes !== undefined && sizeBytes < MIN_STANDALONE_TS_BYTES) {
      return true;
    }
  }
  return false;
}

function resolveClassifyArgs(
  contentRangeOrOptions?: string | ClassifyMediaOptions,
  filenameHintArg?: string,
  pageTitleArg?: string
): ClassifyMediaOptions {
  if (contentRangeOrOptions && typeof contentRangeOrOptions === 'object') {
    return contentRangeOrOptions;
  }
  if (typeof contentRangeOrOptions === 'string') {
    if (
      parseContentRangeTotal(contentRangeOrOptions) !== undefined ||
      /^bytes\s+/i.test(contentRangeOrOptions.trim())
    ) {
      return {
        contentRange: contentRangeOrOptions,
        filenameHint: filenameHintArg,
        pageTitle: pageTitleArg,
      };
    }
    return {
      filenameHint: contentRangeOrOptions,
      contentRange: filenameHintArg,
      pageTitle: pageTitleArg,
    };
  }
  return {
    filenameHint: filenameHintArg,
    pageTitle: pageTitleArg,
  };
}

function classifyVideoPlayback(
  url: string,
  mime: string,
  rangeTotal: number | undefined,
  rawLength: number | undefined,
  opts: ClassifyMediaOptions
): MediaClassification | null {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }

  const itag = parsed.searchParams.get('itag')?.trim() ?? '';
  const queryMime = (parsed.searchParams.get('mime') ?? '').split(';')[0]?.trim().toLowerCase() ?? '';
  const clenRaw = parsed.searchParams.get('clen');
  const clenParsed = clenRaw ? Number.parseInt(clenRaw, 10) : undefined;
  const clen = clenParsed && Number.isFinite(clenParsed) && clenParsed > 0 ? clenParsed : undefined;

  const hadRangeParam =
    parsed.searchParams.has('range') ||
    parsed.searchParams.has('rn') ||
    parsed.searchParams.has('rbuf');

  const effectiveSize =
    rangeTotal !== undefined
      ? Math.max(rangeTotal, clen ?? 0, rawLength ?? 0)
      : clen !== undefined
        ? hadRangeParam
          ? clen
          : Math.max(clen, rawLength ?? 0)
        : hadRangeParam
          ? undefined
          : rawLength;

  const cleanUrl = normalizeVideoPlaybackUrl(url);
  const canonicalUrl = normalizeUrlForDedup(cleanUrl);

  const itagDesc = itag ? ITAG_MAP[itag] : undefined;
  const effectiveMime = queryMime || mime;

  let format: MediaFormat = itagDesc?.format ?? 'MP4';
  let mediaType: MediaCategory = itagDesc?.mediaType ?? 'video';
  let fallbackExt = itagDesc?.ext ?? 'mp4';
  let quality = itagDesc?.quality;

  if (!itagDesc) {
    if (effectiveMime.startsWith('audio/')) {
      mediaType = 'audio';
      format = 'AUDIO';
      fallbackExt = effectiveMime.includes('webm') ? 'webm' : 'm4a';
      quality = effectiveMime.includes('webm') ? 'Audio WebM' : 'Audio M4A';
    } else if (effectiveMime === 'video/webm') {
      format = 'WEBM';
      fallbackExt = 'webm';
      quality = extractQualityHint(url, opts.filenameHint) ?? 'WebM';
    } else if (effectiveMime === 'video/mp4') {
      format = 'MP4';
      fallbackExt = 'mp4';
      quality = extractQualityHint(url, opts.filenameHint) ?? 'MP4';
    } else {
      quality = extractQualityHint(url, opts.filenameHint) ?? 'Stream';
    }
  }

  // If clen is explicitly tiny (< 32 KB), ignore tiny tracking/probe streams.
  // Do NOT drop partial range requests just because a single byte chunk was < 64 KB.
  if (clen !== undefined && Number.isFinite(clen) && clen > 0 && clen < MIN_DIRECT_AUDIO_BYTES) {
    return null;
  }
  if (!hadRangeParam && clen === undefined && effectiveSize !== undefined && effectiveSize < MIN_DIRECT_AUDIO_BYTES) {
    return null;
  }

  const filename = buildMediaFilename({
    pageTitle: opts.pageTitle,
    filenameHint: opts.filenameHint,
    url: cleanUrl,
    fallbackExt,
    quality,
    forcePageTitle: true,
  });

  return {
    url: cleanUrl,
    format,
    mediaType,
    filename,
    quality,
    canonicalUrl,
    sizeBytes: effectiveSize,
    contentType: effectiveMime || undefined,
  };
}

export function classifyMediaRequest(
  url: string,
  contentType?: string,
  contentLength?: number,
  contentRangeOrOptions?: string | ClassifyMediaOptions,
  filenameHintArg?: string,
  pageTitleArg?: string
): MediaClassification | null {
  if (!isHttpUrl(url)) {
    return null;
  }

  const opts = resolveClassifyArgs(contentRangeOrOptions, filenameHintArg, pageTitleArg);
  const ext = extractExtension(url, opts.filenameHint);
  const mime = contentType?.split(';')[0]?.trim().toLowerCase() ?? '';

  const rangeTotal = parseContentRangeTotal(opts.contentRange);
  const rawLength =
    typeof contentLength === 'number' && Number.isFinite(contentLength) && contentLength > 0
      ? contentLength
      : undefined;
  const sizeBytes =
    rangeTotal !== undefined && rawLength !== undefined
      ? Math.max(rangeTotal, rawLength)
      : rangeTotal ?? rawLength;

  // 0. YouTube / GoogleVideo videoplayback streams
  if (isVideoPlaybackUrl(url)) {
    return classifyVideoPlayback(url, mime, rangeTotal, rawLength, opts);
  }

  // 1. Segment filtering (HLS .ts chunks / DASH .m4s segments)
  if (isLikelySegmentChunk(url, ext, mime, sizeBytes)) {
    return null;
  }
  if (ext && SEGMENT_EXTENSIONS.has(ext) && mime !== 'video/mp2t') {
    return null;
  }

  const canonicalUrl = normalizeUrlForDedup(url);
  const lowerUrl = url.toLowerCase();

  // 2. HLS playlists
  const isHlsMime =
    mime === 'application/vnd.apple.mpegurl' ||
    mime === 'application/x-mpegurl' ||
    mime === 'audio/mpegurl' ||
    mime === 'audio/x-mpegurl' ||
    mime === 'application/mpegurl';
  const isHlsHint =
    /manifest\(format=m3u8/i.test(lowerUrl) ||
    /[?&](?:format|type)=m3u8(?:&|$)/i.test(lowerUrl) ||
    (/\/hls\//i.test(lowerUrl) && (!ext || !NON_MEDIA_EXTENSIONS.has(ext)));

  if (ext === 'm3u8' || isHlsMime || isHlsHint) {
    const quality = extractQualityHint(url, opts.filenameHint) ?? 'Stream';
    const filename = ensureMp4Extension(
      buildMediaFilename({
        pageTitle: opts.pageTitle,
        filenameHint: opts.filenameHint,
        url,
        fallbackExt: 'mp4',
        quality,
      })
    );
    return {
      url,
      format: 'HLS',
      mediaType: 'hls',
      filename,
      quality,
      canonicalUrl,
      sizeBytes,
      contentType: mime || undefined,
    };
  }

  // 3. DASH manifests
  const isDashHint =
    /manifest\(format=mpd/i.test(lowerUrl) || /[?&](?:format|type)=mpd(?:&|$)/i.test(lowerUrl);

  if (ext === 'mpd' || mime === 'application/dash+xml' || isDashHint) {
    const quality = extractQualityHint(url, opts.filenameHint) ?? 'Stream';
    const filename = ensureMp4Extension(
      buildMediaFilename({
        pageTitle: opts.pageTitle,
        filenameHint: opts.filenameHint,
        url,
        fallbackExt: 'mp4',
        quality,
      })
    );
    return {
      url,
      format: 'DASH',
      mediaType: 'dash',
      filename,
      quality,
      canonicalUrl,
      sizeBytes,
      contentType: mime || undefined,
    };
  }

  // 4. Direct video formats (including CDN octet-stream video & standalone .ts streams)
  const isVideoExt =
    ext === 'mp4' ||
    ext === 'm4v' ||
    ext === 'webm' ||
    ext === 'mkv' ||
    ext === 'mov' ||
    ext === 'avi' ||
    ext === 'flv' ||
    ext === 'wmv' ||
    ext === '3gp' ||
    ext === 'ogv' ||
    ext === 'ts';

  const isVideoMime =
    (mime.startsWith('video/') && mime !== 'video/iso.segment') ||
    (mime === 'video/mp2t' && ext !== 'm4s');

  const isBinaryOrMissingMime =
    !mime ||
    mime === 'application/octet-stream' ||
    mime === 'binary/octet-stream' ||
    mime === 'application/force-download';

  const hasNonMediaExt = Boolean(ext && NON_MEDIA_EXTENSIONS.has(ext));
  const hasOctetVideoQueryHint =
    isBinaryOrMissingMime &&
    !hasNonMediaExt &&
    (/(?:^|[?&])mime=video/i.test(lowerUrl) ||
      /(?:^|[?&])(?:format|ext)=(?:mp4|webm|mkv|mov|flv|m4v)(?:&|$)/i.test(lowerUrl) ||
      /(?:^|[?&])type=video(?:&|$)/i.test(lowerUrl));

  const hasLargeRangeOnMediaPath =
    isBinaryOrMissingMime &&
    !hasNonMediaExt &&
    rangeTotal !== undefined &&
    rangeTotal >= MIN_OCTET_RANGE_VIDEO_BYTES &&
    (opts.requestType === 'media' ||
      /\/(?:video|media|stream|vod|play|watch|clip|movie|mp4|webm|cdn)\b/i.test(lowerUrl));

  if (isVideoExt || isVideoMime || hasOctetVideoQueryHint || hasLargeRangeOnMediaPath) {
    if (sizeBytes !== undefined && sizeBytes < MIN_DIRECT_VIDEO_BYTES) {
      return null;
    }

    let format: MediaFormat = 'OTHER';
    let fallbackExt = ext || 'mp4';

    if (
      ext === 'mp4' ||
      ext === 'm4v' ||
      mime === 'video/mp4' ||
      /mime=video(?:%2f|\/)mp4/i.test(lowerUrl) ||
      /format=mp4/i.test(lowerUrl)
    ) {
      format = 'MP4';
      fallbackExt = ext || 'mp4';
    } else if (
      ext === 'webm' ||
      mime === 'video/webm' ||
      /mime=video(?:%2f|\/)webm/i.test(lowerUrl) ||
      /format=webm/i.test(lowerUrl)
    ) {
      format = 'WEBM';
      fallbackExt = 'webm';
    } else if (
      ext === 'mkv' ||
      mime === 'video/x-matroska' ||
      /format=mkv/i.test(lowerUrl)
    ) {
      format = 'MKV';
      fallbackExt = 'mkv';
    } else if (ext === 'ts' || mime === 'video/mp2t') {
      format = 'OTHER';
      fallbackExt = 'ts';
    } else if (!ext && mime) {
      fallbackExt = MIME_TO_EXTENSION[mime] || 'mp4';
    }

    const quality = extractQualityHint(url, opts.filenameHint);
    const filename = buildMediaFilename({
      pageTitle: opts.pageTitle,
      filenameHint: opts.filenameHint,
      url,
      fallbackExt,
      quality,
    });

    return {
      url,
      format,
      mediaType: 'video',
      filename,
      quality,
      canonicalUrl,
      sizeBytes,
      contentType: mime || undefined,
      isSegment: ext === 'ts' || mime === 'video/mp2t' ? true : undefined,
    };
  }

  // 5. Direct audio formats
  const isAudioExt =
    ext === 'mp3' ||
    ext === 'm4a' ||
    ext === 'aac' ||
    ext === 'flac' ||
    ext === 'wav' ||
    ext === 'ogg' ||
    ext === 'opus';
  const isAudioMime = mime.startsWith('audio/');
  const hasOctetAudioQueryHint =
    isBinaryOrMissingMime &&
    !hasNonMediaExt &&
    /(?:^|[?&])mime=audio/i.test(lowerUrl);

  if (isAudioExt || isAudioMime || hasOctetAudioQueryHint) {
    if (sizeBytes !== undefined && sizeBytes < MIN_DIRECT_AUDIO_BYTES) {
      return null;
    }
    const fallbackExt = ext || MIME_TO_EXTENSION[mime] || 'm4a';
    const quality = extractQualityHint(url, opts.filenameHint) ?? 'Audio';
    const filename = buildMediaFilename({
      pageTitle: opts.pageTitle,
      filenameHint: opts.filenameHint,
      url,
      fallbackExt,
      quality,
    });
    return {
      url,
      format: 'AUDIO',
      mediaType: 'audio',
      filename,
      quality,
      canonicalUrl,
      sizeBytes,
      contentType: mime || undefined,
    };
  }

  return null;
}

export function suppressSegmentNoise(items: readonly DetectedMedia[]): DetectedMedia[] {
  const hasManifest = items.some(
    (item) => item.mediaType === 'hls' || item.mediaType === 'dash'
  );
  if (!hasManifest) {
    return [...items];
  }
  return items.filter((item) => {
    if (item.isSegment) return false;
    const ext = extractExtension(item.url, item.filename);
    return !ext || !SEGMENT_EXTENSIONS.has(ext);
  });
}

export function deduplicateMediaList(
  existing: readonly DetectedMedia[],
  incoming: DetectedMedia,
  maxItems = 50
): DetectedMedia[] {
  const incomingAudioKey = incoming.audioUrl ? normalizeUrlForDedup(incoming.audioUrl) : '';
  const index = existing.findIndex((item) => {
    if (item.canonicalUrl !== incoming.canonicalUrl) return false;
    const itemAudioKey = item.audioUrl ? normalizeUrlForDedup(item.audioUrl) : '';
    if (itemAudioKey !== incomingAudioKey) return false;
    if (item.mediaType === 'ytdlp' || incoming.mediaType === 'ytdlp') {
      return item.mediaType === incoming.mediaType && item.quality === incoming.quality;
    }
    return true;
  });
  let next: DetectedMedia[];

  if (index >= 0) {
    const prev = existing[index]!;
    const prevSize = prev.sizeBytes;
    const incSize = incoming.sizeBytes;
    const useIncomingSize =
      incSize !== undefined && (prevSize === undefined || incSize >= prevSize);
    const bestSize = useIncomingSize ? incSize : prevSize;
    const isEstimatedSize = useIncomingSize
      ? incoming.isEstimatedSize
      : prev.isEstimatedSize;

    const mergedHeaders =
      prev.requestHeaders || incoming.requestHeaders
        ? { ...(prev.requestHeaders ?? {}), ...(incoming.requestHeaders ?? {}) }
        : undefined;

    const mergedFilename =
      isGenericFilename(incoming.filename) && !isGenericFilename(prev.filename)
        ? prev.filename
        : incoming.filename || prev.filename;

    const mergedSubtitles =
      prev.subtitles?.length || incoming.subtitles?.length
        ? mergeSubtitleTracks(prev.subtitles ?? [], incoming.subtitles ?? [])
        : undefined;

    const merged: DetectedMedia = {
      ...prev,
      ...incoming,
      filename: mergedFilename,
      displayLabel: incoming.displayLabel ?? prev.displayLabel,
      sizeBytes: bestSize,
      isEstimatedSize,
      quality: incoming.quality ?? prev.quality,
      resolution: incoming.resolution ?? prev.resolution,
      bandwidth: incoming.bandwidth ?? prev.bandwidth,
      durationSeconds: incoming.durationSeconds ?? prev.durationSeconds,
      audioUrl: incoming.audioUrl ?? prev.audioUrl,
      audioLabel: incoming.audioLabel ?? prev.audioLabel,
      parentMasterUrl: incoming.parentMasterUrl ?? prev.parentMasterUrl,
      contentType: incoming.contentType ?? prev.contentType,
      referer: incoming.referer ?? prev.referer,
      pageTitle: incoming.pageTitle ?? prev.pageTitle,
      requestHeaders: mergedHeaders,
      playlistText: incoming.playlistText ?? prev.playlistText,
      audioPlaylistText: incoming.audioPlaylistText ?? prev.audioPlaylistText,
      subtitles: mergedSubtitles && mergedSubtitles.length > 0 ? mergedSubtitles : undefined,
      frameId: incoming.frameId ?? prev.frameId,
      detectedAt: prev.detectedAt,
    };
    next = [...existing];
    next[index] = merged;
  } else {
    next = [incoming, ...existing];
  }

  const cleaned = suppressSegmentNoise(next);
  if (cleaned.length > maxItems) {
    return cleaned.slice(0, maxItems);
  }
  return cleaned;
}

export function formatDuration(seconds?: number): string | undefined {
  if (seconds === undefined || !Number.isFinite(seconds) || seconds <= 0) {
    return undefined;
  }
  const total = Math.round(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  }
  return `${m}:${String(s).padStart(2, '0')}`;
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
