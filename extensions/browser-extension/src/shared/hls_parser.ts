import {
  deriveFilenameFromUrl,
  ensureMp4Extension,
  extractQualityHint,
  isGenericFilename,
  isHttpUrl,
  normalizeUrlForDedup,
  sanitizeFilename,
  suppressSegmentNoise,
} from './filters';
import { classifySubtitleFormat, mergeSubtitleTracks } from './subtitles';
import { DetectedMedia, SubtitleTrack } from './types';

export interface HlsAudioRendition {
  groupId: string;
  name: string;
  language?: string;
  isDefault: boolean;
  autoselect: boolean;
  uri?: string;
  channels?: string;
}

export interface HlsVideoVariant {
  url: string;
  bandwidth: number;
  averageBandwidth?: number;
  effectiveBandwidth: number;
  resolution?: { width: number; height: number };
  resolutionLabel?: string;
  resolutionHeight: number;
  frameRate?: number;
  codecs?: string;
  audioGroupId?: string;
  videoGroupId?: string;
  name?: string;
}

export interface HlsParsedEntry {
  url: string;
  audioUrl?: string;
  parentMasterUrl: string;
  mediaType: 'hls';
  format: 'HLS';
  quality: string;
  resolutionLabel?: string;
  resolutionHeight: number;
  bandwidth: number;
  codecs?: string;
  audioLabel?: string;
  audioLanguage?: string;
  isDefaultAudio?: boolean;
  filename: string;
}

export interface HlsMasterParseResult {
  isMaster: true;
  masterUrl: string;
  audioRenditions: HlsAudioRendition[];
  subtitleRenditions: SubtitleTrack[];
  variants: HlsVideoVariant[];
  entries: HlsParsedEntry[];
  childPlaylistUrls: string[];
}

export interface TabHlsState {
  masterUrls: Set<string>;
  suppressedChildUrls: Set<string>;
  subtitleUrls?: Set<string>;
  childToMasters: Map<string, Set<string>>;
  mediaDurations: Map<string, number>;
  playlistTexts: Map<string, string>;
  harvestedHeaders: Map<string, { referer?: string; headers?: Record<string, string> }>;
}

const LANGUAGE_LABELS: Record<string, string> = {
  tr: 'Türkçe',
  tur: 'Türkçe',
  en: 'English',
  eng: 'English',
  de: 'Deutsch',
  deu: 'Deutsch',
  ger: 'Deutsch',
  fr: 'Français',
  fra: 'Français',
  es: 'Español',
  spa: 'Español',
  it: 'Italiano',
  ita: 'Italiano',
  pt: 'Português',
  ru: 'Русский',
  rus: 'Русский',
  ja: '日本語',
  jpn: '日本語',
  ko: '한국어',
  kor: '한국어',
  ar: 'العربية',
  ara: 'العربية',
  und: 'Orijinal',
};

/** Strips optional UTF-8 BOM and checks whether text begins with `#EXTM3U`. */
export function isHlsManifestText(text: string): boolean {
  if (!text || typeof text !== 'string') return false;
  const cleaned = text.replace(/^\uFEFF/, '').trimStart();
  return cleaned.startsWith('#EXTM3U');
}

/** Returns true when the HLS manifest contains master-playlist variant stream tags. */
export function isMasterPlaylist(text: string): boolean {
  if (!isHlsManifestText(text)) return false;
  return /(?:^|\r?\n)#EXT-X-STREAM-INF:/i.test(text);
}

/** Resolves a possibly relative HLS URI against its playlist URL. */
export function resolveHlsUrl(baseUrl: string, target: string): string {
  const trimmed = target.trim();
  if (!trimmed) return trimmed;
  try {
    return new URL(trimmed, baseUrl).toString();
  } catch {
    return trimmed;
  }
}

/** Parses comma-separated HLS attribute lists, respecting quoted values with commas. */
export function parseHlsAttributes(rawAttrs: string): Record<string, string> {
  const attrs: Record<string, string> = {};
  let i = 0;
  const len = rawAttrs.length;

  while (i < len) {
    while (i < len && (rawAttrs[i] === ',' || rawAttrs[i] === ' ' || rawAttrs[i] === '\t')) {
      i++;
    }
    if (i >= len) break;

    const eqIdx = rawAttrs.indexOf('=', i);
    if (eqIdx === -1) break;

    const key = rawAttrs.slice(i, eqIdx).trim().toUpperCase();
    i = eqIdx + 1;

    let value = '';
    if (i < len && rawAttrs[i] === '"') {
      i++;
      const start = i;
      while (i < len && rawAttrs[i] !== '"') {
        i++;
      }
      value = rawAttrs.slice(start, i);
      if (i < len && rawAttrs[i] === '"') {
        i++;
      }
    } else {
      const commaIdx = rawAttrs.indexOf(',', i);
      if (commaIdx === -1) {
        value = rawAttrs.slice(i).trim();
        i = len;
      } else {
        value = rawAttrs.slice(i, commaIdx).trim();
        i = commaIdx + 1;
      }
    }

    if (key) {
      attrs[key] = value;
    }
  }

  return attrs;
}

