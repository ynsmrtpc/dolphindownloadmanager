import { afterEach, describe, expect, it } from "bun:test";
import React from "react";
import { renderToString } from "react-dom/server";
import App from "../src/App";
import { ddmApi } from "../src/api/tauri";
import { StandaloneFileInfoWindow } from "../src/components/StandaloneFileInfoWindow";
import { StandaloneProgressWindow } from "../src/components/StandaloneProgressWindow";
import { useDdmStore } from "../src/stores/useDdmStore";

const ORIGINAL_USE_SYNC_EXTERNAL_STORE = React.useSyncExternalStore;

function resetStore() {
  React.useSyncExternalStore = ORIGINAL_USE_SYNC_EXTERNAL_STORE;
  useDdmStore.setState({
    initialized: false,
    loading: false,
    tasks: [],
    progressByTask: {},
    taskSpeedHistory: {},
    globalSpeedHistory: new Array(60).fill(0),
    categories: [],
    queues: [],
    activeQueues: {},
    settings: null,
    appInfo: null,
    theme: "dark",
    lang: "tr",
    filter: { kind: "view", view: "all" },
    searchQuery: "",
    sortField: "created_at",
    sortDirection: "desc",
    selectedIds: [],
    lastSelectedId: null,
    activeModal: null,
    progressDialogTaskId: null,
    grabber: { jobId: null, running: false, items: [], error: null },
    toasts: [],
    clipboardPromptUrl: null,
  });
}

/**
 * Wraps React.useSyncExternalStore during SSR so that:
 * 1. Both getSnapshot() and getServerSnapshot() are verified to return referentially
 *    stable snapshots on repeated calls (Object.is(a, b) === true), catching any
 *    Zustand v5 selector that allocates fresh objects/arrays (React error #185).
 * 2. SSR renders the live store state (`getSnapshot`) rather than `getInitialState`.
 */
function withClientSnapshotVerification<T>(fn: () => T): T {
  React.useSyncExternalStore = ((subscribe, getSnapshot, getServerSnapshot) => {
    const snap1 = getSnapshot();
    const snap2 = getSnapshot();
    if (!Object.is(snap1, snap2)) {
      throw new Error(
        "Unstable useSyncExternalStore getSnapshot() detected (would trigger React #185 infinite re-render loop)",
      );
    }
    if (getServerSnapshot) {
      const ssr1 = getServerSnapshot();
      const ssr2 = getServerSnapshot();
      if (!Object.is(ssr1, ssr2)) {
        throw new Error(
          "Unstable useSyncExternalStore getServerSnapshot() detected",
        );
      }
    }
    return ORIGINAL_USE_SYNC_EXTERNAL_STORE(subscribe, getSnapshot, getSnapshot);
  }) as typeof React.useSyncExternalStore;

  try {
    return fn();
  } finally {
    React.useSyncExternalStore = ORIGINAL_USE_SYNC_EXTERNAL_STORE;
  }
}

/** Extracts `useDdmStore((s) => ...)` selector expressions using balanced parentheses. */
function extractSelectors(source: string): string[] {
  const results: string[] = [];
  const needle = "useDdmStore(";
  let pos = 0;

  while (true) {
    const start = source.indexOf(needle, pos);
    if (start === -1) break;
    let i = start + needle.length;
    let depth = 1;
    let inSingle = false;
    let inDouble = false;
    let inTemplate = false;
    let escaped = false;

    while (i < source.length && depth > 0) {
      const ch = source[i];
      if (escaped) {
        escaped = false;
      } else if (ch === "\\") {
        escaped = true;
      } else if (inSingle) {
        if (ch === "'") inSingle = false;
      } else if (inDouble) {
        if (ch === '"') inDouble = false;
      } else if (inTemplate) {
        if (ch === "`") inTemplate = false;
      } else if (ch === "'") {
        inSingle = true;
      } else if (ch === '"') {
        inDouble = true;
      } else if (ch === "`") {
        inTemplate = true;
      } else if (ch === "(") {
        depth++;
      } else if (ch === ")") {
        depth--;
      }
      i++;
    }

    if (depth === 0) {
      const arg = source
        .slice(start + needle.length, i - 1)
        .trim()
        .replace(/,\s*$/, "");
      if (arg.startsWith("(s)")) {
        results.push(arg);
      }
    }
    pos = i;
  }

  return results;
}

