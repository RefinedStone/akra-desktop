import type { PieceRef, ReadPiece, ProjectCandidate } from "./projectContext";

/**
 * Akra 에게 맡긴 일의 Gateway 계약이다 (plan 65, #4436). 정본은 Rust 의 `akra_work_host_port.rs` 와 `domain/akra_work` 이고,
 * 두 쪽의 시험이 `tests/fixtures/akra_work_contract_v1.json` 을 함께 읽는다. 시각은 epoch 밀리초이다.
 */
export const AKRA_WORK_METHODS = {
  say: "akra/work/say",
  answer: "akra/work/answer",
  stop: "akra/work/stop",
  read: "akra/work/read",
  listen: "akra/work/listen",
  throw: "akra/dots/throw",
  throws: "akra/dots/throws",
  look: "akra/dots/look",
  readEngines: "akra/engines/read",
  updateEngines: "akra/engines/update",
} as const;
/** 알림이다. 내용은 없다. `read` 로 다시 읽는다. */
export const AKRA_WORK_CHANGED = "akra/work/changed";

export const WORK_STAGES = ["deciding", "doing", "checking", "done", "stopped"] as const;
export const CHUNK_STATES = ["waiting", "building", "checking", "fixing", "merged", "dropped"] as const;
/** 알아낸 것의 표시이다: 아직 모름, 맞음, 아님, 사람이 볼 것. 진행 상태가 아니다. */
export const ROW_MARKS = ["open", "yes", "no", "attention"] as const;
/** Akra 가 지금 듣고 있거나, 마지막으로 들으려다 답하지 못했다. */
export const LISTENING = ["now", "failed"] as const;
export const ENGINES = ["dot", "codex", "claude", "tunnel"] as const;
/** 봇의 역할과 시도의 상태이다. 구조 보기만 쓴다. */
export const BOT_ROLES = ["plan", "split", "build", "review", "explore", "research", "read"] as const;
export const ATTEMPT_STATES = ["deferred", "sending", "thrown", "looking", "again", "quiet", "passed", "moved", "dropped", "failed"] as const;
export type WorkStage = (typeof WORK_STAGES)[number];
export type ChunkState = (typeof CHUNK_STATES)[number];
export type RowMark = (typeof ROW_MARKS)[number];
export type Engine = (typeof ENGINES)[number];

export interface ProjectKey { readonly id: string; readonly generation: number }
export interface PartId { readonly number: number; readonly order: number }
export interface SpeechPart {
  readonly id: PartId;
  readonly version: number;
  readonly text: string;
  readonly occurrence: number;
  readonly project: ProjectKey | null;
  readonly state: "assigned" | "answered" | "asking" | "unheard" | "stopped";
  readonly workId: string | null;
  readonly candidates?: readonly { readonly project: ProjectKey; readonly name: string | null }[];
}
export interface ProjectView extends ProjectKey {
  readonly name: string | null;
  readonly state: "deciding" | "working" | "idle";
  readonly reason: "place" | "answer" | "budget" | "repository" | "cycleOff" | "notStarted" | "unreadable" | null;
  readonly workIds: readonly string[];
}
export interface AssignPart {
  readonly partId: PartId;
  readonly version: number;
  readonly project: ProjectKey;
  readonly previous: StopParams | null;
}

export interface AssignmentParams extends SayParams { readonly assignment: AssignPart }
export interface SayParams {
  readonly text: string;
  readonly workspace: string | null;
  /** 후보의 단추로 고른 프로젝트이다. `text` 는 그 단추의 글이다. */
  readonly projectId?: string;
  /** 그 단추로 물은 말의 번호이다. */
  readonly questionNumber?: number;
}
export interface StopParams { readonly workId: string; readonly revision: number }
export interface StopResult { readonly workId: string }
export interface AnswerParams { readonly workId: string; readonly questionId: string; readonly optionId: string }
/** `say` 와 `answer` 의 답이다. */
export interface SayResult { readonly number: number }
/** `after` 뒤의 말만 받는다. 처음에는 0 이다. 일은 늘 모두 받는다. */
export interface ReadParams { readonly after: number }
export interface ModelFailure {
  readonly stage: (typeof BOT_ROLES)[number];
  readonly kind: "notSent" | "unknown" | "failed";
  readonly reason: "unavailable" | "quota" | "transient" | "interrupted" | "needs_human" | "rejected" | "result_invalid" | "unknown";
}
export interface ReadResult {
  /** V3 에서만 함께 보낸다. 빈 탭과 옛 Gateway 를 구별한다. */
  readonly projects?: readonly ProjectView[];
  readonly others?: { readonly count: number; readonly working: number };
  readonly lockChanges?: number;
  readonly parts?: readonly SpeechPart[];
  /** 이번에 폴더를 가린 사람의 말 번호별 SHA-256 지문. UTF-8 JSON [text, 원래 workspace]를 쓴다. */
  readonly deliveryProofs?: Readonly<Record<number, string>>;
  readonly said: readonly Said[];
  readonly works: readonly WorkView[];
  /** 이 Gateway 가 말을 듣고 답한다. 없으면 (옛 Gateway 도) 말을 적기만 한다. */
  readonly answering?: boolean;
  /** 없으면 듣고 있지도 실패하지도 않았다. `failed` 이면 `listen` 으로 다시 듣는다. */
  readonly listening?: (typeof LISTENING)[number];
  readonly listenFailure?: ModelFailure;
  readonly listenFailureVersion?: number;
  /** 설치한 Codex 가 너무 오래되어 봇을 부르지 않는다. 그 판이다. 올린 뒤 `listen` 으로 다시 한다. */
  readonly oldCodex?: string;
}

