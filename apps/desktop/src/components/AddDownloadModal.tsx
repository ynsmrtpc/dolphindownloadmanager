import { useEffect, useState } from "react";
import {
  ChevronDown,
  ChevronRight,
  Clock,
  Link2,
  Loader2,
  Play,
  ShieldCheck,
} from "lucide-react";
import { ddmApi } from "../api/tauri";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type {
  AuthConfig,
  ChecksumAlgo,
  ProbeInfoDto,
} from "../types/ddm";
import {
  buildDefaultRequest,
  formatBytes,
  inferCategoryId,
} from "../utils/format";
import { ModalShell } from "./ui/ModalShell";

export function AddDownloadModal({
  initialUrl = "",
  onClose,
}: {
  initialUrl?: string;
  onClose: () => void;
}) {
  const lang = useDdmStore((s) => s.lang);
  const categories = useDdmStore((s) => s.categories);
  const queues = useDdmStore((s) => s.queues);
  const settings = useDdmStore((s) => s.settings);
  const addDownload = useDdmStore((s) => s.addDownload);

  const dict = getDict(lang);

  const [url, setUrl] = useState(initialUrl);
  const [filename, setFilename] = useState("");
  const [filenameEdited, setFilenameEdited] = useState(false);
  const [categoryId, setCategoryId] = useState<string>(
    categories.find((c) => c.is_default)?.id ?? categories[0]?.id ?? "general",
  );
  const [saveDir, setSaveDir] = useState(
    settings?.default_download_dir ?? "",
  );
  const [saveDirEdited, setSaveDirEdited] = useState(false);
  const [queueId, setQueueId] = useState<string>(
    queues.find((q) => q.is_default)?.id ?? queues[0]?.id ?? "main",
  );
  const [maxSegments, setMaxSegments] = useState<number>(
    settings?.default_segments_per_download ?? 8,
  );

  // Probe state
  const [probing, setProbing] = useState(false);
  const [probeInfo, setProbeInfo] = useState<ProbeInfoDto | null>(null);
  const [probeErr, setProbeErr] = useState(false);

  // Collapsible advanced
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [authKind, setAuthKind] = useState<"none" | "basic" | "digest">("none");
  const [authUser, setAuthUser] = useState("");
  const [authPass, setAuthPass] = useState("");
  const [referer, setReferer] = useState("");
  const [cookies, setCookies] = useState("");
  const [rawHeaders, setRawHeaders] = useState("");
  const [checksumAlgo, setChecksumAlgo] = useState<ChecksumAlgo>("sha256");
  const [expectedChecksum, setExpectedChecksum] = useState("");
  const [submitting, setSubmitting] = useState(false);

  // Debounced URL probe
  useEffect(() => {
    const trimmed = url.trim();
    if (!/^https?:\/\/|^ftp:\/\//i.test(trimmed)) {
      setProbeInfo(null);
      setProbeErr(false);
      return;
    }

    let cancelled = false;
    const timer = window.setTimeout(async () => {
      setProbing(true);
      setProbeErr(false);
      try {
        const info = await ddmApi.probeUrl({
          url: trimmed,
          cookies: cookies.trim() || null,
          referer: referer.trim() || null,
        });
        if (cancelled) return;
        setProbeInfo(info);
        if (!filenameEdited && info.filename) {
          setFilename(info.filename);
          const inferred = inferCategoryId(info.filename, categories);
          if (inferred) {
            setCategoryId(inferred);
            const cat = categories.find((c) => c.id === inferred);
            if (!saveDirEdited && cat?.save_dir) {
              setSaveDir(cat.save_dir);
            }
          }
        }
      } catch {
        if (!cancelled) {
          setProbeInfo(null);
          setProbeErr(true);
        }
      } finally {
        if (!cancelled) setProbing(false);
      }
    }, 450);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [url, cookies, referer, filenameEdited, saveDirEdited, categories]);

  const handleCategoryChange = (nextId: string) => {
    setCategoryId(nextId);
    const cat = categories.find((c) => c.id === nextId);
    if (!saveDirEdited && cat?.save_dir) {
      setSaveDir(cat.save_dir);
    }
  };

  const parseHeaders = (): Record<string, string> => {
    const out: Record<string, string> = {};
    for (const line of rawHeaders.split(/\r?\n/)) {
      const idx = line.indexOf(":");
      if (idx > 0) {
        const k = line.slice(0, idx).trim();
        const v = line.slice(idx + 1).trim();
        if (k) out[k] = v;
      }
    }
    return out;
  };

  const handleSubmit = async (startImmediately: boolean) => {
    const trimmedUrl = url.trim();
    if (!trimmedUrl) return;
    setSubmitting(true);

    let auth: AuthConfig | null = null;
    if (authKind === "basic" && authUser.trim()) {
      auth = { kind: "basic", username: authUser.trim(), password: authPass };
    } else if (authKind === "digest" && authUser.trim()) {
      auth = { kind: "digest", username: authUser.trim(), password: authPass };
    }

    const req = buildDefaultRequest(trimmedUrl, {
      filename: filename.trim() || null,
      destination_dir: saveDir.trim() || null,
      category_id: categoryId || null,
      queue_id: queueId || null,
      max_segments: maxSegments,
      headers: parseHeaders(),
      cookies: cookies.trim() || null,
      referer: referer.trim() || null,
      auth,
      expected_checksum: expectedChecksum.trim() || null,
      checksum_algo: expectedChecksum.trim() ? checksumAlgo : null,
      start_immediately: startImmediately,
    });

    const added = await addDownload(req, startImmediately);
    setSubmitting(false);
    if (added) onClose();
  };

  return (
    <ModalShell
      title={dict.addModal.title}
      icon={<Link2 className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-xl"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {dict.addModal.cancel}
          </button>
          <button
            type="button"
            disabled={!url.trim() || submitting}
            onClick={() => handleSubmit(false)}
            className="inline-flex items-center gap-1.5 rounded-lg border border-sky-500/40 bg-sky-500/10 px-3.5 py-1.5 text-xs font-semibold text-sky-700 hover:bg-sky-500/20 disabled:opacity-40 dark:text-sky-300"
          >
            <Clock className="h-3.5 w-3.5" />
            {dict.addModal.addToQueue}
          </button>
          <button
            type="button"
            disabled={!url.trim() || submitting}
            onClick={() => handleSubmit(true)}
            className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-500 disabled:opacity-40"
          >
            <Play className="h-3.5 w-3.5 fill-current" />
            {dict.addModal.startNow}
          </button>
        </>
      }
    >
      <div className="space-y-4">
        {/* URL Input */}
        <div>
          <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
            {dict.addModal.urlLabel}
          </label>
          <input
            type="url"
            autoFocus
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder={dict.addModal.urlPlaceholder}
            className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
          />

          {/* Probe Status Bar */}
          {(probing || probeInfo || probeErr) && (
            <div className="mt-2 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-slate-200 bg-slate-50 px-3 py-2 text-[11px] dark:border-slate-800 dark:bg-slate-950">
              {probing ? (
                <span className="inline-flex items-center gap-1.5 text-sky-600 dark:text-sky-400">
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  {dict.addModal.probeLoading}
                </span>
              ) : probeInfo ? (
                <>
                  <div className="flex items-center gap-2">
                    <span className="rounded bg-sky-500/15 px-1.5 py-0.5 text-[10px] font-bold text-sky-600 uppercase dark:text-sky-400">
                      {probeInfo.protocol}
                    </span>
                    <span className="font-medium text-slate-700 dark:text-slate-200">
                      {formatBytes(probeInfo.total_size)}
                    </span>
                    {probeInfo.content_type && (
                      <span className="text-slate-400">
                        • {probeInfo.content_type}
                      </span>
                    )}
                  </div>
                  <span
                    className={`inline-flex items-center gap-1 font-medium ${
                      probeInfo.supports_range
                        ? "text-emerald-600 dark:text-emerald-400"
                        : "text-amber-600 dark:text-amber-400"
                    }`}
                  >
                    <ShieldCheck className="h-3.5 w-3.5" />
                    {probeInfo.supports_range
                      ? dict.addModal.resumableYes
                      : dict.addModal.resumableNo}
                  </span>
                </>
              ) : (
                <span className="text-amber-600 dark:text-amber-400">
                  {dict.addModal.probeError}
                </span>
              )}
            </div>
          )}
        </div>

        {/* File Name & Save Dir */}
        <div className="grid gap-3 sm:grid-cols-2">
          <div>
            <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
              {dict.addModal.filenameLabel}
            </label>
            <input
              type="text"
              value={filename}
              onChange={(e) => {
                setFilename(e.target.value);
                setFilenameEdited(true);
              }}
              placeholder="file.iso"
              className="w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
            />
          </div>
          <div>
            <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
              {dict.addModal.saveDirLabel}
            </label>
            <input
              type="text"
              value={saveDir}
              onChange={(e) => {
                setSaveDir(e.target.value);
                setSaveDirEdited(true);
              }}
              className="w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
            />
          </div>
        </div>

        {/* Category, Queue & Connections */}
        <div className="grid gap-3 sm:grid-cols-3">
          <div>
            <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
              {dict.addModal.categoryLabel}
            </label>
            <select
              value={categoryId}
              onChange={(e) => handleCategoryChange(e.target.value)}
              className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
            >
              {categories.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          </div>

          <div>
            <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
              {dict.addModal.queueLabel}
            </label>
            <select
              value={queueId}
              onChange={(e) => setQueueId(e.target.value)}
              className="w-full rounded-lg border border-slate-300 bg-white px-2.5 py-1.5 text-xs text-slate-900 outline-none focus:border-sky-500 dark:border-slate-700 dark:bg-slate-950 dark:text-slate-100"
            >
              {queues.map((q) => (
                <option key={q.id} value={q.id}>
                  {q.name}
                </option>
              ))}
            </select>
          </div>

          <div>
            <div className="mb-1 flex items-center justify-between text-xs font-medium text-slate-700 dark:text-slate-300">
              <span>{dict.addModal.connectionsLabel}</span>
              <span className="font-mono font-bold text-sky-500">
                {maxSegments}
              </span>
            </div>
            <input
              type="range"
              min={1}
              max={32}
              value={maxSegments}
              onChange={(e) => setMaxSegments(Number(e.target.value))}
              className="mt-1.5 w-full accent-sky-500"
            />
          </div>
        </div>

        {/* Collapsible Auth / Headers / Cookies / Checksum */}
        <div className="rounded-xl border border-slate-200 dark:border-slate-800">
          <button
            type="button"
            onClick={() => setShowAdvanced((v) => !v)}
            className="flex w-full items-center gap-2 px-3.5 py-2.5 text-left text-xs font-semibold text-slate-700 hover:bg-slate-50 dark:text-slate-200 dark:hover:bg-slate-800/50"
          >
            {showAdvanced ? (
              <ChevronDown className="h-3.5 w-3.5 text-sky-500" />
            ) : (
              <ChevronRight className="h-3.5 w-3.5 text-slate-400" />
            )}
            <span>{dict.addModal.advancedToggle}</span>
          </button>

          {showAdvanced && (
            <div className="space-y-3 border-t border-slate-200 p-3.5 dark:border-slate-800">
              <div className="grid gap-3 sm:grid-cols-3">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                    {dict.addModal.authType}
                  </label>
                  <select
                    value={authKind}
                    onChange={(e) =>
                      setAuthKind(e.target.value as "none" | "basic" | "digest")
                    }
                    className="w-full rounded-md border border-slate-300 bg-white px-2 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
                  >
                    <option value="none">{dict.addModal.authNone}</option>
                    <option value="basic">{dict.addModal.authBasic}</option>
                    <option value="digest">{dict.addModal.authDigest}</option>
                  </select>
                </div>
                {authKind !== "none" && (
                  <>
                    <div>
                      <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                        {dict.addModal.username}
                      </label>
                      <input
                        type="text"
                        value={authUser}
                        onChange={(e) => setAuthUser(e.target.value)}
                        className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
                      />
                    </div>
                    <div>
                      <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                        {dict.addModal.password}
                      </label>
                      <input
                        type="password"
                        value={authPass}
                        onChange={(e) => setAuthPass(e.target.value)}
                        className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
                      />
                    </div>
                  </>
                )}
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                    {dict.addModal.referer}
                  </label>
                  <input
                    type="text"
                    value={referer}
                    onChange={(e) => setReferer(e.target.value)}
                    placeholder="https://example.com/"
                    className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                    {dict.addModal.cookies}
                  </label>
                  <input
                    type="text"
                    value={cookies}
                    onChange={(e) => setCookies(e.target.value)}
                    placeholder="session=abc; token=xyz"
                    className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
                  />
                </div>
              </div>

              <div>
                <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                  {dict.addModal.customHeaders}
                </label>
                <textarea
                  rows={2}
                  value={rawHeaders}
                  onChange={(e) => setRawHeaders(e.target.value)}
                  placeholder="Authorization: Bearer ..."
                  className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
                />
              </div>

              <div className="grid gap-3 sm:grid-cols-3">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                    {dict.addModal.checksumAlgo}
                  </label>
                  <select
                    value={checksumAlgo}
                    onChange={(e) =>
                      setChecksumAlgo(e.target.value as ChecksumAlgo)
                    }
                    className="w-full rounded-md border border-slate-300 bg-white px-2 py-1.5 text-xs uppercase dark:border-slate-700 dark:bg-slate-950"
                  >
                    <option value="sha256">SHA-256</option>
                    <option value="sha1">SHA-1</option>
                    <option value="md5">MD5</option>
                  </select>
                </div>
                <div className="sm:col-span-2">
                  <label className="mb-1 block text-[11px] text-slate-500 dark:text-slate-400">
                    {dict.addModal.checksumExpected}
                  </label>
                  <input
                    type="text"
                    value={expectedChecksum}
                    onChange={(e) => setExpectedChecksum(e.target.value)}
                    placeholder="e3b0c44298fc1c149afbf4c8996fb924..."
                    className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
                  />
                </div>
              </div>
            </div>
          )}
        </div>
      </div>
    </ModalShell>
  );
}
