import { DolphinBridge } from '../shared/bridge';
import {
  classifyMediaRequest,
  deduplicateMediaList,
  ensureMp4Extension,
  isHttpUrl,
  normalizeUrlForDedup,
  parseContentDispositionFilename,
  shouldInterceptDownload,
} from '../shared/filters';
import {
  applyHlsMasterToMediaList,
  applyHlsMediaPlaylistToMediaList,
  createTabHlsState,
  deriveOriginFromReferer,
  harvestHeadersForSuppressedMedia,
  isMasterPlaylist,
  isUrlSuppressedByHlsMaster,
  recordHarvestedHeaders,
  resolveFrameReferer as resolveFrameRefererUrl,
  TabHlsState,
  withDerivedOriginHeaders,
} from '../shared/hls_parser';
import {
  isYouTubePageUrl,
  reconcileYouTubeTabMedia,
  shouldSuppressVideoPlayback,
} from '../shared/youtube';
import {
  classifySubtitleFormat,
  isSubtitleRequest,
  mergeSubtitleTracks,
} from '../shared/subtitles';
import {
  DEFAULT_SETTINGS,
  DetectedMedia,
  DownloadPayload,
  ExtRuntimeMessage,
  ExtensionSettings,
  PageLinkItem,
  SubtitleTrack,
} from '../shared/types';

const SETTINGS_STORAGE_KEY = 'ddm_settings';
const MENU_DOWNLOAD_ITEM = 'ddm-download-item';
const MENU_DOWNLOAD_ALL = 'ddm-download-all';
const BYPASS_TTL_MS = 15_000;
const REQUEST_HEADER_TTL_MS = 120_000;
const MAX_REQUEST_HEADER_CACHE = 1200;

interface CachedRequestHeaders {
  referer?: string;
  origin?: string;
  userAgent?: string;
  authorization?: string;
  headers: Record<string, string>;
  timestamp: number;
}

const bridge = new DolphinBridge(DEFAULT_SETTINGS.httpBridgePort);

let cachedSettings: ExtensionSettings = { ...DEFAULT_SETTINGS };
let settingsLoaded = false;

let bypassHeld = false;
let bypassHeldAt = 0;

const tabMediaMap = new Map<number, DetectedMedia[]>();
const tabSubtitleMap = new Map<number, SubtitleTrack[]>();
const tabHlsStateMap = new Map<number, TabHlsState>();
const tabUrlMap = new Map<number, string>();
const tabTitleMap = new Map<number, string>();
const tabSubframeVideoMap = new Map<number, Set<number>>();
const requestHeadersCache = new Map<string, CachedRequestHeaders>();
const fallbackBypassUrls = new Set<string>();

function getTabHlsState(tabId: number): TabHlsState {
  let state = tabHlsStateMap.get(tabId);
  if (!state) {
    state = createTabHlsState();
    tabHlsStateMap.set(tabId, state);
  }
  return state;
}

function isBypassActive(): boolean {
  if (!bypassHeld) return false;
  if (Date.now() - bypassHeldAt > BYPASS_TTL_MS) {
    bypassHeld = false;
    return false;
  }
  return true;
}

async function loadSettings(): Promise<ExtensionSettings> {
  if (settingsLoaded) {
    return cachedSettings;
  }
  try {
    const stored = await chrome.storage.local.get(SETTINGS_STORAGE_KEY);
    const raw = stored[SETTINGS_STORAGE_KEY];
    if (raw && typeof raw === 'object') {
      cachedSettings = {
        ...DEFAULT_SETTINGS,
        ...(raw as Partial<ExtensionSettings>),
      };
    } else {
      cachedSettings = { ...DEFAULT_SETTINGS };
    }
  } catch {
    cachedSettings = { ...DEFAULT_SETTINGS };
  }
  settingsLoaded = true;
  bridge.setHttpPort(cachedSettings.httpBridgePort);
  return cachedSettings;
}

async function saveSettings(patch: Partial<ExtensionSettings>): Promise<ExtensionSettings> {
  const current = await loadSettings();
  const next: ExtensionSettings = {
    ...current,
    ...patch,
    interceptExtensions: Array.isArray(patch.interceptExtensions)
      ? patch.interceptExtensions.map((s) => s.trim()).filter(Boolean)
      : current.interceptExtensions,
    excludedDomains: Array.isArray(patch.excludedDomains)
      ? patch.excludedDomains.map((s) => s.trim()).filter(Boolean)
      : current.excludedDomains,
  };
  cachedSettings = next;
  settingsLoaded = true;
  bridge.setHttpPort(next.httpBridgePort);
  await chrome.storage.local.set({ [SETTINGS_STORAGE_KEY]: next });
  return next;
}