function classifyResolution(
  width: number,
  height: number
): { label: string; score: number } | undefined {
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) {
    return undefined;
  }
  const longSide = Math.max(width, height);
  const shortSide = Math.min(width, height);

  // Use longSide tier for cropped widescreen movies (e.g. 1920x800 -> 1080p)
  // while keeping portrait videos accurate via shortSide.
  const isPortrait = height > width;
  if (isPortrait) {
    if (shortSide >= 2160) return { label: '2160p', score: 2160 };
    if (shortSide >= 1440) return { label: '1440p', score: 1440 };
    if (shortSide >= 1080) return { label: '1080p', score: 1080 };
    if (shortSide >= 720) return { label: '720p', score: 720 };
    if (shortSide >= 480) return { label: '480p', score: 480 };
    if (shortSide >= 360) return { label: '360p', score: 360 };
    if (shortSide >= 240) return { label: '240p', score: 240 };
    return { label: `${shortSide}p`, score: shortSide };
  }

  if (longSide >= 3800 || shortSide >= 2160) return { label: '2160p', score: 2160 };
  if (longSide >= 2500 || shortSide >= 1440) return { label: '1440p', score: 1440 };
  if (longSide >= 1900 || shortSide >= 1080) return { label: '1080p', score: 1080 };
  if (longSide >= 1260 || shortSide >= 720) return { label: '720p', score: 720 };
  if (longSide >= 840 || shortSide >= 480) return { label: '480p', score: 480 };
  if (longSide >= 620 || shortSide >= 360) return { label: '360p', score: 360 };
  if (longSide >= 400 || shortSide >= 240) return { label: '240p', score: 240 };
  return { label: `${shortSide}p`, score: shortSide };
}

function parseResolutionString(
  raw?: string
): { resolution: { width: number; height: number }; label: string; score: number } | undefined {
  if (!raw) return undefined;
  const match = raw.trim().match(/^(\d+)x(\d+)$/i);
  if (!match?.[1] || !match?.[2]) return undefined;
  const width = Number.parseInt(match[1], 10);
  const height = Number.parseInt(match[2], 10);
  const classified = classifyResolution(width, height);
  if (!classified) return undefined;
  return {
    resolution: { width, height },
    label: classified.label,
    score: classified.score,
  };
}

function resolutionScoreFromLabel(label?: string): number {
  if (!label) return 0;
  const match = label.match(/(\d{3,4})p/i);
  if (match?.[1]) {
    return Number.parseInt(match[1], 10) || 0;
  }
  if (/4k|uhd/i.test(label)) return 2160;
  if (/fhd/i.test(label)) return 1080;
  if (/^hd$/i.test(label)) return 720;
  return 0;
}

function formatAudioLabel(name?: string, language?: string): string | undefined {
  const trimmedName = name?.trim();
  if (trimmedName) {
    return trimmedName;
  }
  const langKey = language?.trim().toLowerCase();
  if (!langKey) return undefined;
  const baseLang = langKey.split(/[-_]/)[0] ?? langKey;
  return LANGUAGE_LABELS[langKey] ?? LANGUAGE_LABELS[baseLang] ?? language?.trim().toUpperCase();
}

/** Builds a clean `.mp4` filename for HLS/DASH streams, never `.txt` or `.m3u8`. */
export function buildCleanHlsFilename(opts: {
  pageTitle?: string;
  url: string;
  resolutionLabel?: string;
  audioLabel?: string;
}): string {
  const sanitizedTitle = opts.pageTitle ? sanitizeFilename(opts.pageTitle, 100) : '';
  let base = sanitizedTitle;
  if (!base) {
    const derived = ensureMp4Extension(deriveFilenameFromUrl(opts.url, 'mp4'));
    const withoutExt = derived.replace(/\.[^.]+$/, '');
    base = isGenericFilename(derived)
      ? 'video'
      : sanitizeFilename(withoutExt, 100) || 'video';
  }

  const tags: string[] = [];
  if (opts.resolutionLabel) {
    tags.push(opts.resolutionLabel);
  }
  if (opts.audioLabel) {
    const cleanAudio = sanitizeFilename(opts.audioLabel, 32);
    if (cleanAudio) tags.push(cleanAudio);
  }

  return tags.length > 0 ? `${base} (${tags.join(' - ')}).mp4` : `${base}.mp4`;
}

