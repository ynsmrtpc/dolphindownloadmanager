import {
  classifySubtitleFormat,
  isSubtitleRequest,
  isWebVttText,
  MAX_SUBTITLE_BYTES,
} from '../shared/subtitles';
import { SubtitleFormat } from '../shared/types';

(() => {
  interface DdmPageMediaEvent {
    __ddm_media: true;
    url: string;
    contentType?: string;
    contentLength?: number;
    contentRange?: string;
    source: 'fetch' | 'xhr' | 'config';
  }

  interface DdmHlsManifestEvent {
    __ddm_hls_manifest: true;
    url: string;
    text: string;
    pageTitle?: string;
  }

  interface DdmSubtitleEvent {
    __ddm_subtitle_detected: true;
    url: string;
    content?: string;
    format?: SubtitleFormat;
    label?: string;
    language?: string;
  }

  const win = window as Window & { __ddmPageHookInstalled?: boolean };
  if (win.__ddmPageHookInstalled) {
    return;
  }
  win.__ddmPageHookInstalled = true;

  try {
    if (document.documentElement) {
      document.documentElement.dataset.ddmPageHook = '1';
    }
  } catch {
    // Ignore DOM access issues
  }

  const pendingEvents: Array<DdmPageMediaEvent | DdmHlsManifestEvent | DdmSubtitleEvent> = [];
  const emittedUrls = new Set<string>();
  const emittedManifests = new Set<string>();
  const emittedSubtitles = new Set<string>();
  const MAX_PENDING = 60;
  const MAX_PLAYLIST_INSPECT_BYTES = 512 * 1024;

  const NON_TEXT_INSPECT_EXT_RE =
    /\.(?:js|mjs|cjs|css|html?|json|xml|wasm|png|jpe?g|gif|webp|svg|ico|avif|woff2?|ttf|otf|eot|mp4|m4v|webm|mkv|mov|avi|flv|mp3|m4a|aac|ogg|opus|flac|ts|m4s|cmfv|cmfa|zip|rar|7z|pdf)(?:[?#]|$)/i;

  const MEDIA_URL_RE =
    /(?:\.(?:m3u8|mpd|mp4|m4v|webm|mkv|mov|flv|avi|mp3|m4a|aac|ogg|opus|flac)(?:[?#]|$)|\/videoplayback(?:[?#]|$)|googlevideo\.com\/videoplayback|manifest\(format=(?:m3u8|mpd)|[?&](?:format|type)=(?:m3u8|mpd|mp4|webm)|[?&]mime=(?:video|audio)|\/hls\/)/i;

  const PLAYLIST_INSPECT_URL_RE =
    /(?:\.(?:m3u8|m3u|txt)(?:[?#]|$)|sublist|master|playlist|hls)/i;

  const PLAYLIST_INSPECT_MIME_RE =
    /(?:mpegurl|text\/plain|application\/octet-stream|binary\/octet-stream)/i;

  const SEGMENT_URL_RE =
    /(?:^|[-_/.])(?:seg|segment|frag|fragment|chunk|part|slice|sq)[-_.]?\d+\.(?:ts|m4s|cmfv|cmfa)(?:[?#]|$)|\.(?:m4s|cmfv|cmfa)(?:[?#]|$)/i;

  const PLAYER_CONFIG_URL_RE =
    /(?:player\.vimeo\.com\/video\/\d+\/config|api\.(?:twitter|x)\.com\/.*\/videos|video\.twimg\.com|dailymotion\.com\/player\/metadata|jwplatform\.com|wistia\.com\/embed\/medias)/i;

  const MEDIA_MIME_RE =
    /^(?:video\/|audio\/|application\/(?:vnd\.apple\.mpegurl|x-mpegurl|mpegurl|dash\+xml))/i;

  const isYouTubeHost = /(?:^|\.)(?:youtube\.com|youtu\.be|youtube-nocookie\.com)$/i.test(
    window.location.hostname
  );
  const VIDEOPLAYBACK_URL_RE = /(?:googlevideo\.com\/videoplayback|\/videoplayback(?:[?#]|$))/i;

  function resolveAbsoluteUrl(rawUrl: string): string | null {
    if (!rawUrl || typeof rawUrl !== 'string') return null;
    try {
      const resolved = new URL(rawUrl, document.baseURI || window.location.href);
      if (resolved.protocol !== 'http:' && resolved.protocol !== 'https:') {
        return null;
      }
      return resolved.toString();
    } catch {
      return null;
    }
  }

  function postMedia(event: DdmPageMediaEvent): void {
    if (SEGMENT_URL_RE.test(event.url)) {
      return;
    }
    if (isYouTubeHost && VIDEOPLAYBACK_URL_RE.test(event.url)) {
      return;
    }
    const dedupKey = `${event.url}|${event.contentType ?? ''}|${event.contentRange ?? ''}`;
    if (emittedUrls.has(dedupKey)) {
      return;
    }
    if (emittedUrls.size > 400) {
      emittedUrls.clear();
    }
    emittedUrls.add(dedupKey);

    pendingEvents.push(event);
    if (pendingEvents.length > MAX_PENDING) {
      pendingEvents.shift();
    }

    try {
      window.postMessage(event, '*');
    } catch {
      // Ignore postMessage failure
    }
  }

  function shouldEmitByUrlOrHeaders(
    url: string,
    contentType?: string | null,
    contentRange?: string | null,
    contentLength?: number
  ): boolean {
    if (SEGMENT_URL_RE.test(url)) return false;
    if (MEDIA_URL_RE.test(url)) return true;

    const mime = (contentType ?? '').split(';')[0]?.trim().toLowerCase() ?? '';
    if (mime && MEDIA_MIME_RE.test(mime) && mime !== 'video/iso.segment') {
      return true;
    }
    if (
      (mime === 'application/octet-stream' || mime === 'binary/octet-stream') &&
      contentRange &&
      /\/(\d+)$/.test(contentRange)
    ) {
      return true;
    }
    if (
      (mime === 'application/octet-stream' || mime === 'binary/octet-stream') &&
      contentLength !== undefined &&
      contentLength >= 1024 * 1024 &&
      /\/(?:video|media|stream|vod|play|mp4|webm)/i.test(url)
    ) {
      return true;
    }
    return false;
  }

  function isExtM3uText(text: string): boolean {
    if (!text) return false;
    return text.replace(/^\uFEFF/, '').trimStart().startsWith('#EXTM3U');
  }

  function postHlsManifest(url: string, text: string): void {
    if (!isExtM3uText(text)) return;
    const dedupKey = `${url}|${text.length}`;
    if (emittedManifests.has(dedupKey)) return;
    if (emittedManifests.size > 200) {
      emittedManifests.clear();
    }
    emittedManifests.add(dedupKey);

    const event: DdmHlsManifestEvent = {
      __ddm_hls_manifest: true,
      url,
      text,
      pageTitle: document.title || undefined,
    };

    pendingEvents.push(event);
    if (pendingEvents.length > MAX_PENDING) {
      pendingEvents.shift();
    }

    try {
      window.postMessage(event, '*');
    } catch {
      // Ignore postMessage failure
    }
  }

  function postSubtitle(event: DdmSubtitleEvent): void {
    const contentLen = event.content ? event.content.length : 0;
    const dedupKey = `${event.url}|${contentLen}`;
    if (emittedSubtitles.has(dedupKey)) return;
    if (emittedSubtitles.size > 200) {
      emittedSubtitles.clear();
    }
    emittedSubtitles.add(dedupKey);

    pendingEvents.push(event);
    if (pendingEvents.length > MAX_PENDING) {
      pendingEvents.shift();
    }

    try {
      window.postMessage(event, '*');
    } catch {
      // Ignore postMessage failure
    }
  }

  function shouldInspectTextResponse(
    url: string,
    contentType?: string | null,
    contentLength?: number
  ): boolean {
    if (isSubtitleRequest(url, contentType)) {
      return (
        contentLength === undefined ||
        !Number.isFinite(contentLength) ||
        contentLength <= MAX_SUBTITLE_BYTES
      );
    }
    if (shouldInspectPlaylistResponse(url, contentType, contentLength)) {
      return true;
    }
    if (
      contentLength !== undefined &&
      Number.isFinite(contentLength) &&
      contentLength > MAX_SUBTITLE_BYTES
    ) {
      return false;
    }
    const mime = (contentType ?? '').split(';')[0]?.trim().toLowerCase() ?? '';
    if (
      mime.startsWith('video/') ||
      mime.startsWith('audio/') ||
      mime.startsWith('image/') ||
      mime.startsWith('font/') ||
      mime === 'text/html' ||
      mime === 'text/css' ||
      mime === 'application/javascript' ||
      mime === 'text/javascript' ||
      mime === 'application/json' ||
      mime === 'application/xml' ||
      mime === 'text/xml' ||
      mime === 'application/wasm' ||
      mime === 'application/pdf' ||
      mime === 'application/zip'
    ) {
      return false;
    }
    if (SEGMENT_URL_RE.test(url) || NON_TEXT_INSPECT_EXT_RE.test(url)) {
      return false;
    }
    return !mime || PLAYLIST_INSPECT_MIME_RE.test(mime);
  }

  function handleInspectedText(
    url: string,
    text: string,
    contentType?: string | null
  ): void {
    if (text.length <= MAX_PLAYLIST_INSPECT_BYTES && isExtM3uText(text)) {
      postHlsManifest(url, text);
      return;
    }
    if (
      text.length <= MAX_SUBTITLE_BYTES &&
      (isSubtitleRequest(url, contentType) || isWebVttText(text))
    ) {
      postSubtitle({
        __ddm_subtitle_detected: true,
        url,
        content: text,
        format: classifySubtitleFormat(url, contentType, text),
      });
    }
  }

  async function inspectFetchPlaylistResponse(
    response: Response,
    url: string,
    contentType?: string | null
  ): Promise<void> {
    try {
      if (response.type === 'opaque') return;
      const isExplicitSub = isSubtitleRequest(url, contentType);
      const cloned = response.clone();
      const reader = cloned.body?.getReader?.();
      if (!reader) {
        const text = await cloned.text();
        handleInspectedText(url, text, contentType);
        return;
      }

      const decoder = new TextDecoder('utf-8');
      let totalBytes = 0;
      let text = '';
      let verifiedKind: 'hls' | 'sub' | null = isExplicitSub ? 'sub' : null;

      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        if (value) {
          totalBytes += value.byteLength;
          const byteCap = verifiedKind === 'hls' ? MAX_PLAYLIST_INSPECT_BYTES : MAX_SUBTITLE_BYTES;
          if (totalBytes > byteCap) {
            void reader.cancel().catch(() => {});
            return;
          }
          text += decoder.decode(value, { stream: true });
          if (!verifiedKind) {
            const trimmed = text.replace(/^\uFEFF/, '').trimStart();
            if (trimmed.length >= 7) {
              if (trimmed.startsWith('#EXTM3U')) {
                verifiedKind = 'hls';
                if (totalBytes > MAX_PLAYLIST_INSPECT_BYTES) {
                  void reader.cancel().catch(() => {});
                  return;
                }
              } else if (isWebVttText(trimmed)) {
                verifiedKind = 'sub';
              } else {
                void reader.cancel().catch(() => {});
                return;
              }
            }
          }
        }
      }

      text += decoder.decode();
      handleInspectedText(url, text, contentType);
    } catch {
      // Ignore inspection errors
    }
  }

  function inspectXhrPlaylistResponse(
    xhr: XMLHttpRequest,
    url: string,
    contentType?: string | null
  ): void {
    try {
      if (xhr.readyState !== 4) return;
      if (xhr.responseType === '' || xhr.responseType === 'text') {
        const text = xhr.responseText;
        if (typeof text === 'string' && text.length <= MAX_SUBTITLE_BYTES) {
          handleInspectedText(url, text, contentType);
        }
      } else if (
        xhr.responseType === 'arraybuffer' &&
        xhr.response instanceof ArrayBuffer &&
        xhr.response.byteLength > 5 &&
        xhr.response.byteLength <= MAX_SUBTITLE_BYTES
      ) {
        const text = new TextDecoder('utf-8').decode(xhr.response);
        handleInspectedText(url, text, contentType);
      }
    } catch {
      // Ignore XHR inspection errors
    }
  }

  function shouldInspectPlaylistResponse(
    url: string,
    contentType?: string | null,
    contentLength?: number
  ): boolean {
    if (SEGMENT_URL_RE.test(url)) return false;
    if (
      contentLength !== undefined &&
      Number.isFinite(contentLength) &&
      contentLength > MAX_PLAYLIST_INSPECT_BYTES
    ) {
      return false;
    }

    const mime = (contentType ?? '').split(';')[0]?.trim().toLowerCase() ?? '';
    const hasUrlHint = PLAYLIST_INSPECT_URL_RE.test(url);

    if (
      (mime.startsWith('video/') || mime.startsWith('audio/') || mime.startsWith('image/')) &&
      !hasUrlHint
    ) {
      return false;
    }

    if (hasUrlHint) {
      return true;
    }

    if (mime && PLAYLIST_INSPECT_MIME_RE.test(mime)) {
      if (mime.includes('octet-stream')) {
        return contentLength === undefined || contentLength < MAX_PLAYLIST_INSPECT_BYTES;
      }
      return true;
    }

    return false;
  }

  function extractMediaUrlsFromConfigText(text: string): void {
    if (!text || text.length > 512_000) return;
    const matches = text.match(
      /https?:\\?\/\\?\/[^"'\s<>]+?\.(?:m3u8|mpd|mp4|webm)(?:\?[^"'\s<>]*)?/gi
    );
    if (!matches) return;
    const seen = new Set<string>();
    for (const raw of matches) {
      if (seen.size >= 15) break;
      const unescaped = raw.replace(/\\\//g, '/').replace(/\\u0026/gi, '&');
      const resolved = resolveAbsoluteUrl(unescaped);
      if (!resolved || seen.has(resolved)) continue;
      seen.add(resolved);
      postMedia({
        __ddm_media: true,
        url: resolved,
        source: 'config',
      });
    }
  }

  // Allow isolated content script to flush early document_start detections
  window.addEventListener('message', (ev) => {
    if (ev.source !== window || !ev.data || typeof ev.data !== 'object') return;
    if ((ev.data as { __ddm_flush?: boolean }).__ddm_flush === true) {
      for (const item of pendingEvents) {
        try {
          window.postMessage(item, '*');
        } catch {
          // Ignore
        }
      }
    }
  });

  if (isYouTubeHost) {
    const notifyYtNav = () => {
      try {
        window.postMessage({ __ddm_yt_nav: true, url: window.location.href }, '*');
      } catch {
        // Ignore
      }
    };
    const origPushState = history.pushState;
    if (typeof origPushState === 'function') {
      history.pushState = function ddmPushState(...args) {
        const res = origPushState.apply(this, args);
        notifyYtNav();
        return res;
      };
    }
    const origReplaceState = history.replaceState;
    if (typeof origReplaceState === 'function') {
      history.replaceState = function ddmReplaceState(...args) {
        const res = origReplaceState.apply(this, args);
        notifyYtNav();
        return res;
      };
    }
    window.addEventListener('yt-navigate-finish', notifyYtNav);
    window.addEventListener('yt-page-data-updated', notifyYtNav);
  }

  // 1. Hook window.fetch
  const originalFetch = window.fetch;
  if (typeof originalFetch === 'function') {
    window.fetch = function ddmFetch(
      this: unknown,
      input: RequestInfo | URL,
      init?: RequestInit
    ): Promise<Response> {
      let reqUrl = '';
      try {
        if (typeof input === 'string') {
          reqUrl = input;
        } else if (input instanceof URL) {
          reqUrl = input.toString();
        } else if (input && typeof input === 'object' && 'url' in input) {
          reqUrl = String((input as Request).url ?? '');
        }
        const resolved = resolveAbsoluteUrl(reqUrl);
        if (resolved && MEDIA_URL_RE.test(resolved)) {
          postMedia({
            __ddm_media: true,
            url: resolved,
            source: 'fetch',
          });
        } else if (resolved && isSubtitleRequest(resolved)) {
          postSubtitle({
            __ddm_subtitle_detected: true,
            url: resolved,
            format: classifySubtitleFormat(resolved),
          });
        }
      } catch {
        // Never interfere with fetch
      }

      const promise = originalFetch.call(this, input, init);

      try {
        if (promise && typeof promise.then === 'function') {
          promise.then(
            (response) => {
              try {
                if (!response || !response.headers) return;
                const finalUrl = resolveAbsoluteUrl(response.url || reqUrl);
                if (!finalUrl) return;
                const contentType = response.headers.get('content-type');
                const contentRange = response.headers.get('content-range');
                const rawLen = response.headers.get('content-length');
                const contentLength = rawLen ? Number.parseInt(rawLen, 10) : undefined;

                if (shouldEmitByUrlOrHeaders(finalUrl, contentType, contentRange, contentLength)) {
                  postMedia({
                    __ddm_media: true,
                    url: finalUrl,
                    contentType: contentType ?? undefined,
                    contentLength:
                      contentLength && Number.isFinite(contentLength) ? contentLength : undefined,
                    contentRange: contentRange ?? undefined,
                    source: 'fetch',
                  });
                }

                if (isSubtitleRequest(finalUrl, contentType)) {
                  postSubtitle({
                    __ddm_subtitle_detected: true,
                    url: finalUrl,
                    format: classifySubtitleFormat(finalUrl, contentType),
                  });
                }

                if (shouldInspectTextResponse(finalUrl, contentType, contentLength)) {
                  void inspectFetchPlaylistResponse(response, finalUrl, contentType);
                } else if (
                  PLAYER_CONFIG_URL_RE.test(finalUrl) &&
                  contentType &&
                  contentType.toLowerCase().includes('json')
                ) {
                  response
                    .clone()
                    .text()
                    .then(extractMediaUrlsFromConfigText)
                    .catch(() => {});
                }
              } catch {
                // Ignore inspection errors
              }
            },
            () => {
              // Ignore caller rejection here
            }
          );
        }
      } catch {
        // Never alter returned promise
      }

      return promise;
    };
  }

  // 2. Hook XMLHttpRequest.prototype.open & send
  const xhrMeta = new WeakMap<XMLHttpRequest, { url: string; hooked: boolean }>();
  const originalXhrOpen = XMLHttpRequest.prototype.open;
  const originalXhrSend = XMLHttpRequest.prototype.send;

  if (typeof originalXhrOpen === 'function' && typeof originalXhrSend === 'function') {
    XMLHttpRequest.prototype.open = function ddmXhrOpen(
      this: XMLHttpRequest,
      method: string,
      url: string | URL,
      async?: boolean,
      username?: string | null,
      password?: string | null
    ): void {
      try {
        const rawUrl = typeof url === 'string' ? url : String(url ?? '');
        const resolved = resolveAbsoluteUrl(rawUrl);
        if (resolved) {
          xhrMeta.set(this, { url: resolved, hooked: false });
          if (MEDIA_URL_RE.test(resolved)) {
            postMedia({
              __ddm_media: true,
              url: resolved,
              source: 'xhr',
            });
          } else if (isSubtitleRequest(resolved)) {
            postSubtitle({
              __ddm_subtitle_detected: true,
              url: resolved,
              format: classifySubtitleFormat(resolved),
            });
          }
        }
      } catch {
        // Never break XHR open
      }

      return originalXhrOpen.apply(
        this,
        arguments as unknown as [string, string | URL, boolean, string?, string?]
      );
    };

    XMLHttpRequest.prototype.send = function ddmXhrSend(
      this: XMLHttpRequest,
      body?: Document | XMLHttpRequestBodyInit | null
    ): void {
      try {
        const meta = xhrMeta.get(this);
        if (meta && !meta.hooked) {
          meta.hooked = true;
          this.addEventListener('readystatechange', () => {
            try {
              if (this.readyState < 2) return;
              const finalUrl = resolveAbsoluteUrl(this.responseURL || meta.url);
              if (!finalUrl) return;
              const contentType = this.getResponseHeader('content-type');
              const contentRange = this.getResponseHeader('content-range');
              const rawLen = this.getResponseHeader('content-length');
              const contentLength = rawLen ? Number.parseInt(rawLen, 10) : undefined;

              if (shouldEmitByUrlOrHeaders(finalUrl, contentType, contentRange, contentLength)) {
                postMedia({
                  __ddm_media: true,
                  url: finalUrl,
                  contentType: contentType ?? undefined,
                  contentLength:
                    contentLength && Number.isFinite(contentLength) ? contentLength : undefined,
                  contentRange: contentRange ?? undefined,
                  source: 'xhr',
                });
              }

              if (isSubtitleRequest(finalUrl, contentType)) {
                postSubtitle({
                  __ddm_subtitle_detected: true,
                  url: finalUrl,
                  format: classifySubtitleFormat(finalUrl, contentType),
                });
              }

              if (
                this.readyState === 4 &&
                shouldInspectTextResponse(finalUrl, contentType, contentLength)
              ) {
                inspectXhrPlaylistResponse(this, finalUrl, contentType);
              } else if (
                this.readyState === 4 &&
                PLAYER_CONFIG_URL_RE.test(finalUrl) &&
                contentType &&
                contentType.toLowerCase().includes('json') &&
                typeof this.responseText === 'string'
              ) {
                extractMediaUrlsFromConfigText(this.responseText);
              }
            } catch {
              // Ignore header inspection errors
            }
          });
        }
      } catch {
        // Never break XHR send
      }

      return originalXhrSend.call(this, body);
    };
  }
})();