chrome.storage.onChanged.addListener((changes, areaName) => {
  if (areaName !== 'local' || !changes[SETTINGS_STORAGE_KEY]) return;
  const nextVal = changes[SETTINGS_STORAGE_KEY].newValue;
  if (nextVal && typeof nextVal === 'object') {
    cachedSettings = {
      ...DEFAULT_SETTINGS,
      ...(nextVal as Partial<ExtensionSettings>),
    };
    settingsLoaded = true;
    bridge.setHttpPort(cachedSettings.httpBridgePort);
  }
});

async function collectCookiesForUrl(url: string): Promise<string | undefined> {
  if (!isHttpUrl(url) || !chrome.cookies?.getAll) {
    return undefined;
  }
  try {
    const cookies = await chrome.cookies.getAll({ url });
    if (!cookies || cookies.length === 0) return undefined;
    return cookies.map((c) => `${c.name}=${c.value}`).join('; ');
  } catch {
    return undefined;
  }
}

function getHeaderValue(
  headers: chrome.webRequest.HttpHeader[] | undefined,
  name: string
): string | undefined {
  if (!headers) return undefined;
  const target = name.toLowerCase();
  for (const header of headers) {
    if (header.name.toLowerCase() === target && header.value !== undefined) {
      return header.value;
    }
  }
  return undefined;
}

function extractBaseFilename(filePath?: string): string | undefined {
  if (!filePath) return undefined;
  const base = filePath.split(/[/\\]/).pop()?.trim();
  return base || undefined;
}

function pruneRequestHeadersCache(): void {
  if (requestHeadersCache.size <= MAX_REQUEST_HEADER_CACHE) return;
  const now = Date.now();
  for (const [reqId, entry] of requestHeadersCache.entries()) {
    if (now - entry.timestamp > REQUEST_HEADER_TTL_MS || requestHeadersCache.size > MAX_REQUEST_HEADER_CACHE) {
      requestHeadersCache.delete(reqId);
    }
  }
}

function refreshTabMetadata(tabId: number): void {
  if (tabId < 0 || !chrome.tabs?.get) return;
  void chrome.tabs
    .get(tabId)
    .then((tab) => {
      if (tab?.url) tabUrlMap.set(tabId, tab.url);
      if (tab?.title) tabTitleMap.set(tabId, tab.title);
    })
    .catch(() => {
      // Tab might not exist
    });
}

async function updateTabBadge(tabId: number, count: number): Promise<void> {
  if (tabId < 0 || !chrome.action?.setBadgeText) return;
  try {
    await chrome.action.setBadgeText({
      tabId,
      text: count > 0 ? String(count) : '',
    });
    if (count > 0 && chrome.action.setBadgeBackgroundColor) {
      await chrome.action.setBadgeBackgroundColor({
        tabId,
        color: '#0284c7',
      });
    }
  } catch {
    // Tab might already be closed
  }
}

function hasSubframeVideo(tabId: number): boolean {
  const frames = tabSubframeVideoMap.get(tabId);
  return Boolean(frames && frames.size > 0);
}

function notifyTabMedia(tabId: number, media: DetectedMedia[]): void {
  if (tabId < 0 || !chrome.tabs?.sendMessage) return;
  try {
    const maybePromise = chrome.tabs.sendMessage(tabId, {
      type: 'media_updated',
      media,
      hasSubframeVideo: hasSubframeVideo(tabId),
    } satisfies ExtRuntimeMessage);
    if (maybePromise && typeof maybePromise.catch === 'function') {
      maybePromise.catch(() => {
        // Content script may not be ready on this tab
      });
    }
  } catch {
    // Ignore tab messaging errors
  }
}

function attachTabSubtitlesToItem(tabId: number, item: DetectedMedia): DetectedMedia {
  if (item.mediaType === 'audio') return item;
  const tabSubs = tabSubtitleMap.get(tabId);
  if (!tabSubs || tabSubs.length === 0) return item;
  const merged = mergeSubtitleTracks(item.subtitles ?? [], tabSubs);
  return merged.length > 0 ? { ...item, subtitles: merged } : item;
}

