import { describe, expect, test } from 'bun:test';
import {
  classifyMediaRequest,
  deduplicateMediaList,
  formatBytes,
  formatDuration,
  normalizeUrlForDedup,
} from './filters';
import {
  applyHlsMasterToMediaList,
  applyHlsMediaPlaylistToMediaList,
  buildCleanHlsFilename,
  createTabHlsState,
  deriveOriginFromReferer,
  estimateHlsSizeBytes,
  harvestHeadersForSuppressedMedia,
  isHlsManifestText,
  isMasterPlaylist,
  isUrlSuppressedByHlsMaster,
  parseHlsAttributes,
  parseHlsMaster,
  parseHlsMediaDuration,
  recordHarvestedHeaders,
  resolveFrameReferer,
  withDerivedOriginHeaders,
} from './hls_parser';
import { DetectedMedia } from './types';

const RAPIDRAME_MASTER_URL = 'https://cdn.rapidrame.example/hls/movie42/master.txt?token=abc';
const RAPIDRAME_MASTER_M3U8 = `#EXTM3U
#EXT-X-VERSION:4
#EXT-X-INDEPENDENT-SEGMENTS

#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio",NAME="Türkçe",LANGUAGE="tr",DEFAULT=YES,AUTOSELECT=YES,URI="sublist_aud1.txt"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio",NAME="English",LANGUAGE="en",DEFAULT=NO,AUTOSELECT=YES,URI="sublist_aud2.txt"

#EXT-X-STREAM-INF:BANDWIDTH=1800000,AVERAGE-BANDWIDTH=1500000,RESOLUTION=1280x720,CODECS="avc1.4d401f,mp4a.40.2",AUDIO="audio"
sublist_1.txt
#EXT-X-STREAM-INF:BANDWIDTH=3400000,AVERAGE-BANDWIDTH=2900000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2",AUDIO="audio"
sublist_2.txt
`;

function buildMediaPlaylist(segmentCount: number, segmentDuration: number, bitrateKbps?: number): string {
  const lines = ['#EXTM3U', '#EXT-X-VERSION:4', '#EXT-X-TARGETDURATION:7'];
  if (bitrateKbps) {
    lines.push(`#EXT-X-BITRATE:${bitrateKbps}`);
  }
  for (let i = 0; i < segmentCount; i++) {
    lines.push(`#EXTINF:${segmentDuration},`);
    lines.push(`seg_${i}.jpg`);
  }
  lines.push('#EXT-X-ENDLIST');
  return lines.join('\n');
}

describe('HLS manifest & attribute parsing', () => {
  test('isHlsManifestText handles BOM and whitespace, isMasterPlaylist detects stream-inf', () => {
    expect(isHlsManifestText('\uFEFF  #EXTM3U\n#EXTINF:6.0,\nseg0.ts')).toBe(true);
    expect(isHlsManifestText('{"not":"hls"}')).toBe(false);
    expect(isMasterPlaylist(RAPIDRAME_MASTER_M3U8)).toBe(true);
    expect(isMasterPlaylist('#EXTM3U\n#EXTINF:6.0,\nseg0.ts')).toBe(false);
  });

  test('parseHlsAttributes parses quoted commas, spaces, and unquoted tokens', () => {
    const attrs = parseHlsAttributes(
      'BANDWIDTH=3400000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2",AUDIO="audio-main",NAME="Türkçe (Dublaj)"'
    );
    expect(attrs.BANDWIDTH).toBe('3400000');
    expect(attrs.RESOLUTION).toBe('1920x1080');
    expect(attrs.CODECS).toBe('avc1.640028,mp4a.40.2');
    expect(attrs.AUDIO).toBe('audio-main');
    expect(attrs.NAME).toBe('Türkçe (Dublaj)');
  });
});

