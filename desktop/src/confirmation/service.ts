import type { CommandRequest, CommandResponse, TaskAcceptanceCriterion } from "../shared/kernel-protocol/generated";
import type { IssueConfirmationResponse } from "../shared/issueConfirmation";
import { isRecord, type ConfirmationRpc } from "./connection";
import type { ConfirmationHelper } from "./transport";

import type { SentConfirmation } from "../shared/issueConfirmationProcess";
import { SerialQueue } from "../shared/serialQueue";
export { SerialQueue as IssueConfirmationQueue } from "../shared/serialQueue";

export interface IssueConfirmationDependencies {
  rpc(onClosed: () => void): ConfirmationRpc;
  helper(onClosed: () => void): ConfirmationHelper;
  confirm(display: SentConfirmation, signal: AbortSignal): Promise<boolean>;
  ownerAlive(): boolean;
  beforeSubmit(signal: AbortSignal): Promise<boolean>;
}

export class IssueConfirmationService {
  private generation = 0;
  private active: AbortController | undefined;

  constructor(
    private readonly dependencies: IssueConfirmationDependencies,
    private readonly queue: SerialQueue,
  ) {}

  confirmDecision(input: unknown): Promise<IssueConfirmationResponse> {
    const request = decisionRequest(input);
    return this.enqueue(request.workspace, request.command);
  }

  confirmMode(input: unknown): Promise<IssueConfirmationResponse> {
    const request = modeRequest(input);
    return this.enqueue(request.workspace, request.command);
  }

  confirmAutonomy(input: unknown): Promise<IssueConfirmationResponse> {
    const request = autonomyRequest(input);
    return this.enqueue(request.workspace, request.command);
  }

  confirmBindingResume(input: unknown): Promise<IssueConfirmationResponse> {
    const request = bindingResumeRequest(input);
    return this.enqueue(request.workspace, request.command);
  }

  confirmCommentRequest(input: unknown): Promise<IssueConfirmationResponse> {
    if (!isRecord(input) || !onlyFields(input, ["workspace", "issue", "commentId", "key"]) ||
      !workspace(input.workspace) || !token(input.key, 128) || !token(input.commentId, 256)) throw failure();
    const issue = input.issue;
    if (!isRecord(issue) || !onlyFields(issue, ["provider", "server_id", "repository_id", "issue_id", "project_scope"]) ||
      issue.provider !== "github" || !token(issue.server_id, 4096) || !token(issue.repository_id, 4096) ||
      !token(issue.issue_id, 4096) || !isRecord(issue.project_scope) || !onlyFields(issue.project_scope, ["workspace_dir"]) ||
      !workspace(issue.project_scope.workspace_dir)) throw failure();
    return this.enqueue(input.workspace, {
      command: { type: "apply_issue_comment_request", comment_id: input.commentId, issue: {
        provider: issue.provider, server_id: issue.server_id, repository_id: issue.repository_id,
        issue_id: issue.issue_id, project_scope: { workspace_dir: issue.project_scope.workspace_dir },
      } },
      idempotency_key: input.key,
    });
  }

  confirmCriterionWaiver(input: unknown): Promise<IssueConfirmationResponse> {
    const request = criterionWaiverRequest(input);
    return this.enqueue(request.workspace, request.command);
  }

  invalidate(): void {
    this.generation++;
    this.active?.abort();
  }