afterEach(() => {
  resetStore();
});

describe("Dolphin Download Manager UI render checks", () => {
  it("renders <App /> cleanly in empty initial state with stable snapshots", () => {
    resetStore();
    const html = withClientSnapshotVerification(() => renderToString(<App />));
    expect(html).toContain("Dolphin DM");
    expect(html).toContain("Panodan URL Yapıştır");
  });

  it("renders <App /> cleanly with populated mock backend data and stable snapshots", async () => {
    await useDdmStore.getState().refreshAll();
    const state = useDdmStore.getState();
    expect(state.tasks.length).toBeGreaterThan(0);

    const html = withClientSnapshotVerification(() => renderToString(<App />));
    expect(html).toContain("Dolphin DM");
    expect(html).toContain(state.tasks[0].filename);
    expect(html).toContain(state.queues[0].name);
    expect(html).toContain("Hız / Süre");
    expect(html).toContain("İşlemler");
  });

  it("renders ProgressDialog and all feature modals without throwing", async () => {
    const [tasks, categories, queues, settings, appInfo] = await Promise.all([
      ddmApi.listDownloads(),
      ddmApi.listCategories(),
      ddmApi.listQueues(),
      ddmApi.getSettings(),
      ddmApi.getAppInfo(),
    ]);
    const task = tasks[0];
    expect(task).toBeDefined();

    useDdmStore.setState({
      tasks,
      categories,
      queues,
      settings,
      appInfo,
      progressDialogTaskId: task.id,
      toasts: [{ id: "t1", kind: "info", title: "Ready", detail: "OK" }],
      clipboardPromptUrl: "https://example.com/archive.zip",
    });

    const modalCases: Array<{
      modal: Parameters<ReturnType<typeof useDdmStore.getState>["openModal"]>[0];
      expectedText: string;
    }> = [
      { modal: null, expectedText: task.filename },
      {
        modal: { type: "add_download", initialUrl: "https://example.com/file.iso" },
        expectedText: "https://example.com/file.iso",
      },
      { modal: { type: "batch_download" }, expectedText: "part_[001-012].zip" },
      { modal: { type: "site_grabber" }, expectedText: "https://example.com/downloads/" },
      { modal: { type: "scheduler", queueId: queues[0]?.id }, expectedText: queues[0].name },
      { modal: { type: "refresh_url", taskId: task.id }, expectedText: task.url },
      { modal: { type: "verify_checksum", taskId: task.id }, expectedText: "SHA-256" },
      { modal: { type: "task_speed_limit", taskId: task.id }, expectedText: task.filename },
      { modal: { type: "settings", tab: "general" }, expectedText: settings.default_download_dir },
      { modal: { type: "settings", tab: "connection" }, expectedText: settings.user_agent },
      { modal: { type: "settings", tab: "categories" }, expectedText: categories[0].save_dir },
      { modal: { type: "settings", tab: "browser" }, expectedText: "com.dolphin.downloadmanager" },
      { modal: { type: "settings", tab: "browser" }, expectedText: "Native Host Kur" },
      { modal: { type: "settings", tab: "browser" }, expectedText: "chrome://extensions" },
      { modal: { type: "settings", tab: "post" }, expectedText: settings.ffmpeg_path ?? "" },
    ];

    for (const { modal, expectedText } of modalCases) {
      useDdmStore.setState({ activeModal: modal });
      const html = withClientSnapshotVerification(() => renderToString(<App />));
      expect(html).toContain(expectedText);
    }
  });

  it("every useDdmStore selector in src/ returns a referentially stable value across repeated calls", async () => {
    await useDdmStore.getState().refreshAll();
    const emptyState = useDdmStore.getInitialState();
    const populatedState = useDdmStore.getState();
    const sampleTask = populatedState.tasks[0];
    const sampleTaskId = sampleTask.id;

    const glob = new Bun.Glob("src/**/*.{ts,tsx}");
    let checkedCount = 0;

    for await (const file of glob.scan(".")) {
      const content = await Bun.file(file).text();
      const selectors = extractSelectors(content);
      for (const expr of selectors) {
        const selectorFn = new Function(
          "taskId",
          "task",
          `return (${expr});`,
        )(sampleTaskId, sampleTask) as (s: typeof emptyState) => unknown;

        for (const [label, state] of [
          ["empty", emptyState],
          ["populated", populatedState],
        ] as const) {
          const snap1 = selectorFn(state);
          const snap2 = selectorFn(state);
          expect(
            Object.is(snap1, snap2),
            `Unstable selector in ${file} (${label}): ${expr}`,
          ).toBe(true);
        }

        // Also verify with taskId = null for ProgressDialog-style selectors
        const nullIdSelectorFn = new Function(
          "taskId",
          "task",
          `return (${expr});`,
        )(null, sampleTask) as (s: typeof emptyState) => unknown;
        expect(
          Object.is(nullIdSelectorFn(emptyState), nullIdSelectorFn(emptyState)),
          `Unstable selector in ${file} (null taskId): ${expr}`,
        ).toBe(true);

        checkedCount++;
      }
    }

    expect(checkedCount).toBeGreaterThan(50);
  });

  it("renders StandaloneFileInfoWindow cleanly in populated, loading, and missing states", () => {
    const htmlLoaded = renderToString(
      <StandaloneFileInfoWindow
        token="demo"
        initialPayload={{
          url: "https://cdn.example.com/streams/master.m3u8",
          filename: "sample-stream.mp4",
          referer: "https://example.com/watch",
          user_agent: "Mozilla/5.0",
          cookies: "session=abc",
          headers: {},
          media_type: "hls",
          quality: "1080p",
          show_dialog: true,
          page_title: "Sample Stream",
        }}
      />,
    );
    expect(htmlLoaded).toContain("sample-stream.mp4");
    expect(htmlLoaded).toContain("HLS");
    expect(htmlLoaded).toContain("1080p");
    expect(htmlLoaded).toContain("İndirmeyi Başlat");
    expect(htmlLoaded).toContain("Sonra İndir");
    expect(htmlLoaded).toContain("İptal");

    const htmlMissing = renderToString(
      <StandaloneFileInfoWindow token="missing" initialPayload={null} />,
    );
    expect(htmlMissing).toContain("İndirme bilgisi bulunamadı");

    const htmlLoading = renderToString(<StandaloneFileInfoWindow token="pending" />);
    expect(htmlLoading).toContain("İndirme bilgileri hazırlanıyor");

    const htmlDualAudio = renderToString(
      <StandaloneFileInfoWindow
        token="dual-audio"
        initialPayload={{
          url: "https://cdn.example.com/sublist_2.txt",
          audio_url: "https://cdn.example.com/sublist_aud1.txt",
          filename: "sublist_2.txt",
          referer: "https://example.com/embed",
          user_agent: "Mozilla/5.0",
          cookies: null,
          headers: {},
          media_type: "hls",
          quality: "1080p",
          show_dialog: true,
          page_title: "Sample Film",
        }}
      />,
    );
    expect(htmlDualAudio).toContain("sublist_2.mp4");
    expect(htmlDualAudio).toContain("HLS + Ses");
    expect(htmlDualAudio).toContain("Ayrı ses akışı tespit edildi");

    const htmlYtdlp = renderToString(
      <StandaloneFileInfoWindow
        token="yt-dlp"
        initialPayload={{
          url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
          filename: "Sample Video (1080p).mp4",
          referer: "https://www.youtube.com/",
          user_agent: "Mozilla/5.0",
          cookies: null,
          headers: {},
          media_type: "ytdlp",
          quality: "1080p",
          show_dialog: true,
          page_title: "Sample Video",
        }}
      />,
    );
    expect(htmlYtdlp).toContain("Sample Video (1080p).mp4");
    expect(htmlYtdlp).toContain("YT-DLP");
    expect(htmlYtdlp).toContain("1080p");
    expect(htmlYtdlp).toContain("yt-dlp + FFmpeg");

    const htmlWithSubtitles = renderToString(
      <StandaloneFileInfoWindow
        token="with-subs"
        initialPayload={{
          url: "https://cdn.example.com/streams/master.m3u8",
          filename: "subtitled-film.mp4",
          referer: "https://example.com/watch",
          user_agent: "Mozilla/5.0",
          cookies: null,
          headers: {},
          media_type: "hls",
          quality: "1080p",
          show_dialog: true,
          page_title: "Subtitled Film",
          subtitles: [
            {
              url: "https://cdn.example.com/subs/tr.vtt",
              label: "Türkçe",
              language: "tr",
              format: "vtt",
            },
            {
              url: "https://cdn.example.com/subs/en.srt",
              label: "English",
              language: "en",
              format: "srt",
            },
          ],
        }}
      />,
    );
    expect(htmlWithSubtitles).toContain("CC · Altyazı (2)");
    expect(htmlWithSubtitles).toContain(
      "Altyazıları videoyla birlikte indir ve MP4 içine göm",
    );
    expect(htmlWithSubtitles).toContain("Türkçe, English");
    expect(htmlWithSubtitles).toContain('type="checkbox"');
    expect(htmlWithSubtitles).toContain("checked");
  });

  it("renders StandaloneProgressWindow cleanly for downloading, details-expanded, and completed tasks", async () => {
    const tasks = await ddmApi.listDownloads();
    const activeTask = tasks.find((t) => t.status === "downloading");
    const completedTask = tasks.find((t) => t.status === "completed");
    expect(activeTask).toBeDefined();
    expect(completedTask).toBeDefined();

    // Default compact collapsed state
    const activeHtml = renderToString(
      <StandaloneProgressWindow taskId={activeTask!.id} initialTask={activeTask!} />,
    );
    expect(activeHtml).toContain(activeTask!.filename);
    expect(activeHtml).toContain("Duraklat");
    expect(activeHtml).toContain("İptal Et");
    expect(activeHtml).toContain("Ayrıntılar");
    expect(activeHtml).toContain('aria-expanded="false"');
    expect(activeHtml).not.toContain("Bayt Aralığı");
    expect(activeHtml).not.toContain("Hız Geçmişi");

    // Expanded details state
    const expandedHtml = renderToString(
      <StandaloneProgressWindow
        taskId={activeTask!.id}
        initialTask={activeTask!}
        initialDetailsOpen={true}
      />,
    );
    expect(expandedHtml).toContain('aria-expanded="true"');
    expect(expandedHtml).toContain("Bayt Aralığı");
    expect(expandedHtml).toContain("Hız Geçmişi");
    expect(expandedHtml).toContain("Hız Sınırlayıcı");
    expect(expandedHtml).toContain("Tamamlandığında");

    const completedHtml = renderToString(
      <StandaloneProgressWindow taskId={completedTask!.id} initialTask={completedTask!} />,
    );
    expect(completedHtml).toContain(completedTask!.filename);
    expect(completedHtml).toContain("Dosyayı Aç");
    expect(completedHtml).toContain("Klasörü Aç");
    expect(completedHtml).toContain("Kapat");
  });
});