function attachTabSubtitlesToList(tabId: number, items: readonly DetectedMedia[]): DetectedMedia[] {
  const tabSubs = tabSubtitleMap.get(tabId);
  if (!tabSubs || tabSubs.length === 0) return [...items];
  return items.map((item) => attachTabSubtitlesToItem(tabId, item));
}

function addTabSubtitles(tabId: number, incoming: SubtitleTrack | readonly SubtitleTrack[]): void {
  if (tabId < 0) return;
  const prev = tabSubtitleMap.get(tabId) ?? [];
  const next = mergeSubtitleTracks(prev, incoming);
  if (next.length === 0) return;
  tabSubtitleMap.set(tabId, next);

  const existingMedia = tabMediaMap.get(tabId);
  if (existingMedia && existingMedia.length > 0) {
    const updated = attachTabSubtitlesToList(tabId, existingMedia);
    tabMediaMap.set(tabId, updated);
    notifyTabMedia(tabId, updated);
  }
}

function clearTabMedia(tabId: number): void {
  if (tabId < 0) return;
  tabMediaMap.delete(tabId);
  tabSubtitleMap.delete(tabId);
  tabHlsStateMap.delete(tabId);
  tabSubframeVideoMap.delete(tabId);
  void updateTabBadge(tabId, 0);
  notifyTabMedia(tabId, []);
}

function registerContextMenus(): void {
  if (!chrome.contextMenus) return;
  try {
    chrome.contextMenus.removeAll(() => {
      void chrome.runtime.lastError;
      chrome.contextMenus.create(
        {
          id: MENU_DOWNLOAD_ITEM,
          title: 'Download with Dolphin',
          contexts: ['link', 'image', 'audio', 'video'],
        },
        () => {
          void chrome.runtime.lastError;
        }
      );
      chrome.contextMenus.create(
        {
          id: MENU_DOWNLOAD_ALL,
          title: 'Download all links with Dolphin',
          contexts: ['page'],
        },
        () => {
          void chrome.runtime.lastError;
        }
      );
    });
  } catch {
    // Ignore context menu registration failures
  }
}

chrome.runtime.onInstalled.addListener(() => {
  void loadSettings();
  registerContextMenus();
});

chrome.runtime.onStartup.addListener(() => {
  void loadSettings();
  registerContextMenus();
});

registerContextMenus();
void loadSettings();

// 1. Automatic Download Interception
chrome.downloads.onCreated.addListener((item) => {
  void handleDownloadCreated(item);
});

async function handleDownloadCreated(item: chrome.downloads.DownloadItem): Promise<void> {
  const targetUrl = item.finalUrl || item.url;
  if (!targetUrl) return;

  if (item.byExtensionId && item.byExtensionId === chrome.runtime.id) {
    return;
  }

  if (fallbackBypassUrls.has(targetUrl)) {
    fallbackBypassUrls.delete(targetUrl);
    return;
  }

  const settings = await loadSettings();
  if (!shouldInterceptDownload(item, settings, isBypassActive())) {
    return;
  }

  let paused = false;
  try {
    await chrome.downloads.pause(item.id);
    paused = true;
  } catch {
    // Download may have finished or cannot be paused; continue attempt
  }

  const cookies = await collectCookiesForUrl(targetUrl);
  const payload: DownloadPayload = {
    url: targetUrl,
    filename: extractBaseFilename(item.filename),
    referer: item.referrer || undefined,
    user_agent: navigator.userAgent,
    cookies,
    show_dialog: true,
  };

  const result = await bridge.addDownload(payload);
  if (result.ok) {
    try {
      await chrome.downloads.cancel(item.id);
    } catch {
      // Ignore if already completed/cancelled
    }
    try {
      await chrome.downloads.erase({ id: item.id });
    } catch {
      // Ignore erase errors
    }
    return;
  }

  // DDM is unreachable: gracefully resume browser download
  if (paused) {
    try {
      await chrome.downloads.resume(item.id);
      return;
    } catch {
      // Fall through if resume fails
    }
  }
}

// 2. Context Menu Actions
chrome.contextMenus.onClicked.addListener((info, tab) => {
  void handleContextMenuClick(info, tab);
});

