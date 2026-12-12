import { formatBytes, isHttpUrl } from '../shared/filters';
import {
  BypassKey,
  DEFAULT_SETTINGS,
  DetectedMedia,
  ExtRuntimeMessage,
  ExtensionSettings,
  PageLinkItem,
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

  let settings: ExtensionSettings = { ...DEFAULT_SETTINGS };
  let detectedMedia: DetectedMedia[] = [];
  let isExpanded = false;
  let dismissedForUrl: string | null = null;
  let bypassHeld = false;

  let hostEl: HTMLDivElement | null = null;
  let shadowRoot: ShadowRoot | null = null;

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

  // --- Page Link Collection ---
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
    }

    * {
      box-sizing: border-box;
    }

    .ddm-pill {
      display: inline-flex;
      align-items: center;
      gap: 8px;
      background: linear-gradient(135deg, #0f172a 0%, #1e293b 100%);
      border: 1px solid rgba(56, 189, 248, 0.45);
      border-radius: 9999px;
      padding: 8px 10px 8px 12px;
      box-shadow: 0 10px 28px rgba(2, 6, 23, 0.45), 0 0 0 1px rgba(14, 165, 233, 0.15);
      cursor: pointer;
      user-select: none;
      transition: transform 0.16s ease, box-shadow 0.16s ease, border-color 0.16s ease;
    }

    .ddm-pill:hover {
      transform: translateY(-1px);
      border-color: rgba(56, 189, 248, 0.8);
      box-shadow: 0 14px 32px rgba(2, 132, 199, 0.32);
    }

    .ddm-logo {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 24px;
      height: 24px;
      border-radius: 9999px;
      background: linear-gradient(135deg, #0284c7, #06b6d4);
      color: #ffffff;
      flex-shrink: 0;
    }

    .ddm-pill-label {
      font-size: 13px;
      font-weight: 600;
      color: #f8fafc;
      letter-spacing: -0.01em;
      white-space: nowrap;
    }

    .ddm-count {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      min-width: 20px;
      height: 20px;
      padding: 0 6px;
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
      width: 22px;
      height: 22px;
      border: none;
      border-radius: 9999px;
      background: rgba(148, 163, 184, 0.14);
      color: #cbd5e1;
      font-size: 14px;
      line-height: 1;
      cursor: pointer;
      transition: background 0.14s ease, color 0.14s ease;
    }

    .ddm-icon-btn:hover {
      background: rgba(248, 113, 113, 0.24);
      color: #fecaca;
    }

    .ddm-card {
      width: 340px;
      max-width: calc(100vw - 32px);
      background: rgba(15, 23, 42, 0.96);
      backdrop-filter: blur(12px);
      border: 1px solid rgba(56, 189, 248, 0.35);
      border-radius: 14px;
      box-shadow: 0 18px 42px rgba(2, 6, 23, 0.6);
      overflow: hidden;
    }

    .ddm-card-header {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 10px 12px;
      background: linear-gradient(135deg, rgba(2, 132, 199, 0.22), rgba(6, 182, 212, 0.12));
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
      background: rgba(30, 41, 59, 0.75);
      border: 1px solid rgba(148, 163, 184, 0.12);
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
      padding: 6px 10px;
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

  function renderPanel(): void {
    if (
      !settings.showVideoPanel ||
      detectedMedia.length === 0 ||
      dismissedForUrl === window.location.href
    ) {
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
      pill.title = 'Click to view detected video/audio streams';

      const logo = document.createElement('span');
      logo.className = 'ddm-logo';
      logo.innerHTML = DOLPHIN_SVG;

      const label = document.createElement('span');
      label.className = 'ddm-pill-label';
      label.textContent = 'Download This Video';

      const count = document.createElement('span');
      count.className = 'ddm-count';
      count.textContent = String(detectedMedia.length);

      const dismissBtn = document.createElement('button');
      dismissBtn.type = 'button';
      dismissBtn.className = 'ddm-icon-btn';
      dismissBtn.textContent = '×';
      dismissBtn.title = 'Dismiss';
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
    collapseBtn.title = 'Collapse';
    collapseBtn.addEventListener('click', () => {
      isExpanded = false;
      renderPanel();
    });

    const dismissBtn = document.createElement('button');
    dismissBtn.type = 'button';
    dismissBtn.className = 'ddm-icon-btn';
    dismissBtn.textContent = '×';
    dismissBtn.title = 'Dismiss';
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
      badge.className = badgeClassForFormat(item.format);
      badge.textContent = item.format;

      const name = document.createElement('span');
      name.className = 'ddm-filename';
      name.textContent = item.filename;
      name.title = item.url;

      top.append(badge, name);

      const meta = document.createElement('div');
      meta.className = 'ddm-meta';
      const parts: string[] = [];
      if (item.quality) parts.push(item.quality);
      parts.push(formatBytes(item.sizeBytes));
      meta.textContent = parts.join(' • ');

      info.append(top, meta);

      const dlBtn = document.createElement('button');
      dlBtn.type = 'button';
      dlBtn.className = 'ddm-dl-btn';
      dlBtn.textContent = 'Download';
      dlBtn.addEventListener('click', async () => {
        dlBtn.disabled = true;
        dlBtn.textContent = 'Sending...';
        const res = await sendMessageSafe<{ ok?: boolean }>({
          type: 'download_media',
          media: item,
        });
        if (res?.ok) {
          dlBtn.textContent = 'Sent ✓';
        } else {
          dlBtn.textContent = 'Offline';
        }
        setTimeout(() => {
          dlBtn.disabled = false;
          dlBtn.textContent = 'Download';
        }, 1800);
      });

      row.append(info, dlBtn);
      list.appendChild(row);
    }

    card.append(header, list);
    root.appendChild(card);
  }

  // --- Runtime Messages & Storage Sync ---
  chrome.runtime.onMessage.addListener((rawMessage, _sender, sendResponse) => {
    const message = rawMessage as ExtRuntimeMessage | undefined;
    if (!message || typeof message !== 'object') return false;

    if (message.type === 'media_updated') {
      detectedMedia = message.media ?? [];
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
  void sendMessageSafe<{ settings?: ExtensionSettings; media?: DetectedMedia[] }>({
    type: 'get_content_init',
  }).then((initData) => {
    if (initData?.settings) {
      settings = initData.settings;
    }
    if (Array.isArray(initData?.media)) {
      detectedMedia = initData.media;
    }
    renderPanel();
  });
}
