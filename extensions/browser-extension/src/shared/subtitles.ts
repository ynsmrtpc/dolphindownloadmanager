import { extractExtension, isHttpUrl, normalizeUrlForDedup } from './filters';
import { SubtitleFormat, SubtitleTrack } from './types';

export const MAX_SUBTITLE_BYTES = 2 * 1024 * 1024;
export const MAX_TAB_SUBTITLES = 30;

const SUBTITLE_URL_RE = /\.(?:vtt|srt|ass|ssa)(?:[?#]|$)/i;
const SUBTITLE_MIME_RE =
  /(?:text\/vtt|application\/vtt|subrip|text\/srt|text\/x-ssa|text\/x-ass|application\/x-ssa|application\/x-ass)/i;

/** Strips optional UTF-8 BOM and leading whitespace, then checks for a `WEBVTT` header. */
export function isWebVttText(text: string): boolean {
  if (!text || typeof text !== 'string') return false;
  const cleaned = text.replace(/^\uFEFF/, '').trimStart();
  if (!cleaned.startsWith('WEBVTT')) return false;
  return cleaned.length === 6 || /[\s\r\n\t]/.test(cleaned[6] ?? '');
}

/** Returns true when a request URL or Content-Type header indicates a subtitle file. */
export function isSubtitleRequest(url: string, contentType?: string | null): boolean {
  if (url && SUBTITLE_URL_RE.test(url)) {
    return true;
  }
  const mime = (contentType ?? '').split(';')[0]?.trim().toLowerCase() ?? '';
  if (mime && SUBTITLE_MIME_RE.test(mime)) {
    return true;
  }
  return false;
}

/** Classifies subtitle format from URL extension, MIME type, or text body. */
export function classifySubtitleFormat(
  url?: string,
  contentType?: string | null,
  content?: string
): SubtitleFormat | undefined {
  if (content && isWebVttText(content)) {
    return 'vtt';
  }

  const mime = (contentType ?? '').split(';')[0]?.trim().toLowerCase() ?? '';
  if (mime) {
    if (mime.includes('text/vtt') || mime.includes('application/vtt')) return 'vtt';
    if (mime.includes('subrip') || mime.includes('text/srt')) return 'srt';
    if (mime.includes('ssa') || mime.includes('ass')) return 'ass';
  }

  if (url) {
    const ext = extractExtension(url);
    if (ext === 'vtt') return 'vtt';
    if (ext === 'srt') return 'srt';
    if (ext === 'ass' || ext === 'ssa') return 'ass';
    if (ext === 'm3u8' || ext === 'm3u') return 'hls';
  }

  if (content) {
    const cleaned = content.replace(/^\uFEFF/, '').trimStart();
    if (/^\[Script Info\]/i.test(cleaned)) return 'ass';
    if (/^\d+\r?\n\d{2}:\d{2}:\d{2},\d{3}\s*-->\s*\d{2}:\d{2}:\d{2},\d{3}/.test(cleaned)) {
      return 'srt';
    }
  }

  return undefined;
}

function cleanOptionalText(value?: string): string | undefined {
  const trimmed = value?.trim();
  return trimmed ? trimmed : undefined;
}

function isValidSubtitleUrl(url: string, content?: string): boolean {
  if (!url) return false;
  if (isHttpUrl(url)) return true;
  return url.startsWith('blob:') && Boolean(content && content.trim());
}

/** Normalizes a SubtitleTrack by trimming fields and inferring missing format. */
export function normalizeSubtitleTrack(track: SubtitleTrack): SubtitleTrack | null {
  const url = track.url?.trim();
  const content = track.content && track.content.trim().length > 0 ? track.content : undefined;
  if (!url || !isValidSubtitleUrl(url, content)) {
    return null;
  }

  const label = cleanOptionalText(track.label);
  const language = cleanOptionalText(track.language);
  const format = track.format ?? classifySubtitleFormat(url, undefined, content);

  return {
    url,
    ...(label ? { label } : {}),
    ...(language ? { language } : {}),
    ...(format ? { format } : {}),
    ...(content ? { content } : {}),
  };
}

function pickRicherContent(prev?: string, incoming?: string): string | undefined {
  if (!incoming) return prev;
  if (!prev) return incoming;
  return incoming.length >= prev.length ? incoming : prev;
}

/**
 * Merges incoming SubtitleTrack(s) into an existing list, deduplicating by canonical URL
 * and preserving richer label, language, format, and content metadata.
 */
export function mergeSubtitleTracks(
  existing: readonly SubtitleTrack[],
  incoming: SubtitleTrack | readonly SubtitleTrack[],
  maxItems = MAX_TAB_SUBTITLES
): SubtitleTrack[] {
  const list = Array.isArray(incoming) ? incoming : [incoming];
  const result = existing.map((item) => ({ ...item }));
  const indexByCanon = new Map<string, number>();

  for (let i = 0; i < result.length; i++) {
    const canon = normalizeUrlForDedup(result[i]!.url);
    if (!indexByCanon.has(canon)) {
      indexByCanon.set(canon, i);
    }
  }

  for (const raw of list) {
    const clean = normalizeSubtitleTrack(raw);
    if (!clean) continue;

    const canon = normalizeUrlForDedup(clean.url);
    const existingIdx = indexByCanon.get(canon);

    if (existingIdx !== undefined) {
      const prev = result[existingIdx]!;
      const mergedContent = pickRicherContent(prev.content, clean.content);
      const mergedLabel = clean.label ?? prev.label;
      const mergedLang = clean.language ?? prev.language;
      const mergedFormat =
        (mergedContent ? classifySubtitleFormat(clean.url, undefined, mergedContent) : undefined) ??
        clean.format ??
        prev.format;

      result[existingIdx] = {
        url: clean.url || prev.url,
        ...(mergedLabel ? { label: mergedLabel } : {}),
        ...(mergedLang ? { language: mergedLang } : {}),
        ...(mergedFormat ? { format: mergedFormat } : {}),
        ...(mergedContent ? { content: mergedContent } : {}),
      };
    } else if (result.length < maxItems) {
      indexByCanon.set(canon, result.length);
      result.push(clean);
    }
  }

  return result;
}
