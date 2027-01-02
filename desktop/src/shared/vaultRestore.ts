import type { IssueEventReference } from "./kernel-protocol/generated";

// 로컬 복원본 창의 상태·표시와 채널 값이다 (#2427). window.akra 권한 계약은 bridge.ts 에 있다.
// 복원 평문은 main 에서 복원 창의 renderer 로만 간다. Gateway 와 Kernel 프로토콜로 가지 않는다.

/** 로컬 복원본 창의 preload 만 쓰는 채널이다. main 은 보낸 창이 복원본 창인지 확인한다. */
export const VAULT_RESTORE_CHANNELS = {
  ready: "akra-vault-restore:ready",
  backupPreview: "akra-vault-restore:backup-preview",
  backupExport: "akra-vault-restore:backup-export",
  state: "akra-vault-restore:state",
  unlock: "akra-vault-restore:unlock",
  lock: "akra-vault-restore:lock",
  review: "akra-vault-restore:review",
  reconnect: "akra-vault-restore:reconnect",
} as const;

export type VaultBackupExport =
  | { readonly status: "saved"; readonly recoveryKey: string }
  | { readonly status: "cancelled" | "rejected" | "save_failed" };

/** 열람을 보류한 이유이다. 값에 평문이나 게시본의 글은 없다. */
export type VaultRestoreHold =
  // 실행 프로필: 신뢰된 경계를 강제할 수 없다.
  | "profile_automation"
  | "profile_dev_renderer"
  | "profile_hidden_window"
  | "window_not_visible"
  | "agent_working"
  | "os_locked"
  | "os_lock_unavailable"
  | "os_lock_unsupported"
  | "system_suspended"
  // 로컬 helper를 열 수 없거나 이 플랫폼이 native Vault 열람을 지원하지 않는다.
  | "source_unavailable"
  | "platform_unsupported"
  | "confirmation_cancelled"
  // Vault 복원 서비스의 보류 상태이다 (`VaultRestoreHold`, #2425).
  | "locked"
  | "latest_read_failed"
  | "not_bound"
  | "published_copy_changed"
  | "marker_moved"
  | "marker_duplicated"
  | "marker_missing"
  | "changed_during_review"
  | "mapping_rejected"
  | "record_unavailable"
  | "write_outcome_unknown";

/** 다시 잠근 이유이다. */
export type VaultRelockCause =
  | "user"
  | "window_closed"
  | "window_hidden"
  | "renderer_changed"
  | "session_expired"
  | "os_lock"
  | "suspend"
  | "project_switch"
  | "agent_working";

export type VaultField = "title" | "body";

/** 게시본에서 표식이 있는 자리이다. `position` 은 필드의 글에서 표식이 시작하는 바이트 위치이다. */
interface VaultMarkerPlace {
  field: VaultField;
  position: number;
}

/** 지금 게시본에서 표식이 있는 자리와 그 앞뒤의 글이다. */
interface VaultMarkerCandidate extends VaultMarkerPlace {
  context: string;
}

interface VaultReconnectMarker {
  marker: string;
  /** 연결한 판(기존 공유본)에서의 자리이다. */
  previous: VaultMarkerPlace;
  /** 지금 공유본에서 이 표식이 있는 모든 자리이다. 없으면 비어 있다. */
  candidates: VaultMarkerCandidate[];
}

/** 재연결 검토의 값이다. 평문은 없다. 게시본의 글은 다른 사람이 고친 원시 값이다: 글로만 보인다. */
export interface VaultReconnectReview {
  /** 검토한 게시본의 필드 해시이다. 승인은 이 값에 묶인다. */
  reviewedHash: string;
  publishedTitle: string;
  publishedBody: string;
  markers: VaultReconnectMarker[];
}

/** 사용자가 승인한 연결 하나이다. 승인하지 않은 표식은 복원본에 표식으로 남는다. */
export interface VaultApprovedMapping extends VaultMarkerPlace {
  marker: string;
}

export type VaultRestoreViewState =
  /** `cause` 가 null 이면 아직 열지 않았다. */
  | { phase: "locked"; cause: VaultRelockCause | null }
  | { phase: "opening" }
  | { phase: "reviewing" }
  | { phase: "reconnecting" }
  | { phase: "held"; reason: VaultRestoreHold; canReconnect?: boolean }
  | { phase: "restored"; title: string; body: string; expiresAt: number }
  | { phase: "review"; review: VaultReconnectReview };

/** 로컬 복원본을 여는 대상이다: github.com 의 이슈 주소 하나이다. */
export function isVaultRestoreIssueUrl(url: unknown): url is string {
  if (typeof url !== "string") return false;
  const match = /^https:\/\/github\.com\/([\w.-]{1,100})\/([\w.-]{1,100})\/issues\/([1-9]\d{0,18})$/.exec(url);
  return match !== null && ![".", ".."].includes(match[1]!) && ![".", ".."].includes(match[2]!) &&
    BigInt(match[3]!) <= 9_223_372_036_854_775_807n;
}