async function handleContextMenuClick(
  info: chrome.contextMenus.OnClickData,
  tab?: chrome.tabs.Tab
): Promise<void> {
  await loadSettings();

  if (info.menuItemId === MENU_DOWNLOAD_ITEM) {
    const targetUrl = info.linkUrl || info.srcUrl;
    if (!targetUrl || !isHttpUrl(targetUrl)) return;

    const cookies = await collectCookiesForUrl(targetUrl);
    const payload: DownloadPayload = {
      url: targetUrl,
      referer: info.pageUrl || tab?.url || undefined,
      user_agent: navigator.userAgent,
      cookies,
      media_type:
        info.mediaType === 'video' || info.mediaType === 'audio' ? info.mediaType : undefined,
      show_dialog: true,
      page_title: tab?.title || (tab?.id !== undefined ? tabTitleMap.get(tab.id) : undefined),
    };
    await bridge.addDownload(payload);
    return;
  }

  if (info.menuItemId === MENU_DOWNLOAD_ALL && tab?.id !== undefined) {
    try {
      const response = (await chrome.tabs.sendMessage(tab.id, {
        type: 'collect_page_links',
      } satisfies ExtRuntimeMessage)) as { links?: PageLinkItem[] } | undefined;

      const links = response?.links ?? [];
      if (links.length === 0) return;

      const seen = new Set<string>();
      const cookieCache = new Map<string, string | undefined>();
      const payloads: DownloadPayload[] = [];
      const pageReferer = info.pageUrl || tab.url || undefined;

      for (const link of links) {
        if (!isHttpUrl(link.url)) continue;
        const canonical = normalizeUrlForDedup(link.url);
        if (seen.has(canonical)) continue;
        seen.add(canonical);

        let originKey = canonical;
        try {
          originKey = new URL(link.url).origin;
        } catch {
          // fallback
        }

        let cookies = cookieCache.get(originKey);
        if (!cookieCache.has(originKey)) {
          cookies = await collectCookiesForUrl(link.url);
          cookieCache.set(originKey, cookies);
        }

        payloads.push({
          url: link.url,
          filename: link.filename,
          referer: pageReferer,
          user_agent: navigator.userAgent,
          cookies,
          page_title: tab.title || undefined,
        });
      }

      if (payloads.length > 0) {
        await bridge.addBatch(payloads);
      }
    } catch {
      // Tab has no content script or cannot be queried
    }
  }
}

// 3. Video / Audio Stream Sniffer (WebRequest + Page Hook)
function addDetectedMediaToTab(tabId: number, media: DetectedMedia): void {
  if (
    shouldSuppressVideoPlayback({
      mediaUrl: media.url,
      tabUrl: tabUrlMap.get(tabId),
      referer: media.referer,
    })
  ) {
    return;
  }

  const existing = tabMediaMap.get(tabId) ?? [];
  const hlsState = tabHlsStateMap.get(tabId);
  if (hlsState && isUrlSuppressedByHlsMaster(hlsState, media.canonicalUrl)) {
    const updated = harvestHeadersForSuppressedMedia(hlsState, existing, media);
    if (updated !== existing) {
      tabMediaMap.set(tabId, updated);
      notifyTabMedia(tabId, updated);
    }
    return;
  }

  const enrichedMedia = attachTabSubtitlesToItem(tabId, media);
  const next = deduplicateMediaList(existing, enrichedMedia);
  tabMediaMap.set(tabId, next);

  void updateTabBadge(tabId, next.length);
  notifyTabMedia(tabId, next);
}

chrome.webRequest.onBeforeRequest.addListener(
  (details) => {
    if (details.tabId >= 0 && details.type === 'main_frame') {
      tabUrlMap.set(details.tabId, details.url);
      tabTitleMap.delete(details.tabId);
      clearTabMedia(details.tabId);
    }
  },
  { urls: ['http://*/*', 'https://*/*'], types: ['main_frame'] }
);

function resolveFrameReferer(
  sender: chrome.runtime.MessageSender,
  tabId: number
): string | undefined {
  return resolveFrameRefererUrl({
    senderUrl: sender.url,
    tabUrl: sender.tab?.url,
    fallbackTabUrl: tabUrlMap.get(tabId),
  });
}

const IGNORED_HEADER_HARVEST_TYPES = new Set([
  'stylesheet',
  'font',
  'script',
  'ping',
  'csp_report',
  'websocket',
]);