  private enqueue(workspace: string, request: CommandRequest): Promise<IssueConfirmationResponse> {
    const generation = this.generation;
    return this.queue.run(async () => {
      if (generation !== this.generation || !this.dependencies.ownerAlive()) return { cancelled: true };
      const controller = new AbortController();
      this.active = controller;
      const current = () => !controller.signal.aborted && generation === this.generation && this.dependencies.ownerAlive();
      let rpc: ConfirmationRpc | undefined;
      let helper: ConfirmationHelper | undefined;
      let submitted = false;
      const close = () => {
        rpc?.close();
        helper?.close();
      };
      controller.signal.addEventListener("abort", close, { once: true });
      try {
        rpc = this.dependencies.rpc(() => controller.abort());
        helper = this.dependencies.helper(() => controller.abort());
        await rpc.request("akra/kernel/attach", { workspace, client_name: "akra-desktop-confirmation" });
        if (!current()) return { cancelled: true };
        const registration = await helper.prepare();
        if (!current()) return { cancelled: true };
        const binding = await rpc.request("akra/kernel/confirmation/register", registration);
        if (!current()) return { cancelled: true };
        if (!isRecord(binding) || !isRecord(binding.binding)) throw failure();
        const registeredBinding = binding.binding;
        if (!BINDING_FIELDS.every((field) => boundedText(registeredBinding[field], 32_768)) ||
          registeredBinding.registration_id !== registration.registration_id) throw failure();
        const prepared = await rpc.request("akra/kernel/confirmation/prepare", { request });
        if (!current()) return { cancelled: true };
        const { intent, display } = preparedConfirmation(prepared, registeredBinding, request.idempotency_key);
        if (containsSecret(display, [registration.registration_id, registration.session_file])) throw failure();
        const approved = await this.dependencies.confirm(display, controller.signal);
        if (!current() || !approved) return { cancelled: true };
        const proof = await helper.approve(registration.registration_id, intent);
        if (!current()) return { cancelled: true };
        if (!(await this.dependencies.beforeSubmit(controller.signal)) || !current()) return { cancelled: true };
        // 호출이 시작되면 응답 유실만으로 저장 여부를 알 수 없다. 이후 중단은 취소로 보고하지 않는다.
        submitted = true;
        const result = await rpc.request("akra/kernel/command_confirmed", {
          request,
          confirmation: { registration_id: registration.registration_id, proof_id: proof.proof_id, intent },
        });
        if (!current()) return { cancelled: false, outcome: "unknown" };
        // 확인 증거와 helper 주소는 성공/오류 응답에도 renderer로 되돌려 보내지 않는다.
        if (containsSecret(result, [proof.proof_id, registration.registration_id, registration.session_file])) throw failure();
        return { cancelled: false, response: commandResponse(result) };
      } catch {
        if (submitted) return { cancelled: false, outcome: "unknown" };
        if (!current()) return { cancelled: true };
        throw failure();
      } finally {
        controller.signal.removeEventListener("abort", close);
        close();
        if (this.active === controller) this.active = undefined;
      }
    });
  }
}

const BINDING_FIELDS = ["registration_id", "connection_id", "attachment_id", "client_id", "workspace"] as const;

function preparedConfirmation(value: unknown, binding: Record<string, unknown>, key: string | null | undefined): { intent: unknown; display: SentConfirmation } {
  if (!isRecord(value) || !isRecord(value.intent) || !isRecord(value.intent.binding) || !isRecord(value.display) || value.intent.key !== key) throw failure();
  const intentBinding = value.intent.binding;
  if (!BINDING_FIELDS.every((field) => intentBinding[field] === binding[field])) throw failure();
  const display = value.display;
  if (!boundedText(display.message, 8_192) || !boundedText(display.detail, 32_768, true) || !boundedText(display.confirm_label, 256)) throw failure();
  return { intent: value.intent, display: {
    message: display.message, detail: display.detail, confirm_label: display.confirm_label, ...(display.text == null ? {} : { text: display.text }),
  } };
}

function commandResponse(value: unknown): CommandResponse {
  if (!isRecord(value) || typeof value.processed !== "boolean") throw failure();
  // 서버가 반환한 기존 CommandResponse 필드만 전달한다.
  return {
    processed: value.processed,
    ...(value.failure !== undefined ? { failure: value.failure } : {}),
    ...(value.operation !== undefined ? { operation: value.operation } : {}),
    ...(value.rejection !== undefined ? { rejection: value.rejection } : {}),
    ...(value.result !== undefined ? { result: value.result } : {}),
  } as CommandResponse;
}

function decisionRequest(value: unknown): { workspace: string; command: CommandRequest } {
  if (!isRecord(value) || !onlyFields(value, ["workspace", "decisionId", "option", "note", "criteria", "key"]) ||
    !workspace(value.workspace) || !token(value.decisionId, 128) || !token(value.option, 128) || !token(value.key, 128) ||
    (value.note !== undefined && value.note !== null && !boundedText(value.note, 4_096, true))) throw failure();
  const criteria = value.criteria == null ? undefined : decisionCriteria(value.criteria);
  return {
    workspace: value.workspace,
    command: {
      command: { type: "answer_issue_decision", decision_id: value.decisionId, option: value.option, ...(value.note != null ? { note: value.note } : {}), ...(criteria ? { criteria } : {}) },
      idempotency_key: value.key,
    },
  };
}

function decisionCriteria(value: unknown): TaskAcceptanceCriterion[] {
  if (!Array.isArray(value) || value.length < 1 || value.length > 64) throw failure();
  const ids = new Set<string>();
  let totalBytes = 0;
  return value.map((criterion: unknown) => {
    if (!isRecord(criterion) || !onlyFields(criterion, ["id", "scenario", "channel", "essential", "verification_recipe"]) ||
      !boundedText(criterion.id, 128, false) || !boundedText(criterion.scenario, 4_096, false) ||
      !["command", "data", "http", "screen"].includes(criterion.channel as string) || typeof criterion.essential !== "boolean" ||
      (criterion.verification_recipe != null && ((criterion.verification_recipe !== "git_diff_check_v1" && criterion.verification_recipe !== "repo_git_grep_v1" && criterion.verification_recipe !== "repo_snapshot_test_v1" && criterion.verification_recipe !== "repo_declared_command_v1") || criterion.channel !== "command"))) throw failure();
    const id = (criterion.id as string).trim();
    const scenario = (criterion.scenario as string).trim();
    totalBytes += new TextEncoder().encode(id + scenario).length;
    if (ids.has(id) || totalBytes > 16_384) throw failure();
    ids.add(id);
    return { id, scenario, channel: criterion.channel as TaskAcceptanceCriterion["channel"], essential: criterion.essential,
      ...(criterion.verification_recipe != null ? { verification_recipe: criterion.verification_recipe } : {}) };
  });
}