/** Sums `#EXTINF:<duration>,` lines in an HLS media playlist to compute total seconds. */
export function parseHlsMediaDuration(text: string): number | undefined {
  if (!isHlsManifestText(text)) return undefined;
  const lines = text.split(/\r?\n/);
  let total = 0;
  let count = 0;
  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line.startsWith('#EXTINF:')) continue;
    const match = line.match(/^#EXTINF:\s*([0-9]+(?:\.[0-9]+)?)/i);
    if (!match?.[1]) continue;
    const dur = Number.parseFloat(match[1]);
    if (Number.isFinite(dur) && dur > 0) {
      total += dur;
      count++;
    }
  }
  if (count === 0 || total <= 0) return undefined;
  return Math.round(total * 1000) / 1000;
}

/** Parses optional `#EXT-X-BITRATE:<kbps>` from a media playlist into bps. */
export function parseHlsMediaBitrateBps(text: string): number | undefined {
  const match = text.match(/(?:^|\r?\n)#EXT-X-BITRATE:\s*(\d+)/i);
  if (!match?.[1]) return undefined;
  const kbps = Number.parseInt(match[1], 10);
  if (!Number.isFinite(kbps) || kbps <= 0) return undefined;
  return kbps * 1000;
}

/** Estimates media size in bytes from duration in seconds and bitrate in bits/sec. */
export function estimateHlsSizeBytes(
  durationSeconds?: number,
  bandwidthBps?: number
): number | undefined {
  if (
    durationSeconds === undefined ||
    bandwidthBps === undefined ||
    !Number.isFinite(durationSeconds) ||
    !Number.isFinite(bandwidthBps) ||
    durationSeconds <= 0 ||
    bandwidthBps <= 0
  ) {
    return undefined;
  }
  return Math.round((durationSeconds * bandwidthBps) / 8);
}

/** Parses an HLS master playlist into combined (video variant, audio rendition) download entries. */
export function parseHlsMaster(
  masterUrl: string,
  text: string,
  options?: { pageTitle?: string }
): HlsMasterParseResult | null {
  if (!isMasterPlaylist(text)) {
    return null;
  }

  const lines = text.replace(/^\uFEFF/, '').split(/\r?\n/);
  const audioRenditions: HlsAudioRendition[] = [];
  const rawSubtitleRenditions: SubtitleTrack[] = [];
  const variants: HlsVideoVariant[] = [];

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!.trim();
    if (!line) continue;

    if (line.toUpperCase().startsWith('#EXT-X-MEDIA:')) {
      const attrs = parseHlsAttributes(line.slice('#EXT-X-MEDIA:'.length));
      const mediaType = (attrs.TYPE ?? '').toUpperCase();
      if (mediaType === 'AUDIO' && attrs['GROUP-ID']) {
        const uri = attrs.URI ? resolveHlsUrl(masterUrl, attrs.URI) : undefined;
        audioRenditions.push({
          groupId: attrs['GROUP-ID'],
          name: attrs.NAME ?? '',
          language: attrs.LANGUAGE,
          isDefault: (attrs.DEFAULT ?? '').toUpperCase() === 'YES',
          autoselect: (attrs.AUTOSELECT ?? '').toUpperCase() === 'YES',
          uri,
          channels: attrs.CHANNELS,
        });
      } else if (mediaType === 'SUBTITLES' && attrs.URI) {
        const uri = resolveHlsUrl(masterUrl, attrs.URI);
        const language = attrs.LANGUAGE?.trim() || undefined;
        const label = formatAudioLabel(attrs.NAME, language);
        const format = classifySubtitleFormat(uri) ?? 'hls';
        rawSubtitleRenditions.push({
          url: uri,
          ...(label ? { label } : {}),
          ...(language ? { language } : {}),
          format,
        });
      }
      continue;
    }

    if (line.toUpperCase().startsWith('#EXT-X-STREAM-INF:')) {
      const attrs = parseHlsAttributes(line.slice('#EXT-X-STREAM-INF:'.length));

      let variantUri = '';
      for (let j = i + 1; j < lines.length; j++) {
        const nextLine = lines[j]!.trim();
        if (!nextLine) continue;
        if (nextLine.startsWith('#')) {
          // Stop if another stream tag begins before a URI appeared
          if (nextLine.toUpperCase().startsWith('#EXT-X-STREAM-INF:')) {
            break;
          }
          continue;
        }
        variantUri = resolveHlsUrl(masterUrl, nextLine);
        i = j;
        break;
      }

      if (!variantUri) continue;

      const bandwidth = Number.parseInt(attrs.BANDWIDTH ?? '0', 10) || 0;
      const avgRaw = attrs['AVERAGE-BANDWIDTH']
        ? Number.parseInt(attrs['AVERAGE-BANDWIDTH'], 10)
        : undefined;
      const averageBandwidth =
        avgRaw && Number.isFinite(avgRaw) && avgRaw > 0 ? avgRaw : undefined;
      const effectiveBandwidth = averageBandwidth ?? bandwidth;

      const resParsed = parseResolutionString(attrs.RESOLUTION);
      const hintLabel = resParsed?.label ?? extractQualityHint(variantUri, attrs.NAME);
      const resolutionHeight = resParsed?.score ?? resolutionScoreFromLabel(hintLabel);

      const fpsRaw = attrs['FRAME-RATE'] ? Number.parseFloat(attrs['FRAME-RATE']) : undefined;
      const frameRate = fpsRaw && Number.isFinite(fpsRaw) && fpsRaw > 0 ? fpsRaw : undefined;

      variants.push({
        url: variantUri,
        bandwidth,
        averageBandwidth,
        effectiveBandwidth,
        resolution: resParsed?.resolution,
        resolutionLabel: hintLabel,
        resolutionHeight,
        frameRate,
        codecs: attrs.CODECS,
        audioGroupId: attrs.AUDIO,
        videoGroupId: attrs.VIDEO,
        name: attrs.NAME,
      });
    }
  }

  if (variants.length === 0) {
    return null;
  }

  const rawEntries: HlsParsedEntry[] = [];
  const seenPairs = new Set<string>();

  for (const variant of variants) {
    const groupAudios = variant.audioGroupId
      ? audioRenditions.filter((a) => a.groupId === variant.audioGroupId)
      : [];

    const pairTargets: Array<{ audio?: HlsAudioRendition }> =
      groupAudios.length > 0 ? groupAudios.map((audio) => ({ audio })) : [{}];

    for (const { audio } of pairTargets) {
      const audioUrl = audio?.uri;
      const pairKey = `${normalizeUrlForDedup(variant.url)}|${audioUrl ? normalizeUrlForDedup(audioUrl) : ''}`;
      if (seenPairs.has(pairKey)) continue;
      seenPairs.add(pairKey);

      const audioLabel = audio ? formatAudioLabel(audio.name, audio.language) : undefined;
      const resOrBwLabel =
        variant.resolutionLabel ??
        (variant.effectiveBandwidth > 0
          ? `${Math.round(variant.effectiveBandwidth / 1000)} kbps`
          : undefined);

      const baseQuality = resOrBwLabel ? `${resOrBwLabel} MP4` : 'HLS MP4';
      const quality = audioLabel ? `${baseQuality} · ${audioLabel}` : baseQuality;

      const filename = buildCleanHlsFilename({
        pageTitle: options?.pageTitle,
        url: variant.url,
        resolutionLabel: variant.resolutionLabel,
        audioLabel,
      });

      rawEntries.push({
        url: variant.url,
        audioUrl,
        parentMasterUrl: masterUrl,
        mediaType: 'hls',
        format: 'HLS',
        quality,
        resolutionLabel: variant.resolutionLabel,
        resolutionHeight: variant.resolutionHeight,
        bandwidth: variant.effectiveBandwidth,
        codecs: variant.codecs,
        audioLabel,
        audioLanguage: audio?.language,
        isDefaultAudio: audio?.isDefault,
        filename,
      });
    }
  }

  rawEntries.sort((a, b) => {
    if (b.resolutionHeight !== a.resolutionHeight) {
      return b.resolutionHeight - a.resolutionHeight;
    }
    if (b.bandwidth !== a.bandwidth) {
      return b.bandwidth - a.bandwidth;
    }
    const defA = a.isDefaultAudio ? 0 : 1;
    const defB = b.isDefaultAudio ? 0 : 1;
    if (defA !== defB) {
      return defA - defB;
    }
    return (a.audioLabel ?? '').localeCompare(b.audioLabel ?? '');
  });

  const subtitleRenditions = mergeSubtitleTracks([], rawSubtitleRenditions);

  const childSet = new Set<string>();
  for (const v of variants) {
    childSet.add(v.url);
  }
  for (const a of audioRenditions) {
    if (a.uri) {
      childSet.add(a.uri);
    }
  }
  for (const s of subtitleRenditions) {
    childSet.add(s.url);
  }

  return {
    isMaster: true,
    masterUrl,
    audioRenditions,
    subtitleRenditions,
    variants,
    entries: rawEntries,
    childPlaylistUrls: [...childSet],
  };
}