function handleSendHeaders(details: chrome.webRequest.WebRequestHeadersDetails): void {
  if (details.tabId < 0 || !details.requestHeaders) return;

  const referer = getHeaderValue(details.requestHeaders, 'referer');
  const origin = getHeaderValue(details.requestHeaders, 'origin');
  const userAgent = getHeaderValue(details.requestHeaders, 'user-agent');
  const authorization = getHeaderValue(details.requestHeaders, 'authorization');

  const rawHeaders: Record<string, string> = {};
  if (referer) rawHeaders.Referer = referer;
  if (origin) rawHeaders.Origin = origin;
  if (userAgent) rawHeaders['User-Agent'] = userAgent;
  if (authorization) rawHeaders.Authorization = authorization;

  const headers = withDerivedOriginHeaders(referer, rawHeaders);
  if (!headers) return;

  requestHeadersCache.set(details.requestId, {
    referer,
    origin: headers.Origin ?? origin,
    userAgent,
    authorization,
    headers,
    timestamp: Date.now(),
  });
  pruneRequestHeadersCache();

  if (!IGNORED_HEADER_HARVEST_TYPES.has(details.type) && isHttpUrl(details.url)) {
    const hlsState = getTabHlsState(details.tabId);
    const canonicalUrl = normalizeUrlForDedup(details.url);
    recordHarvestedHeaders(hlsState, canonicalUrl, referer, headers);

    const existing = tabMediaMap.get(details.tabId);
    if (existing && existing.length > 0) {
      if (isUrlSuppressedByHlsMaster(hlsState, canonicalUrl)) {
        const updated = harvestHeadersForSuppressedMedia(
          hlsState,
          existing,
          { canonicalUrl, referer, requestHeaders: headers },
          true
        );
        if (updated !== existing) {
          tabMediaMap.set(details.tabId, updated);
          notifyTabMedia(details.tabId, updated);
        }
      } else {
        let changed = false;
        const updated = existing.map((item) => {
          const itemAudioCanon = item.audioUrl ? normalizeUrlForDedup(item.audioUrl) : undefined;
          if (item.canonicalUrl !== canonicalUrl && itemAudioCanon !== canonicalUrl) {
            return item;
          }
          changed = true;
          const nextReferer = referer ?? item.referer;
          const mergedHeaders = withDerivedOriginHeaders(nextReferer, {
            ...(item.requestHeaders ?? {}),
            ...headers,
          });
          return {
            ...item,
            referer: nextReferer,
            requestHeaders: mergedHeaders,
          };
        });
        if (changed) {
          tabMediaMap.set(details.tabId, updated);
          notifyTabMedia(details.tabId, updated);
        }
      }
    }
  }
}

function handleSniffResponse(details: chrome.webRequest.WebResponseHeadersDetails): void {
  if (details.tabId < 0) return;
  if (details.statusCode && (details.statusCode < 200 || details.statusCode >= 300)) {
    return;
  }

  const contentType = getHeaderValue(details.responseHeaders, 'content-type');
  if (isHttpUrl(details.url) && isSubtitleRequest(details.url, contentType)) {
    addTabSubtitles(details.tabId, {
      url: details.url,
      format: classifySubtitleFormat(details.url, contentType),
    });
    return;
  }

  const rawLength = getHeaderValue(details.responseHeaders, 'content-length');
  const contentLength = rawLength ? Number.parseInt(rawLength, 10) : undefined;
  const contentRange = getHeaderValue(details.responseHeaders, 'content-range');
  const cdHeader = getHeaderValue(details.responseHeaders, 'content-disposition');
  const cdFilename = parseContentDispositionFilename(cdHeader);

  let pageTitle = tabTitleMap.get(details.tabId);
  if (!pageTitle) {
    refreshTabMetadata(details.tabId);
  }

  const classified = classifyMediaRequest(details.url, contentType, contentLength, {
    contentRange,
    filenameHint: cdFilename,
    pageTitle,
    requestType: details.type,
  });
  if (!classified) return;

  const cachedReqHeaders = requestHeadersCache.get(details.requestId);
  const referer =
    cachedReqHeaders?.referer ||
    details.documentUrl ||
    details.initiator ||
    tabUrlMap.get(details.tabId) ||
    undefined;

  if (
    shouldSuppressVideoPlayback({
      mediaUrl: details.url,
      tabUrl: tabUrlMap.get(details.tabId),
      referer,
      documentUrl: details.documentUrl,
      initiator: details.initiator,
    })
  ) {
    return;
  }

  const requestHeaders = withDerivedOriginHeaders(referer, cachedReqHeaders?.headers);

  const media: DetectedMedia = {
    id: `${details.tabId}:${classified.canonicalUrl}`,
    url: classified.url,
    canonicalUrl: classified.canonicalUrl,
    filename: classified.filename,
    format: classified.format,
    mediaType: classified.mediaType,
    contentType: classified.contentType,
    sizeBytes: classified.sizeBytes,
    quality: classified.quality,
    referer,
    requestHeaders,
    pageTitle,
    isSegment: classified.isSegment,
    tabId: details.tabId,
    detectedAt: Date.now(),
  };

  addDetectedMediaToTab(details.tabId, media);
}

