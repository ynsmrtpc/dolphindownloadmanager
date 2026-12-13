import { describe, expect, test } from 'bun:test';
import { deduplicateMediaList } from './filters';
import {
  classifySubtitleFormat,
  isSubtitleRequest,
  isWebVttText,
  mergeSubtitleTracks,
  normalizeSubtitleTrack,
} from './subtitles';
import { DetectedMedia, SubtitleTrack } from './types';

describe('WEBVTT detection & subtitle format classification', () => {
  test('isWebVttText detects WEBVTT with optional BOM, leading whitespace, and header title', () => {
    expect(isWebVttText('WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nHello')).toBe(true);
    expect(isWebVttText('\uFEFF  WEBVTT - Turkish Subtitles\r\n00:00:01.000 --> 00:00:03.000\nMerhaba')).toBe(true);
    expect(isWebVttText('WEBVTT')).toBe(true);
    expect(isWebVttText('WEBVTTFileNotValid')).toBe(false);
    expect(isWebVttText('#EXTM3U\n#EXTINF:6,\nseg_0.ts')).toBe(false);
    expect(isWebVttText('')).toBe(false);
  });

  test('isSubtitleRequest & classifySubtitleFormat classify .vtt, .srt, .ass, Content-Type, and WEBVTT body', () => {
    expect(isSubtitleRequest('https://cdn.example.com/subs/movie_tr.vtt?token=1')).toBe(true);
    expect(isSubtitleRequest('https://cdn.example.com/subs/movie_en.srt')).toBe(true);
    expect(isSubtitleRequest('https://cdn.example.com/subs/anime.ass')).toBe(true);
    expect(isSubtitleRequest('https://cdn.example.com/api/sub?id=42', 'text/vtt; charset=utf-8')).toBe(true);
    expect(isSubtitleRequest('https://cdn.example.com/api/sub?id=43', 'application/x-subrip')).toBe(true);
    expect(isSubtitleRequest('https://cdn.example.com/video.mp4', 'video/mp4')).toBe(false);

    expect(classifySubtitleFormat('https://cdn.example.com/subs/tr.vtt?v=2')).toBe('vtt');
    expect(classifySubtitleFormat('https://cdn.example.com/subs/en.srt')).toBe('srt');
    expect(classifySubtitleFormat('https://cdn.example.com/subs/jp.ass')).toBe('ass');
    expect(classifySubtitleFormat('https://cdn.example.com/subs/tr.m3u8')).toBe('hls');
    expect(classifySubtitleFormat('https://cdn.example.com/sub?id=1', 'text/vtt; charset=utf-8')).toBe('vtt');
    expect(classifySubtitleFormat('https://cdn.example.com/sub?id=2', 'application/x-subrip')).toBe('srt');
    expect(
      classifySubtitleFormat(
        'https://cdn.example.com/caption?id=99',
        'text/plain',
        'WEBVTT\n\n00:00:00.500 --> 00:00:02.000\nTest'
      )
    ).toBe('vtt');
  });
});

describe('subtitle deduplication & metadata merging', () => {
  test('mergeSubtitleTracks deduplicates by canonical URL and merges richer label, language, format, and content', () => {
    // 1. Initial fetch capture has content & format, but no label/language
    const fromFetch: SubtitleTrack = {
      url: 'https://cdn.example.com:443/subs/movie_tr.vtt?token=abc#track1',
      format: 'vtt',
      content: 'WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nMerhaba dünya',
    };
    // 2. DOM <track> arrives with label & srclang, but no content
    const fromDomTrack: SubtitleTrack = {
      url: 'https://cdn.example.com/subs/movie_tr.vtt?token=abc',
      label: 'Türkçe',
      language: 'tr',
      format: 'vtt',
    };
    // 3. Second language track
    const enTrack: SubtitleTrack = {
      url: 'https://cdn.example.com/subs/movie_en.srt',
      label: 'English',
      language: 'en',
    };

    const step1 = mergeSubtitleTracks([], fromFetch);
    expect(step1).toHaveLength(1);

    const step2 = mergeSubtitleTracks(step1, fromDomTrack);
    expect(step2).toHaveLength(1);
    expect(step2[0]).toEqual({
      url: 'https://cdn.example.com/subs/movie_tr.vtt?token=abc',
      label: 'Türkçe',
      language: 'tr',
      format: 'vtt',
      content: 'WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nMerhaba dünya',
    });

    // Reverse order: DOM <track> first, fetch with content second
    const reversed = mergeSubtitleTracks([fromDomTrack], fromFetch);
    expect(reversed).toHaveLength(1);
    expect(reversed[0]?.label).toBe('Türkçe');
    expect(reversed[0]?.language).toBe('tr');
    expect(reversed[0]?.content).toBe('WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nMerhaba dünya');

    const withEn = mergeSubtitleTracks(step2, enTrack);
    expect(withEn).toHaveLength(2);
    expect(withEn[1]?.format).toBe('srt');
  });

  test('normalizeSubtitleTrack rejects invalid URLs without content and accepts blob URLs with content', () => {
    expect(normalizeSubtitleTrack({ url: 'blob:https://example.com/123' })).toBeNull();
    expect(
      normalizeSubtitleTrack({
        url: 'blob:https://example.com/123',
        content: 'WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHi',
      })
    ).toEqual({
      url: 'blob:https://example.com/123',
      format: 'vtt',
      content: 'WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHi',
    });
  });

  test('deduplicateMediaList preserves and merges subtitles across duplicate media detections', () => {
    const baseMedia: DetectedMedia = {
      id: '1:https://cdn.example.com/movie.mp4',
      url: 'https://cdn.example.com/movie.mp4',
      canonicalUrl: 'https://cdn.example.com/movie.mp4',
      filename: 'movie.mp4',
      format: 'MP4',
      mediaType: 'video',
      tabId: 1,
      detectedAt: 1000,
      subtitles: [{ url: 'https://cdn.example.com/sub_tr.vtt', language: 'tr', format: 'vtt' }],
    };
    const updateMedia: DetectedMedia = {
      ...baseMedia,
      sizeBytes: 50_000_000,
      subtitles: [
        {
          url: 'https://cdn.example.com/sub_tr.vtt',
          label: 'Türkçe',
          content: 'WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nSelam',
        },
      ],
    };

    const merged = deduplicateMediaList([baseMedia], updateMedia);
    expect(merged).toHaveLength(1);
    expect(merged[0]?.subtitles).toHaveLength(1);
    expect(merged[0]?.subtitles?.[0]).toEqual({
      url: 'https://cdn.example.com/sub_tr.vtt',
      label: 'Türkçe',
      language: 'tr',
      format: 'vtt',
      content: 'WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nSelam',
    });
  });
});
