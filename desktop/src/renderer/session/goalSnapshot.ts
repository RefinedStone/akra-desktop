import { t } from "../../shared/i18n";
import { goalText } from "./goalText";
import {
  artifactChangeLabels, criterionSourceLabels, criterionStatusLabels, eventLabels, goalPhases,
  recoveryLabels, toolDenialLabels, toolReceiptLabels, toolReceiptLimitLabels, type Goal,
} from "./goalControl";

// Only project fields this client understands. Never put reply text in a parse error;
// JSON-RPC errors (including the code/data) are handled separately by JsonRpcClient.
type Read<T> = (value: unknown) => T;
function invalid(): never { throw new Error(t("session.goalUnreadable")); }
function text(value: unknown) { return typeof value === "string" ? value : invalid(); }
function id(value: unknown) { return text(value).trim() ? text(value) : invalid(); }
function flag(value: unknown) { return typeof value === "boolean" ? value : invalid(); }
function integer(value: unknown) { return typeof value === "number" && Number.isSafeInteger(value) ? value : invalid(); }
function count(value: unknown) { const n = integer(value); return n >= 0 ? n : invalid(); }
function optional<T>(read: Read<T>) { return (v: unknown) => v == null ? undefined : read(v); }
function nullable<T>(read: Read<T>) { return (v: unknown) => v == null ? v : read(v); }
function array<T>(read: Read<T>) { return (v: unknown) => Array.isArray(v) ? v.map(read) : invalid(); }
function named<T extends object>(labels: T) {
  return (v: unknown) => typeof v === "string" && Object.hasOwn(labels, v) ? v as keyof T : invalid();
}
function oneOf<const T extends string[]>(...values: T) {
  return (v: unknown) => typeof v === "string" && values.includes(v) ? v as T[number] : invalid();
}

function fields<T extends Record<string, Read<unknown>>>(schema: T) {
  return (value: unknown) => {
    if (!value || typeof value !== "object" || Array.isArray(value)) invalid();
    const result: Record<string, unknown> = {};
    for (const [name, read] of Object.entries(schema)) {
      const decoded = read(Object.hasOwn(value, name) ? (value as Record<string, unknown>)[name] : undefined);
      if (decoded !== undefined) result[name] = decoded;
    }
    return result as { [K in keyof T]: ReturnType<T[K]> };
  };
}

/** `names` 의 글을 화면의 말로 바꾼다. 그 code 는 `<이름>Text` 에 있다. */
function translated<T extends object>(read: Read<T>, ...names: (keyof T & string)[]): Read<T> {
  return (value) => {
    const result = read(value);
    for (const name of names) {
      const sent = result[name];
      if (typeof sent === "string") result[name] = goalText(sent, (value as Record<string, unknown>)[`${name}Text`]) as T[typeof name];
    }
    return result;
  };
}

const time = nullable(integer);
const task = fields({
  // Incomplete review drafts stay editable: empty text is not a valid *approval*,
  // but validation of an edit belongs to the host, not the list reader.
  id, title: text, dependsOn: array(text), acceptanceCriteria: array(text),
  scope: optional(text), deliverables: optional(array(text)),
});
const recovery = fields({
  state: named(recoveryLabels),
  nextAction: oneOf("observe", "wait", "review", "confirm", "stop", "continue", "none"),
  pageObservedAt: time, markerObservedAt: time, tunnelObservedAt: time, nextCheckAt: time, canStop: flag,
});
const capacity = fields({
  reason: oneOf("legacy", "unsupported", "unavailable", "stopped", "stale", "external", "full", "room", "managed", "waiting", "available"),
  token: optional(id), revision: optional(count), stopped: optional(flag),
  override: optional(flag), meter: optional(flag), meterStale: optional(flag),
  room: optional(count), managed: optional(count), total: optional(count), local: optional(count),
  ade: optional(count), used: nullable(count), external: nullable(count), waiting: optional(count),
});
const pull = fields({
  taskId: id, nextCheckAt: integer,
  link: fields({ repository: id, number: count, base: id, head: id, mergeIndex: count, reviewIndex: optional(count) }),
  receipt: nullable(fields({
    mergeCommit: id, mergedAt: integer, mergedBy: id, reviewer: nullable(id), observedAt: integer,
  })),
});
const verification = fields({
  unresolvedFailures: optional(array(count)),
  taskId: id, planVersion: optional(count), attempt: count, status: named(criterionStatusLabels),
  source: nullable(fields({ githubRepository: nullable(text) })), nextCheckAt: time,
  criteria: array(fields({ index: count, source: named(criterionSourceLabels), status: named(criterionStatusLabels) })),
});