function registerWebRequestListeners(): void {
  const filter: chrome.webRequest.RequestFilter = { urls: ['http://*/*', 'https://*/*'] };

  if (chrome.webRequest.onSendHeaders) {
    try {
      chrome.webRequest.onSendHeaders.addListener(handleSendHeaders, filter, [
        'requestHeaders',
        'extraHeaders',
      ]);
    } catch {
      try {
        chrome.webRequest.onSendHeaders.addListener(handleSendHeaders, filter, ['requestHeaders']);
      } catch {
        // Ignore if unsupported
      }
    }
  }

  for (const eventTarget of [chrome.webRequest.onHeadersReceived, chrome.webRequest.onResponseStarted]) {
    if (!eventTarget) continue;
    try {
      eventTarget.addListener(handleSniffResponse, filter, ['responseHeaders', 'extraHeaders']);
    } catch {
      eventTarget.addListener(handleSniffResponse, filter, ['responseHeaders']);
    }
  }

  chrome.webRequest.onCompleted?.addListener(
    (details) => {
      requestHeadersCache.delete(details.requestId);
    },
    filter
  );
  chrome.webRequest.onErrorOccurred?.addListener(
    (details) => {
      requestHeadersCache.delete(details.requestId);
    },
    filter
  );
}

registerWebRequestListeners();

chrome.tabs.onRemoved.addListener((tabId) => {
  tabMediaMap.delete(tabId);
  tabSubtitleMap.delete(tabId);
  tabHlsStateMap.delete(tabId);
  tabUrlMap.delete(tabId);
  tabTitleMap.delete(tabId);
  tabSubframeVideoMap.delete(tabId);
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.title) {
    tabTitleMap.set(tabId, changeInfo.title);
  } else if (tab?.title) {
    tabTitleMap.set(tabId, tab.title);
  }
  const currentUrl = changeInfo.url || tab?.url || tabUrlMap.get(tabId);
  if (changeInfo.url) {
    tabUrlMap.set(tabId, changeInfo.url);
  }
  if (currentUrl && isYouTubePageUrl(currentUrl) && (changeInfo.url || changeInfo.title)) {
    const next = reconcileYouTubeTabMedia({
      tabId,
      pageUrl: currentUrl,
      rawTitle: changeInfo.title || tab?.title || tabTitleMap.get(tabId),
      existingMedia: tabMediaMap.get(tabId) ?? [],
      referer: currentUrl,
    });
    tabMediaMap.set(tabId, next);
    void updateTabBadge(tabId, next.length);
    notifyTabMedia(tabId, next);
  }
});

chrome.tabs.onActivated?.addListener(({ tabId }) => {
  refreshTabMetadata(tabId);
});