describe('parseHlsMaster with Rapidrame-style disguised .txt playlists', () => {
  test('pairs video variants with separate audio renditions, sorts highest first, and builds clean .mp4 filenames', () => {
    const parsed = parseHlsMaster(RAPIDRAME_MASTER_URL, RAPIDRAME_MASTER_M3U8, {
      pageTitle: 'Başkalarının Adına - Proxies izle | HDFilmCehennemi',
    });

    expect(parsed).not.toBeNull();
    expect(parsed!.audioRenditions).toHaveLength(2);
    expect(parsed!.variants).toHaveLength(2);
    expect(parsed!.entries).toHaveLength(4);

    // Highest resolution + default audio first
    const top = parsed!.entries[0]!;
    expect(top.url).toBe('https://cdn.rapidrame.example/hls/movie42/sublist_2.txt');
    expect(top.audioUrl).toBe('https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt');
    expect(top.mediaType).toBe('hls');
    expect(top.format).toBe('HLS');
    expect(top.resolutionLabel).toBe('1080p');
    expect(top.audioLabel).toBe('Türkçe');
    expect(top.quality).toBe('1080p MP4 · Türkçe');
    expect(top.bandwidth).toBe(2900000);
    expect(top.filename).toBe('Başkalarının Adına - Proxies izle HDFilmCehennemi (1080p - Türkçe).mp4');
    expect(top.filename.endsWith('.mp4')).toBe(true);
    expect(top.filename).not.toContain('.txt');
    expect(top.filename).not.toContain('.m3u8');

    const second = parsed!.entries[1]!;
    expect(second.url).toBe('https://cdn.rapidrame.example/hls/movie42/sublist_2.txt');
    expect(second.audioUrl).toBe('https://cdn.rapidrame.example/hls/movie42/sublist_aud2.txt');
    expect(second.quality).toBe('1080p MP4 · English');
    expect(second.filename).toBe('Başkalarının Adına - Proxies izle HDFilmCehennemi (1080p - English).mp4');

    const third = parsed!.entries[2]!;
    expect(third.resolutionLabel).toBe('720p');
    expect(third.audioLabel).toBe('Türkçe');
    expect(third.url).toBe('https://cdn.rapidrame.example/hls/movie42/sublist_1.txt');

    const fourth = parsed!.entries[3]!;
    expect(fourth.resolutionLabel).toBe('720p');
    expect(fourth.audioLabel).toBe('English');

    // Tracks all child playlists for suppression
    expect(parsed!.childPlaylistUrls).toContain('https://cdn.rapidrame.example/hls/movie42/sublist_1.txt');
    expect(parsed!.childPlaylistUrls).toContain('https://cdn.rapidrame.example/hls/movie42/sublist_2.txt');
    expect(parsed!.childPlaylistUrls).toContain('https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt');
    expect(parsed!.childPlaylistUrls).toContain('https://cdn.rapidrame.example/hls/movie42/sublist_aud2.txt');
  });

  test('handles cropped cinema aspect ratios, portrait resolutions, and muxed single-track masters', () => {
    const master = `#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=2400000,RESOLUTION=1920x800
v_1080.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x536
v_720.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=720x1280
v_portrait.m3u8
`;
    const parsed = parseHlsMaster('https://cdn.example.com/master.m3u8', master, {
      pageTitle: 'Cinema Movie',
    });
    expect(parsed).not.toBeNull();
    expect(parsed!.entries).toHaveLength(3);
    expect(parsed!.entries[0]?.resolutionLabel).toBe('1080p');
    expect(parsed!.entries[0]?.quality).toBe('1080p MP4');
    expect(parsed!.entries[0]?.filename).toBe('Cinema Movie (1080p).mp4');
    expect(parsed!.entries[1]?.resolutionLabel).toBe('720p');
    expect(parsed!.entries[2]?.resolutionLabel).toBe('720p');
  });

  test('never produces .txt or generic sublist names even without pageTitle', () => {
    const filename = buildCleanHlsFilename({
      url: 'https://cdn.rapidrame.example/hls/sublist_2.txt',
      resolutionLabel: '1080p',
      audioLabel: 'Türkçe',
    });
    expect(filename).toBe('video (1080p - Türkçe).mp4');
  });
});

describe('duration parsing & file size estimation', () => {
  test('parseHlsMediaDuration sums #EXTINF segments and formats H:MM:SS cleanly', () => {
    // 1000 segments * 7.727s = 7727s = 2:08:47
    const playlist = buildMediaPlaylist(1000, 7.727);
    const duration = parseHlsMediaDuration(playlist);
    expect(duration).toBe(7727);
    expect(formatDuration(duration)).toBe('2:08:47');

    // 2 Mbps over 7727s -> ~1.93 GB
    const estBytes = estimateHlsSizeBytes(duration, 2_000_000);
    expect(estBytes).toBe(1_931_750_000);
    expect(formatBytes(estBytes)).toBe('1.8 GB');
  });
});

