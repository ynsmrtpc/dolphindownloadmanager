import { mergeSubtitleTracks } from './subtitles';
import {
  BridgeResponse,
  DdmStatusSnapshot,
  DownloadPayload,
  NativeMessageRequest,
} from './types';

export const NATIVE_HOST_ID = 'com.dolphin.downloadmanager';
export const DEFAULT_HTTP_BRIDGE_PORT = 17420;
const NATIVE_TIMEOUT_MS = 2500;
const HTTP_TIMEOUT_MS = 3500;

interface RawBridgeJson {
  ok?: boolean;
  status?: string;
  error?: string;
  version?: string;
  active_downloads?: number;
  activeDownloads?: number;
  active_count?: number;
  total_speed_bps?: number;
  totalSpeedBps?: number;
  speed_bps?: number;
  [key: string]: unknown;
}

function sendNativeOnce(message: NativeMessageRequest): Promise<unknown> {
  return new Promise((resolve, reject) => {
    if (typeof chrome === 'undefined' || !chrome.runtime?.sendNativeMessage) {
      reject(new Error('Native messaging API unavailable'));
      return;
    }

    let settled = false;
    const timer = setTimeout(() => {
      if (!settled) {
        settled = true;
        reject(new Error('Native messaging request timed out'));
      }
    }, NATIVE_TIMEOUT_MS);

    const finish = (err: Error | null, resp?: unknown) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (err) reject(err);
      else resolve(resp);
    };

    try {
      const maybePromise = chrome.runtime.sendNativeMessage(NATIVE_HOST_ID, message, (resp) => {
        if (chrome.runtime.lastError) {
          finish(new Error(chrome.runtime.lastError.message || 'Native host error'));
          return;
        }
        finish(null, resp);
      });

      if (maybePromise && typeof (maybePromise as Promise<unknown>).then === 'function') {
        (maybePromise as Promise<unknown>).then(
          (resp) => finish(null, resp),
          (err: unknown) =>
            finish(err instanceof Error ? err : new Error(String(err || 'Native host error')))
        );
      }
    } catch (err) {
      finish(err instanceof Error ? err : new Error(String(err)));
    }
  });
}

async function fetchHttpBridge(
  port: number,
  path: string,
  init?: RequestInit
): Promise<RawBridgeJson> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), HTTP_TIMEOUT_MS);

  try {
    const headers: Record<string, string> = {
      ...(init?.headers as Record<string, string> | undefined),
    };
    if (init?.body !== undefined && !headers['Content-Type']) {
      headers['Content-Type'] = 'application/json';
    }

    const response = await fetch(`http://127.0.0.1:${port}${path}`, {
      ...init,
      signal: controller.signal,
      headers,
    });

    if (!response.ok) {
      throw new Error(`HTTP ${response.status} from local bridge`);
    }

    const text = await response.text();
    if (!text) {
      return { ok: true };
    }
    return JSON.parse(text) as RawBridgeJson;
  } finally {
    clearTimeout(timer);
  }
}

function isBridgePayloadOk(raw: unknown): { ok: boolean; error?: string; json?: RawBridgeJson } {
  if (!raw || typeof raw !== 'object') {
    return { ok: false, error: 'Empty bridge response' };
  }
  const json = raw as RawBridgeJson;
  if (json.ok === false || json.status === 'error') {
    return { ok: false, error: json.error || 'Bridge returned error', json };
  }
  return { ok: true, json };
}

function parseStatusSnapshot(json?: RawBridgeJson): DdmStatusSnapshot {
  return {
    version: typeof json?.version === 'string' ? json.version : undefined,
    activeDownloads: Number(
      json?.active_downloads ?? json?.activeDownloads ?? json?.active_count ?? 0
    ),
    totalSpeedBps: Number(
      json?.total_speed_bps ?? json?.totalSpeedBps ?? json?.speed_bps ?? 0
    ),
  };
}