export function createTabHlsState(): TabHlsState {
  return {
    masterUrls: new Set<string>(),
    suppressedChildUrls: new Set<string>(),
    subtitleUrls: new Set<string>(),
    childToMasters: new Map<string, Set<string>>(),
    mediaDurations: new Map<string, number>(),
    playlistTexts: new Map<string, string>(),
    harvestedHeaders: new Map<string, { referer?: string; headers?: Record<string, string> }>(),
  };
}

/** Prefers the actual iframe `sender.url` over outer `tab.url` for frame Referer headers. */
export function resolveFrameReferer(opts: {
  senderUrl?: string;
  tabUrl?: string;
  fallbackTabUrl?: string;
}): string | undefined {
  if (opts.senderUrl && isHttpUrl(opts.senderUrl)) return opts.senderUrl;
  if (opts.tabUrl && isHttpUrl(opts.tabUrl)) return opts.tabUrl;
  if (opts.fallbackTabUrl && isHttpUrl(opts.fallbackTabUrl)) return opts.fallbackTabUrl;
  return undefined;
}

/** Derives `<scheme>://<host>[:port]` Origin from an HTTP(S) Referer URL. */
export function deriveOriginFromReferer(referer?: string): string | undefined {
  if (!referer) return undefined;
  try {
    const parsed = new URL(referer);
    if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
      return parsed.origin;
    }
  } catch {
    // Ignore invalid Referer URL
  }
  return undefined;
}

