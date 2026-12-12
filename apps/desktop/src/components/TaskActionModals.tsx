import { useState } from "react";
import { CheckCircle2, Gauge, ShieldCheck, XCircle } from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type { ChecksumAlgo } from "../types/ddm";
import { ModalShell } from "./ui/ModalShell";

export function ChecksumVerifyModal({
  taskId,
  onClose,
}: {
  taskId: string;
  onClose: () => void;
}) {
  const lang = useDdmStore((s) => s.lang);
  const task = useDdmStore((s) => s.tasks.find((t) => t.id === taskId));
  const verifyChecksum = useDdmStore((s) => s.verifyChecksum);
  const dict = getDict(lang);

  const [algo, setAlgo] = useState<ChecksumAlgo>(task?.checksum_algo ?? "sha256");
  const [expectedHex, setExpectedHex] = useState(task?.expected_checksum ?? "");
  const [result, setResult] = useState<boolean | null>(null);
  const [checking, setChecking] = useState(false);

  if (!task) return null;

  const handleVerify = async () => {
    if (!expectedHex.trim()) return;
    setChecking(true);
    const ok = await verifyChecksum(task.id, algo, expectedHex.trim());
    setResult(ok);
    setChecking(false);
  };

  return (
    <ModalShell
      title={`${dict.checksumModal.title} — ${task.filename}`}
      icon={<ShieldCheck className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-md"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {dict.checksumModal.close}
          </button>
          <button
            type="button"
            disabled={!expectedHex.trim() || checking}
            onClick={handleVerify}
            className="rounded-lg bg-sky-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-500 disabled:opacity-40"
          >
            {dict.checksumModal.verify}
          </button>
        </>
      }
    >
      <div className="space-y-3">
        <div>
          <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
            {dict.checksumModal.algo}
          </label>
          <select
            value={algo}
            onChange={(e) => setAlgo(e.target.value as ChecksumAlgo)}
            className="w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 text-xs uppercase dark:border-slate-700 dark:bg-slate-950"
          >
            <option value="sha256">SHA-256</option>
            <option value="sha1">SHA-1</option>
            <option value="md5">MD5</option>
          </select>
        </div>

        <div>
          <label className="mb-1 block text-xs font-medium text-slate-700 dark:text-slate-300">
            {dict.checksumModal.expectedHex}
          </label>
          <input
            type="text"
            autoFocus
            value={expectedHex}
            onChange={(e) => {
              setExpectedHex(e.target.value);
              setResult(null);
            }}
            className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
          />
        </div>

        {result !== null && (
          <div
            className={`flex items-center gap-2 rounded-lg border px-3 py-2 text-xs font-medium ${
              result
                ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-600 dark:text-emerald-300"
                : "border-rose-500/30 bg-rose-500/10 text-rose-600 dark:text-rose-300"
            }`}
          >
            {result ? (
              <CheckCircle2 className="h-4 w-4 shrink-0" />
            ) : (
              <XCircle className="h-4 w-4 shrink-0" />
            )}
            <span>
              {result ? dict.checksumModal.match : dict.checksumModal.mismatch}
            </span>
          </div>
        )}
      </div>
    </ModalShell>
  );
}

export function TaskSpeedLimitModal({
  taskId,
  onClose,
}: {
  taskId: string;
  onClose: () => void;
}) {
  const lang = useDdmStore((s) => s.lang);
  const task = useDdmStore((s) => s.tasks.find((t) => t.id === taskId));
  const setTaskSpeedLimit = useDdmStore((s) => s.setTaskSpeedLimit);
  const dict = getDict(lang);

  const [kbInput, setKbInput] = useState(
    task?.speed_limit_bps ? String(Math.round(task.speed_limit_bps / 1024)) : "",
  );

  if (!task) return null;

  const handleApply = async () => {
    const val = Number(kbInput.trim());
    const limitBps =
      !kbInput.trim() || Number.isNaN(val) || val <= 0
        ? null
        : Math.round(val * 1024);
    await setTaskSpeedLimit(task.id, limitBps);
    onClose();
  };

  return (
    <ModalShell
      title={`${dict.taskSpeedModal.title} — ${task.filename}`}
      icon={<Gauge className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-sm"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
          >
            {dict.taskSpeedModal.cancel}
          </button>
          <button
            type="button"
            onClick={handleApply}
            className="rounded-lg bg-sky-600 px-4 py-1.5 text-xs font-semibold text-white hover:bg-sky-500"
          >
            {dict.taskSpeedModal.apply}
          </button>
        </>
      }
    >
      <div>
        <label className="mb-1.5 block text-xs font-medium text-slate-700 dark:text-slate-300">
          {dict.taskSpeedModal.limitLabel}
        </label>
        <input
          type="number"
          min={0}
          autoFocus
          value={kbInput}
          onChange={(e) => setKbInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") handleApply();
          }}
          placeholder="2048"
          className="w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-xs dark:border-slate-700 dark:bg-slate-950"
        />
      </div>
    </ModalShell>
  );
}
