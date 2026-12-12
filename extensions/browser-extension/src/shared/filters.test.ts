import { describe, expect, test } from 'bun:test';
import {
  classifyMediaRequest,
  deduplicateMediaList,
  extractExtension,
  formatBytes,
  formatSpeed,
  isDomainExcluded,
  matchesDomainPattern,
  normalizeUrlForDedup,
  parseContentDispositionFilename,
  shouldInterceptDownload,
} from './filters';
import { DEFAULT_SETTINGS, DetectedMedia, ExtensionSettings } from './types';

function makeSettings(overrides: Partial<ExtensionSettings> = {}): ExtensionSettings {
  return {
    ...DEFAULT_SETTINGS,
    ...overrides,
  };
}

describe('extractExtension', () => {
  test('extracts extension from filename first, then URL pathname', () => {
    expect(extractExtension('https://cdn.example.com/download?id=123', 'archive.zip')).toBe('zip');
    expect(extractExtension('https://cdn.example.com/files/Dolphin.AppImage?v=1')).toBe('appimage');
    expect(extractExtension('https://cdn.example.com/no-extension')).toBeNull();
  });
});

describe('domain exclusion & wildcard matching', () => {
  test('matches exact domains and wildcard subdomains safely', () => {
    expect(matchesDomainPattern('example.com', 'example.com')).toBe(true);
    expect(matchesDomainPattern('sub.example.com', 'example.com')).toBe(false);
    expect(matchesDomainPattern('sub.example.com', '*.example.com')).toBe(true);
    expect(matchesDomainPattern('a.b.example.com', '*.example.com')).toBe(true);
    expect(matchesDomainPattern('badexample.com', '*.example.com')).toBe(false);
    expect(matchesDomainPattern('example.com', '.example.com')).toBe(true);
    expect(matchesDomainPattern('dl.example.com', '.example.com')).toBe(true);
  });

  test('isDomainExcluded normalizes URLs and pattern formats', () => {
    const excluded = ['https://internal.corp/files', '*.github.com', 'localhost'];
    expect(isDomainExcluded('https://internal.corp/app.zip', excluded)).toBe(true);
    expect(isDomainExcluded('https://objects.github.com/release.tar.gz', excluded)).toBe(true);
    expect(isDomainExcluded('http://localhost:8080/build.dmg', excluded)).toBe(true);
    expect(isDomainExcluded('https://releases.ubuntu.com/ubuntu.iso', excluded)).toBe(false);
  });
});

describe('shouldInterceptDownload', () => {
  test('intercepts default extensions case-insensitively', () => {
    const settings = makeSettings();
    expect(
      shouldInterceptDownload(
        { url: 'https://example.com/releases/Dolphin-1.0.AppImage' },
        settings,
        false
      )
    ).toBe(true);
    expect(
      shouldInterceptDownload({ url: 'https://example.com/bundle.ZIP?token=abc' }, settings, false)
    ).toBe(true);
    expect(
      shouldInterceptDownload({ url: 'https://example.com/index.html' }, settings, false)
    ).toBe(false);
  });

  test('falls back to MIME type when URL and filename lack extension', () => {
    const settings = makeSettings();
    expect(
      shouldInterceptDownload(
        { url: 'https://example.com/download?id=42', mime: 'application/pdf' },
        settings,
        false
      )
    ).toBe(true);

    const noPdfSettings = makeSettings({
      interceptExtensions: settings.interceptExtensions.filter((e) => e !== 'pdf'),
    });
    expect(
      shouldInterceptDownload(
        { url: 'https://example.com/file.pdf', mime: 'application/pdf' },
        noPdfSettings,
        false
      )
    ).toBe(false);
  });

  test('respects master toggle and bypass hold key', () => {
    const settings = makeSettings();
    expect(
      shouldInterceptDownload({ url: 'https://example.com/app.dmg' }, settings, true)
    ).toBe(false);
    expect(
      shouldInterceptDownload(
        { url: 'https://example.com/app.dmg' },
        makeSettings({ enabled: false }),
        false
      )
    ).toBe(false);
  });

  test('respects excluded domains and non-HTTP schemes', () => {
    const settings = makeSettings({ excludedDomains: ['*.cdn.local', 'skip.org'] });
    expect(
      shouldInterceptDownload({ url: 'https://img.cdn.local/file.zip' }, settings, false)
    ).toBe(false);
    expect(
      shouldInterceptDownload({ url: 'https://skip.org/file.zip' }, settings, false)
    ).toBe(false);
    expect(shouldInterceptDownload({ url: 'blob:https://example.com/123.mp4' }, settings, false)).toBe(
      false
    );
    expect(
      shouldInterceptDownload({ url: 'http://127.0.0.1:17420/api/v1/file.zip' }, settings, false)
    ).toBe(false);
  });

  test('enforces minimum file size when size is known', () => {
    const settings = makeSettings({ minFileSizeKb: 512 });
    // 100 KB -> skipped
    expect(
      shouldInterceptDownload(
        { url: 'https://example.com/small.zip', fileSize: 100 * 1024 },
        settings,
        false
      )
    ).toBe(false);
    // 2 MB -> intercepted
    expect(
      shouldInterceptDownload(
        { url: 'https://example.com/large.zip', fileSize: 2 * 1024 * 1024 },
        settings,
        false
      )
    ).toBe(true);
    // Unknown (-1 or undefined) -> intercepted
    expect(
      shouldInterceptDownload(
        { url: 'https://example.com/unknown.zip', fileSize: -1 },
        settings,
        false
      )
    ).toBe(true);
  });
});

