import { useEffect, useState } from "react";
import { CalendarClock, Play, Plus, Save, Square, Trash2 } from "lucide-react";
import { getDict } from "../i18n";
import { useDdmStore } from "../stores/useDdmStore";
import type { DownloadQueue, PostAction } from "../types/ddm";
import { normalizeTimeForRust, timeInputFromRust } from "../utils/format";
import { ModalShell } from "./ui/ModalShell";

export function SchedulerModal({
  initialQueueId,
  onClose,
}: {
  initialQueueId?: string;
  onClose: () => void;
}) {
  const lang = useDdmStore((s) => s.lang);
  const queues = useDdmStore((s) => s.queues);
  const activeQueues = useDdmStore((s) => s.activeQueues);
  const saveQueue = useDdmStore((s) => s.saveQueue);
  const deleteQueue = useDdmStore((s) => s.deleteQueue);
  const startQueue = useDdmStore((s) => s.startQueue);
  const stopQueue = useDdmStore((s) => s.stopQueue);

  const dict = getDict(lang);

  const [selectedId, setSelectedId] = useState<string>(
    initialQueueId ?? queues[0]?.id ?? "main",
  );
  const [draft, setDraft] = useState<DownloadQueue | null>(null);
  const [speedKb, setSpeedKb] = useState("");
  const [cmdPath, setCmdPath] = useState("");
  const [cmdArgs, setCmdArgs] = useState("");

  useEffect(() => {
    const found = queues.find((q) => q.id === selectedId) ?? queues[0];
    if (found) {
      setDraft(structuredClone(found));
      setSpeedKb(
        found.speed_limit_bps ? String(Math.round(found.speed_limit_bps / 1024)) : "",
      );
      if (found.post_action.kind === "run_command") {
        setCmdPath(found.post_action.command);
        setCmdArgs(found.post_action.args.join(" "));
      } else {
        setCmdPath("");
        setCmdArgs("");
      }
    }
  }, [selectedId, queues]);

  const handleNewQueue = () => {
    const id = `queue-${Date.now().toString(36)}`;
    const fresh: DownloadQueue = {
      id,
      name: `Queue ${queues.length + 1}`,
      max_concurrent: 2,
      speed_limit_bps: null,
      schedule: {
        enabled: false,
        start_time: "01:00:00",
        stop_time: "06:00:00",
        days_of_week: [1, 2, 3, 4, 5, 6, 7],
        start_on_launch: false,
      },
      post_action: { kind: "none" },
      is_default: false,
      created_at: new Date().toISOString(),
    };
    setDraft(fresh);
    setSelectedId(id);
    setSpeedKb("");
    setCmdPath("");
    setCmdArgs("");
  };

  const toggleDay = (day: number) => {
    if (!draft) return;
    const exists = draft.schedule.days_of_week.includes(day);
    const nextDays = exists
      ? draft.schedule.days_of_week.filter((d) => d !== day)
      : [...draft.schedule.days_of_week, day].sort((a, b) => a - b);
    setDraft({
      ...draft,
      schedule: { ...draft.schedule, days_of_week: nextDays },
    });
  };

  const handleSave = async () => {
    if (!draft) return;
    const kbVal = Number(speedKb.trim());
    const speed_limit_bps =
      speedKb.trim() && !Number.isNaN(kbVal) && kbVal > 0
        ? Math.round(kbVal * 1024)
        : null;

    let post_action: PostAction = draft.post_action;
    if (draft.post_action.kind === "run_command") {
      post_action = {
        kind: "run_command",
        command: cmdPath.trim(),
        args: cmdArgs
          .split(/\s+/)
          .map((s) => s.trim())
          .filter(Boolean),
      };
    }

    await saveQueue({
      ...draft,
      speed_limit_bps,
      post_action,
    });
  };

  const isRunning = draft ? Boolean(activeQueues[draft.id]) : false;

  return (
    <ModalShell
      title={dict.schedulerModal.title}
      icon={<CalendarClock className="h-4.5 w-4.5" />}
      maxWidthClass="max-w-3xl"
      onClose={onClose}
      footer={
        <button
          type="button"
          onClick={onClose}
          className="rounded-lg border border-slate-300 px-3.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
        >
          {dict.schedulerModal.close}
        </button>
      }
    >
      <div className="grid gap-4 md:grid-cols-12">
        {/* Queue List */}
        <div className="space-y-2 md:col-span-4">
          <div className="flex items-center justify-between">
            <span className="text-xs font-semibold text-slate-600 dark:text-slate-300">
              {dict.schedulerModal.queues}
            </span>
            <button
              type="button"
              onClick={handleNewQueue}
              className="inline-flex items-center gap-1 rounded-md bg-sky-600 px-2 py-1 text-[11px] font-semibold text-white hover:bg-sky-500"
            >
              <Plus className="h-3 w-3" />
              {dict.schedulerModal.newQueue}
            </button>
          </div>

          <div className="space-y-1">
            {queues.map((q) => {
              const active = Boolean(activeQueues[q.id]);
              return (
                <button
                  key={q.id}
                  type="button"
                  onClick={() => setSelectedId(q.id)}
                  className={`flex w-full items-center justify-between rounded-lg border px-3 py-2 text-left text-xs transition ${
                    selectedId === q.id
                      ? "border-sky-500 bg-sky-500/10 font-semibold text-sky-600 dark:text-sky-300"
                      : "border-slate-200 hover:bg-slate-50 dark:border-slate-800 dark:hover:bg-slate-800/60"
                  }`}
                >
                  <span className="truncate">{q.name}</span>
                  <span
                    className={`h-2 w-2 shrink-0 rounded-full ${
                      active ? "bg-emerald-500" : "bg-slate-400 dark:bg-slate-600"
                    }`}
                  />
                </button>
              );
            })}
          </div>
        </div>

        {/* Queue Editor */}
        {draft && (
          <div className="space-y-4 rounded-xl border border-slate-200 bg-slate-50/70 p-4 md:col-span-8 dark:border-slate-800 dark:bg-slate-950/70">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                {isRunning ? (
                  <button
                    type="button"
                    onClick={() => stopQueue(draft.id)}
                    className="inline-flex items-center gap-1.5 rounded-lg bg-amber-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-amber-500"
                  >
                    <Square className="h-3 w-3 fill-current" />
                    {dict.schedulerModal.stopNow}
                  </button>
                ) : (
                  <button
                    type="button"
                    onClick={() => startQueue(draft.id)}
                    className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-emerald-500"
                  >
                    <Play className="h-3 w-3 fill-current" />
                    {dict.schedulerModal.startNow}
                  </button>
                )}
              </div>

              <div className="flex items-center gap-2">
                {!draft.is_default && (
                  <button
                    type="button"
                    onClick={() => deleteQueue(draft.id)}
                    className="inline-flex items-center gap-1 rounded-lg border border-rose-500/30 px-2.5 py-1.5 text-xs font-medium text-rose-600 hover:bg-rose-50 dark:text-rose-400 dark:hover:bg-rose-950/40"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                    {dict.schedulerModal.deleteQueue}
                  </button>
                )}
                <button
                  type="button"
                  onClick={handleSave}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-sky-500"
                >
                  <Save className="h-3.5 w-3.5" />
                  {dict.schedulerModal.saveQueue}
                </button>
              </div>
            </div>

            <div className="grid gap-3 sm:grid-cols-3">
              <div>
                <label className="mb-1 block text-[11px] text-slate-500">
                  {dict.schedulerModal.queueName}
                </label>
                <input
                  type="text"
                  value={draft.name}
                  onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                  className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                />
              </div>
              <div>
                <label className="mb-1 block text-[11px] text-slate-500">
                  {dict.schedulerModal.maxConcurrent}
                </label>
                <input
                  type="number"
                  min={1}
                  max={16}
                  value={draft.max_concurrent}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      max_concurrent: Math.max(1, Number(e.target.value) || 1),
                    })
                  }
                  className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                />
              </div>
              <div>
                <label className="mb-1 block text-[11px] text-slate-500">
                  {dict.schedulerModal.speedLimitKb}
                </label>
                <input
                  type="number"
                  min={0}
                  value={speedKb}
                  onChange={(e) => setSpeedKb(e.target.value)}
                  placeholder="∞"
                  className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                />
              </div>
            </div>

            {/* Schedule Controls */}
            <div className="space-y-3 border-t border-slate-200 pt-3 dark:border-slate-800">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <label className="flex items-center gap-2 text-xs font-semibold text-slate-700 dark:text-slate-200">
                  <input
                    type="checkbox"
                    checked={draft.schedule.enabled}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        schedule: {
                          ...draft.schedule,
                          enabled: e.target.checked,
                        },
                      })
                    }
                    className="accent-sky-500"
                  />
                  {dict.schedulerModal.scheduleEnabled}
                </label>

                <label className="flex items-center gap-2 text-xs text-slate-600 dark:text-slate-300">
                  <input
                    type="checkbox"
                    checked={draft.schedule.start_on_launch}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        schedule: {
                          ...draft.schedule,
                          start_on_launch: e.target.checked,
                        },
                      })
                    }
                    className="accent-sky-500"
                  />
                  {dict.schedulerModal.startOnLaunch}
                </label>
              </div>

              <div className="grid gap-3 sm:grid-cols-2">
                <div>
                  <label className="mb-1 block text-[11px] text-slate-500">
                    {dict.schedulerModal.startTime}
                  </label>
                  <input
                    type="time"
                    value={timeInputFromRust(draft.schedule.start_time)}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        schedule: {
                          ...draft.schedule,
                          start_time: normalizeTimeForRust(e.target.value),
                        },
                      })
                    }
                    className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-[11px] text-slate-500">
                    {dict.schedulerModal.stopTime}
                  </label>
                  <input
                    type="time"
                    value={timeInputFromRust(draft.schedule.stop_time)}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        schedule: {
                          ...draft.schedule,
                          stop_time: normalizeTimeForRust(e.target.value),
                        },
                      })
                    }
                    className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>
              </div>

              <div>
                <div className="mb-1.5 text-[11px] text-slate-500">
                  {dict.schedulerModal.daysOfWeek}
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {dict.schedulerModal.days.map((dayLabel, idx) => {
                    const isoDay = idx + 1;
                    const active = draft.schedule.days_of_week.includes(isoDay);
                    return (
                      <button
                        key={isoDay}
                        type="button"
                        onClick={() => toggleDay(isoDay)}
                        className={`rounded-md border px-2.5 py-1 text-[11px] font-medium transition ${
                          active
                            ? "border-sky-500 bg-sky-500/15 text-sky-600 dark:text-sky-300"
                            : "border-slate-300 text-slate-500 dark:border-slate-700 dark:text-slate-400"
                        }`}
                      >
                        {dayLabel}
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>

            {/* Post-Queue Action */}
            <div className="space-y-2 border-t border-slate-200 pt-3 dark:border-slate-800">
              <label className="block text-[11px] text-slate-500">
                {dict.schedulerModal.postAction}
              </label>
              <select
                value={draft.post_action.kind}
                onChange={(e) => {
                  const kind = e.target.value as PostAction["kind"];
                  const nextAction: PostAction =
                    kind === "run_command"
                      ? { kind: "run_command", command: cmdPath, args: [] }
                      : { kind: kind as Exclude<PostAction["kind"], "run_command"> };
                  setDraft({ ...draft, post_action: nextAction });
                }}
                className="w-full rounded-md border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-900"
              >
                <option value="none">{dict.postActions.none}</option>
                <option value="open_folder">{dict.postActions.open_folder}</option>
                <option value="run_command">{dict.postActions.run_command}</option>
                <option value="shutdown_system">
                  {dict.postActions.shutdown_system}
                </option>
                <option value="sleep_system">{dict.postActions.sleep_system}</option>
                <option value="exit_app">{dict.postActions.exit_app}</option>
              </select>

              {draft.post_action.kind === "run_command" && (
                <div className="grid gap-2 sm:grid-cols-2">
                  <input
                    type="text"
                    value={cmdPath}
                    onChange={(e) => setCmdPath(e.target.value)}
                    placeholder={dict.schedulerModal.commandPath}
                    className="rounded-md border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                  <input
                    type="text"
                    value={cmdArgs}
                    onChange={(e) => setCmdArgs(e.target.value)}
                    placeholder={dict.schedulerModal.commandArgs}
                    className="rounded-md border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-900"
                  />
                </div>
              )}
            </div>
          </div>
        )}
      </div>
    </ModalShell>
  );
}
