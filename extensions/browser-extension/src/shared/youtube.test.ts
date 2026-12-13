import { describe, expect, test } from 'bun:test';
import { deduplicateMediaList } from './filters';
import {
  buildYouTubeMediaOptions,
  canonicalYouTubeWatchUrl,
  cleanYouTubeTitle,
  extractYouTubeVideoId,
  isYouTubeHost,
  isYouTubePageUrl,
  reconcileYouTubeTabMedia,
  shouldSuppressVideoPlayback,
} from './youtube';
import { DetectedMedia } from './types';

describe('YouTube URL detection & title cleaning', () => {
  test('detects watch, shorts, live, youtu.be, and music.youtube.com URLs', () => {
    expect(extractYouTubeVideoId('https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42s')).toBe(
      'dQw4w9WgXcQ'
    );
    expect(extractYouTubeVideoId('https://m.youtube.com/watch?v=abc123_XY-9')).toBe('abc123_XY-9');
    expect(extractYouTubeVideoId('https://music.youtube.com/watch?v=M7lc1UVf-VE&list=RD')).toBe(
      'M7lc1UVf-VE'
    );
    expect(extractYouTubeVideoId('https://www.youtube.com/shorts/sH0rtS12345')).toBe(
      'sH0rtS12345'
    );
    expect(extractYouTubeVideoId('https://youtu.be/jNQXAC9IVRw?si=xyz')).toBe('jNQXAC9IVRw');

    expect(extractYouTubeVideoId('https://www.youtube.com/')).toBeNull();
    expect(extractYouTubeVideoId('https://www.youtube.com/results?search_query=dolphin')).toBeNull();
    expect(extractYouTubeVideoId('https://vimeo.com/123456')).toBeNull();

    expect(canonicalYouTubeWatchUrl('sH0rtS12345')).toBe(
      'https://www.youtube.com/watch?v=sH0rtS12345'
    );
    expect(isYouTubeHost('music.youtube.com')).toBe(true);
    expect(isYouTubeHost('notyoutube.com')).toBe(false);
    expect(isYouTubePageUrl('https://youtu.be/abc123456')).toBe(true);
  });

  test('cleanYouTubeTitle strips notification counts, - YouTube suffix, and unsafe chars', () => {
    expect(cleanYouTubeTitle('(3) Dolphin: Deep Dive? / 2026 - YouTube')).toBe(
      'Dolphin Deep Dive 2026'
    );
    expect(cleanYouTubeTitle('Lo-Fi Beats - YouTube Music')).toBe('Lo-Fi Beats');
    expect(cleanYouTubeTitle('YouTube')).toBe('youtube_video');
    expect(cleanYouTubeTitle(undefined)).toBe('youtube_video');
  });
});

describe('YouTube download options & googlevideo suppression', () => {
  test('suppresses googlevideo.com/videoplayback requests originating from YouTube pages', () => {
    const chunkUrl =
      'https://rr3---sn-abc.googlevideo.com/videoplayback?itag=137&range=0-65535&clen=50000000';

    expect(
      shouldSuppressVideoPlayback({
        mediaUrl: chunkUrl,
        tabUrl: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
      })
    ).toBe(true);

    expect(
      shouldSuppressVideoPlayback({
        mediaUrl: chunkUrl,
        referer: 'https://music.youtube.com/watch?v=M7lc1UVf-VE',
      })
    ).toBe(true);

    expect(
      shouldSuppressVideoPlayback({
        mediaUrl: chunkUrl,
        initiator: 'https://www.youtube.com',
      })
    ).toBe(true);

    // Non-YouTube pages using videoplayback are untouched
    expect(
      shouldSuppressVideoPlayback({
        mediaUrl: chunkUrl,
        tabUrl: 'https://example.com/player',
      })
    ).toBe(false);
  });

  test('buildYouTubeMediaOptions generates the 5 IDM-style ytdlp options with clean filenames', () => {
    const options = buildYouTubeMediaOptions({
      tabId: 7,
      pageUrl: 'https://www.youtube.com/shorts/sH0rtS12345',
      rawTitle: '(1) Amazing: Short Clip - YouTube',
    });

    expect(options).toHaveLength(5);
    expect(options.map((o) => o.quality)).toEqual(['best', '1080p', '720p', '480p', 'audio']);
    expect(options.map((o) => o.displayLabel)).toEqual([
      'En İyi Kalite (MP4)',
      '1080p Full HD (MP4)',
      '720p HD (MP4)',
      '480p (MP4)',
      'Sadece Ses (M4A)',
    ]);
    expect(options.map((o) => o.filename)).toEqual([
      'Amazing Short Clip.mp4',
      'Amazing Short Clip (1080p).mp4',
      'Amazing Short Clip (720p).mp4',
      'Amazing Short Clip (480p).mp4',
      'Amazing Short Clip.m4a',
    ]);

    for (const opt of options) {
      expect(opt.url).toBe('https://www.youtube.com/watch?v=sH0rtS12345');
      expect(opt.mediaType).toBe('ytdlp');
      expect(opt.pageTitle).toBe('Amazing Short Clip');
    }
    expect(options[4]?.format).toBe('AUDIO');
  });

  test('reconcileYouTubeTabMedia clears stale videoplayback/previous video on SPA navigation', () => {
    const staleVideoPlayback: DetectedMedia = {
      id: '7:vp',
      url: 'https://rr1---sn-abc.googlevideo.com/videoplayback?itag=137',
      canonicalUrl: 'https://rr1---sn-abc.googlevideo.com/videoplayback?itag=137',
      filename: 'old.mp4',
      format: 'MP4',
      mediaType: 'video',
      tabId: 7,
      detectedAt: 1000,
    };

    const videoA = reconcileYouTubeTabMedia({
      tabId: 7,
      pageUrl: 'https://www.youtube.com/watch?v=videoA11111',
      rawTitle: 'Video A - YouTube',
      existingMedia: [staleVideoPlayback],
    });
    expect(videoA).toHaveLength(5);
    expect(videoA[0]?.url).toBe('https://www.youtube.com/watch?v=videoA11111');
    expect(videoA.some((m) => m.url.includes('googlevideo.com'))).toBe(false);

    // SPA navigation to Video B replaces Video A completely
    const videoB = reconcileYouTubeTabMedia({
      tabId: 7,
      pageUrl: 'https://www.youtube.com/watch?v=videoB22222',
      rawTitle: 'Video B - YouTube',
      existingMedia: videoA,
    });
    expect(videoB).toHaveLength(5);
    expect(videoB.every((m) => m.url === 'https://www.youtube.com/watch?v=videoB22222')).toBe(true);
    expect(videoB[1]?.filename).toBe('Video B (1080p).mp4');

    // Navigating back to YouTube homepage clears all video options
    const home = reconcileYouTubeTabMedia({
      tabId: 7,
      pageUrl: 'https://www.youtube.com/',
      rawTitle: 'YouTube',
      existingMedia: videoB,
    });
    expect(home).toHaveLength(0);
  });

  test('deduplicateMediaList preserves all 5 ytdlp quality tiers sharing the same watch URL', () => {
    const options = buildYouTubeMediaOptions({
      tabId: 3,
      pageUrl: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ',
      rawTitle: 'Test Video - YouTube',
    });

    let list: DetectedMedia[] = [];
    for (const opt of options) {
      list = deduplicateMediaList(list, opt);
    }
    expect(list).toHaveLength(5);
  });
});