/** main 이 직접 확인한 실행 프로필의 사실이다. renderer 가 준 값은 쓰지 않는다. */
export interface VaultRestoreProfile {
  /** 원격 디버깅이나 inspector 로 앱을 조종할 수 있다 (화면 시험, 자동화 도구). */
  automation: boolean;
  /** renderer 를 개발 서버(http)에서 읽는다. 검증한 로컬 파일이 아니다. */
  devRenderer: boolean;
  /** 창을 숨기는 시험 방식이다. */
  hiddenWindows: boolean;
  /** 이 앱의 창에 실행 중인 턴이 있다. 기본 실행 프로필의 에이전트는 범용 shell 권한을 가진다. */
  agentWorking: boolean;
}

/** 신뢰된 경계를 강제할 수 없는 실행 프로필이면 보류 이유를 준다. 열람할 수 있으면 null 이다. */
export function vaultRestoreProfileHold(profile: VaultRestoreProfile): VaultRestoreHold | null {
  if (profile.automation) return "profile_automation";
  if (profile.devRenderer) return "profile_dev_renderer";
  if (profile.hiddenWindows) return "profile_hidden_window";
  if (profile.agentWorking) return "agent_working";
  return null;
}

/** 게시본의 변경이 확인된 보류이다. 이때 재연결 검토를 할 수 있다. */
export function isReconnectableHold(reason: VaultRestoreHold): boolean {
  return reason === "published_copy_changed" || reason === "marker_moved" || reason === "marker_duplicated" || reason === "marker_missing";
}

export type VaultBackupPreview = {readonly status:"verified"; readonly version:1|2; readonly projects:readonly string[]} | {readonly status:"rejected"};

/** 같은 URL의 다른 저장소를 구분하기 위해 확인과 복원을 전체 좌표에 묶는다. */
export interface VaultRestoreTarget {
  workspace: string;
  issueUrl: string;
  issue: IssueEventReference;
}

export function isVaultRestoreTarget(value: unknown): value is VaultRestoreTarget {
  if (!record(value) || !fields(value, ["workspace", "issueUrl", "issue"]) ||
    !bounded(value.workspace, 4_096) || !absoluteWorkspace(value.workspace) ||
    !isVaultRestoreIssueUrl(value.issueUrl) || value.issueUrl.length > 4_096 || !record(value.issue)) return false;
  const issue = value.issue;
  return fields(issue, ["provider", "server_id", "repository_id", "issue_id", "project_scope"]) &&
    issue.provider === "github" && issue.server_id === "github.com" &&
    token(issue.repository_id) && token(issue.issue_id) && record(issue.project_scope) &&
    fields(issue.project_scope, ["workspace_dir"]) && issue.project_scope.workspace_dir === value.workspace;
}

export function copyVaultRestoreTarget(value: VaultRestoreTarget): VaultRestoreTarget {
  return {
    workspace: value.workspace,
    issueUrl: value.issueUrl,
    issue: {
      provider: value.issue.provider,
      server_id: value.issue.server_id,
      repository_id: value.issue.repository_id,
      issue_id: value.issue.issue_id,
      project_scope: { workspace_dir: value.workspace },
    },
  };
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
function fields(value: Record<string, unknown>, allowed: readonly string[]): boolean {
  return Object.keys(value).every((key) => allowed.includes(key));
}
function bounded(value: unknown, maximum: number): value is string {
  return typeof value === "string" && value.length > 0 && value.trim() === value && new TextEncoder().encode(value).length <= maximum &&
    !/[\u0000-\u001f\u007f-\u009f]/.test(value);
}
function token(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_=-]{1,200}$/.test(value);
}
function absoluteWorkspace(value: string): boolean {
  return value.startsWith("/") || /^[A-Za-z]:[\\/]/.test(value) || /^\\\\[^\\]+\\[^\\]+/.test(value);
}

/** 전용 renderer의 선택만 복사한다. 추가 필드·중복·제시하지 않은 후보를 승인으로 보내지 않는다. */
export function approvedVaultMappings(review: VaultReconnectReview, mappings: unknown): VaultApprovedMapping[] | null {
  if (!Array.isArray(mappings) || mappings.length > review.markers.length) return null;
  const offered = new Map(review.markers.map((marker) => [marker.marker, marker]));
  const selected = new Set<string>();
  const approved: VaultApprovedMapping[] = [];
  for (const mapping of mappings) {
    if (!record(mapping) || Object.keys(mapping).length !== 3 || !fields(mapping, ["marker", "field", "position"]) ||
      typeof mapping.marker !== "string" || (mapping.field !== "title" && mapping.field !== "body") ||
      typeof mapping.position !== "number" || !Number.isSafeInteger(mapping.position) || mapping.position < 0 ||
      selected.has(mapping.marker)) return null;
    const marker = offered.get(mapping.marker);
    if (!marker?.candidates.some((place) => place.field === mapping.field && place.position === mapping.position)) return null;
    selected.add(mapping.marker);
    approved.push({ marker: mapping.marker, field: mapping.field, position: mapping.position });
  }
  return approved;
}