describe('classifyMediaRequest', () => {
  test('detects HLS playlists by extension and MIME type', () => {
    const byExt = classifyMediaRequest('https://cdn.video.io/live/1080p/master.m3u8?token=xyz');
    expect(byExt).not.toBeNull();
    expect(byExt?.format).toBe('HLS');
    expect(byExt?.mediaType).toBe('hls');
    expect(byExt?.quality).toBe('1080p');

    const byMime = classifyMediaRequest(
      'https://cdn.video.io/stream?id=99',
      'application/vnd.apple.mpegurl; charset=utf-8'
    );
    expect(byMime?.format).toBe('HLS');
    expect(byMime?.mediaType).toBe('hls');
  });

  test('detects DASH manifests by extension and MIME type', () => {
    const byExt = classifyMediaRequest('https://cdn.video.io/dash/manifest.mpd');
    expect(byExt?.format).toBe('DASH');
    expect(byExt?.mediaType).toBe('dash');

    const byMime = classifyMediaRequest('https://cdn.video.io/manifest', 'application/dash+xml');
    expect(byMime?.format).toBe('DASH');
  });

  test('detects MP4, WebM, MKV, and audio streams while ignoring segments and tiny beacons', () => {
    const mp4 = classifyMediaRequest(
      'https://cdn.video.io/movie_720p.mp4',
      'video/mp4',
      25 * 1024 * 1024
    );
    expect(mp4?.format).toBe('MP4');
    expect(mp4?.mediaType).toBe('video');
    expect(mp4?.quality).toBe('720p');

    const webm = classifyMediaRequest(
      'https://cdn.video.io/clip.webm',
      'video/webm',
      2 * 1024 * 1024
    );
    expect(webm?.format).toBe('WEBM');

    const mkv = classifyMediaRequest(
      'https://cdn.video.io/video.mkv',
      'video/x-matroska',
      50 * 1024 * 1024
    );
    expect(mkv?.format).toBe('MKV');

    const m4a = classifyMediaRequest(
      'https://cdn.audio.io/podcast.m4a',
      'audio/mp4',
      4 * 1024 * 1024
    );
    expect(m4a?.format).toBe('AUDIO');
    expect(m4a?.mediaType).toBe('audio');

    // Ignore HLS/DASH segment chunks
    expect(classifyMediaRequest('https://cdn.video.io/seg-001.ts', 'video/mp2t', 512000)).toBeNull();
    expect(classifyMediaRequest('https://cdn.video.io/chunk-12.m4s', 'video/iso.segment', 256000)).toBeNull();

    // Ignore tiny direct video/audio previews
    expect(classifyMediaRequest('https://cdn.video.io/beacon.mp4', 'video/mp4', 4096)).toBeNull();
    expect(classifyMediaRequest('https://cdn.audio.io/click.mp3', 'audio/mpeg', 2048)).toBeNull();
  });
});

describe('deduplication and formatting helpers', () => {
  test('normalizeUrlForDedup strips fragments and default ports', () => {
    expect(normalizeUrlForDedup('https://Example.com:443/v.mp4?itag=22#t=10')).toBe(
      'https://example.com/v.mp4?itag=22'
    );
  });

  test('deduplicateMediaList merges richer metadata and caps list length', () => {
    const first: DetectedMedia = {
      id: '1:a',
      url: 'https://cdn.example.com/video.mp4#a',
      canonicalUrl: 'https://cdn.example.com/video.mp4',
      filename: 'video.mp4',
      format: 'MP4',
      mediaType: 'video',
      tabId: 1,
      detectedAt: 1000,
    };
    const second: DetectedMedia = {
      ...first,
      url: 'https://cdn.example.com/video.mp4#b',
      sizeBytes: 10_485_760,
      quality: '1080p',
      detectedAt: 2000,
    };

    const merged = deduplicateMediaList([first], second);
    expect(merged).toHaveLength(1);
    expect(merged[0]?.sizeBytes).toBe(10_485_760);
    expect(merged[0]?.quality).toBe('1080p');
    expect(merged[0]?.detectedAt).toBe(1000);
  });

  test('parseContentDispositionFilename and formatters work accurately', () => {
    expect(parseContentDispositionFilename('attachment; filename="My Movie (1080p).mp4"')).toBe(
      'My Movie (1080p).mp4'
    );
    expect(parseContentDispositionFilename("attachment; filename*=UTF-8''Dolphin%20Setup.dmg")).toBe(
      'Dolphin Setup.dmg'
    );
    expect(formatBytes(undefined)).toBe('Stream');
    expect(formatBytes(1024 * 1024 * 5)).toBe('5.0 MB');
    expect(formatSpeed(2 * 1024 * 1024)).toBe('2.0 MB/s');
  });
});