describe('sub-playlist suppression & reconciliation', () => {
  test('replaces raw webRequest sublist_2.txt / sublist_aud1.txt entries and enriches duration from media playlist', () => {
    const hlsState = createTabHlsState();
    const rawItems: DetectedMedia[] = [
      {
        id: '1:https://cdn.rapidrame.example/hls/movie42/sublist_aud2.txt',
        url: 'https://cdn.rapidrame.example/hls/movie42/sublist_aud2.txt',
        canonicalUrl: 'https://cdn.rapidrame.example/hls/movie42/sublist_aud2.txt',
        filename: 'sublist_aud2.txt',
        format: 'HLS',
        mediaType: 'hls',
        referer: 'https://rapidrame.example/embed/42',
        requestHeaders: { Referer: 'https://rapidrame.example/embed/42' },
        tabId: 1,
        detectedAt: 1000,
      },
      {
        id: '1:https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
        url: 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
        canonicalUrl: 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
        filename: 'sublist_2.txt',
        format: 'HLS',
        mediaType: 'hls',
        referer: 'https://rapidrame.example/embed/42',
        requestHeaders: { Referer: 'https://rapidrame.example/embed/42', Origin: 'https://rapidrame.example' },
        tabId: 1,
        detectedAt: 1001,
      },
      {
        id: '1:https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt',
        url: 'https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt',
        canonicalUrl: 'https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt',
        filename: 'sublist_aud1.txt',
        format: 'HLS',
        mediaType: 'hls',
        tabId: 1,
        detectedAt: 1002,
      },
    ];

    // 1. Master playlist arrives -> suppresses all raw sublist_*.txt entries & harvests headers
    const afterMaster = applyHlsMasterToMediaList({
      tabId: 1,
      masterUrl: RAPIDRAME_MASTER_URL,
      text: RAPIDRAME_MASTER_M3U8,
      pageTitle: 'Başkalarının Adına - Proxies izle',
      existingMedia: rawItems,
      hlsState,
    });

    expect(afterMaster).not.toBeNull();
    expect(afterMaster!).toHaveLength(4);
    expect(afterMaster!.some((m) => m.filename.endsWith('.txt'))).toBe(false);
    expect(afterMaster![0]?.quality).toBe('1080p MP4 · Türkçe');
    expect(afterMaster![0]?.audioUrl).toBe('https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt');
    expect(afterMaster![0]?.requestHeaders?.Origin).toBe('https://rapidrame.example');

    // 2. Late webRequest for child URL is suppressed & harvests headers onto master items
    expect(
      isUrlSuppressedByHlsMaster(hlsState, 'https://cdn.rapidrame.example/hls/movie42/sublist_1.txt')
    ).toBe(true);
    const afterHarvest = harvestHeadersForSuppressedMedia(hlsState, afterMaster!, {
      canonicalUrl: 'https://cdn.rapidrame.example/hls/movie42/sublist_1.txt',
      referer: 'https://rapidrame.example/embed/42',
      requestHeaders: { Authorization: 'Bearer xyz' },
    });
    expect(afterHarvest.find((m) => m.resolution === '720p')?.requestHeaders?.Authorization).toBe(
      'Bearer xyz'
    );

    // 3. Media playlist sublist_2.txt arrives -> does NOT re-add raw entry, enriches duration & size!
    const mediaText = buildMediaPlaylist(100, 60); // 6000s = 1:40:00
    const afterMedia = applyHlsMediaPlaylistToMediaList({
      tabId: 1,
      url: 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
      text: mediaText,
      pageTitle: 'Başkalarının Adına - Proxies izle',
      existingMedia: afterHarvest,
      hlsState,
    });

    expect(afterMedia).toHaveLength(4);
    expect(afterMedia[0]?.durationSeconds).toBe(6000);
    expect(afterMedia[0]?.isEstimatedSize).toBe(true);
    expect(afterMedia[0]?.sizeBytes).toBe(Math.round((6000 * 2900000) / 8));
    // Sibling 720p variant also receives duration & computes its own size from its 1.5 Mbps bitrate
    expect(afterMedia[2]?.durationSeconds).toBe(6000);
    expect(afterMedia[2]?.sizeBytes).toBe(Math.round((6000 * 1500000) / 8));
  });

  test('handles media playlist arriving BEFORE master playlist and standalone disguised .txt playlists', () => {
    const hlsState = createTabHlsState();
    const mediaText = buildMediaPlaylist(50, 12, 1800); // 600s, 1800 kbps

    // Standalone media playlist disguised as .txt before master arrives
    const afterStandalone = applyHlsMediaPlaylistToMediaList({
      tabId: 2,
      url: 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
      text: mediaText,
      pageTitle: 'Test Filmi izle',
      existingMedia: [],
      hlsState,
    });

    expect(afterStandalone).toHaveLength(1);
    expect(afterStandalone[0]?.filename).toBe('Test Filmi izle.mp4');
    expect(afterStandalone[0]?.filename.endsWith('.txt')).toBe(false);
    expect(afterStandalone[0]?.durationSeconds).toBe(600);
    expect(afterStandalone[0]?.sizeBytes).toBe(Math.round((600 * 1_800_000) / 8));

    // Now master arrives -> replaces standalone sublist_2.txt and carries over 600s duration!
    const afterMaster = applyHlsMasterToMediaList({
      tabId: 2,
      masterUrl: RAPIDRAME_MASTER_URL,
      text: RAPIDRAME_MASTER_M3U8,
      pageTitle: 'Test Filmi izle',
      existingMedia: afterStandalone,
      hlsState,
    });

    expect(afterMaster).not.toBeNull();
    expect(afterMaster!).toHaveLength(4);
    expect(afterMaster![0]?.durationSeconds).toBe(600);
    expect(afterMaster![0]?.sizeBytes).toBe(Math.round((600 * 2_900_000) / 8));
  });

  test('classifyMediaRequest and deduplicateMediaList preserve dual-audio entries and .mp4 extension', () => {
    const classified = classifyMediaRequest(
      'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
      'application/vnd.apple.mpegurl',
      undefined,
      { pageTitle: 'Başkalarının Adına' }
    );
    expect(classified).not.toBeNull();
    expect(classified?.mediaType).toBe('hls');
    expect(classified?.filename).toBe('Başkalarının Adına.mp4');

    const trItem: DetectedMedia = {
      id: '1:v|tr',
      url: 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
      canonicalUrl: 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
      audioUrl: 'https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt',
      audioLabel: 'Türkçe',
      filename: 'Başkalarının Adına (1080p - Türkçe).mp4',
      format: 'HLS',
      mediaType: 'hls',
      tabId: 1,
      detectedAt: 1000,
    };
    const enItem: DetectedMedia = {
      ...trItem,
      id: '1:v|en',
      audioUrl: 'https://cdn.rapidrame.example/hls/movie42/sublist_aud2.txt',
      audioLabel: 'English',
      filename: 'Başkalarının Adına (1080p - English).mp4',
    };

    const deduped = deduplicateMediaList([trItem], enItem);
    expect(deduped).toHaveLength(2);
  });

  test('prefers iframe sender.url over outer tab.url, derives Origin, and preserves harvested webRequest headers', () => {
    // 1. Frame referer prefers iframe sender.url over outer page tab.url
    const iframeReferer = resolveFrameReferer({
      senderUrl: 'https://rapidrame.com/embed/8M1AhsMLqy0?autoplay=1',
      tabUrl: 'https://www.hdfilmcehennemi.nl/the-odyssey-izle/',
      fallbackTabUrl: 'https://www.hdfilmcehennemi.nl/the-odyssey-izle/',
    });
    expect(iframeReferer).toBe('https://rapidrame.com/embed/8M1AhsMLqy0?autoplay=1');
    expect(deriveOriginFromReferer(iframeReferer)).toBe('https://rapidrame.com');

    // Non-HTTP sender.url (e.g., about:blank or extension popup) falls back to tab.url
    expect(
      resolveFrameReferer({
        senderUrl: 'about:blank',
        tabUrl: 'https://www.hdfilmcehennemi.nl/the-odyssey-izle/',
      })
    ).toBe('https://www.hdfilmcehennemi.nl/the-odyssey-izle/');

    // 2. Derived Origin is populated when Referer is known and Origin is missing
    const derived = withDerivedOriginHeaders('https://rapidrame.com:8443/player/1');
    expect(derived).toEqual({
      Referer: 'https://rapidrame.com:8443/player/1',
      Origin: 'https://rapidrame.com:8443',
    });

    // 3. webRequest.onSendHeaders harvested headers (iframe Referer/Origin/UA/Auth) are never overwritten by outer tab defaultReferer
    const hlsState = createTabHlsState();
    recordHarvestedHeaders(hlsState, normalizeUrlForDedup(RAPIDRAME_MASTER_URL), 'https://rapidrame.com/embed/42', {
      Referer: 'https://rapidrame.com/embed/42',
      Origin: 'https://rapidrame.com',
      'User-Agent': 'CustomBrowser/1.0',
      Authorization: 'Bearer frame-token',
    });

    const items = applyHlsMasterToMediaList({
      tabId: 7,
      masterUrl: RAPIDRAME_MASTER_URL,
      text: RAPIDRAME_MASTER_M3U8,
      pageTitle: 'The Odyssey',
      existingMedia: [],
      hlsState,
      defaultReferer: 'https://www.hdfilmcehennemi.nl/the-odyssey-izle/',
    });

    expect(items).not.toBeNull();
    expect(items![0]?.referer).toBe('https://rapidrame.com/embed/42');
    expect(items![0]?.requestHeaders?.Referer).toBe('https://rapidrame.com/embed/42');
    expect(items![0]?.requestHeaders?.Origin).toBe('https://rapidrame.com');
    expect(items![0]?.requestHeaders?.['User-Agent']).toBe('CustomBrowser/1.0');
    expect(items![0]?.requestHeaders?.Authorization).toBe('Bearer frame-token');
  });

  test('caches intercepted #EXTM3U video and audio playlists in TabHlsState and propagates playlistText / audioPlaylistText', () => {
    const videoPlaylist = buildMediaPlaylist(10, 6);
    const audioPlaylist = '#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\naud_0.jpg\n#EXT-X-ENDLIST\n';

    // Case A: Media playlists arrive AFTER master playlist
    const hlsStateAfter = createTabHlsState();
    let media = applyHlsMasterToMediaList({
      tabId: 3,
      masterUrl: RAPIDRAME_MASTER_URL,
      text: RAPIDRAME_MASTER_M3U8,
      pageTitle: 'The Odyssey',
      existingMedia: [],
      hlsState: hlsStateAfter,
      defaultReferer: 'https://rapidrame.com/embed/42',
    })!;

    media = applyHlsMediaPlaylistToMediaList({
      tabId: 3,
      url: 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
      text: videoPlaylist,
      existingMedia: media,
      hlsState: hlsStateAfter,
      defaultReferer: 'https://rapidrame.com/embed/42',
    });
    media = applyHlsMediaPlaylistToMediaList({
      tabId: 3,
      url: 'https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt',
      text: audioPlaylist,
      existingMedia: media,
      hlsState: hlsStateAfter,
      defaultReferer: 'https://rapidrame.com/embed/42',
    });

    const topItem = media.find(
      (m) =>
        m.url === 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt' &&
        m.audioUrl === 'https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt'
    )!;
    expect(topItem.playlistText).toBe(videoPlaylist);
    expect(topItem.audioPlaylistText).toBe(audioPlaylist);
    expect(topItem.requestHeaders?.Origin).toBe('https://rapidrame.com');
    expect(hlsStateAfter.playlistTexts.get('https://cdn.rapidrame.example/hls/movie42/sublist_2.txt')).toBe(
      videoPlaylist
    );

    // Case B: Media playlists arrive BEFORE master playlist
    const hlsStateBefore = createTabHlsState();
    const standalone = applyHlsMediaPlaylistToMediaList({
      tabId: 4,
      url: 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt',
      text: videoPlaylist,
      existingMedia: [],
      hlsState: hlsStateBefore,
      defaultReferer: 'https://rapidrame.com/embed/42',
    });
    expect(standalone[0]?.playlistText).toBe(videoPlaylist);
    expect(standalone[0]?.requestHeaders?.Origin).toBe('https://rapidrame.com');

    const withAudioCached = applyHlsMediaPlaylistToMediaList({
      tabId: 4,
      url: 'https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt',
      text: audioPlaylist,
      existingMedia: standalone,
      hlsState: hlsStateBefore,
      defaultReferer: 'https://rapidrame.com/embed/42',
    });
    const reconciled = applyHlsMasterToMediaList({
      tabId: 4,
      masterUrl: RAPIDRAME_MASTER_URL,
      text: RAPIDRAME_MASTER_M3U8,
      existingMedia: withAudioCached,
      hlsState: hlsStateBefore,
      defaultReferer: 'https://rapidrame.com/embed/42',
    })!;
    const reconciledTop = reconciled.find(
      (m) =>
        m.url === 'https://cdn.rapidrame.example/hls/movie42/sublist_2.txt' &&
        m.audioUrl === 'https://cdn.rapidrame.example/hls/movie42/sublist_aud1.txt'
    )!;
    expect(reconciledTop.playlistText).toBe(videoPlaylist);
    expect(reconciledTop.audioPlaylistText).toBe(audioPlaylist);
  });

  test('parses #EXT-X-MEDIA:TYPE=SUBTITLES renditions, attaches them to entries, and suppresses subtitle playlists from video list', () => {
    const masterWithSubs = `#EXTM3U
#EXT-X-VERSION:4
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Original",LANGUAGE="en",DEFAULT=YES,URI="aud_en.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="Türkçe",LANGUAGE="tr",DEFAULT=YES,AUTOSELECT=YES,URI="subs_tr.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="English",LANGUAGE="en",URI="subs_en.vtt"

#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1920x1080,AUDIO="aud",SUBTITLES="subs"
video_1080.m3u8
`;
    const parsed = parseHlsMaster('https://cdn.example.com/hls/master.m3u8', masterWithSubs, {
      pageTitle: 'Subtitle Test Movie',
    });

    expect(parsed).not.toBeNull();
    expect(parsed!.subtitleRenditions).toEqual([
      {
        url: 'https://cdn.example.com/hls/subs_tr.m3u8',
        label: 'Türkçe',
        language: 'tr',
        format: 'hls',
      },
      {
        url: 'https://cdn.example.com/hls/subs_en.vtt',
        label: 'English',
        language: 'en',
        format: 'vtt',
      },
    ]);
    expect(parsed!.childPlaylistUrls).toContain('https://cdn.example.com/hls/subs_tr.m3u8');
    expect(parsed!.childPlaylistUrls).toContain('https://cdn.example.com/hls/subs_en.vtt');

    const hlsState = createTabHlsState();
    let capturedRenditions: unknown[] = [];
    const media = applyHlsMasterToMediaList({
      tabId: 9,
      masterUrl: 'https://cdn.example.com/hls/master.m3u8',
      text: masterWithSubs,
      pageTitle: 'Subtitle Test Movie',
      existingMedia: [],
      hlsState,
      onSubtitleRenditions: (subs) => {
        capturedRenditions = subs;
      },
    })!;

    expect(capturedRenditions).toHaveLength(2);
    expect(media).toHaveLength(1);
    expect(media[0]?.subtitles).toHaveLength(2);
    expect(isUrlSuppressedByHlsMaster(hlsState, 'https://cdn.example.com/hls/subs_tr.m3u8')).toBe(
      true
    );

    // Subtitle HLS playlist arriving later must NOT be added as a bogus video stream or alter duration
    const afterSubPlaylist = applyHlsMediaPlaylistToMediaList({
      tabId: 9,
      url: 'https://cdn.example.com/hls/subs_tr.m3u8',
      text: '#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:10,\nseg0.vtt\n#EXT-X-ENDLIST\n',
      existingMedia: media,
      hlsState,
    });
    expect(afterSubPlaylist).toHaveLength(1);
    expect(afterSubPlaylist[0]?.durationSeconds).toBeUndefined();
  });
});