// 4. Runtime Message Router (Content Script + Popup)
chrome.runtime.onMessage.addListener((rawMessage, sender, sendResponse) => {
  const message = rawMessage as ExtRuntimeMessage | undefined;
  if (!message || typeof message !== 'object' || !('type' in message)) {
    return false;
  }

  switch (message.type) {
    case 'bypass_state': {
      bypassHeld = Boolean(message.held);
      bypassHeldAt = bypassHeld ? Date.now() : 0;
      sendResponse({ ok: true });
      return false;
    }

    case 'get_content_init': {
      const tabId = sender.tab?.id;
      if (tabId !== undefined && sender.tab?.title && sender.frameId === 0) {
        tabTitleMap.set(tabId, sender.tab.title);
      }
      void loadSettings().then((settings) => {
        const media = tabId !== undefined ? tabMediaMap.get(tabId) ?? [] : [];
        sendResponse({
          settings,
          media,
          hasSubframeVideo: tabId !== undefined ? hasSubframeVideo(tabId) : false,
        });
      });
      return true;
    }

    case 'page_media_detected': {
      const tabId = sender.tab?.id;
      if (tabId === undefined || tabId < 0) {
        sendResponse({ ok: false });
        return false;
      }
      if (sender.tab?.title) {
        tabTitleMap.set(tabId, sender.tab.title);
      } else if (message.pageTitle && sender.frameId === 0) {
        tabTitleMap.set(tabId, message.pageTitle);
      }

      const pageTitle =
        tabTitleMap.get(tabId) ||
        sender.tab?.title ||
        (sender.frameId === 0 ? message.pageTitle : undefined) ||
        message.pageTitle;
      const classified = classifyMediaRequest(message.url, message.contentType, message.contentLength, {
        contentRange: message.contentRange,
        pageTitle,
      });

      if (!classified) {
        sendResponse({ ok: false });
        return false;
      }

      const referer = resolveFrameReferer(sender, tabId);
      if (
        shouldSuppressVideoPlayback({
          mediaUrl: message.url,
          tabUrl: tabUrlMap.get(tabId),
          referer,
          documentUrl: sender.url,
        })
      ) {
        sendResponse({ ok: false });
        return false;
      }

      const requestHeaders = withDerivedOriginHeaders(referer);
      const media: DetectedMedia = {
        id: `${tabId}:${classified.canonicalUrl}`,
        url: classified.url,
        canonicalUrl: classified.canonicalUrl,
        filename: classified.filename,
        format: classified.format,
        mediaType: classified.mediaType,
        contentType: classified.contentType,
        sizeBytes: classified.sizeBytes,
        quality: classified.quality,
        referer,
        requestHeaders,
        pageTitle,
        isSegment: classified.isSegment,
        frameId: sender.frameId,
        tabId,
        detectedAt: Date.now(),
      };

      addDetectedMediaToTab(tabId, media);
      sendResponse({ ok: true });
      return false;
    }

    case 'hls_manifest_detected': {
      const tabId = sender.tab?.id;
      if (tabId === undefined || tabId < 0 || !isHttpUrl(message.url)) {
        sendResponse({ ok: false });
        return false;
      }

      if (sender.tab?.title) {
        tabTitleMap.set(tabId, sender.tab.title);
      } else if (message.pageTitle && sender.frameId === 0) {
        tabTitleMap.set(tabId, message.pageTitle);
      }

      const pageTitle =
        tabTitleMap.get(tabId) ||
        sender.tab?.title ||
        (sender.frameId === 0 ? message.pageTitle : undefined) ||
        message.pageTitle;

      const hlsState = getTabHlsState(tabId);
      const existingMedia = tabMediaMap.get(tabId) ?? [];
      const defaultReferer = resolveFrameReferer(sender, tabId);
      let discoveredSubs: SubtitleTrack[] = [];

      const next = isMasterPlaylist(message.text)
        ? applyHlsMasterToMediaList({
            tabId,
            masterUrl: message.url,
            text: message.text,
            pageTitle,
            existingMedia,
            hlsState,
            defaultReferer,
            onSubtitleRenditions: (subs) => {
              discoveredSubs = subs;
            },
          })
        : applyHlsMediaPlaylistToMediaList({
            tabId,
            url: message.url,
            text: message.text,
            pageTitle,
            existingMedia,
            hlsState,
            defaultReferer,
          });

      if (discoveredSubs.length > 0) {
        tabSubtitleMap.set(
          tabId,
          mergeSubtitleTracks(tabSubtitleMap.get(tabId) ?? [], discoveredSubs)
        );
      }

      if (next) {
        const enriched = attachTabSubtitlesToList(tabId, next);
        tabMediaMap.set(tabId, enriched);
        void updateTabBadge(tabId, enriched.length);
        notifyTabMedia(tabId, enriched);
      }
      sendResponse({ ok: Boolean(next) });
      return false;
    }

    case 'subtitle_detected': {
      const tabId = sender.tab?.id;
      if (tabId === undefined || tabId < 0 || typeof message.url !== 'string') {
        sendResponse({ ok: false });
        return false;
      }
      const format =
        message.format ?? classifySubtitleFormat(message.url, undefined, message.content);
      addTabSubtitles(tabId, {
        url: message.url,
        label: message.label,
        language: message.language,
        format,
        content: message.content,
      });
      sendResponse({ ok: true });
      return false;
    }

    case 'youtube_page_detected': {
      const tabId = sender.tab?.id;
      if (tabId === undefined || tabId < 0 || !isHttpUrl(message.url)) {
        sendResponse({ ok: false });
        return false;
      }

      tabUrlMap.set(tabId, message.url);
      if (message.pageTitle) {
        tabTitleMap.set(tabId, message.pageTitle);
      } else if (sender.tab?.title) {
        tabTitleMap.set(tabId, sender.tab.title);
      }

      const next = reconcileYouTubeTabMedia({
        tabId,
        pageUrl: message.url,
        rawTitle: message.pageTitle || sender.tab?.title || tabTitleMap.get(tabId),
        existingMedia: tabMediaMap.get(tabId) ?? [],
        referer: message.url,
      });

      tabMediaMap.set(tabId, next);
      void updateTabBadge(tabId, next.length);
      notifyTabMedia(tabId, next);
      sendResponse({ ok: true, count: next.length });
      return false;
    }

    case 'frame_video_state': {
      const tabId = sender.tab?.id;
      const frameId = sender.frameId;
      if (tabId !== undefined && tabId >= 0 && frameId !== undefined && frameId > 0) {
        let frames = tabSubframeVideoMap.get(tabId);
        if (!frames) {
          frames = new Set<number>();
          tabSubframeVideoMap.set(tabId, frames);
        }
        const prevHas = frames.size > 0;
        if (message.hasVideo) {
          frames.add(frameId);
        } else {
          frames.delete(frameId);
        }
        if (prevHas !== (frames.size > 0)) {
          notifyTabMedia(tabId, tabMediaMap.get(tabId) ?? []);
        }
      }
      sendResponse({ ok: true });
      return false;
    }

    case 'download_media': {
      void (async () => {
        await loadSettings();
        const media = message.media;
        let cookies = await collectCookiesForUrl(media.url);
        if (!cookies && media.audioUrl) {
          cookies = await collectCookiesForUrl(media.audioUrl);
        }
        const hlsState = tabHlsStateMap.get(media.tabId);
        const videoCanon = normalizeUrlForDedup(media.url);
        const audioCanon = media.audioUrl ? normalizeUrlForDedup(media.audioUrl) : undefined;
        const pageTitle =
          media.pageTitle || tabTitleMap.get(media.tabId) || sender.tab?.title || undefined;
        const referer =
          media.referer ||
          media.requestHeaders?.Referer ||
          (sender.url && isHttpUrl(sender.url) ? sender.url : undefined) ||
          sender.tab?.url ||
          tabUrlMap.get(media.tabId) ||
          undefined;
        const requestHeaders = withDerivedOriginHeaders(referer, media.requestHeaders);
        if (requestHeaders && !requestHeaders.Origin && referer) {
          const origin = deriveOriginFromReferer(referer);
          if (origin) requestHeaders.Origin = origin;
        }
        const userAgent = requestHeaders?.['User-Agent'] || navigator.userAgent;
        const filename =
          media.mediaType === 'hls' || media.mediaType === 'dash'
            ? ensureMp4Extension(media.filename)
            : media.filename;
        const playlistText =
          media.playlistText || hlsState?.playlistTexts.get(videoCanon) || undefined;
        const audioPlaylistText =
          media.audioPlaylistText ||
          (audioCanon ? hlsState?.playlistTexts.get(audioCanon) : undefined) ||
          undefined;
        const tabSubs = tabSubtitleMap.get(media.tabId) ?? [];
        const subtitles =
          media.mediaType === 'audio'
            ? undefined
            : mergeSubtitleTracks(media.subtitles ?? [], tabSubs);

        const payload: DownloadPayload = {
          url: media.url,
          filename,
          referer,
          user_agent: userAgent,
          cookies,
          headers: requestHeaders,
          audio_url: media.audioUrl,
          media_type: media.mediaType,
          quality: media.quality,
          show_dialog: true,
          page_title: pageTitle,
          playlist_text: playlistText,
          audio_playlist_text: audioPlaylistText,
          subtitles: subtitles && subtitles.length > 0 ? subtitles : undefined,
        };
        const res = await bridge.addDownload(payload);
        sendResponse(res);
      })();
      return true;
    }

    case 'get_tab_media': {
      void (async () => {
        let tabId = message.tabId;
        if (tabId === undefined) {
          const activeTabs = await chrome.tabs.query({ active: true, currentWindow: true });
          tabId = activeTabs[0]?.id;
        }
        const media = tabId !== undefined ? tabMediaMap.get(tabId) ?? [] : [];
        sendResponse({ tabId, media });
      })();
      return true;
    }

    case 'get_bridge_status': {
      void (async () => {
        await loadSettings();
        const status = await bridge.getStatus();
        sendResponse(status);
      })();
      return true;
    }

    case 'get_settings': {
      void loadSettings().then((settings) => {
        sendResponse({ settings });
      });
      return true;
    }

    case 'update_settings': {
      void saveSettings(message.patch).then((settings) => {
        sendResponse({ settings });
      });
      return true;
    }

    default:
      return false;
  }
});