function getHeaderCaseInsensitive(
  headers: Record<string, string> | undefined,
  targetName: string
): string | undefined {
  if (!headers) return undefined;
  const lowerTarget = targetName.toLowerCase();
  for (const [k, v] of Object.entries(headers)) {
    if (k.toLowerCase() === lowerTarget && v) {
      return v;
    }
  }
  return undefined;
}

/** Ensures `Referer` and derived `Origin` are populated in `requestHeaders` without clobbering existing values. */
export function withDerivedOriginHeaders(
  referer?: string,
  headers?: Record<string, string>
): Record<string, string> | undefined {
  const result: Record<string, string> = headers ? { ...headers } : {};
  const existingReferer = getHeaderCaseInsensitive(result, 'referer');
  const effectiveReferer = existingReferer || referer;

  if (effectiveReferer && !existingReferer) {
    result.Referer = effectiveReferer;
  }

  const existingOrigin = getHeaderCaseInsensitive(result, 'origin');
  if (!existingOrigin && effectiveReferer) {
    const derived = deriveOriginFromReferer(effectiveReferer);
    if (derived) {
      result.Origin = derived;
    }
  }

  return Object.keys(result).length > 0 ? result : undefined;
}

export function isUrlSuppressedByHlsMaster(state: TabHlsState, canonicalUrl: string): boolean {
  return state.masterUrls.has(canonicalUrl) || state.suppressedChildUrls.has(canonicalUrl);
}

function mergeHeaderMaps(
  base?: Record<string, string>,
  extra?: Record<string, string>
): Record<string, string> | undefined {
  if (!base && !extra) return undefined;
  return { ...(base ?? {}), ...(extra ?? {}) };
}

export function recordHarvestedHeaders(
  state: TabHlsState,
  canonicalUrl: string,
  referer?: string,
  headers?: Record<string, string>
): void {
  if (!referer && (!headers || Object.keys(headers).length === 0)) return;
  if (!state.harvestedHeaders.has(canonicalUrl) && state.harvestedHeaders.size >= 500) {
    const oldest = state.harvestedHeaders.keys().next().value;
    if (oldest !== undefined) {
      state.harvestedHeaders.delete(oldest);
    }
  }
  const prev = state.harvestedHeaders.get(canonicalUrl);
  const nextReferer = referer ?? prev?.referer;
  const merged = withDerivedOriginHeaders(nextReferer, mergeHeaderMaps(prev?.headers, headers));
  state.harvestedHeaders.set(canonicalUrl, {
    referer: nextReferer,
    headers: merged,
  });
}

