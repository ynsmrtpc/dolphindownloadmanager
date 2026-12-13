import { formatBytes, formatDuration, isHttpUrl } from '../shared/filters';
import { classifySubtitleFormat } from '../shared/subtitles';
import { cleanYouTubeTitle, extractYouTubeVideoId, isYouTubePageUrl } from '../shared/youtube';
import {
  BypassKey,
  DEFAULT_SETTINGS,
  DetectedMedia,
  ExtRuntimeMessage,
  ExtensionSettings,
  PageLinkItem,
  SubtitleFormat,
} from '../shared/types';

declare global {
  interface Window {
    __ddmVideoPanelInjected?: boolean;
  }
}

if (!window.__ddmVideoPanelInjected) {
  window.__ddmVideoPanelInjected = true;
  initDolphinContentScript();
}

function initDolphinContentScript(): void {
  const HOST_ID = 'ddm-video-panel-host';
  const isTopFrame = (() => {
    try {
      return window.self === window.top;
    } catch {
      return false;
    }
  })();

  let settings: ExtensionSettings = { ...DEFAULT_SETTINGS };
  let detectedMedia: DetectedMedia[] = [];
  let hasSubframeVideo = false;
  let isExpanded = false;
  let dismissedForUrl: string | null = null;
  let bypassHeld = false;

  let hostEl: HTMLDivElement | null = null;
  let shadowRoot: ShadowRoot | null = null;
  let activeVideoEl: HTMLVideoElement | null = null;
  let videoResizeObserver: ResizeObserver | null = null;
  let lastReportedSubframeHasVideo = false;
  let positionRafId: number | null = null;
  let scanTimerId: ReturnType<typeof setTimeout> | null = null;

  const reportedPageUrls = new Set<string>();
  const reportedManifestKeys = new Set<string>();
  const reportedSubtitles = new Set<string>();
  let lastYouTubeKey = '';
  let lastYouTubeVideoId: string | null = null;
  let ytSyncTimer: ReturnType<typeof setTimeout> | null = null;

  function sendMessageSafe<T = unknown>(msg: ExtRuntimeMessage): Promise<T | undefined> {
    return new Promise((resolve) => {
      try {
        const maybePromise = chrome.runtime.sendMessage(msg, (resp) => {
          if (chrome.runtime.lastError) {
            resolve(undefined);
            return;
          }
          resolve(resp as T);
        });
        if (maybePromise && typeof (maybePromise as Promise<unknown>).then === 'function') {
          (maybePromise as Promise<unknown>).then(
            (resp) => resolve(resp as T),
            () => resolve(undefined)
          );
        }
      } catch {
        resolve(undefined);
      }
    });
  }

  // --- Firefox / Fallback MAIN-world Page Hook Injection ---
  function ensurePageHookInjected(): void {
    try {
      if (document.documentElement?.dataset?.ddmPageHook === '1') {
        return;
      }
      if (!chrome.runtime?.getURL) return;
      const script = document.createElement('script');
      script.src = chrome.runtime.getURL('content/page_hook.js');
      script.async = false;
      script.onload = () => {
        script.remove();
        window.postMessage({ __ddm_flush: true }, '*');
      };
      script.onerror = () => {
        script.remove();
      };
      const target = document.head || document.documentElement;
      if (target) {
        target.appendChild(script);
      }
    } catch {
      // Ignore injection failure on restricted pages
    }
  }

  function reportDetectedMediaUrl(data: {
    url: string;
    contentType?: string;
    contentLength?: number;
    contentRange?: string;
    source?: string;
  }): void {
    if (!data.url || !isHttpUrl(data.url)) return;
    const dedupKey = `${data.url}|${data.contentType ?? ''}|${data.contentRange ?? ''}|${data.contentLength ?? ''}`;
    if (reportedPageUrls.has(dedupKey)) return;
    if (reportedPageUrls.size > 300) {
      reportedPageUrls.clear();
    }
    reportedPageUrls.add(dedupKey);

    void sendMessageSafe({
      type: 'page_media_detected',
      url: data.url,
      contentType: data.contentType,
      contentLength: data.contentLength,
      contentRange: data.contentRange,
      source: data.source,
      pageTitle: document.title || undefined,
    });
  }

  function reportDetectedSubtitle(data: {
    url: string;
    label?: string;
    language?: string;
    format?: SubtitleFormat;
    content?: string;
  }): void {
    const hasContent = Boolean(data.content && data.content.length > 0);
    if (!data.url || (!isHttpUrl(data.url) && !(data.url.startsWith('blob:') && hasContent))) {
      return;
    }
    const dedupKey = `${data.url}|${data.label ?? ''}|${data.language ?? ''}|${data.format ?? ''}|${data.content?.length ?? 0}`;
    if (reportedSubtitles.has(dedupKey)) return;
    if (reportedSubtitles.size > 300) {
      reportedSubtitles.clear();
    }
    reportedSubtitles.add(dedupKey);

    void sendMessageSafe({
      type: 'subtitle_detected',
      url: data.url,
      label: data.label,
      language: data.language,
      format: data.format,
      content: data.content,
    });
  }

  function getYouTubeRawTitle(): string {
    const docTitle = document.title?.trim() ?? '';
    if (docTitle && !/^(?:\(\d+\)\s*)?youtube(?:\s+music)?$/i.test(docTitle)) {
      return docTitle;
    }
    const domEl = document.querySelector<HTMLElement>(
      'h1.ytd-watch-metadata yt-formatted-string, #above-the-fold #title h1 yt-formatted-string, ytd-reel-video-renderer[is-active] h2.title'
    );
    const domText = domEl?.textContent?.trim();
    return domText || docTitle;
  }

  function syncYouTubePageState(): void {
    if (!isTopFrame || !isYouTubePageUrl(window.location.href)) return;
    const currentHref = window.location.href;
    const videoId = extractYouTubeVideoId(currentHref);
    const rawTitle = videoId ? getYouTubeRawTitle() : '';
    const cleaned = videoId ? cleanYouTubeTitle(rawTitle) : '';
    const nextKey = `${videoId ?? ''}|${cleaned}`;

    if (videoId !== lastYouTubeVideoId) {
      lastYouTubeVideoId = videoId;
      isExpanded = false;
      if (ytSyncTimer) clearTimeout(ytSyncTimer);
      ytSyncTimer = setTimeout(() => {
        ytSyncTimer = null;
        syncYouTubePageState();
      }, 450);
    }

    if (nextKey === lastYouTubeKey) return;
    lastYouTubeKey = nextKey;

    void sendMessageSafe({
      type: 'youtube_page_detected',
      url: currentHref,
      pageTitle: rawTitle || undefined,
    });
  }

  window.addEventListener('message', (event) => {
    if (event.source !== window || !event.data || typeof event.data !== 'object') return;
    const payload = event.data as {
      __ddm_media?: boolean;
      __ddm_hls_manifest?: boolean;
      __ddm_subtitle_detected?: boolean;
      __ddm_yt_nav?: boolean;
      url?: string;
      text?: string;
      pageTitle?: string;
      contentType?: string;
      contentLength?: number;
      contentRange?: string;
      source?: string;
      content?: string;
      format?: SubtitleFormat;
      label?: string;
      language?: string;
    };
    if (payload.__ddm_yt_nav === true) {
      syncYouTubePageState();
    }
    if (payload.__ddm_media === true && typeof payload.url === 'string') {
      reportDetectedMediaUrl({
        url: payload.url,
        contentType: payload.contentType,
        contentLength: payload.contentLength,
        contentRange: payload.contentRange,
        source: payload.source,
      });
    }
    if (payload.__ddm_subtitle_detected === true && typeof payload.url === 'string') {
      reportDetectedSubtitle({
        url: payload.url,
        label: typeof payload.label === 'string' ? payload.label : undefined,
        language: typeof payload.language === 'string' ? payload.language : undefined,
        format: payload.format,
        content: typeof payload.content === 'string' ? payload.content : undefined,
      });
    }
    if (
      payload.__ddm_hls_manifest === true &&
      typeof payload.url === 'string' &&
      typeof payload.text === 'string' &&
      isHttpUrl(payload.url)
    ) {
      const manifestKey = `${payload.url}|${payload.text.length}`;
      if (reportedManifestKeys.has(manifestKey)) return;
      if (reportedManifestKeys.size > 120) {
        reportedManifestKeys.clear();
      }
      reportedManifestKeys.add(manifestKey);
      void sendMessageSafe({
        type: 'hls_manifest_detected',
        url: payload.url,
        text: payload.text,
        pageTitle: payload.pageTitle || document.title || undefined,
      });
    }
  });

  ensurePageHookInjected();
  window.postMessage({ __ddm_flush: true }, '*');

  // --- Bypass Hold-Key Tracking ---
  function matchesBypassKey(e: KeyboardEvent, key: BypassKey): boolean {
    if (e.key === key) return true;
    if (key === 'Alt' && (e.code === 'AltLeft' || e.code === 'AltRight')) return true;
    if (key === 'Control' && (e.code === 'ControlLeft' || e.code === 'ControlRight')) return true;
    if (key === 'Shift' && (e.code === 'ShiftLeft' || e.code === 'ShiftRight')) return true;
    return false;
  }

  function isModifierStillPressed(e: KeyboardEvent, key: BypassKey): boolean {
    if (key === 'Alt') return e.altKey;
    if (key === 'Control') return e.ctrlKey;
    if (key === 'Shift') return e.shiftKey;
    return false;
  }

  function setBypassState(held: boolean): void {
    if (bypassHeld === held) return;
    bypassHeld = held;
    void sendMessageSafe({ type: 'bypass_state', held });
  }

  window.addEventListener(
    'keydown',
    (e) => {
      if (matchesBypassKey(e, settings.bypassKey) || isModifierStillPressed(e, settings.bypassKey)) {
        setBypassState(true);
      }
    },
    true
  );

  window.addEventListener(
    'keyup',
    (e) => {
      if (matchesBypassKey(e, settings.bypassKey) && !isModifierStillPressed(e, settings.bypassKey)) {
        setBypassState(false);
      }
    },
    true
  );

  window.addEventListener('blur', () => {
    setBypassState(false);
  });

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      setBypassState(false);
    }
  });

  // --- Page Link Collection & DOM Media Scanning ---
  function collectPageLinks(): PageLinkItem[] {
    const results: PageLinkItem[] = [];
    const seen = new Set<string>();

    const addUrl = (rawUrl: string | null | undefined, filename?: string, text?: string) => {
      if (!rawUrl) return;
      try {
        const resolved = new URL(rawUrl, document.baseURI).toString();
        if (!isHttpUrl(resolved) || seen.has(resolved)) return;
        seen.add(resolved);
        results.push({
          url: resolved,
          filename: filename?.trim() || undefined,
          text: text?.trim().slice(0, 120) || undefined,
        });
      } catch {
        // Ignore malformed URLs
      }
    };

    document.querySelectorAll<HTMLAnchorElement>('a[href]').forEach((anchor) => {
      const dlAttr = anchor.getAttribute('download') || undefined;
      addUrl(anchor.getAttribute('href'), dlAttr, anchor.textContent ?? undefined);
    });

    document
      .querySelectorAll<HTMLSourceElement | HTMLVideoElement | HTMLAudioElement>(
        'video[src], video source[src], audio[src], audio source[src]'
      )
      .forEach((el) => {
        addUrl(el.getAttribute('src'));
      });

    return results;
  }

  function scanDomMediaElements(): void {
    const elements = document.querySelectorAll<HTMLVideoElement | HTMLAudioElement | HTMLSourceElement>(
      'video, audio, video source, audio source'
    );

    elements.forEach((el) => {
      const candidates = [
        'currentSrc' in el ? el.currentSrc : '',
        'src' in el ? el.src : '',
        el.getAttribute('src') ?? '',
        el.getAttribute('data-src') ?? '',
        el.getAttribute('data-video-url') ?? '',
      ];

      for (const raw of candidates) {
        if (!raw) continue;
        try {
          const resolved = new URL(raw, document.baseURI).toString();
          if (isHttpUrl(resolved)) {
            const typeAttr = el.getAttribute('type') ?? undefined;
            reportDetectedMediaUrl({
              url: resolved,
              contentType: typeAttr,
              source: 'dom',
            });
          }
        } catch {
          // Ignore malformed src
        }
      }
    });

    const tracks = document.querySelectorAll<HTMLTrackElement>(
      'video track[kind="subtitles"], video track[kind="captions"], video track[src]'
    );
    tracks.forEach((track) => {
      const kind = (track.getAttribute('kind') || track.kind || '').trim().toLowerCase();
      if (kind && kind !== 'subtitles' && kind !== 'captions') {
        return;
      }
      const rawSrc = track.src || track.getAttribute('src') || '';
      if (!rawSrc) return;
      try {
        const resolved = new URL(rawSrc, document.baseURI).toString();
        if (!isHttpUrl(resolved)) return;
        const label = (track.label || track.getAttribute('label') || '').trim() || undefined;
        const language = (track.srclang || track.getAttribute('srclang') || '').trim() || undefined;
        const format = classifySubtitleFormat(resolved);
        reportDetectedSubtitle({
          url: resolved,
          label,
          language,
          format,
        });
      } catch {
        // Ignore malformed track src
      }
    });
  }

  // --- Active <video> Element Detection & IDM-Style Anchoring ---
  function isElementVisible(el: HTMLElement): boolean {
    try {
      const style = window.getComputedStyle(el);
      if (
        style.display === 'none' ||
        style.visibility === 'hidden' ||
        Number.parseFloat(style.opacity || '1') <= 0.05
      ) {
        return false;
      }
    } catch {
      return false;
    }
    return true;
  }

  function findBestAnchorVideo(): { video: HTMLVideoElement; rect: DOMRect } | null {
    const videos = document.querySelectorAll<HTMLVideoElement>('video');
    let bestPlaying: { video: HTMLVideoElement; rect: DOMRect; area: number } | null = null;
    let bestVisible: { video: HTMLVideoElement; rect: DOMRect; area: number } | null = null;

    const vw = window.innerWidth;
    const vh = window.innerHeight;

    videos.forEach((video) => {
      if (!isElementVisible(video)) return;
      const rect = video.getBoundingClientRect();
      if (rect.width < 200 || rect.height < 120) return;

      const inViewport =
        rect.bottom > 24 && rect.top < vh - 24 && rect.right > 24 && rect.left < vw - 24;
      if (!inViewport) return;

      const area = rect.width * rect.height;
      const isPlaying = !video.paused && !video.ended && video.readyState >= 2;

      if (isPlaying && (!bestPlaying || area > bestPlaying.area)) {
        bestPlaying = { video, rect, area };
      }
      if (!bestVisible || area > bestVisible.area) {
        bestVisible = { video, rect, area };
      }
    });

    const chosen = bestPlaying ?? bestVisible;
    return chosen ? { video: chosen.video, rect: chosen.rect } : null;
  }

  function syncVideoResizeObserver(video: HTMLVideoElement | null): void {
    if (activeVideoEl === video) return;
    if (videoResizeObserver) {
      videoResizeObserver.disconnect();
      videoResizeObserver = null;
    }
    activeVideoEl = video;
    if (video && typeof ResizeObserver !== 'undefined') {
      videoResizeObserver = new ResizeObserver(() => {
        scheduleReposition();
      });
      videoResizeObserver.observe(video);
    }
  }

  function updateSubframeVideoState(hasVideo: boolean): void {
    if (isTopFrame) return;
    if (lastReportedSubframeHasVideo === hasVideo) return;
    lastReportedSubframeHasVideo = hasVideo;
    void sendMessageSafe({ type: 'frame_video_state', hasVideo });
  }

  function applyHostPosition(): void {
    const anchor = findBestAnchorVideo();
    syncVideoResizeObserver(anchor?.video ?? null);
    updateSubframeVideoState(Boolean(anchor));

    if (!hostEl) return;

    const vw = window.innerWidth;
    const vh = window.innerHeight;

    if (anchor) {
      const { rect } = anchor;
      const top = Math.max(8, Math.min(rect.top + 10, vh - (isExpanded ? 260 : 48)));
      const right = Math.max(8, Math.min(vw - rect.right + 10, vw - 190));
      hostEl.style.top = `${Math.round(top)}px`;
      hostEl.style.right = `${Math.round(right)}px`;
      hostEl.style.bottom = 'auto';
      hostEl.style.left = 'auto';
    } else {
      hostEl.style.top = 'auto';
      hostEl.style.left = 'auto';
      hostEl.style.right = '20px';
      hostEl.style.bottom = '20px';
    }
  }

  function scheduleReposition(): void {
    if (positionRafId !== null) return;
    positionRafId = window.requestAnimationFrame(() => {
      positionRafId = null;
      const hadAnchor = Boolean(activeVideoEl);
      const anchor = findBestAnchorVideo();
      const hasAnchor = Boolean(anchor);

      if (!isTopFrame && hadAnchor !== hasAnchor) {
        renderPanel();
        return;
      }
      applyHostPosition();
    });
  }

  // --- Shadow DOM Floating Video Panel ---
  const DOLPHIN_SVG = `
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" aria-hidden="true">
      <path d="M4.5 16.5C6.5 11.5 10.5 6.8 16.8 6.2C18.5 6.0 20.1 6.7 21.2 7.8C19.8 8.3 18.7 9.1 18.0 10.2C18.8 11.2 19.2 12.6 18.8 14.1C16.2 13.8 13.7 14.3 11.7 15.6C9.5 17.0 7.1 17.6 4.5 16.5Z" fill="currentColor"/>
      <path d="M9.6 8.3L11.2 4.5C12.7 5.2 13.8 6.3 14.3 7.6" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
      <circle cx="17.2" cy="8.7" r="0.9" fill="#0f172a"/>
    </svg>
  `;

  const PANEL_STYLES = `
    :host {
      all: initial;
      position: fixed;
      right: 20px;
      bottom: 20px;
      z-index: 2147483647;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Inter, sans-serif;
      color: #f8fafc;
      pointer-events: auto;
      transition: top 0.12s ease-out, right 0.12s ease-out;
    }

    * {
      box-sizing: border-box;
    }

    .ddm-pill {
      display: inline-flex;
      align-items: center;
      gap: 8px;
      background: linear-gradient(135deg, rgba(15, 23, 42, 0.94) 0%, rgba(30, 41, 59, 0.94) 100%);
      backdrop-filter: blur(10px);
      border: 1px solid rgba(56, 189, 248, 0.55);
      border-radius: 9999px;
      padding: 6px 8px 6px 10px;
      box-shadow: 0 10px 28px rgba(2, 6, 23, 0.52), 0 0 0 1px rgba(14, 165, 233, 0.2);
      cursor: pointer;
      user-select: none;
      transition: transform 0.16s ease, box-shadow 0.16s ease, border-color 0.16s ease;
    }

    .ddm-pill:hover {
      transform: translateY(-1px);
      border-color: rgba(56, 189, 248, 0.9);
      box-shadow: 0 14px 32px rgba(2, 132, 199, 0.36);
    }

    .ddm-logo {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 22px;
      height: 22px;
      border-radius: 9999px;
      background: linear-gradient(135deg, #0284c7, #06b6d4);
      color: #ffffff;
      flex-shrink: 0;
    }

    .ddm-pill-label {
      font-size: 12.5px;
      font-weight: 600;
      color: #f8fafc;
      letter-spacing: -0.01em;
      white-space: nowrap;
    }

    .ddm-count {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      min-width: 19px;
      height: 19px;
      padding: 0 5px;
      border-radius: 9999px;
      background: #0ea5e9;
      color: #ffffff;
      font-size: 11px;
      font-weight: 700;
    }

    .ddm-icon-btn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 20px;
      height: 20px;
      border: none;
      border-radius: 9999px;
      background: rgba(148, 163, 184, 0.16);
      color: #cbd5e1;
      font-size: 13px;
      line-height: 1;
      cursor: pointer;
      transition: background 0.14s ease, color 0.14s ease;
    }

    .ddm-icon-btn:hover {
      background: rgba(248, 113, 113, 0.24);
      color: #fecaca;
    }

    .ddm-card {
      width: 392px;
      max-width: calc(100vw - 24px);
      background: rgba(15, 23, 42, 0.96);
      backdrop-filter: blur(12px);
      border: 1px solid rgba(56, 189, 248, 0.4);
      border-radius: 14px;
      box-shadow: 0 18px 42px rgba(2, 6, 23, 0.65);
      overflow: hidden;
    }

    .ddm-card-header {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 10px 12px;
      background: linear-gradient(135deg, rgba(2, 132, 199, 0.24), rgba(6, 182, 212, 0.12));
      border-bottom: 1px solid rgba(148, 163, 184, 0.16);
    }

    .ddm-card-title-wrap {
      display: flex;
      align-items: center;
      gap: 8px;
      min-width: 0;
    }

    .ddm-card-title {
      font-size: 13px;
      font-weight: 600;
      color: #f8fafc;
    }

    .ddm-header-actions {
      display: flex;
      align-items: center;
      gap: 4px;
    }

    .ddm-list {
      max-height: 260px;
      overflow-y: auto;
      padding: 8px;
      display: flex;
      flex-direction: column;
      gap: 6px;
    }

    .ddm-item {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      padding: 8px 10px;
      border-radius: 10px;
      background: rgba(30, 41, 59, 0.78);
      border: 1px solid rgba(148, 163, 184, 0.14);
    }

    .ddm-item-info {
      min-width: 0;
      flex: 1;
    }

    .ddm-item-top {
      display: flex;
      align-items: center;
      gap: 6px;
      margin-bottom: 3px;
    }

    .ddm-badge {
      display: inline-block;
      padding: 2px 6px;
      border-radius: 5px;
      font-size: 10px;
      font-weight: 700;
      letter-spacing: 0.03em;
      text-transform: uppercase;
      flex-shrink: 0;
    }

    .ddm-badge-hls { background: rgba(168, 85, 247, 0.25); color: #d8b4fe; }
    .ddm-badge-dash { background: rgba(249, 115, 22, 0.25); color: #fdba74; }
    .ddm-badge-mp4, .ddm-badge-webm, .ddm-badge-mkv, .ddm-badge-other {
      background: rgba(14, 165, 233, 0.25); color: #7dd3fc;
    }
    .ddm-badge-audio { background: rgba(16, 185, 129, 0.25); color: #6ee7b7; }
    .ddm-badge-hd {
      background: rgba(14, 165, 233, 0.28);
      color: #bae6fd;
      border: 1px solid rgba(56, 189, 248, 0.35);
    }

    .ddm-audio-pill {
      display: inline-block;
      padding: 2px 6px;
      border-radius: 5px;
      font-size: 10px;
      font-weight: 600;
      background: rgba(16, 185, 129, 0.2);
      color: #6ee7b7;
      border: 1px solid rgba(16, 185, 129, 0.3);
      flex-shrink: 0;
      max-width: 96px;
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }

    .ddm-sub-pill {
      display: inline-block;
      padding: 2px 6px;
      border-radius: 5px;
      font-size: 10px;
      font-weight: 600;
      background: rgba(245, 158, 11, 0.2);
      color: #fcd34d;
      border: 1px solid rgba(245, 158, 11, 0.35);
      flex-shrink: 0;
      white-space: nowrap;
    }

    .ddm-filename {
      font-size: 12px;
      font-weight: 500;
      color: #f1f5f9;
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }

    .ddm-meta {
      font-size: 11px;
      color: #94a3b8;
    }

    .ddm-dl-btn {
      border: none;
      border-radius: 8px;
      padding: 6px 11px;
      font-size: 11px;
      font-weight: 600;
      background: linear-gradient(135deg, #0284c7, #06b6d4);
      color: #ffffff;
      cursor: pointer;
      flex-shrink: 0;
      transition: opacity 0.15s ease, transform 0.12s ease;
    }

    .ddm-dl-btn:hover:not(:disabled) {
      opacity: 0.92;
      transform: translateY(-0.5px);
    }

    .ddm-dl-btn:disabled {
      opacity: 0.7;
      cursor: default;
    }
  `;

  function ensureShadowHost(): ShadowRoot | null {
    if (!document.documentElement) return null;
    if (!hostEl || !document.documentElement.contains(hostEl)) {
      const existing = document.getElementById(HOST_ID) as HTMLDivElement | null;
      hostEl = existing ?? document.createElement('div');
      hostEl.id = HOST_ID;
      if (!existing) {
        document.documentElement.appendChild(hostEl);
      }
      shadowRoot = hostEl.shadowRoot ?? hostEl.attachShadow({ mode: 'open' });
    }
    return shadowRoot;
  }

  function removeShadowHost(): void {
    if (hostEl && hostEl.parentNode) {
      hostEl.parentNode.removeChild(hostEl);
    }
    hostEl = null;
    shadowRoot = null;
  }

  function badgeClassForFormat(format: DetectedMedia['format']): string {
    return `ddm-badge ddm-badge-${format.toLowerCase()}`;
  }

  function shouldRenderInThisFrame(): boolean {
    const anchor = findBestAnchorVideo();
    syncVideoResizeObserver(anchor?.video ?? null);
    updateSubframeVideoState(Boolean(anchor));

    if (!settings.showVideoPanel || detectedMedia.length === 0) {
      return false;
    }
    if (dismissedForUrl === window.location.href) {
      return false;
    }
    if (!isTopFrame) {
      return Boolean(anchor);
    }
    if (!anchor && hasSubframeVideo) {
      return false;
    }
    return true;
  }

  function renderPanel(): void {
    if (!shouldRenderInThisFrame()) {
      removeShadowHost();
      return;
    }

    const root = ensureShadowHost();
    if (!root) return;

    root.innerHTML = '';

    const style = document.createElement('style');
    style.textContent = PANEL_STYLES;
    root.appendChild(style);

    if (!isExpanded) {
      const pill = document.createElement('div');
      pill.className = 'ddm-pill';
      pill.title = 'Dolphin Download Manager — Algılanan video/ses akışlarını göster';

      const logo = document.createElement('span');
      logo.className = 'ddm-logo';
      logo.innerHTML = DOLPHIN_SVG;

      const label = document.createElement('span');
      label.className = 'ddm-pill-label';
      label.textContent = 'Bu Videoyu İndir';

      const count = document.createElement('span');
      count.className = 'ddm-count';
      count.textContent = String(detectedMedia.length);

      const dismissBtn = document.createElement('button');
      dismissBtn.type = 'button';
      dismissBtn.className = 'ddm-icon-btn';
      dismissBtn.textContent = '×';
      dismissBtn.title = 'Kapat';
      dismissBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        dismissedForUrl = window.location.href;
        renderPanel();
      });

      pill.addEventListener('click', () => {
        isExpanded = true;
        renderPanel();
      });

      pill.append(logo, label, count, dismissBtn);
      root.appendChild(pill);
      applyHostPosition();
      return;
    }

    const card = document.createElement('div');
    card.className = 'ddm-card';

    const header = document.createElement('div');
    header.className = 'ddm-card-header';

    const titleWrap = document.createElement('div');
    titleWrap.className = 'ddm-card-title-wrap';

    const logo = document.createElement('span');
    logo.className = 'ddm-logo';
    logo.innerHTML = DOLPHIN_SVG;

    const title = document.createElement('span');
    title.className = 'ddm-card-title';
    title.textContent = `Dolphin Media (${detectedMedia.length})`;

    titleWrap.append(logo, title);

    const headerActions = document.createElement('div');
    headerActions.className = 'ddm-header-actions';

    const collapseBtn = document.createElement('button');
    collapseBtn.type = 'button';
    collapseBtn.className = 'ddm-icon-btn';
    collapseBtn.textContent = '−';
    collapseBtn.title = 'Küçült';
    collapseBtn.addEventListener('click', () => {
      isExpanded = false;
      renderPanel();
    });

    const dismissBtn = document.createElement('button');
    dismissBtn.type = 'button';
    dismissBtn.className = 'ddm-icon-btn';
    dismissBtn.textContent = '×';
    dismissBtn.title = 'Kapat';
    dismissBtn.addEventListener('click', () => {
      dismissedForUrl = window.location.href;
      isExpanded = false;
      renderPanel();
    });

    headerActions.append(collapseBtn, dismissBtn);
    header.append(titleWrap, headerActions);

    const list = document.createElement('div');
    list.className = 'ddm-list';

    for (const item of detectedMedia) {
      const row = document.createElement('div');
      row.className = 'ddm-item';

      const info = document.createElement('div');
      info.className = 'ddm-item-info';

      const top = document.createElement('div');
      top.className = 'ddm-item-top';

      const badge = document.createElement('span');
      if (item.format === 'AUDIO') {
        badge.className = 'ddm-badge ddm-badge-audio';
        badge.textContent = item.resolution || item.format;
      } else if (item.resolution) {
        badge.className = 'ddm-badge ddm-badge-hd';
        badge.textContent = item.resolution;
      } else {
        badge.className = badgeClassForFormat(item.format);
        badge.textContent = item.format;
      }
      top.append(badge);

      if (item.audioLabel) {
        const audioPill = document.createElement('span');
        audioPill.className = 'ddm-audio-pill';
        audioPill.textContent = item.audioLabel;
        audioPill.title = `Ses: ${item.audioLabel}`;
        top.append(audioPill);
      }

      if (item.subtitles && item.subtitles.length > 0) {
        const subPill = document.createElement('span');
        subPill.className = 'ddm-sub-pill';
        subPill.textContent = `CC · Altyazı (${item.subtitles.length})`;
        const subDetails = item.subtitles
          .map((s) => s.label || s.language || s.format?.toUpperCase() || 'Altyazı')
          .join(', ');
        subPill.title = `Yakalanan altyazılar (${item.subtitles.length}): ${subDetails}`;
        top.append(subPill);
      }

      const name = document.createElement('span');
      name.className = 'ddm-filename';
      name.textContent = item.displayLabel || item.filename;
      name.title = `${item.filename}\n${item.url}`;

      top.append(name);

      const meta = document.createElement('div');
      meta.className = 'ddm-meta';
      const parts: string[] = [];
      if (item.mediaType === 'ytdlp') {
        parts.push(item.filename);
      } else if (item.mediaType === 'hls') {
        parts.push(item.resolution ? 'HLS → MP4' : item.quality || 'HLS → MP4');
      } else if (item.mediaType === 'dash') {
        parts.push(item.resolution ? 'DASH → MP4' : item.quality || 'DASH → MP4');
      } else if (item.quality) {
        parts.push(item.quality);
      }

      const durationStr = formatDuration(item.durationSeconds);
      if (durationStr) {
        parts.push(durationStr);
      }

      if (item.sizeBytes !== undefined && item.sizeBytes > 0) {
        const sizeStr = formatBytes(item.sizeBytes);
        parts.push(item.isEstimatedSize ? `~${sizeStr}` : sizeStr);
      } else if (!durationStr && item.mediaType !== 'ytdlp') {
        parts.push('Stream');
      }

      meta.textContent = parts.join(' • ');

      info.append(top, meta);

      const defaultBtnText =
        item.mediaType === 'ytdlp' && item.quality === 'audio'
          ? 'İndir (M4A)'
          : item.mediaType === 'audio'
            ? 'İndir'
            : item.format === 'WEBM'
              ? 'İndir (WEBM)'
              : item.format === 'MKV'
                ? 'İndir (MKV)'
                : 'İndir (MP4)';

      const dlBtn = document.createElement('button');
      dlBtn.type = 'button';
      dlBtn.className = 'ddm-dl-btn';
      dlBtn.textContent = defaultBtnText;
      dlBtn.addEventListener('click', async () => {
        dlBtn.disabled = true;
        dlBtn.textContent = 'Gönderiliyor...';
        const res = await sendMessageSafe<{ ok?: boolean }>({
          type: 'download_media',
          media: item,
        });
        if (res?.ok) {
          dlBtn.textContent = 'Gönderildi ✓';
        } else {
          dlBtn.textContent = 'DDM Kapalı';
        }
        setTimeout(() => {
          dlBtn.disabled = false;
          dlBtn.textContent = defaultBtnText;
        }, 1800);
      });

      row.append(info, dlBtn);
      list.appendChild(row);
    }

    card.append(header, list);
    root.appendChild(card);
    applyHostPosition();
  }

  // --- DOM Observers & Scroll/Resize Tracking ---
  function scheduleDomScan(): void {
    if (scanTimerId !== null) return;
    scanTimerId = setTimeout(() => {
      scanTimerId = null;
      scanDomMediaElements();
      scheduleReposition();
    }, 250);
  }

  function startDomObservation(): void {
    scanDomMediaElements();
    syncYouTubePageState();
    scheduleReposition();

    const target = document.body || document.documentElement;
    if (target && typeof MutationObserver !== 'undefined') {
      const observer = new MutationObserver(() => {
        scheduleDomScan();
      });
      observer.observe(target, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ['src', 'data-src', 'data-video-url', 'kind', 'label', 'srclang', 'style', 'class'],
      });
    }

    if (isTopFrame && isYouTubePageUrl(window.location.href)) {
      window.addEventListener('yt-navigate-finish', syncYouTubePageState);
      window.addEventListener('yt-page-data-updated', syncYouTubePageState);
      window.addEventListener('popstate', syncYouTubePageState);
      const titleEl = document.querySelector('title');
      if (titleEl && typeof MutationObserver !== 'undefined') {
        const titleObserver = new MutationObserver(() => {
          syncYouTubePageState();
        });
        titleObserver.observe(titleEl, { childList: true, characterData: true, subtree: true });
      }
    }

    window.addEventListener('scroll', scheduleReposition, { capture: true, passive: true });
    window.addEventListener('resize', scheduleReposition, { passive: true });
    document.addEventListener('fullscreenchange', scheduleReposition, { passive: true });

    setInterval(() => {
      scanDomMediaElements();
      syncYouTubePageState();
      if (detectedMedia.length > 0 || !isTopFrame) {
        scheduleReposition();
      }
    }, 2000);
  }

  if (document.readyState === 'loading') {
    document.addEventListener(
      'DOMContentLoaded',
      () => {
        window.postMessage({ __ddm_flush: true }, '*');
        startDomObservation();
      },
      { once: true }
    );
  } else {
    startDomObservation();
  }

  // --- Runtime Messages & Storage Sync ---
  chrome.runtime.onMessage.addListener((rawMessage, _sender, sendResponse) => {
    const message = rawMessage as ExtRuntimeMessage | undefined;
    if (!message || typeof message !== 'object') return false;

    if (message.type === 'media_updated') {
      detectedMedia = message.media ?? [];
      if (message.hasSubframeVideo !== undefined) {
        hasSubframeVideo = message.hasSubframeVideo;
      }
      renderPanel();
      return false;
    }

    if (message.type === 'settings_updated') {
      settings = message.settings;
      renderPanel();
      return false;
    }

    if (message.type === 'collect_page_links') {
      sendResponse({ links: collectPageLinks() });
      return false;
    }

    return false;
  });

  if (chrome.storage?.onChanged) {
    chrome.storage.onChanged.addListener((changes, area) => {
      if (area === 'local' && changes.ddm_settings?.newValue) {
        settings = {
          ...DEFAULT_SETTINGS,
          ...(changes.ddm_settings.newValue as Partial<ExtensionSettings>),
        };
        renderPanel();
      }
    });
  }

  // Initial state hydration
  void sendMessageSafe<{
    settings?: ExtensionSettings;
    media?: DetectedMedia[];
    hasSubframeVideo?: boolean;
  }>({
    type: 'get_content_init',
  }).then((initData) => {
    if (initData?.settings) {
      settings = initData.settings;
    }
    if (Array.isArray(initData?.media)) {
      detectedMedia = initData.media;
    }
    if (initData?.hasSubframeVideo !== undefined) {
      hasSubframeVideo = initData.hasSubframeVideo;
    }
    renderPanel();
  });
}