export interface Said {
  readonly number: number;
  readonly who: "me" | "akra";
  readonly text: string;
  readonly at: number;
  readonly workId: string | null;
  readonly workspace: string | null;
  /** Akra 의 말이 답하는 말의 번호이다. 비어 있으면 Akra 가 먼저 말했다. */
  readonly answers: readonly number[];
  readonly readPieces?: readonly ReadPiece[];
  readonly projectCandidates?: readonly ProjectCandidate[];
  /** 사람이 후보의 단추로 고른 프로젝트이다. */
  readonly projectId?: string;
  /** 그 단추로 물은 말의 번호이다. 예전에 고른 말에는 없다. Akra 의 말에 있으면 늦은 출처를 잇는 앞의 답의 번호이다. */
  readonly questionNumber?: number;
}
export interface WorkView {
  readonly work: Work;
  /** V3: explicitly classified technical questions, never inferred from wording. */
  readonly technicalQuestionIds?: readonly string[];
  /** 던진 적이 있으면 여는 단추를 둔다. */
  readonly dotRoom: { readonly dotId: string; readonly roomId: string } | null;
  /** 적기만 했고 기획을 시작하지 않았다. */
  readonly notStarted?: boolean;
  /** 지금 부른 봇이다. 구조 보기만 쓴다. */
  readonly bots?: readonly CalledBot[];
  readonly modelFailures?: readonly ModelFailure[];
  /** 한 장의 부분, 조각, 결정의 id 마다 그 글을 쓴 봇이 맥락에서 본 프로젝트이다. 없으면 보지 않았다. */
  readonly pastProjects?: Readonly<Record<string, readonly string[]>>;
}
/** 빌린 조각은 `akra/project/lends` 에 `attemptId` 로 묻는다. */
export interface CalledBot {
  readonly attemptId: string;
  readonly chunkId: string | null;
  readonly role: (typeof BOT_ROLES)[number];
  readonly engine: Engine;
  readonly state: (typeof ATTEMPT_STATES)[number];
}
export interface Work {
  readonly id: string;
  readonly version: number;
  readonly project: string;
  readonly projectId?: ProjectKey;
  readonly repository: { readonly id: string; readonly workspace: string; readonly baseBranch: string } | null;
  readonly goal: string;
  readonly check: string | null;
  readonly revision: number;
  readonly stage: WorkStage;
  readonly decisions: readonly Decision[];
  readonly chunks: readonly Chunk[];
  readonly questions: readonly Question[];
  readonly sheet: readonly SheetPart[];
  readonly budget: { readonly sendsLeft: number; readonly until: number };
}
export interface Decision {
  readonly id: string;
  readonly ask: string;
  readonly researchAsk?: string;
  readonly borrowed?: PieceRef;
  /** 없으면 `research` 는 조사 중, `person` 은 사람을 기다린다. */
  readonly answer: string | null;
  readonly by: "past" | "research" | "person";
  readonly source: string | null;
  readonly check: string | null;
  readonly revision: number;
  readonly locked: boolean;
}
export interface Chunk {
  readonly id: string;
  readonly title: string;
  readonly task: string;
  readonly needs: readonly string[];
  readonly keeps: readonly string[];
  readonly expectedLines: number;
  readonly model: ModelChoice | null;
  readonly revision: number;
  readonly state: ChunkState;
  readonly note: string | null;
  readonly attemptId: string | null;
  readonly pull: { readonly repositoryId: string; readonly number: number; readonly headSha: string } | null;
}
export interface Question {
  readonly id: string;
  readonly decisionId: string | null;
  readonly text: string;
  readonly options: readonly { readonly id: string; readonly label: string }[];
}

export interface SheetPart { readonly id: string; readonly title: string | null; readonly folded: boolean; readonly body: SheetBody }
/** 부품 네 가지이다. 모르는 `kind` 가 오면 화면은 글로 보인다. */
export type SheetBody =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "list"; readonly rows: readonly ListRow[] }
  | { readonly kind: "facts"; readonly rows: readonly FactRow[] }
  | { readonly kind: "table"; readonly columns: readonly string[]; readonly rows: readonly (readonly string[])[] };
/** `chunkId` 와 `decisionId` 는 같은 일의 `chunks` 와 `decisions` 를 가리킨다. 상태는 거기에서 읽는다. */
export type ListRow =
  | { readonly kind: "chunk"; readonly chunkId: string }
  | { readonly kind: "text"; readonly text: string; readonly mark: RowMark | null; readonly note: string | null };
export type FactRow =
  | { readonly kind: "decision"; readonly decisionId: string }
  | { readonly kind: "value"; readonly name: string; readonly value: string; readonly source: string; readonly mark: RowMark | null };

export interface ModelChoice { readonly model: string; readonly effort: string }
export interface EngineSettings {
  readonly on: readonly Engine[];
  /** 말을 걸 dot 이다. 없으면 dot 을 켜도 던지지 않는다. */
  readonly dotId: string | null;
  /** 없으면 자동이다. */
  readonly plan: ModelChoice | null;
  readonly stages?: Partial<Record<"split" | "build" | "review" | "explore" | "research" | "read", ModelChoice>>;
}
/** Optional compare-and-set guard for edits from independently open settings windows. */
export interface UpdateEnginesParams extends EngineSettings { readonly expected?: EngineSettings }
/** `ready` 에 없는 곳은 "준비 중" 이고 켤 수 없다. */
export interface EnginesResult { readonly settings: EngineSettings; readonly ready: readonly Engine[] }

/** `throws` 의 답이다. 화면이 쓰는 칸만 적는다: 던진 메시지 가운데 보냈다고 확인한 것의 id. */
export interface ThrowsResult {
  readonly throws: readonly { readonly attempt: { readonly throw: { readonly messages: readonly { readonly sent: { readonly messageId: string } | null }[] } | null } }[];
}
