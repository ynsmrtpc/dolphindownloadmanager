import { useEffect, useState } from "react";
import {
  CheckCircle2,
  Copy,
  Film,
  Folder,
  Globe,
  PlugZap,
  Plus,
  Save,
  Settings,
  Shield,
  Sliders,
  Trash2,
} from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type {
  AppSettings,
  Category,
  DuplicatePolicy,
  ProxyConfig,
  UiLang,
  UiTheme,
} from "../types/ddm";
import { ModalShell } from "./ui/ModalShell";

type SettingsTab = "general" | "connection" | "categories" | "browser" | "post";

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

  const nativeHostCmd = "./scripts/install-native-host.sh";

  return (
    <ModalShell
      title={dict.settingsModal.title}
      icon={<Settings className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-3xl"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {dict.settingsModal.cancel}
          </button>
          <button
            type="button"
            onClick={handleSave}
            className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-500"
          >
            <Save className="h-3.5 w-3.5" />
            {dict.settingsModal.saveSettings}
          </button>
        </>
      }
    >
      <div className="grid gap-4 md:grid-cols-12">
        {/* Vertical Tabs */}
        <nav className="space-y-1 md:col-span-4">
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
        <div className="space-y-4 rounded-xl border border-slate-200 bg-slate-50/60 p-4 md:col-span-8 dark:border-slate-800 dark:bg-slate-950/60">
          {tab === "general" && (
            <div className="space-y-3">
              <div>
                <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
                  {dict.settingsModal.general.defaultDir}
                </label>
                <input
                  type="text"
                  value={draft.default_download_dir}
                  onChange={(e) =>
                    setDraft({ ...draft, default_download_dir: e.target.value })
                  }
                  className="w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                />
              </div>

              <div>
                <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
                  {dict.settingsModal.general.tempDir}
                </label>
                <input
                  type="text"
                  value={draft.temp_dir}
                  onChange={(e) =>
                    setDraft({ ...draft, temp_dir: e.target.value })
                  }
                  className="w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                />
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
                    {dict.settingsModal.general.theme}
                  </label>
                  <select
                    value={theme}
                    onChange={(e) => setTheme(e.target.value as UiTheme)}
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  >
                    <option value="dark">{dict.toolbar.darkMode}</option>
                    <option value="light">{dict.toolbar.lightMode}</option>
                  </select>
                </div>

                <div>
                  <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
                    {dict.settingsModal.general.language}
                  </label>
                  <select
                    value={lang}
                    onChange={(e) => setLang(e.target.value as UiLang)}
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  >
                    <option value="tr">Türkçe (TR)</option>
                    <option value="en">English (EN)</option>
                  </select>
                </div>
              </div>

              <div>
                <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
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
                  className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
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

              <div className="space-y-2 border-t border-slate-200 pt-2.5 text-xs dark:border-slate-800">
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
                    className="accent-sky-500"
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
                    className="accent-sky-500"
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
                    className="accent-sky-500"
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
                  <div className="mb-1 flex justify-between text-xs font-medium">
                    <span>{dict.settingsModal.connection.defaultSegments}</span>
                    <span className="font-mono font-bold text-sky-500">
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
                    className="w-full accent-sky-500"
                  />
                </div>

                <div>
                  <label className="mb-1 block text-xs font-medium">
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
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-xs font-medium">
                    {dict.settingsModal.connection.globalSpeedLimit}
                  </label>
                  <input
                    type="number"
                    min={0}
                    value={globalLimitKb}
                    onChange={(e) => setGlobalLimitKb(e.target.value)}
                    placeholder="0"
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>

                <div>
                  <label className="mb-1 block text-xs font-medium">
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
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>
              </div>

              <div>
                <label className="mb-1 block text-xs font-medium">
                  {dict.settingsModal.connection.userAgent}
                </label>
                <input
                  type="text"
                  value={draft.user_agent}
                  onChange={(e) =>
                    setDraft({ ...draft, user_agent: e.target.value })
                  }
                  className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                />
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-xs font-medium">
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
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-xs font-medium">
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
                    className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>
              </div>

              {/* Proxy Section */}
              <div className="space-y-2.5 border-t border-slate-200 pt-3 dark:border-slate-800">
                <label className="block text-xs font-semibold">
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
                  className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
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
                      className="rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs sm:col-span-2 dark:border-slate-700 dark:bg-slate-900"
                    />
                    <input
                      type="number"
                      value={proxyPort}
                      onChange={(e) => setProxyPort(e.target.value)}
                      placeholder={dict.settingsModal.connection.proxyPort}
                      className="rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                    />
                    <input
                      type="text"
                      value={proxyUser}
                      onChange={(e) => setProxyUser(e.target.value)}
                      placeholder={dict.settingsModal.connection.proxyUser}
                      className="rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs sm:col-span-2 dark:border-slate-700 dark:bg-slate-900"
                    />
                    <input
                      type="password"
                      value={proxyPass}
                      onChange={(e) => setProxyPass(e.target.value)}
                      placeholder={dict.settingsModal.connection.proxyPass}
                      className="rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs sm:col-span-2 dark:border-slate-700 dark:bg-slate-900"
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
                    className="flex items-center justify-between gap-2 rounded-lg border border-slate-200 bg-white px-3 py-2 text-xs dark:border-slate-800 dark:bg-slate-900"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-2 font-semibold">
                        <span>{cat.name}</span>
                        {cat.is_default && (
                          <span className="rounded bg-sky-500/15 px-1.5 py-0.5 text-[10px] text-sky-600 dark:text-sky-400">
                            {dict.settingsModal.categories.defaultBadge}
                          </span>
                        )}
                      </div>
                      <div className="truncate font-mono text-[10px] text-slate-400">
                        {cat.save_dir}
                      </div>
                      {cat.extensions.length > 0 && (
                        <div className="truncate text-[10px] text-slate-500">
                          .{cat.extensions.join(", .")}
                        </div>
                      )}
                    </div>
                    {!cat.is_default && (
                      <button
                        type="button"
                        onClick={() => deleteCategory(cat.id)}
                        className="rounded p-1.5 text-rose-500 hover:bg-rose-50 dark:hover:bg-rose-950/40"
                        title={dict.settingsModal.categories.delete}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    )}
                  </div>
                ))}
              </div>

              <div className="space-y-2 border-t border-slate-200 pt-3 dark:border-slate-800">
                <div className="text-xs font-semibold">
                  {dict.settingsModal.categories.addNew}
                </div>
                <div className="grid gap-2 sm:grid-cols-2">
                  <input
                    type="text"
                    value={catName}
                    onChange={(e) => setCatName(e.target.value)}
                    placeholder={dict.settingsModal.categories.name}
                    className="rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                  <input
                    type="text"
                    value={catExts}
                    onChange={(e) => setCatExts(e.target.value)}
                    placeholder={dict.settingsModal.categories.extensions}
                    className="rounded-md border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>
                <div className="flex gap-2">
                  <input
                    type="text"
                    value={catDir}
                    onChange={(e) => setCatDir(e.target.value)}
                    placeholder={dict.settingsModal.categories.saveDir}
                    className="flex-1 rounded-md border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                  <button
                    type="button"
                    disabled={!catName.trim()}
                    onClick={handleAddCategory}
                    className="inline-flex items-center gap-1 rounded-md bg-sky-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-sky-500 disabled:opacity-40"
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
              <div className="grid gap-2.5 sm:grid-cols-2">
                <div className="rounded-lg border border-slate-200 bg-white p-3 dark:border-slate-800 dark:bg-slate-900">
                  <div className="text-[11px] text-slate-500">
                    {dict.settingsModal.browser.bridgeStatus}
                  </div>
                  <div className="mt-1 flex items-center gap-1.5 font-semibold text-emerald-600 dark:text-emerald-400">
                    <CheckCircle2 className="h-4 w-4" />
                    <span>
                      {appInfo?.bridge_running
                        ? `${dict.settingsModal.browser.active} (${appInfo.http_bridge_addr})`
                        : dict.settingsModal.browser.inactive}
                    </span>
                  </div>
                </div>
                <div className="rounded-lg border border-slate-200 bg-white p-3 dark:border-slate-800 dark:bg-slate-900">
                  <div className="text-[11px] text-slate-500">
                    {dict.settingsModal.browser.nativeHostId}
                  </div>
                  <div className="mt-1 font-mono font-semibold text-sky-600 dark:text-sky-400">
                    com.dolphin.downloadmanager
                  </div>
                </div>
              </div>

              <div className="rounded-lg border border-slate-200 bg-white p-3 dark:border-slate-800 dark:bg-slate-900">
                <div className="text-[11px] text-slate-500">
                  {dict.settingsModal.browser.socketPath}
                </div>
                <div className="mt-0.5 font-mono text-xs text-slate-700 dark:text-slate-300">
                  {appInfo?.ipc_socket_path ?? "/tmp/ddm-ipc.sock"}
                </div>
              </div>

              <div className="space-y-2 rounded-lg border border-sky-500/30 bg-sky-500/5 p-3.5">
                <div className="font-semibold text-sky-700 dark:text-sky-300">
                  {dict.settingsModal.browser.guideTitle}
                </div>
                <p className="text-slate-600 dark:text-slate-300">
                  {dict.settingsModal.browser.guideStep1}
                </p>
                <div className="flex items-center justify-between gap-2 rounded-md border border-slate-200 bg-white px-2.5 py-1.5 font-mono text-[11px] dark:border-slate-800 dark:bg-slate-950">
                  <span>{nativeHostCmd}</span>
                  <button
                    type="button"
                    onClick={async () => {
                      await navigator.clipboard.writeText(nativeHostCmd);
                      pushToast({ kind: "info", title: dict.toasts.urlCopied });
                    }}
                    className="inline-flex items-center gap-1 rounded px-2 py-0.5 text-[10px] font-sans font-medium text-sky-600 hover:bg-sky-50 dark:text-sky-400 dark:hover:bg-sky-950"
                  >
                    <Copy className="h-3 w-3" />
                    {dict.settingsModal.browser.copyCmd}
                  </button>
                </div>
                <p className="text-slate-600 dark:text-slate-300">
                  {dict.settingsModal.browser.guideStep2}
                </p>
                <p className="text-slate-500 dark:text-slate-400">
                  {dict.settingsModal.browser.guideStep3}
                </p>
              </div>
            </div>
          )}

          {tab === "post" && (
            <div className="space-y-3 text-xs">
              <label className="flex items-center gap-2 font-medium">
                <input
                  type="checkbox"
                  checked={draft.verify_checksums}
                  onChange={(e) =>
                    setDraft({ ...draft, verify_checksums: e.target.checked })
                  }
                  className="accent-sky-500"
                />
                <span>{dict.settingsModal.post.verifyChecksums}</span>
              </label>

              <div>
                <label className="mb-1 block text-xs font-medium">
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
                  className="w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                />
              </div>

              <div className="flex items-center justify-between rounded-lg border border-slate-200 bg-white px-3 py-2.5 dark:border-slate-800 dark:bg-slate-900">
                <span className="font-medium">
                  {dict.settingsModal.post.ffmpegDetected}
                </span>
                <span
                  className={`inline-flex items-center gap-1.5 font-semibold ${
                    appInfo?.ffmpeg_available
                      ? "text-emerald-600 dark:text-emerald-400"
                      : "text-amber-600 dark:text-amber-400"
                  }`}
                >
                  <Film className="h-3.5 w-3.5" />
                  {appInfo?.ffmpeg_available
                    ? dict.statusBar.ffmpegReady
                    : dict.statusBar.ffmpegMissing}
                </span>
              </div>

              <div className="rounded-lg border border-slate-200 bg-white p-3 dark:border-slate-800 dark:bg-slate-900">
                <div className="font-semibold text-slate-800 dark:text-slate-200">
                  {dict.settingsModal.post.avInfoTitle}
                </div>
                <p className="mt-1 leading-relaxed text-slate-500 dark:text-slate-400">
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
      className={`flex w-full items-center gap-2 rounded-lg px-3 py-2 text-left text-xs font-medium transition ${
        active
          ? "bg-sky-500/15 font-semibold text-sky-600 dark:bg-sky-500/20 dark:text-sky-300"
          : "text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
      }`}
    >
      {icon}
      <span>{label}</span>
    </button>
  );
}
