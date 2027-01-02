import { locale, t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { useState } from "react";
import { goalMoves, pullCriteria } from "../session/goalMoves";
import type { Goal, GoalCommand, HostCapacity } from "../session/goalControl";

type Props = { goal: Goal; send(input: GoalCommand): Promise<boolean> };
const reasons: Record<HostCapacity["reason"], string> = {
  legacy: t("work.capacityLegacy"), unsupported: t("work.capacityUnsupported"),
  unavailable: t("work.capacityUnavailable"), stopped: t("work.capacityStopped"),
  stale: t("work.capacityStale"), external: t("work.capacityExternal"),
  full: t("work.capacityFull"), room: t("work.capacityRoom"), managed: t("work.capacityManaged"),
  waiting: t("work.capacityWaiting"), available: t("work.capacityAvailable"),
};

export function GoalHost({ goal, send }: Props) {
  const c = goal.capacity;
  const [room, setRoom] = useState(String(c?.room ?? 1));
  const [managed, setManaged] = useState(String(c?.managed ?? 1));
  const [total, setTotal] = useState(String(c?.total ?? 1));
  if (!c) return null;
  if (!c.token || c.revision === undefined) return <small>{reasons[c.reason]}</small>;
  const limits = { room: Number(room), managed: Number(managed), total: Number(total) };
  const valid = Object.values(limits).every(n => Number.isInteger(n) && n >= 1 && n <= 1024)
    && limits.room <= limits.managed && limits.managed <= limits.total;
  async function change(operation: "limits" | "reset" | "stop" | "resume") {
    if (!c?.token || c.revision === undefined) return;
    const request = {
      stop: t("work.stopHint"),
      resume: t("work.resumeHint"),
      limits: t("work.limitsHint", { room, managed, total }),
      reset: t("work.resetHint"),
    };
    if (await askConfirm(t("work.askCapacity", { host: goal.host, what: request[operation] }), t("work.apply"))) {
      void send({ action: "capacity", id: goal.id, revision: goal.revision, confirmed: true,
        token: c.token, hostRevision: c.revision, operation, ...(operation === "limits" ? limits : {}) });
    }
  }
  return <div className="goal-host" data-testid="goal-capacity">
    <div className="goal-actions">
      <strong>{goal.host} · {reasons[c.reason]}</strong>
      <span>{t("work.capacityNow", { local: c.local ?? "", room: c.room ?? "", ade: c.ade ?? "", managed: c.managed ?? "", used: c.meterStale || c.used == null ? "?" : c.used, total: c.total ?? "" })}</span>
      <button type="button" className={c.stopped ? undefined : "goal-danger"} onClick={() => change(c.stopped ? "resume" : "stop")}>
        {c.stopped ? t("work.resumeAssign") : t("work.stopAssign")}</button>
    </div>
    {c.stopped && c.meterStale && <small>{t("work.loadExpired")}</small>}
    <details>
      <summary>{t("work.capacitySummary", { waiting: c.waiting ?? "", external: c.meterStale || c.external == null ? t("common.unknown") : c.external })}</summary>
      <p>{t("work.capacityUse", { limits: c.override ? t("work.userSetting") : t("work.hostDefault"), meter: c.meter ? t("work.meterIncluded") : t("work.meterHostOnly") })}</p>
      <div className="goal-actions">
        <label>{t("work.roomLimit")} <input type="number" min={1} max={1024} value={room} onChange={e => setRoom(e.target.value)} /></label>
        <label>ADE M <input type="number" min={1} max={1024} value={managed} onChange={e => setManaged(e.target.value)} /></label>
        <label>{t("work.wholeHost")} <input type="number" min={1} max={1024} value={total} onChange={e => setTotal(e.target.value)} /></label>
        <button type="button" disabled={!valid} onClick={() => change("limits")}>{t("work.applyLimits")}</button>
        {c.override && <button type="button" onClick={() => change("reset")}>{t("work.restoreDefault")}</button>}
      </div>
      {!valid && <p>{t("work.limitsRange")}</p>}
      <small>{t("work.sharedHint")}</small>
    </details>
  </div>;
}

/** 연결한 PR 은 늘 보인다. 연결하는 칸은 메뉴에서 열 때만 보인다. */
export function GoalPullControl({ goal, send, open }: Props & { open: boolean }) {
  const task = goal.tasks[goal.index];
  const current = goal.pull;
  const previous = current ?? goal.pullHistory?.at(-1);
  const receipt = previous?.receipt;
  const criteria = task?.acceptanceCriteria ?? [];
  const choices = pullCriteria(goal);
  const editing = open && choices && goalMoves(goal).menu.includes("linkPr");
  const [repo, setRepo] = useState(current?.link.repository ?? "");
  const [enteredNumber, setNumber] = useState(current ? String(current.link.number) : "");
  const number = choices?.number ?? enteredNumber;
  const [head, setHead] = useState(current?.link.head ?? "");
  const [base, setBase] = useState(current?.link.base ?? "");
  const [selectedMerge, setMerge] = useState(String(current?.link.mergeIndex ?? ""));
  const [selectedReview, setReview] = useState(String(current?.link.reviewIndex ?? ""));
  // A plan can arrive while this panel is already open. Only free selections are local state.
  const merge = String(choices?.mergeIndex ?? selectedMerge);
  const review = String(choices?.reviewIndex ?? selectedReview);
  if (!editing && !previous) return null;
  const valid = choices && /^[\w.-]+\/[\w.-]+$/.test(repo) && /^[a-f\d]{40}$/i.test(head) && base.trim()
    && Number.isSafeInteger(Number(number)) && Number(number) > 0 && review !== merge
    && choices.merge.some(x => String(x.i) === merge)
    && (review === "" ? choices.reviewIndex === undefined : choices.review.some(x => String(x.i) === review));
  async function connect() {
    if (!valid || !await askConfirm([`${repo}#${number} → ${base}`, head, t("work.mergeConditionIs", { condition: criteria[Number(merge)]! }),
      review !== "" && t("work.approvalConditionIs", { condition: criteria[Number(review)]! }),
      t("work.linkPrHint")].filter(Boolean).join("\n"), t("common.connect"))) return;
    void send({ action: "linkPr", id: goal.id, revision: goal.revision, confirmed: true,
      link: { repository: repo, number: Number(number), head: head.toLowerCase(), base: base.trim(),
        mergeIndex: Number(merge), ...(review !== "" ? { reviewIndex: Number(review) } : {}) } });
  }
  return <div className="goal-host">
    {previous && <div>
      <strong>{previous.taskId} · {previous.link.repository}#{previous.link.number} → {previous.link.base}</strong>
      {receipt && <p>{[t("work.mergeConfirmed", { commit: receipt.mergeCommit.slice(0, 12), person: receipt.mergedBy, time: new Date(receipt.mergedAt).toLocaleString(locale()) }),
        previous.link.reviewIndex != null && t("work.approvedBy", { person: receipt.reviewer ?? t("common.unknown") })].filter(Boolean).join(" · ")}</p>}
      {current && goal.phase === "blocked" && <small>{t("work.nextLookup", { time: new Date(current.nextCheckAt).toLocaleTimeString(locale()) })}</small>}
    </div>}
    {editing && <div className="goal-form">
      <strong>{current ? t("work.editPrLink") : t("work.usePr")}</strong>
      <div className="goal-actions">
        <label>{t("work.repository")} <input value={repo} placeholder="owner/repo" onChange={e => setRepo(e.target.value)} /></label>
        <label>{t("work.prNumber")} <input type="number" min={1} readOnly={!!choices.number} value={number} onChange={e => setNumber(e.target.value)} /></label>
        <label>{t("work.targetBranch")} <input value={base} onChange={e => setBase(e.target.value)} /></label>
        <label>{t("work.reviewedHead")} <input value={head} maxLength={40} onChange={e => setHead(e.target.value)} /></label>
        <label>{t("work.mergeCondition")} <select value={merge} disabled={choices.mergeIndex !== undefined} onChange={e => setMerge(e.target.value)}>
          {choices.mergeIndex === undefined && <option value="">{t("work.choose")}</option>}
          {choices.merge.map(x => <option key={x.i} value={x.i}>{x.text}</option>)}
        </select></label>
        <label>{t("work.approvalCondition")} <select value={review} disabled={choices.reviewIndex !== undefined} onChange={e => setReview(e.target.value)}>
          {choices.reviewIndex === undefined && <option value="">{t("work.notRequired")}</option>}
          {choices.review.map(x => <option key={x.i} value={x.i}>{x.text}</option>)}
        </select></label>
        <button type="button" disabled={!valid} onClick={connect}>{t("work.confirmPrLink")}</button>
      </div>
    </div>}
  </div>;
}
