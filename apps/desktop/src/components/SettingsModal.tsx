import { useEffect, useState } from "react";
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  Film,
  Folder,
  FolderOpen,
  Globe,
  Loader2,
  PlugZap,
  Plus,
  Save,
  Settings,
  Shield,
  Sliders,
  Trash2,
} from "lucide-react";
import { ddmApi } from "../api/tauri";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type {
  AppSettings,
  BrowserIntegrationStatusDto,
  Category,
  DuplicatePolicy,
  ProxyConfig,
  UiLang,
  UiTheme,
} from "../types/ddm";
import { ModalShell } from "./ui/ModalShell";

type SettingsTab = "general" | "connection" | "categories" | "browser" | "post";

const CHROMIUM_URLS = [
  "chrome://extensions",
  "brave://extensions",
  "edge://extensions",
];

export function SettingsModal({
  initialTab = "general",
  onClose,
}: {
  initialTab?: SettingsTab;
  onClose: () => void;
}) {
  const lang = useDdmStore((s) => s.lang);
  const theme = useDdmStore((s) => s.theme);
  const settings = useDdmStore((s) => s.settings);
  const categories = useDdmStore((s) => s.categories);
  const appInfo = useDdmStore((s) => s.appInfo);

  const setLang = useDdmStore((s) => s.setLang);
  const setTheme = useDdmStore((s) => s.setTheme);
  const saveSettings = useDdmStore((s) => s.saveSettings);
  const saveCategory = useDdmStore((s) => s.saveCategory);
  const deleteCategory = useDdmStore((s) => s.deleteCategory);
  const pushToast = useDdmStore((s) => s.pushToast);

  const dict = getDict(lang);

  const [tab, setTab] = useState<SettingsTab>(initialTab);
  const [draft, setDraft] = useState<AppSettings | null>(
    settings ? structuredClone(settings) : null,
  );
  const [globalLimitKb, setGlobalLimitKb] = useState(
    settings?.global_speed_limit_bps
      ? String(Math.round(settings.global_speed_limit_bps / 1024))
      : "",
  );

  // Proxy sub-fields
  const [proxyHost, setProxyHost] = useState("");
  const [proxyPort, setProxyPort] = useState("8080");
  const [proxyUser, setProxyUser] = useState("");
  const [proxyPass, setProxyPass] = useState("");

  // Category editor
  const [catName, setCatName] = useState("");
  const [catExts, setCatExts] = useState("");
  const [catDir, setCatDir] = useState(settings?.default_download_dir ?? "");

  // Browser integration onboarding state
  const [browserStatus, setBrowserStatus] =
    useState<BrowserIntegrationStatusDto | null>(null);
  const [chromeExtIdsInput, setChromeExtIdsInput] = useState("");
  const [installingHost, setInstallingHost] = useState(false);
  const [guideBrowser, setGuideBrowser] = useState<"chrome" | "firefox">("chrome");
  const [diagnosticsOpen, setDiagnosticsOpen] = useState(false);

  useEffect(() => {
    if (!settings) return;
    setDraft(structuredClone(settings));
    setGlobalLimitKb(
      settings.global_speed_limit_bps
        ? String(Math.round(settings.global_speed_limit_bps / 1024))
        : "",
    );
    if (
      settings.proxy.kind === "http" ||
      settings.proxy.kind === "https" ||
      settings.proxy.kind === "socks5"
    ) {
      setProxyHost(settings.proxy.host);
      setProxyPort(String(settings.proxy.port));
      setProxyUser(settings.proxy.username ?? "");
      setProxyPass(settings.proxy.password ?? "");
    }
  }, [settings]);

  useEffect(() => {
    if (tab !== "browser") return;
    let cancelled = false;
    ddmApi
      .getBrowserIntegrationStatus()
      .then((status) => {
        if (!cancelled) setBrowserStatus(status);
      })
      .catch(() => {
        // fallback to appInfo
      });
    return () => {
      cancelled = true;
    };
  }, [tab]);

  if (!draft) return null;

  const handleSave = async () => {
    const kbVal = Number(globalLimitKb.trim());
    const global_speed_limit_bps =
      globalLimitKb.trim() && !Number.isNaN(kbVal) && kbVal > 0
        ? Math.round(kbVal * 1024)
        : null;

    let proxy: ProxyConfig = draft.proxy;
    if (
      proxy.kind === "http" ||
      proxy.kind === "https" ||
      proxy.kind === "socks5"
    ) {
      proxy = {
        kind: proxy.kind,
        host: proxyHost.trim() || "127.0.0.1",
        port: Math.max(1, Math.min(65535, Number(proxyPort) || 8080)),
        username: proxyUser.trim() || null,
        password: proxyPass || null,
      };
    }

    await saveSettings({
      ...draft,
      global_speed_limit_bps,
      proxy,
    });
    onClose();
  };

  const handleAddCategory = async () => {
    if (!catName.trim()) return;
    const id = catName
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-");
    const newCat: Category = {
      id: id || `cat-${Date.now()}`,
      name: catName.trim(),
      extensions: catExts
        .split(",")
        .map((s) => s.trim().replace(/^\./, "").toLowerCase())
        .filter(Boolean),
      save_dir: catDir.trim() || draft.default_download_dir,
      icon: "folder",
      is_default: false,
    };
    await saveCategory(newCat);
    setCatName("");
    setCatExts("");
  };

  const handleInstallNativeHost = async () => {
    setInstallingHost(true);
    try {
      const ids = chromeExtIdsInput
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
      const installed = await ddmApi.installNativeHost(ids);
      setBrowserStatus((prev) =>
        prev
          ? { ...prev, installed_browsers: installed }
          : {
              bridge_running: appInfo?.bridge_running ?? true,
              http_bridge_addr: appInfo?.http_bridge_addr ?? "127.0.0.1:17420",
              native_host_binary: null,
              installed_browsers: installed,
              extension_chrome_dir: null,
              extension_firefox_dir: null,
            },
      );
      pushToast({
        kind: "success",
        title: dict.settingsModal.browser.installSuccess,
        detail: installed.join(", ") || undefined,
      });
    } catch (err) {
      pushToast({
        kind: "error",
        title: dict.toasts.errorTitle,
        detail: String(err),
      });
    } finally {
      setInstallingHost(false);
    }
  };

  const handleOpenExtensionFolder = async (browser: "chrome" | "firefox") => {
    try {
      await ddmApi.openExtensionFolder(browser);
    } catch (err) {
      pushToast({
        kind: "error",
        title: dict.toasts.errorTitle,
        detail: String(err),
      });
    }
  };

  const copyText = async (value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      pushToast({ kind: "info", title: dict.toasts.urlCopied, detail: value });
    } catch {
      // ignore clipboard error
    }
  };

  const nativeHostCmd = "./scripts/install-native-host.sh";
  const bridgeRunning = browserStatus?.bridge_running ?? appInfo?.bridge_running ?? false;
  const bridgeAddr = browserStatus?.http_bridge_addr ?? appInfo?.http_bridge_addr ?? "127.0.0.1:17420";
  const installedBrowsers = browserStatus?.installed_browsers ?? [];

  return (
    <ModalShell
      title={dict.settingsModal.title}
      icon={<Settings className="h-4 w-4" />}
      maxWidthClass="max-w-3xl"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
          >
            {dict.settingsModal.cancel}
          </button>
          <button
            type="button"
            onClick={handleSave}
            className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)]"
          >
            <Save className="h-3.5 w-3.5" />
            {dict.settingsModal.saveSettings}
          </button>
        </>
      }
    >
      <div className="grid gap-4 md:grid-cols-12">
        {/* Vertical Tabs */}
        <nav className="space-y-0.5 md:col-span-4">
          <TabButton
            active={tab === "general"}
            icon={<Sliders className="h-3.5 w-3.5" />}
            label={dict.settingsModal.tabs.general}
            onClick={() => setTab("general")}
          />
          <TabButton
            active={tab === "connection"}
            icon={<Globe className="h-3.5 w-3.5" />}
            label={dict.settingsModal.tabs.connection}
            onClick={() => setTab("connection")}
          />
          <TabButton
            active={tab === "categories"}
            icon={<Folder className="h-3.5 w-3.5" />}
            label={dict.settingsModal.tabs.categories}
            onClick={() => setTab("categories")}
          />
          <TabButton
            active={tab === "browser"}
            icon={<PlugZap className="h-3.5 w-3.5" />}
            label={dict.settingsModal.tabs.browser}
            onClick={() => setTab("browser")}
          />
          <TabButton
            active={tab === "post"}
            icon={<Shield className="h-3.5 w-3.5" />}
            label={dict.settingsModal.tabs.post}
            onClick={() => setTab("post")}
          />
        </nav>

        {/* Tab Body */}
        <div className="space-y-3.5 rounded-lg border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-4 md:col-span-8">
          {tab === "general" && (
            <div className="space-y-3">
              <div>
                <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                  {dict.settingsModal.general.defaultDir}
                </label>
                <input
                  type="text"
                  value={draft.default_download_dir}
                  onChange={(e) =>
                    setDraft({ ...draft, default_download_dir: e.target.value })
                  }
                  className="ddm-input font-mono text-[11px]"
                />
              </div>

              <div>
                <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                  {dict.settingsModal.general.tempDir}
                </label>
                <input
                  type="text"
                  value={draft.temp_dir}
                  onChange={(e) =>
                    setDraft({ ...draft, temp_dir: e.target.value })
                  }
                  className="ddm-input font-mono text-[11px]"
                />
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                    {dict.settingsModal.general.theme}
                  </label>
                  <select
                    value={theme}
                    onChange={(e) => setTheme(e.target.value as UiTheme)}
                    className="ddm-input"
                  >
                    <option value="dark">{dict.toolbar.darkMode}</option>
                    <option value="light">{dict.toolbar.lightMode}</option>
                  </select>
                </div>

                <div>
                  <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                    {dict.settingsModal.general.language}
                  </label>
                  <select
                    value={lang}
                    onChange={(e) => setLang(e.target.value as UiLang)}
                    className="ddm-input"
                  >
                    <option value="tr">Türkçe (TR)</option>
                    <option value="en">English (EN)</option>
                  </select>
                </div>
              </div>

              <div>
                <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                  {dict.settingsModal.general.duplicatePolicy}
                </label>
                <select
                  value={draft.duplicate_policy}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      duplicate_policy: e.target.value as DuplicatePolicy,
                    })
                  }
                  className="ddm-input"
                >
                  <option value="auto_rename">
                    {dict.settingsModal.general.dupAutoRename}
                  </option>
                  <option value="overwrite">
                    {dict.settingsModal.general.dupOverwrite}
                  </option>
                  <option value="skip">
                    {dict.settingsModal.general.dupSkip}
                  </option>
                  <option value="prompt">
                    {dict.settingsModal.general.dupPrompt}
                  </option>
                </select>
              </div>

              <div className="space-y-2 border-t border-[var(--border-hairline)] pt-2.5 text-xs text-[var(--text-secondary)]">
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={draft.clipboard_monitoring}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        clipboard_monitoring: e.target.checked,
                      })
                    }
                    className="accent-[var(--accent-solid)]"
                  />
                  <span>{dict.settingsModal.general.clipboardMonitor}</span>
                </label>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={draft.minimize_to_tray}
                    onChange={(e) =>
                      setDraft({ ...draft, minimize_to_tray: e.target.checked })
                    }
                    className="accent-[var(--accent-solid)]"
                  />
                  <span>{dict.settingsModal.general.minimizeToTray}</span>
                </label>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={draft.start_on_boot}
                    onChange={(e) =>
                      setDraft({ ...draft, start_on_boot: e.target.checked })
                    }
                    className="accent-[var(--accent-solid)]"
                  />
                  <span>{dict.settingsModal.general.startOnBoot}</span>
                </label>
              </div>
            </div>
          )}

          {tab === "connection" && (
            <div className="space-y-3">
              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <div className="mb-1.5 flex justify-between text-[11px] font-medium text-[var(--text-secondary)]">
                    <span>{dict.settingsModal.connection.defaultSegments}</span>
                    <span className="tabular-nums font-semibold text-[var(--accent-fg)]">
                      {draft.default_segments_per_download}
                    </span>
                  </div>
                  <input
                    type="range"
                    min={1}
                    max={32}
                    value={draft.default_segments_per_download}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        default_segments_per_download: Number(e.target.value),
                      })
                    }
                    className="ddm-range mt-1.5"
                  />
                </div>

                <div>
                  <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                    {dict.settingsModal.connection.maxConcurrent}
                  </label>
                  <input
                    type="number"
                    min={1}
                    max={16}
                    value={draft.max_concurrent_downloads}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        max_concurrent_downloads: Math.max(
                          1,
                          Number(e.target.value) || 1,
                        ),
                      })
                    }
                    className="ddm-input tabular-nums"
                  />
                </div>
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                    {dict.settingsModal.connection.globalSpeedLimit}
                  </label>
                  <input
                    type="number"
                    min={0}
                    value={globalLimitKb}
                    onChange={(e) => setGlobalLimitKb(e.target.value)}
                    placeholder="0"
                    className="ddm-input tabular-nums"
                  />
                </div>

                <div>
                  <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                    {dict.settingsModal.connection.timeout}
                  </label>
                  <input
                    type="number"
                    min={5}
                    value={draft.connect_timeout_secs}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        connect_timeout_secs: Math.max(
                          5,
                          Number(e.target.value) || 30,
                        ),
                      })
                    }
                    className="ddm-input tabular-nums"
                  />
                </div>
              </div>

              <div>
                <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                  {dict.settingsModal.connection.userAgent}
                </label>
                <input
                  type="text"
                  value={draft.user_agent}
                  onChange={(e) =>
                    setDraft({ ...draft, user_agent: e.target.value })
                  }
                  className="ddm-input font-mono text-[11px]"
                />
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                    {dict.settingsModal.connection.maxRetries}
                  </label>
                  <input
                    type="number"
                    min={0}
                    value={draft.max_retries}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        max_retries: Math.max(0, Number(e.target.value) || 0),
                      })
                    }
                    className="ddm-input tabular-nums"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                    {dict.settingsModal.connection.retryDelay}
                  </label>
                  <input
                    type="number"
                    min={1}
                    value={draft.retry_delay_secs}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        retry_delay_secs: Math.max(
                          1,
                          Number(e.target.value) || 1,
                        ),
                      })
                    }
                    className="ddm-input tabular-nums"
                  />
                </div>
              </div>

              {/* Proxy Section */}
              <div className="space-y-2.5 border-t border-[var(--border-hairline)] pt-3">
                <label className="block text-[11px] font-medium text-[var(--text-secondary)]">
                  {dict.settingsModal.connection.proxyType}
                </label>
                <select
                  value={draft.proxy.kind}
                  onChange={(e) => {
                    const kind = e.target.value as ProxyConfig["kind"];
                    if (kind === "none") setDraft({ ...draft, proxy: { kind: "none" } });
                    else if (kind === "system")
                      setDraft({ ...draft, proxy: { kind: "system" } });
                    else
                      setDraft({
                        ...draft,
                        proxy: {
                          kind,
                          host: proxyHost || "127.0.0.1",
                          port: Number(proxyPort) || 8080,
                          username: proxyUser || null,
                          password: proxyPass || null,
                        },
                      });
                  }}
                  className="ddm-input"
                >
                  <option value="none">
                    {dict.settingsModal.connection.proxyNone}
                  </option>
                  <option value="system">
                    {dict.settingsModal.connection.proxySystem}
                  </option>
                  <option value="http">HTTP Proxy</option>
                  <option value="https">HTTPS Proxy</option>
                  <option value="socks5">SOCKS5 Proxy</option>
                </select>

                {(draft.proxy.kind === "http" ||
                  draft.proxy.kind === "https" ||
                  draft.proxy.kind === "socks5") && (
                  <div className="grid gap-2 sm:grid-cols-4">
                    <input
                      type="text"
                      value={proxyHost}
                      onChange={(e) => setProxyHost(e.target.value)}
                      placeholder={dict.settingsModal.connection.proxyHost}
                      className="ddm-input sm:col-span-2"
                    />
                    <input
                      type="number"
                      value={proxyPort}
                      onChange={(e) => setProxyPort(e.target.value)}
                      placeholder={dict.settingsModal.connection.proxyPort}
                      className="ddm-input tabular-nums"
                    />
                    <input
                      type="text"
                      value={proxyUser}
                      onChange={(e) => setProxyUser(e.target.value)}
                      placeholder={dict.settingsModal.connection.proxyUser}
                      className="ddm-input sm:col-span-2"
                    />
                    <input
                      type="password"
                      value={proxyPass}
                      onChange={(e) => setProxyPass(e.target.value)}
                      placeholder={dict.settingsModal.connection.proxyPass}
                      className="ddm-input sm:col-span-2"
                    />
                  </div>
                )}
              </div>
            </div>
          )}

          {tab === "categories" && (
            <div className="space-y-3">
              <div className="max-h-52 space-y-1.5 overflow-y-auto">
                {categories.map((cat) => (
                  <div
                    key={cat.id}
                    className="flex items-center justify-between gap-2 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] px-3 py-2 text-xs"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-2 font-medium text-[var(--text-primary)]">
                        <span>{cat.name}</span>
                        {cat.is_default && (
                          <span className="rounded border border-[var(--accent-border)] bg-[var(--accent-subtle)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--accent-fg)]">
                            {dict.settingsModal.categories.defaultBadge}
                          </span>
                        )}
                      </div>
                      <div className="truncate font-mono text-[10px] text-[var(--text-muted)]">
                        {cat.save_dir}
                      </div>
                      {cat.extensions.length > 0 && (
                        <div className="truncate text-[10px] text-[var(--text-secondary)]">
                          .{cat.extensions.join(", .")}
                        </div>
                      )}
                    </div>
                    {!cat.is_default && (
                      <button
                        type="button"
                        onClick={() => deleteCategory(cat.id)}
                        className="rounded p-1.5 text-[var(--text-muted)] hover:bg-[var(--status-danger-bg)] hover:text-[var(--status-danger)]"
                        title={dict.settingsModal.categories.delete}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    )}
                  </div>
                ))}
              </div>

              <div className="space-y-2 border-t border-[var(--border-hairline)] pt-3">
                <div className="text-xs font-semibold text-[var(--text-primary)]">
                  {dict.settingsModal.categories.addNew}
                </div>
                <div className="grid gap-2 sm:grid-cols-2">
                  <input
                    type="text"
                    value={catName}
                    onChange={(e) => setCatName(e.target.value)}
                    placeholder={dict.settingsModal.categories.name}
                    className="ddm-input"
                  />
                  <input
                    type="text"
                    value={catExts}
                    onChange={(e) => setCatExts(e.target.value)}
                    placeholder={dict.settingsModal.categories.extensions}
                    className="ddm-input font-mono text-[11px]"
                  />
                </div>
                <div className="flex gap-2">
                  <input
                    type="text"
                    value={catDir}
                    onChange={(e) => setCatDir(e.target.value)}
                    placeholder={dict.settingsModal.categories.saveDir}
                    className="ddm-input flex-1 font-mono text-[11px]"
                  />
                  <button
                    type="button"
                    disabled={!catName.trim()}
                    onClick={handleAddCategory}
                    className="inline-flex h-8 shrink-0 items-center gap-1 rounded-md bg-[var(--accent-solid)] px-3 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
                  >
                    <Plus className="h-3.5 w-3.5" />
                    {dict.settingsModal.categories.save}
                  </button>
                </div>
              </div>
            </div>
          )}

          {tab === "browser" && (
            <div className="space-y-3 text-xs">
              {/* Live Bridge + Native Host Status Summary */}
              <div className="grid gap-2.5 sm:grid-cols-2">
                <div className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-3">
                  <div className="text-[11px] text-[var(--text-muted)]">
                    {dict.settingsModal.browser.bridgeStatus}
                  </div>
                  <div className="mt-1 flex items-center gap-2 font-medium text-[var(--text-primary)]">
                    <span
                      className={`h-2 w-2 rounded-full ${
                        bridgeRunning
                          ? "bg-[var(--status-success)]"
                          : "bg-[var(--text-faint)]"
                      }`}
                    />
                    <span>
                      {bridgeRunning
                        ? `${dict.settingsModal.browser.active} (${bridgeAddr})`
                        : dict.settingsModal.browser.inactive}
                    </span>
                  </div>
                </div>

                <div className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-3">
                  <div className="text-[11px] text-[var(--text-muted)]">
                    {dict.settingsModal.browser.nativeHostStatus}
                  </div>
                  <div className="mt-1 flex items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-1.5 font-medium text-[var(--text-primary)]">
                      {installedBrowsers.length > 0 ? (
                        <>
                          <CheckCircle2 className="h-3.5 w-3.5 text-[var(--status-success)]" />
                          <span>
                            {dict.settingsModal.browser.installed} (
                            {installedBrowsers.join(", ")})
                          </span>
                        </>
                      ) : (
                        <span className="text-[var(--text-muted)]">
                          {dict.settingsModal.browser.notInstalled}
                        </span>
                      )}
                    </span>
                  </div>
                  <div className="mt-0.5 truncate font-mono text-[10px] text-[var(--text-muted)]">
                    com.dolphin.downloadmanager
                  </div>
                </div>
              </div>

              {/* 1-Click Onboarding Actions + Optional Chrome Extension ID */}
              <div className="space-y-2.5 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-3">
                <div>
                  <label className="mb-1 block text-[11px] text-[var(--text-muted)]">
                    {dict.settingsModal.browser.chromeExtIdsLabel}
                  </label>
                  <input
                    type="text"
                    value={chromeExtIdsInput}
                    onChange={(e) => setChromeExtIdsInput(e.target.value)}
                    placeholder={dict.settingsModal.browser.chromeExtIdsPlaceholder}
                    className="ddm-input font-mono text-[11px]"
                  />
                </div>

                <div className="flex flex-wrap gap-2">
                  <button
                    type="button"
                    disabled={installingHost}
                    onClick={() => void handleInstallNativeHost()}
                    className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--accent-solid)] px-3 text-xs font-medium text-white transition hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
                  >
                    {installingHost ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <PlugZap className="h-3.5 w-3.5" />
                    )}
                    <span>
                      {installingHost
                        ? dict.settingsModal.browser.installing
                        : dict.settingsModal.browser.installNativeHost}
                    </span>
                  </button>

                  <button
                    type="button"
                    onClick={() => void handleOpenExtensionFolder(guideBrowser)}
                    className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3 text-xs font-medium text-[var(--text-primary)] transition hover:bg-[var(--bg-surface-hover)]"
                  >
                    <FolderOpen className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                    <span>{dict.settingsModal.browser.showFolder}</span>
                  </button>
                </div>
              </div>

              {/* Crisp 2-Step Segmented Browser Guide */}
              <div className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-3">
                <div className="mb-2.5 flex gap-1 rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] p-1">
                  <button
                    type="button"
                    onClick={() => setGuideBrowser("chrome")}
                    className={`flex-1 rounded py-1 text-[11px] font-medium transition ${
                      guideBrowser === "chrome"
                        ? "bg-[var(--bg-surface)] text-[var(--text-primary)] shadow-xs"
                        : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {dict.settingsModal.browser.tabChrome}
                  </button>
                  <button
                    type="button"
                    onClick={() => setGuideBrowser("firefox")}
                    className={`flex-1 rounded py-1 text-[11px] font-medium transition ${
                      guideBrowser === "firefox"
                        ? "bg-[var(--bg-surface)] text-[var(--text-primary)] shadow-xs"
                        : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                    }`}
                  >
                    {dict.settingsModal.browser.tabFirefox}
                  </button>
                </div>

                {guideBrowser === "chrome" ? (
                  <div className="space-y-2 text-[11px] text-[var(--text-secondary)]">
                    <p>1. {dict.settingsModal.browser.chromeStep1}</p>
                    <div className="flex flex-wrap gap-1.5">
                      {CHROMIUM_URLS.map((extUrl) => (
                        <button
                          key={extUrl}
                          type="button"
                          onClick={() => void copyText(extUrl)}
                          title={dict.settingsModal.browser.copyCmd}
                          className="inline-flex items-center gap-1 rounded border border-[var(--border-control)] bg-[var(--bg-surface-subtle)] px-2 py-1 font-mono text-[10px] text-[var(--text-primary)] transition hover:border-[var(--accent-border)] hover:text-[var(--accent-fg)]"
                        >
                          <span>{extUrl}</span>
                          <Copy className="h-2.5 w-2.5 text-[var(--text-muted)]" />
                        </button>
                      ))}
                    </div>
                    <p>2. {dict.settingsModal.browser.chromeStep2}</p>
                  </div>
                ) : (
                  <div className="space-y-2 text-[11px] text-[var(--text-secondary)]">
                    <p>1. {dict.settingsModal.browser.firefoxStep1}</p>
                    <div className="flex flex-wrap gap-1.5">
                      <button
                        type="button"
                        onClick={() =>
                          void copyText("about:debugging#/runtime/this-firefox")
                        }
                        title={dict.settingsModal.browser.copyCmd}
                        className="inline-flex items-center gap-1 rounded border border-[var(--border-control)] bg-[var(--bg-surface-subtle)] px-2 py-1 font-mono text-[10px] text-[var(--text-primary)] transition hover:border-[var(--accent-border)] hover:text-[var(--accent-fg)]"
                      >
                        <span>about:debugging#/runtime/this-firefox</span>
                        <Copy className="h-2.5 w-2.5 text-[var(--text-muted)]" />
                      </button>
                    </div>
                    <p>2. {dict.settingsModal.browser.firefoxStep2}</p>
                  </div>
                )}
              </div>

              {/* Collapsed-by-default Advanced Diagnostics */}
              <div className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)]">
                <button
                  type="button"
                  onClick={() => setDiagnosticsOpen((v) => !v)}
                  aria-expanded={diagnosticsOpen}
                  className="flex w-full items-center gap-1.5 px-3 py-2 text-left text-[11px] font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
                >
                  {diagnosticsOpen ? (
                    <ChevronDown className="h-3.5 w-3.5" />
                  ) : (
                    <ChevronRight className="h-3.5 w-3.5" />
                  )}
                  <span>{dict.settingsModal.browser.advancedDiagnostics}</span>
                </button>

                {diagnosticsOpen && (
                  <div className="space-y-2 border-t border-[var(--border-hairline)] p-3 text-[11px]">
                    <div>
                      <div className="text-[var(--text-muted)]">
                        {dict.settingsModal.browser.socketPath}
                      </div>
                      <div className="mt-0.5 font-mono text-[var(--text-primary)]">
                        {appInfo?.ipc_socket_path ?? "/tmp/ddm-ipc.sock"}
                      </div>
                    </div>
                    {browserStatus?.native_host_binary && (
                      <div>
                        <div className="text-[var(--text-muted)]">
                          Native Host Binary
                        </div>
                        <div className="mt-0.5 truncate font-mono text-[var(--text-primary)]">
                          {browserStatus.native_host_binary}
                        </div>
                      </div>
                    )}
                    <div>
                      <div className="text-[var(--text-muted)]">
                        {dict.settingsModal.browser.cliFallback}
                      </div>
                      <div className="mt-1 flex items-center justify-between gap-2 rounded border border-[var(--border-hairline)] bg-[var(--bg-surface-subtle)] px-2.5 py-1.5 font-mono text-[10px] text-[var(--text-primary)]">
                        <span>{nativeHostCmd}</span>
                        <button
                          type="button"
                          onClick={() => void copyText(nativeHostCmd)}
                          className="inline-flex items-center gap-1 font-sans text-[10px] font-medium text-[var(--accent-fg)] hover:underline"
                        >
                          <Copy className="h-3 w-3" />
                          {dict.settingsModal.browser.copyCmd}
                        </button>
                      </div>
                    </div>
                  </div>
                )}
              </div>
            </div>
          )}

          {tab === "post" && (
            <div className="space-y-3 text-xs">
              <label className="flex items-center gap-2 font-medium text-[var(--text-primary)]">
                <input
                  type="checkbox"
                  checked={draft.verify_checksums}
                  onChange={(e) =>
                    setDraft({ ...draft, verify_checksums: e.target.checked })
                  }
                  className="accent-[var(--accent-solid)]"
                />
                <span>{dict.settingsModal.post.verifyChecksums}</span>
              </label>

              <div>
                <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
                  {dict.settingsModal.post.ffmpegPath}
                </label>
                <input
                  type="text"
                  value={draft.ffmpeg_path ?? ""}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      ffmpeg_path: e.target.value.trim() || null,
                    })
                  }
                  placeholder="/opt/homebrew/bin/ffmpeg"
                  className="ddm-input font-mono text-[11px]"
                />
              </div>

              <div className="flex items-center justify-between rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] px-3 py-2.5">
                <span className="font-medium text-[var(--text-primary)]">
                  {dict.settingsModal.post.ffmpegDetected}
                </span>
                <span
                  className={`inline-flex items-center gap-1.5 font-medium ${
                    appInfo?.ffmpeg_available
                      ? "text-[var(--status-success)]"
                      : "text-[var(--status-warning)]"
                  }`}
                >
                  <Film className="h-3.5 w-3.5" />
                  {appInfo?.ffmpeg_available
                    ? dict.statusBar.ffmpegReady
                    : dict.statusBar.ffmpegMissing}
                </span>
              </div>

              <div className="rounded-md border border-[var(--border-hairline)] bg-[var(--bg-surface)] p-3">
                <div className="font-medium text-[var(--text-primary)]">
                  {dict.settingsModal.post.avInfoTitle}
                </div>
                <p className="mt-1 leading-relaxed text-[var(--text-muted)]">
                  {dict.settingsModal.post.avInfoDesc}
                </p>
              </div>
            </div>
          )}
        </div>
      </div>
    </ModalShell>
  );
}

function TabButton({
  active,
  icon,
  label,
  onClick,
}: {
  active: boolean;
  icon: React.ReactNode;
  label: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={`flex h-8 w-full items-center gap-2 rounded-md px-2.5 text-left text-xs transition ${
        active
          ? "bg-[var(--accent-subtle)] font-medium text-[var(--accent-fg)]"
          : "text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
      }`}
    >
      {icon}
      <span>{label}</span>
    </button>
  );
}
