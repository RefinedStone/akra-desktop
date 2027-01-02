/** V2 맥락 계약. Rust project_context_port.rs 와 같은 본보기 JSON 을 쓴다. */
export const PROJECT_METHODS = {
  status: "akra/project/status",
  configure: "akra/project/configure",
  setReading: "akra/project/reading",
  setClaude: "akra/project/claude",
  list: "akra/project/list",
  find: "akra/project/find",
  lend: "akra/project/lend",
  lends: "akra/project/lends",
  putPiece: "akra/project/piece/put",
  editPiece: "akra/project/piece/edit",
  pinPiece: "akra/project/piece/pin",
  deletePiece: "akra/project/piece/delete",
  lock: "akra/project/lock",
  forget: "akra/project/forget",
  clearIndex: "akra/project/index/clear",
  model: "akra/project/model",
} as const;
/** 받은 검색 모델을 쓰거나 놓는 요청이다 (#4664). `use` 가 없으면 묻기만 한다. `false` 의 답은 파일을 놓은 뒤에 온다. */
export interface ModelParams { readonly use?: boolean }
export const MODEL_STATES = ["absent", "making", "ready", "broken"] as const;
/** `making` 은 읽은 말을 뒤에서 정리하는 중이다. `made` 와 `total` 은 말의 수이다. */
export interface ModelStatus { readonly state: (typeof MODEL_STATES)[number]; readonly made: number; readonly total: number }
export const PROJECT_CHANGED = "akra/project/changed";
/** `PROJECT_CHANGED` 의 params 이다. 이 접속이 시작된 뒤에 잠금, 잊기, 켜고 끄기가 바뀐 수이다. 옛 Gateway 에는 없다. */
export interface ProjectChanged { readonly lockChanges: number }
/** Gateway 가 잠긴 프로젝트의 이름 자리에 적는 글이다 (`locked_names.rs`). */
export const LOCKED_NAME = "(잠긴 프로젝트)";
export const PROJECT_DISABLED = "project_context_disabled";
/** 대화의 목록을 읽지 못해서 켜거나 동의를 받지 않았다. */
export const PROJECT_LIST_UNAVAILABLE = "project_list_unavailable";
export const PIECE_KINDS = ["decision", "fact", "method", "state"] as const;
export const PIECE_STATUSES = ["unchecked", "current", "needsReview", "checking", "sourceMissing"] as const;
export const SOURCE_KINDS = ["said", "talk", "commit", "pull_request", "file", "document", "web"] as const;
export const CONTEXT_RECIPIENTS = ["local", "dot"] as const;
export const TALK_PROVIDERS = ["codex", "claude"] as const;
export const TALK_SPEAKERS = ["user", "agent"] as const;

export type PieceKind = (typeof PIECE_KINDS)[number];
export type PieceStatus = (typeof PIECE_STATUSES)[number];
export type SourceKind = (typeof SOURCE_KINDS)[number];
export type TalkProvider = (typeof TALK_PROVIDERS)[number];
export type ProjectPlace =
  | { readonly kind: "repository"; readonly repositoryId: string; readonly workspace: string }
  | { readonly kind: "folder"; readonly path: string };