const goal = translated(fields({
  id, revision: count, threadId: id, goal: text, phase: named(goalPhases), reason: text, backend: text, host: text,
  projectGate: optional(oneOf("wait", "broken")), planVersion: optional(count), sequence: optional(count),
  project: optional(fields({ id, after: optional(array(id)) })), backendId: optional(id),
  tasks: array(task), index: count, resumes: count, calls: count, available: flag,
  startedAt: integer, progressAt: integer, toolAt: time, responseAt: time,
  events: array(translated(fields({ at: integer, message: text, kind: optional(named(eventLabels)) }), "message")),
  planBeforeEdit: nullable(array(task)), planChangeReason: nullable(text), canEditPlan: optional(flag),
  hasActive: optional(flag), processUnconfirmed: optional(flag), pendingEvidence: optional(flag),
  approved: optional(flag), auto: optional(flag), verified: optional(flag), autoHandoff: optional(flag),
  handoffUsed: optional(flag), openingRoom: optional(flag),
  hostEvidence: optional(oneOf("legacy", "unknown", "active", "settled")),
  toolDenial: nullable(named(toolDenialLabels)), toolReceipt: optional(fields({
    state: named(toolReceiptLabels), observedAt: time, expiresAt: time,
    // An unknown advisory label does not invalidate the goal's mandatory state.
    limit: v => typeof v === "string" && Object.hasOwn(toolReceiptLimitLabels, v)
      ? v as keyof typeof toolReceiptLimitLabels : undefined,
  })),
  toolPending: optional(flag), toolRunning: optional(flag), answerProgressAt: time,
  userConfirmedFiles: optional(array(fields({ taskId: id, confirmedAt: integer, criteria: array(text) }))),
  verifiedCheckpointAt: time, artifactChange: nullable(named(artifactChangeLabels)),
  checkpoints: optional(array(text)), report: nullable(text), decisionQuestion: optional(id),
  decisions: optional(array(fields({ taskId: id, choice: text, reason: text }))),
  previousRooms: optional(array(id)),
  handoff: nullable(fields({
    to: id, stage: oneOf("prepared", "attaching", "unconfirmed", "ready"), receivedAt: time, verifiedAt: time,
  })),
  recovery: nullable(recovery), verification: nullable(verification),
  continuations: optional(array(fields({
    taskId: id, verification: nullable(fields({ result: oneOf("passed", "incomplete", "unconfirmed", "noProgress") })),
  }))),
  turnBlock: optional(fields({ goalId: id, global: flag, reason: id, canCheck: flag, canRetryNotSent: flag })),
  canRetryNotSent: optional(flag), manualConversationUrl: optional(text),
  probeAfter: time, remaining: optional(fields({ probes: count, reconnects: count, resumes: count, repairs: count, requests: optional(count), until: optional(integer) })),
  capacity: nullable(capacity), pull: nullable(pull), pullHistory: optional(array(pull)),
}), "reason", "planChangeReason", "host");

const snapshot = fields({
  goals: array(goal),
  projects: nullable(array(fields({ id, goals: array(id), done: count, cancelled: count, complete: flag }))),
  replayed: nullable(flag),
});
export type GoalSnapshot = ReturnType<typeof snapshot>;

export function parseGoalSnapshot(value: unknown): GoalSnapshot {
  const result = snapshot(value);
  if (new Set(result.goals.map(item => item.id)).size !== result.goals.length) invalid();
  for (const item of result.goals) {
    if (item.turnBlock && item.turnBlock.goalId !== item.id) invalid();
    if (new Set(item.tasks.map(task => task.id)).size !== item.tasks.length) invalid();
  }
  return result;
}

// Project and receipt metadata are not per-goal approval or execution signals.
// Keep the existing array consumer and the view's absent (rather than null) controls.
export function displayGoals(snapshot: GoalSnapshot): Goal[] {
  return snapshot.goals.map(({ project, backendId, capacity, pull, ...display }) => ({
    ...display,
    ...(capacity && { capacity }),
    ...(pull && { pull }),
  }));
}