/** Merges network headers from a suppressed raw request onto its master-derived DetectedMedia entries. */
export function harvestHeadersForSuppressedMedia(
  state: TabHlsState,
  existingMedia: readonly DetectedMedia[],
  incoming: Pick<DetectedMedia, 'canonicalUrl' | 'referer' | 'requestHeaders'>,
  preferIncoming = false
): DetectedMedia[] {
  recordHarvestedHeaders(state, incoming.canonicalUrl, incoming.referer, incoming.requestHeaders);

  const linkedMasters = state.childToMasters.get(incoming.canonicalUrl);
  let changed = false;

  const next = existingMedia.map((item) => {
    const itemMasterCanon = item.parentMasterUrl
      ? normalizeUrlForDedup(item.parentMasterUrl)
      : undefined;
    const itemAudioCanon = item.audioUrl ? normalizeUrlForDedup(item.audioUrl) : undefined;
    const matches =
      item.canonicalUrl === incoming.canonicalUrl ||
      itemAudioCanon === incoming.canonicalUrl ||
      itemMasterCanon === incoming.canonicalUrl ||
      (itemMasterCanon !== undefined && linkedMasters?.has(itemMasterCanon));

    if (!matches) return item;
    changed = true;
    const nextReferer = preferIncoming
      ? incoming.referer ?? item.referer
      : item.referer ?? incoming.referer;
    const merged = mergeHeaderMaps(item.requestHeaders, incoming.requestHeaders);
    if (preferIncoming && incoming.referer && merged) {
      merged.Referer = incoming.referer;
    }
    return {
      ...item,
      referer: nextReferer,
      requestHeaders: withDerivedOriginHeaders(nextReferer, merged),
    };
  });

  return changed ? next : [...existingMedia];
}

function makeMasterItemId(tabId: number, url: string, audioUrl?: string): string {
  const videoCanon = normalizeUrlForDedup(url);
  const audioCanon = audioUrl ? normalizeUrlForDedup(audioUrl) : '';
  return audioCanon ? `${tabId}:${videoCanon}|${audioCanon}` : `${tabId}:${videoCanon}`;
}

function resolveDurationForMasterEntries(
  state: TabHlsState,
  entries: readonly HlsParsedEntry[]
): { byVideoUrl: Map<string, number>; fallbackMasterDuration?: number } {
  const byVideoUrl = new Map<string, number>();
  let fallbackMasterDuration: number | undefined;

  for (const entry of entries) {
    const videoCanon = normalizeUrlForDedup(entry.url);
    const vDur = state.mediaDurations.get(videoCanon);
    if (vDur !== undefined) {
      byVideoUrl.set(videoCanon, vDur);
      fallbackMasterDuration ??= vDur;
      continue;
    }
    if (entry.audioUrl) {
      const aDur = state.mediaDurations.get(normalizeUrlForDedup(entry.audioUrl));
      if (aDur !== undefined) {
        fallbackMasterDuration ??= aDur;
      }
    }
  }

  return { byVideoUrl, fallbackMasterDuration };
}

