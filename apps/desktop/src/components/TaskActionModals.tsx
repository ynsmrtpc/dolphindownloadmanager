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
      icon={<ShieldCheck className="h-4 w-4" />}
      maxWidthClass="max-w-md"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
          >
            {dict.checksumModal.close}
          </button>
          <button
            type="button"
            disabled={!expectedHex.trim() || checking}
            onClick={handleVerify}
            className="h-8 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)] disabled:opacity-40"
          >
            {dict.checksumModal.verify}
          </button>
        </>
      }
    >
      <div className="space-y-3">
        <div>
          <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
            {dict.checksumModal.algo}
          </label>
          <select
            value={algo}
            onChange={(e) => setAlgo(e.target.value as ChecksumAlgo)}
            className="ddm-input uppercase"
          >
            <option value="sha256">SHA-256</option>
            <option value="sha1">SHA-1</option>
            <option value="md5">MD5</option>
          </select>
        </div>

        <div>
          <label className="mb-1 block text-[11px] font-medium text-[var(--text-secondary)]">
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
            className="ddm-input font-mono text-[11px]"
          />
        </div>

        {result !== null && (
          <div
            className={`flex items-center gap-2 rounded-md border px-3 py-2 text-xs font-medium ${
              result
                ? "border-[var(--status-success)]/30 bg-[var(--status-success-bg)] text-[var(--status-success)]"
                : "border-[var(--status-danger)]/30 bg-[var(--status-danger-bg)] text-[var(--status-danger)]"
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
      icon={<Gauge className="h-4 w-4" />}
      maxWidthClass="max-w-sm"
      onClose={onClose}
      footer={
        <>
          <button
            type="button"
            onClick={onClose}
            className="h-8 rounded-md border border-[var(--border-control)] bg-[var(--bg-surface)] px-3.5 text-xs font-medium text-[var(--text-secondary)] hover:bg-[var(--bg-surface-hover)] hover:text-[var(--text-primary)]"
          >
            {dict.taskSpeedModal.cancel}
          </button>
          <button
            type="button"
            onClick={handleApply}
            className="h-8 rounded-md bg-[var(--accent-solid)] px-3.5 text-xs font-medium text-white hover:bg-[var(--accent-solid-hover)]"
          >
            {dict.taskSpeedModal.apply}
          </button>
        </>
      }
    >
      <div>
        <label className="mb-1.5 block text-[11px] font-medium text-[var(--text-secondary)]">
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
          className="ddm-input tabular-nums"
        />
      </div>
    </ModalShell>
  );
}
