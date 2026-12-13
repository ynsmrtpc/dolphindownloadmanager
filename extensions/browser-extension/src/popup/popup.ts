import { formatBytes, formatDuration, formatSpeed } from '../shared/filters';
import {
  BridgeResponse,
  BypassKey,
  DEFAULT_INTERCEPTED_EXTENSIONS,
  DEFAULT_SETTINGS,
  DdmStatusSnapshot,
  DetectedMedia,
  ExtRuntimeMessage,
  ExtensionSettings,
} from '../shared/types';

function sendMessage<T>(msg: ExtRuntimeMessage): Promise<T | undefined> {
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

function parseListInput(raw: string): string[] {
  return raw
    .split(/[\s,;]+/)
    .map((item) => item.trim().replace(/^\./, ''))
    .filter(Boolean);
}

document.addEventListener('DOMContentLoaded', () => {
  const statusPill = document.getElementById('status-pill') as HTMLDivElement;
  const statusText = document.getElementById('status-text') as HTMLSpanElement;
  const statActive = document.getElementById('stat-active') as HTMLSpanElement;
  const statSpeed = document.getElementById('stat-speed') as HTMLSpanElement;
  const refreshStatusBtn = document.getElementById('refresh-status-btn') as HTMLButtonElement;

  const toggleEnabled = document.getElementById('toggle-enabled') as HTMLInputElement;
  const bypassKbd = document.getElementById('bypass-kbd') as HTMLElement;
  const inputBypassKey = document.getElementById('input-bypass-key') as HTMLSelectElement;
  const inputMinSize = document.getElementById('input-min-size') as HTMLInputElement;
  const toggleVideoPanel = document.getElementById('toggle-video-panel') as HTMLInputElement;
  const inputExtensions = document.getElementById('input-extensions') as HTMLTextAreaElement;
  const resetExtBtn = document.getElementById('reset-ext-btn') as HTMLButtonElement;
  const inputExcludedDomains = document.getElementById(
    'input-excluded-domains'
  ) as HTMLTextAreaElement;
  const saveIndicator = document.getElementById('save-indicator') as HTMLSpanElement;

  const mediaCountBadge = document.getElementById('media-count-badge') as HTMLSpanElement;
  const mediaListEl = document.getElementById('media-list') as HTMLDivElement;

  let saveFadeTimer: ReturnType<typeof setTimeout> | undefined;

  function showSaved(): void {
    saveIndicator.textContent = 'Saved';
    if (saveFadeTimer) clearTimeout(saveFadeTimer);
    saveFadeTimer = setTimeout(() => {
      saveIndicator.textContent = '';
    }, 1400);
  }

  async function savePatch(patch: Partial<ExtensionSettings>): Promise<void> {
    const res = await sendMessage<{ settings?: ExtensionSettings }>({
      type: 'update_settings',
      patch,
    });
    if (res?.settings) {
      bypassKbd.textContent = res.settings.bypassKey;
      showSaved();
    }
  }

  function applySettingsToForm(s: ExtensionSettings): void {
    toggleEnabled.checked = s.enabled;
    inputBypassKey.value = s.bypassKey;
    bypassKbd.textContent = s.bypassKey;
    inputMinSize.value = String(s.minFileSizeKb);
    toggleVideoPanel.checked = s.showVideoPanel;
    inputExtensions.value = s.interceptExtensions.join(', ');
    inputExcludedDomains.value = s.excludedDomains.join(', ');
  }

  async function refreshBridgeStatus(): Promise<void> {
    statusPill.className = 'status-pill status-checking';
    statusText.textContent = 'Checking...';

    const res = await sendMessage<BridgeResponse<DdmStatusSnapshot>>({
      type: 'get_bridge_status',
    });

    if (!res || !res.ok) {
      statusPill.className = 'status-pill status-disconnected';
      statusText.textContent = 'Disconnected';
      statActive.textContent = '0';
      statSpeed.textContent = '0 B/s';
      return;
    }

    if (res.transport === 'native') {
      statusPill.className = 'status-pill status-native';
      statusText.textContent = 'Native Host';
    } else {
      statusPill.className = 'status-pill status-http';
      statusText.textContent = 'HTTP Bridge';
    }

    statActive.textContent = String(res.data?.activeDownloads ?? 0);
    statSpeed.textContent = formatSpeed(res.data?.totalSpeedBps ?? 0);
  }

  function renderMediaList(items: DetectedMedia[]): void {
    mediaCountBadge.textContent = String(items.length);
    mediaListEl.innerHTML = '';

    if (items.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'empty-state';
      empty.textContent = 'No media streams detected on this tab.';
      mediaListEl.appendChild(empty);
      return;
    }

    for (const item of items) {
      const row = document.createElement('div');
      row.className = 'media-item';

      const info = document.createElement('div');
      info.className = 'media-info';

      const top = document.createElement('div');
      top.className = 'media-top';

      const badge = document.createElement('span');
      badge.className = `format-badge fmt-${item.format.toLowerCase()}`;
      badge.textContent = item.resolution || item.format;

      top.append(badge);

      if (item.subtitles && item.subtitles.length > 0) {
        const subPill = document.createElement('span');
        subPill.className = 'sub-pill';
        subPill.textContent = `CC · Altyazı (${item.subtitles.length})`;
        const subDetails = item.subtitles
          .map((s) => s.label || s.language || s.format?.toUpperCase() || 'Subtitle')
          .join(', ');
        subPill.title = `Captured subtitles (${item.subtitles.length}): ${subDetails}`;
        top.append(subPill);
      }

      const name = document.createElement('span');
      name.className = 'media-name';
      name.textContent = item.displayLabel || item.filename;
      name.title = item.url;

      top.append(name);

      const meta = document.createElement('div');
      meta.className = 'media-meta';
      const metaParts: string[] = [];
      if (item.mediaType === 'ytdlp') {
        metaParts.push(item.filename);
      } else if (item.quality) {
        metaParts.push(item.quality);
      }
      const durationStr = formatDuration(item.durationSeconds);
      if (durationStr) metaParts.push(durationStr);
      if (item.sizeBytes !== undefined && item.sizeBytes > 0) {
        const sizeStr = formatBytes(item.sizeBytes);
        metaParts.push(item.isEstimatedSize ? `~${sizeStr}` : sizeStr);
      } else if (!durationStr && item.mediaType !== 'ytdlp') {
        metaParts.push('Stream');
      }
      meta.textContent = metaParts.join(' • ');

      info.append(top, meta);

      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'dl-btn';
      btn.textContent = 'Download';
      btn.addEventListener('click', async () => {
        btn.disabled = true;
        btn.textContent = '...';
        const res = await sendMessage<{ ok?: boolean }>({
          type: 'download_media',
          media: item,
        });
        btn.textContent = res?.ok ? 'Sent ✓' : 'Offline';
        setTimeout(() => {
          btn.disabled = false;
          btn.textContent = 'Download';
        }, 1600);
      });

      row.append(info, btn);
      mediaListEl.appendChild(row);
    }
  }

  async function loadTabMedia(): Promise<void> {
    const res = await sendMessage<{ media?: DetectedMedia[] }>({
      type: 'get_tab_media',
    });
    renderMediaList(res?.media ?? []);
  }

  // Wire listeners
  toggleEnabled.addEventListener('change', () => {
    void savePatch({ enabled: toggleEnabled.checked });
  });

  toggleVideoPanel.addEventListener('change', () => {
    void savePatch({ showVideoPanel: toggleVideoPanel.checked });
  });

  inputBypassKey.addEventListener('change', () => {
    void savePatch({ bypassKey: inputBypassKey.value as BypassKey });
  });

  inputMinSize.addEventListener('change', () => {
    const val = Math.max(0, Number.parseInt(inputMinSize.value, 10) || 0);
    inputMinSize.value = String(val);
    void savePatch({ minFileSizeKb: val });
  });

  inputExtensions.addEventListener('change', () => {
    const exts = parseListInput(inputExtensions.value);
    void savePatch({ interceptExtensions: exts });
  });

  inputExcludedDomains.addEventListener('change', () => {
    const domains = parseListInput(inputExcludedDomains.value);
    void savePatch({ excludedDomains: domains });
  });

  resetExtBtn.addEventListener('click', () => {
    const defaults = [...DEFAULT_INTERCEPTED_EXTENSIONS];
    inputExtensions.value = defaults.join(', ');
    void savePatch({ interceptExtensions: defaults });
  });

  refreshStatusBtn.addEventListener('click', () => {
    void refreshBridgeStatus();
    void loadTabMedia();
  });

  // Initial load
  void sendMessage<{ settings?: ExtensionSettings }>({ type: 'get_settings' }).then((res) => {
    applySettingsToForm(res?.settings ?? DEFAULT_SETTINGS);
  });
  void refreshBridgeStatus();
  void loadTabMedia();
});