export interface Project {
  readonly id: string;
  readonly name: string;
  readonly aliases: readonly string[];
  readonly places: readonly ProjectPlace[];
  readonly locked: boolean;
  readonly generation: number;
}
export type PieceAuthor = { readonly kind: "person" } | { readonly kind: "akra" } | { readonly kind: "bot"; readonly workId: string };
export interface Piece {
  readonly id: string;
  readonly projectId: string;
  readonly kind: PieceKind;
  readonly ask: string | null;
  readonly text: string;
  readonly sourceKind: SourceKind;
  readonly sourceRef: string;
  readonly sourceVersion: string | null;
  /** Akra 가 읽은 때이다. */
  readonly seenAt: number;
  /** 그 말을 한 때이다. 원본에 때가 없으면 없다. */
  readonly saidAt?: number;
  readonly author: PieceAuthor;
  readonly coveredBy: string | null;
  readonly pinned: boolean;
}
export interface ListedProject {
  readonly project: Project;
  readonly talks: number;
  /** 지운 worktree 의 대화인데 주소가 같은 저장소가 둘 이상이거나, 저장소의 식별자를 믿을 수 없어, 처음 볼 때 잠근 채로 더했다. */
  readonly repositoryUnclear?: boolean;
}
export interface ListedPiece { readonly piece: Piece; readonly status: PieceStatus }
export interface PieceRef { readonly pieceId: string; readonly projectId: string }
export interface ReadPiece extends PieceRef {
  readonly kind: PieceKind;
  readonly status: PieceStatus;
  readonly ask: string | null;
  readonly text: string;
  readonly sourceKind: SourceKind;
  readonly sourceRef: string;
  readonly sourceVersion: string | null;
  /** Akra 가 읽은 때이다. */
  readonly seenAt: number;
  /** 그 말을 한 때이다. 원본에 때가 없으면 없다. */
  readonly saidAt?: number;
}
export interface ProjectCandidate { readonly projectId: string; readonly name: string }
export interface ProjectCard { readonly projectId: string; readonly text: string }
export interface Lend {
  readonly workId: string;
  readonly attemptId: string;
  readonly piece: ReadPiece;
  readonly at: number;
}
export interface ContextStatus {
  readonly enabled: boolean;
  readonly progress: ReadProgress;
  /** 이 PC 의 Claude Code 대화를 읽어도 된다고 사람이 답했다. 없으면 그 대화를 읽을 줄 모르는 Gateway 이다. */
  readonly claudeTalks?: boolean;
}
export const READ_STATES = ["reading", "stopped", "done"] as const;
export type ReadState = (typeof READ_STATES)[number];
/** 화면의 단계는 이 값으로 안다. 표는 D1 의 M1 계약, 단계마다의 본보기는 `progressByPhase` 이다. */
export interface ReadProgress {
  /** 켜기와 끄기는 바꾸지 않는다. 사람이 멈추거나 색인을 지우면 `stopped`, 끝까지 읽으면 `done` 이다. */
  readonly state: ReadState;
  readonly readTalks: number;
  /** 열지 못한 대화이다. `readTalks` 에 들지 않고, 다시 읽어서 열릴 때까지 남는다. */
  readonly failedTalks: number;
  readonly totalTalks: number;
}
/** 거짓이면 멈춘다. 참이면 읽지 않은 대화와 읽지 못한 대화만 읽는다. */
export interface SetReadingParams { readonly reading: boolean }
/** 읽는다고 적힌 글을 보고 사람이 답한 것이다. 켜기 전에도 답할 수 있다. 켠 뒤의 답은 Claude Code 에서만 쓴 프로젝트를 잠근 채로 더한다. */
export interface SetClaudeParams { readonly read: boolean }
/** `lockedProjects` 는 더할 잠금이다. 켜기는 잠금을 풀지 않는다. 목록에 없는 id 가 있으면 `project_context_stale` 이고 켜지 않는다. */
export interface ConfigureParams { readonly enabled: boolean; readonly lockedProjects: readonly string[] }
export interface ListContextResult {
  readonly projects: readonly ListedProject[];
  readonly pieces: readonly ListedPiece[];
  /** 일의 폴더 가운데 목록의 저장소도 잊은 저장소도 아니라고 Gateway 가 확인한 것이다. 하나도 없거나 옛 Gateway 이면 없다. */
  readonly newFolders?: readonly string[];
  /** 잊은 프로젝트라서 대화를 모으지 않는 폴더 가운데 지금 있는 것이다. 하나도 없거나 옛 Gateway 이면 없다. */
  readonly forgottenFolders?: readonly string[];
}
export interface FindContextParams {
  readonly query: string;
  readonly terms: readonly string[];
  readonly currentProject: string | null;
  /** 사람이 이번에 허락한 잠긴 프로젝트이다. 비어 있으면 허락이 없다. */
  readonly grantedProjects: readonly string[];
}
export interface FindContextResult {
  readonly candidates: readonly ProjectCandidate[];
  readonly cards: readonly ProjectCard[];
  readonly pieces: readonly ReadPiece[];
  readonly excerpts: readonly TalkExcerpt[];
  readonly omitted: number;
  readonly hasLocked: boolean;
}
export interface LendParams {
  readonly workId: string;
  readonly attemptId: string;
  readonly currentProject: string | null;
  readonly recipient: (typeof CONTEXT_RECIPIENTS)[number];
  readonly pieces: readonly PieceRef[];
  readonly grantedProjects: readonly string[];
}
/** `lend` 와 `lends` 의 답이다. */
export interface LendResult { readonly lends: readonly Lend[] }
/** 구조 보기가 `WorkView.bots` 의 시도로 묻는다. */
export interface LendsParams { readonly attemptIds: readonly string[] }
export interface PutPieceParams { readonly piece: Piece; readonly covers: string | null; readonly currentProject: string | null; readonly expectedGeneration: number }
export interface EditPieceParams { readonly piece: PieceRef; readonly ask: string | null; readonly text: string; readonly expectedGeneration: number }
export interface PinPieceParams { readonly piece: PieceRef; readonly pinned: boolean; readonly expectedGeneration: number }
export interface DeletePieceParams { readonly piece: PieceRef; readonly expectedGeneration: number }
export interface LockProjectParams { readonly projectId: string; readonly locked: boolean; readonly expectedGeneration: number }
export interface ForgetProjectParams { readonly projectId: string; readonly expectedGeneration: number }
export interface ForgottenProject { readonly projectId: string; readonly generation: number; readonly sourceIds: readonly string[] }
export interface ClearIndexParams { readonly projectId: string | null }
export type EmptyContext = Record<string, never>;
export interface TalkExcerpt {
  readonly projectId: string;
  readonly provider: TalkProvider;
  readonly sourceId: string;
  readonly itemId: string;
  readonly text: string;
  readonly sourceVersion: string | null;
  /** Akra 가 읽은 때이다. */
  readonly seenAt: number;
  /** 그 말을 한 때이다. 원본에 때가 없으면 없다. */
  readonly saidAt?: number;
}
export interface IndexedTalk extends TalkExcerpt { readonly generation: number; readonly speaker: (typeof TALK_SPEAKERS)[number] }
export interface TalkCheckpoint {
  readonly projectId: string;
  readonly generation: number;
  readonly provider: TalkProvider;
  readonly sourceId: string;
  readonly cursor: string | null;
  readonly complete: boolean;
}