/** Applies a parsed Master HLS playlist to a tab's media list, suppressing raw master/child entries. */
export function applyHlsMasterToMediaList(opts: {
  tabId: number;
  masterUrl: string;
  text: string;
  pageTitle?: string;
  existingMedia: readonly DetectedMedia[];
  hlsState: TabHlsState;
  defaultReferer?: string;
  maxItems?: number;
  onSubtitleRenditions?: (subtitles: SubtitleTrack[]) => void;
}): DetectedMedia[] | null {
  const parsed = parseHlsMaster(opts.masterUrl, opts.text, { pageTitle: opts.pageTitle });
  if (!parsed) return null;

  const masterCanon = normalizeUrlForDedup(opts.masterUrl);
  opts.hlsState.masterUrls.add(masterCanon);

  for (const sub of parsed.subtitleRenditions) {
    if (!opts.hlsState.subtitleUrls) {
      opts.hlsState.subtitleUrls = new Set<string>();
    }
    opts.hlsState.subtitleUrls.add(normalizeUrlForDedup(sub.url));
  }
  if (parsed.subtitleRenditions.length > 0) {
    opts.onSubtitleRenditions?.(parsed.subtitleRenditions);
  }

  for (const childUrl of parsed.childPlaylistUrls) {
    const childCanon = normalizeUrlForDedup(childUrl);
    opts.hlsState.suppressedChildUrls.add(childCanon);
    let masters = opts.hlsState.childToMasters.get(childCanon);
    if (!masters) {
      masters = new Set<string>();
      opts.hlsState.childToMasters.set(childCanon, masters);
    }
    masters.add(masterCanon);
  }

  // Harvest headers from any raw entries about to be suppressed
  for (const item of opts.existingMedia) {
    if (
      item.canonicalUrl === masterCanon ||
      opts.hlsState.suppressedChildUrls.has(item.canonicalUrl)
    ) {
      recordHarvestedHeaders(opts.hlsState, item.canonicalUrl, item.referer, item.requestHeaders);
    }
  }

  const remaining = opts.existingMedia.filter((item) => {
    if (item.canonicalUrl === masterCanon) return false;
    if (opts.hlsState.suppressedChildUrls.has(item.canonicalUrl)) return false;
    if (item.parentMasterUrl && normalizeUrlForDedup(item.parentMasterUrl) === masterCanon) {
      return false;
    }
    return true;
  });

  const masterHeaders = opts.hlsState.harvestedHeaders.get(masterCanon);
  const { byVideoUrl, fallbackMasterDuration } = resolveDurationForMasterEntries(
    opts.hlsState,
    parsed.entries
  );
  const now = Date.now();

  const newItems: DetectedMedia[] = parsed.entries.map((entry) => {
    const videoCanon = normalizeUrlForDedup(entry.url);
    const audioCanon = entry.audioUrl ? normalizeUrlForDedup(entry.audioUrl) : undefined;
    const videoHeaders = opts.hlsState.harvestedHeaders.get(videoCanon);
    const audioHeaders = audioCanon ? opts.hlsState.harvestedHeaders.get(audioCanon) : undefined;

    const referer =
      videoHeaders?.referer ??
      masterHeaders?.referer ??
      audioHeaders?.referer ??
      opts.defaultReferer;
    const mergedHeaders = mergeHeaderMaps(
      opts.defaultReferer ? { Referer: opts.defaultReferer } : undefined,
      mergeHeaderMaps(
        masterHeaders?.headers,
        mergeHeaderMaps(audioHeaders?.headers, videoHeaders?.headers)
      )
    );
    if (referer && mergedHeaders) {
      mergedHeaders.Referer = referer;
    }
    const requestHeaders = withDerivedOriginHeaders(referer, mergedHeaders);
    const playlistText = opts.hlsState.playlistTexts.get(videoCanon);
    const audioPlaylistText = audioCanon
      ? opts.hlsState.playlistTexts.get(audioCanon)
      : undefined;

    const durationSeconds = byVideoUrl.get(videoCanon) ?? fallbackMasterDuration;
    const sizeBytes = estimateHlsSizeBytes(durationSeconds, entry.bandwidth);

    return {
      id: makeMasterItemId(opts.tabId, entry.url, entry.audioUrl),
      url: entry.url,
      canonicalUrl: videoCanon,
      filename: entry.filename,
      format: 'HLS',
      mediaType: 'hls',
      contentType: 'application/vnd.apple.mpegurl',
      sizeBytes,
      isEstimatedSize: sizeBytes !== undefined ? true : undefined,
      quality: entry.quality,
      resolution: entry.resolutionLabel,
      bandwidth: entry.bandwidth > 0 ? entry.bandwidth : undefined,
      durationSeconds,
      audioUrl: entry.audioUrl,
      audioLabel: entry.audioLabel,
      parentMasterUrl: opts.masterUrl,
      referer,
      requestHeaders,
      playlistText,
      audioPlaylistText,
      pageTitle: opts.pageTitle,
      subtitles: parsed.subtitleRenditions.length > 0 ? parsed.subtitleRenditions : undefined,
      tabId: opts.tabId,
      detectedAt: now,
    };
  });

  const combined = suppressSegmentNoise([...newItems, ...remaining]);
  const maxItems = opts.maxItems ?? 50;
  return combined.length > maxItems ? combined.slice(0, maxItems) : combined;
}