function modeRequest(value: unknown): { workspace: string; command: CommandRequest } {
  if (!isRecord(value) || !onlyFields(value, ["workspace", "mode", "key"]) || !workspace(value.workspace) ||
    !token(value.key, 128) || (value.mode !== "off" && value.mode !== "observe")) throw failure();
  return { workspace: value.workspace, command: { command: { type: "set_issue_automation_mode", mode: value.mode }, idempotency_key: value.key } };
}

function autonomyRequest(value: unknown): { workspace: string; command: CommandRequest } {
  if (!isRecord(value) || !onlyFields(value, ["workspace", "level", "commandId", "key"]) || !workspace(value.workspace) ||
    !token(value.key, 128) || !token(value.commandId, 128) ||
    (value.level !== "off" && value.level !== "observe" && value.level !== "propose" && value.level !== "gated" && value.level !== "auto")) throw failure();
  return {
    workspace: value.workspace,
    command: {
      command: { type: "set_issue_autonomy", command_id: value.commandId, level: value.level },
      idempotency_key: value.key,
    },
  };
}

function bindingResumeRequest(value: unknown): { workspace: string; command: CommandRequest } {
  if (!isRecord(value) || !onlyFields(value, ["workspace", "commandId", "bindingId", "expectedRevision", "key"])
    || !workspace(value.workspace) || !token(value.key, 128) || !token(value.commandId, 128)
    || !boundedText(value.bindingId, 512) || value.bindingId.trim() !== value.bindingId || /[\p{Cc}]/u.test(value.bindingId)
    || typeof value.expectedRevision !== "number" || !Number.isSafeInteger(value.expectedRevision) || value.expectedRevision < 0) throw failure();
  return { workspace: value.workspace, command: {
    command: { type: "set_issue_binding_paused", command_id: value.commandId, binding_id: value.bindingId, paused: false, expected_revision: value.expectedRevision },
    idempotency_key: value.key,
  } };
}


function criterionWaiverRequest(value: unknown): { workspace: string; command: CommandRequest } {
  if (!isRecord(value) || !onlyFields(value, ["workspace", "taskId", "criterionId", "scopeId", "expectedAcceptanceRevision", "reason", "requestId", "key"])
    || !workspace(value.workspace) || !token(value.key, 128) || !token(value.requestId, 128)
    || !evidenceIdentifier(value.taskId) || !evidenceIdentifier(value.criterionId)
    || typeof value.scopeId !== "string" || value.scopeId.length !== 64 || !/^[a-f0-9]{64}$/.test(value.scopeId)
    || typeof value.expectedAcceptanceRevision !== "number" || !Number.isSafeInteger(value.expectedAcceptanceRevision) || value.expectedAcceptanceRevision < 1
    || !boundedText(value.reason, 4096) || !value.reason.trim()) throw failure();
  return { workspace: value.workspace, command: {
    command: { type: "waive_criterion", task_id: value.taskId, criterion_id: value.criterionId, scope_id: value.scopeId,
      expected_acceptance_revision: value.expectedAcceptanceRevision, reason: value.reason, request_id: value.requestId },
    idempotency_key: value.key,
  } };
}

function evidenceIdentifier(value: unknown): value is string {
  return boundedText(value, 4096) && value.trim() === value;
}

function workspace(value: unknown): value is string {
  return boundedText(value, 32_768) && !value.includes("\0");
}

function token(value: unknown, maxBytes: number): value is string {
  return boundedText(value, maxBytes) && !/[\s\p{Cc}]/u.test(value);
}

function boundedText(value: unknown, maxBytes: number, empty = false): value is string {
  return typeof value === "string" && (empty || value.length > 0) && Buffer.byteLength(value, "utf8") <= maxBytes;
}

function onlyFields(value: Record<string, unknown>, fields: readonly string[]): boolean {
  return Object.keys(value).every((field) => fields.includes(field));
}

function containsSecret(value: unknown, secrets: readonly string[]): boolean {
  const serialized = JSON.stringify(value);
  return typeof serialized !== "string" || secrets.some((secret) => serialized.includes(JSON.stringify(secret).slice(1, -1)));
}

function failure(): Error {
  // 번역 안 함: 확인 프로세스 밖으로 나가지 않는 오류이다
  return new Error("확인 요청을 완료하지 못했습니다. 상태를 다시 읽고 시도해 주세요.");
}