function normalizeDownloadPayload(payload: DownloadPayload): DownloadPayload {
  const mediaType = payload.media_type;
  let filename = payload.filename;
  if (
    filename &&
    (mediaType === 'hls' || mediaType === 'dash') &&
    /\.(?:txt|m3u8|m3u|mpd)$/i.test(filename)
  ) {
    filename = filename.replace(/\.(?:txt|m3u8|m3u|mpd)$/i, '.mp4');
  }
  const subtitles =
    payload.subtitles && payload.subtitles.length > 0
      ? mergeSubtitleTracks([], payload.subtitles)
      : undefined;
  return {
    ...payload,
    filename,
    audio_url: payload.audio_url?.trim() || undefined,
    media_type: mediaType,
    playlist_text: payload.playlist_text?.trim() ? payload.playlist_text : undefined,
    audio_playlist_text: payload.audio_playlist_text?.trim()
      ? payload.audio_playlist_text
      : undefined,
    subtitles: subtitles && subtitles.length > 0 ? subtitles : undefined,
  };
}

export class DolphinBridge {
  constructor(private httpPort: number = DEFAULT_HTTP_BRIDGE_PORT) {}

  setHttpPort(port: number): void {
    if (Number.isFinite(port) && port > 0 && port <= 65535) {
      this.httpPort = port;
    }
  }

  private async request<T>(
    nativeMessage: NativeMessageRequest,
    httpPath: string,
    httpInit: RequestInit,
    transform: (json?: RawBridgeJson) => T
  ): Promise<BridgeResponse<T>> {
    let nativeErr = '';
    try {
      const rawNative = await sendNativeOnce(nativeMessage);
      const parsed = isBridgePayloadOk(rawNative);
      if (parsed.ok) {
        return {
          ok: true,
          transport: 'native',
          data: transform(parsed.json),
        };
      }
      nativeErr = parsed.error || 'Native host rejected request';
    } catch (err) {
      nativeErr = err instanceof Error ? err.message : String(err);
    }

    try {
      const rawHttp = await fetchHttpBridge(this.httpPort, httpPath, httpInit);
      const parsed = isBridgePayloadOk(rawHttp);
      if (parsed.ok) {
        return {
          ok: true,
          transport: 'http',
          data: transform(parsed.json),
        };
      }
      return {
        ok: false,
        transport: 'none',
        error: parsed.error || nativeErr || 'HTTP bridge rejected request',
      };
    } catch (err) {
      const httpErr = err instanceof Error ? err.message : String(err);
      return {
        ok: false,
        transport: 'none',
        error: `Native: ${nativeErr}; HTTP: ${httpErr}`,
      };
    }
  }

  async ping(): Promise<BridgeResponse<{ version?: string }>> {
    return this.request(
      { type: 'ping' },
      '/api/v1/ping',
      { method: 'GET' },
      (json) => ({ version: typeof json?.version === 'string' ? json.version : undefined })
    );
  }

  async getStatus(): Promise<BridgeResponse<DdmStatusSnapshot>> {
    const statusRes = await this.request(
      { type: 'get_status' },
      '/api/v1/status',
      { method: 'GET' },
      parseStatusSnapshot
    );
    if (statusRes.ok) {
      return statusRes;
    }
    const pingRes = await this.ping();
    if (pingRes.ok) {
      return {
        ok: true,
        transport: pingRes.transport,
        data: {
          version: pingRes.data?.version,
          activeDownloads: 0,
          totalSpeedBps: 0,
        },
      };
    }
    return statusRes;
  }

  async addDownload(payload: DownloadPayload): Promise<BridgeResponse<RawBridgeJson | undefined>> {
    const normalized = normalizeDownloadPayload(payload);
    return this.request(
      { type: 'add_download', payload: normalized },
      '/api/v1/download',
      {
        method: 'POST',
        body: JSON.stringify(normalized),
      },
      (json) => json
    );
  }

  async addBatch(items: DownloadPayload[]): Promise<BridgeResponse<RawBridgeJson | undefined>> {
    const normalized = items.map(normalizeDownloadPayload);
    return this.request(
      { type: 'add_batch', payload: { items: normalized } },
      '/api/v1/batch',
      {
        method: 'POST',
        body: JSON.stringify({ items: normalized }),
      },
      (json) => json
    );
  }
}