/** Applies an HLS media playlist (`#EXTINF`) for duration/size enrichment or standalone clean display. */
export function applyHlsMediaPlaylistToMediaList(opts: {
  tabId: number;
  url: string;
  text: string;
  pageTitle?: string;
  existingMedia: readonly DetectedMedia[];
  hlsState: TabHlsState;
  defaultReferer?: string;
  maxItems?: number;
}): DetectedMedia[] {
  const mediaCanon = normalizeUrlForDedup(opts.url);
  const durationSeconds = parseHlsMediaDuration(opts.text);
  const bitrateBps = parseHlsMediaBitrateBps(opts.text);

  if (durationSeconds !== undefined) {
    opts.hlsState.mediaDurations.set(mediaCanon, durationSeconds);
  }
  if (!opts.hlsState.playlistTexts.has(mediaCanon) && opts.hlsState.playlistTexts.size >= 200) {
    const oldest = opts.hlsState.playlistTexts.keys().next().value;
    if (oldest !== undefined) {
      opts.hlsState.playlistTexts.delete(oldest);
    }
  }
  opts.hlsState.playlistTexts.set(mediaCanon, opts.text);

  const isSuppressed = isUrlSuppressedByHlsMaster(opts.hlsState, mediaCanon);
  if (isSuppressed) {
    if (opts.hlsState.subtitleUrls?.has(mediaCanon)) {
      return [...opts.existingMedia];
    }
    const linkedMasters = opts.hlsState.childToMasters.get(mediaCanon);
    const updated = opts.existingMedia.map((item) => {
      const itemMasterCanon = item.parentMasterUrl
        ? normalizeUrlForDedup(item.parentMasterUrl)
        : undefined;
      const itemAudioCanon = item.audioUrl ? normalizeUrlForDedup(item.audioUrl) : undefined;
      const exactVideoMatch = item.canonicalUrl === mediaCanon;
      const exactAudioMatch = itemAudioCanon === mediaCanon;
      const exactMatch = exactVideoMatch || exactAudioMatch;
      const siblingMatch = itemMasterCanon !== undefined && linkedMasters?.has(itemMasterCanon);

      if (!exactMatch && !siblingMatch) return item;
      if (siblingMatch && !exactMatch && (durationSeconds === undefined || item.durationSeconds !== undefined)) {
        return item;
      }

      const effectiveDuration =
        durationSeconds !== undefined
          ? exactVideoMatch
            ? durationSeconds
            : item.durationSeconds ?? durationSeconds
          : item.durationSeconds;
      const bw = item.bandwidth ?? bitrateBps;
      const estimatedSize = estimateHlsSizeBytes(effectiveDuration, bw);

      return {
        ...item,
        durationSeconds: effectiveDuration,
        bandwidth: bw,
        sizeBytes: estimatedSize ?? item.sizeBytes,
        isEstimatedSize: estimatedSize !== undefined ? true : item.isEstimatedSize,
        playlistText: exactVideoMatch ? opts.text : item.playlistText,
        audioPlaylistText: exactAudioMatch ? opts.text : item.audioPlaylistText,
      };
    });
    return updated;
  }

  // Standalone media playlist (no master playlist seen yet)
  const harvested = opts.hlsState.harvestedHeaders.get(mediaCanon);
  const referer = harvested?.referer ?? opts.defaultReferer;
  const requestHeaders = withDerivedOriginHeaders(
    referer,
    mergeHeaderMaps(referer ? { Referer: referer } : undefined, harvested?.headers)
  );
  const resolutionLabel = extractQualityHint(opts.url);
  const filename = buildCleanHlsFilename({
    pageTitle: opts.pageTitle,
    url: opts.url,
    resolutionLabel,
  });
  const sizeBytes = estimateHlsSizeBytes(durationSeconds, bitrateBps);
  const quality = resolutionLabel ? `${resolutionLabel} MP4` : 'HLS MP4';

  const standaloneItem: DetectedMedia = {
    id: makeMasterItemId(opts.tabId, opts.url),
    url: opts.url,
    canonicalUrl: mediaCanon,
    filename,
    format: 'HLS',
    mediaType: 'hls',
    contentType: 'application/vnd.apple.mpegurl',
    sizeBytes,
    isEstimatedSize: sizeBytes !== undefined ? true : undefined,
    quality,
    resolution: resolutionLabel,
    bandwidth: bitrateBps,
    durationSeconds,
    referer,
    requestHeaders,
    playlistText: opts.text,
    pageTitle: opts.pageTitle,
    tabId: opts.tabId,
    detectedAt: Date.now(),
  };

  const existingIdx = opts.existingMedia.findIndex((m) => m.canonicalUrl === mediaCanon);
  let next: DetectedMedia[];
  if (existingIdx >= 0) {
    const prev = opts.existingMedia[existingIdx]!;
    const mergedReferer = harvested?.referer ?? prev.referer ?? standaloneItem.referer;
    const mergedHeaders = withDerivedOriginHeaders(
      mergedReferer,
      mergeHeaderMaps(prev.requestHeaders, standaloneItem.requestHeaders)
    );
    next = [...opts.existingMedia];
    next[existingIdx] = {
      ...prev,
      ...standaloneItem,
      filename: ensureMp4Extension(standaloneItem.filename),
      durationSeconds: durationSeconds ?? prev.durationSeconds,
      bandwidth: bitrateBps ?? prev.bandwidth,
      sizeBytes: sizeBytes ?? prev.sizeBytes,
      isEstimatedSize: sizeBytes !== undefined ? true : prev.isEstimatedSize,
      referer: mergedReferer,
      requestHeaders: mergedHeaders,
      playlistText: opts.text,
      detectedAt: prev.detectedAt,
    };
  } else {
    next = [standaloneItem, ...opts.existingMedia];
  }

  const cleaned = suppressSegmentNoise(next);
  const maxItems = opts.maxItems ?? 50;
  return cleaned.length > maxItems ? cleaned.slice(0, maxItems) : cleaned;
}
