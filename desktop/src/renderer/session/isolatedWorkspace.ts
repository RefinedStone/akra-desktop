import { t } from "../../shared/i18n";
import { samePath, fetchFirstGraphPage } from "../git/gitGraph";
import { isDefiniteRejection } from "../rpc/jsonRpcClient";
import type { GatewayRequest } from "../work/notionHub";

export interface PreparedWorkspace {
  requestId: string;
  repositoryDir: string;
  workspaceDir: string;
  branch: string;
  baseCommit: string;
  state: "preparing" | "prepared" | "preserved";
  reason: string | null;
}

export class UnconfirmedWorkspaceThread extends Error {}

export function isWorkspaceBaseCommit(commit: string | null | undefined): commit is string {
  return !!commit && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(commit);
}

interface Attempt {
  requestId: string;
  baseCommit: string;
  prepared?: PreparedWorkspace;
  startRequested: boolean;
}

interface WorkspaceThreadIdentity {
  readonly id: string;
  readonly cwd: string;
  readonly gitInfo?: { readonly branch: string | null } | null;
}

/** Retry only preparation with its original coordinates. Never replay an uncertain thread/start. */
export class IsolatedWorkspaceStarter {
  private readonly attempts = new Map<string, Attempt>();
  // A live Desktop session can verify accepted bindings across Gateway reconnects.
  // The recovery inventory does not prove ownership after a Desktop restart.
  private readonly bindings = new Map<string, PreparedWorkspace>();
  private readonly verifying = new Set<string>();
  private busy = false;

  constructor(private readonly request: GatewayRequest, private readonly newId: () => string = () => crypto.randomUUID()) {}

  bind(thread: WorkspaceThreadIdentity, workspace: PreparedWorkspace): void {
    if (!thread.id || !samePath(thread.cwd, workspace.workspaceDir)
      || (thread.gitInfo?.branch != null && thread.gitInfo.branch !== workspace.branch)) {
      throw new Error(t("session.spaceUnlinked"));
    }
    this.bindings.set(thread.id, workspace);
  }

  beginResume(threadId: string | null): void {
    if (threadId !== null && this.bindings.has(threadId)) this.verifying.add(threadId);
  }

  completeResume(threadId: string, thread: WorkspaceThreadIdentity): void {
    const workspace = this.bindings.get(threadId);
    if (!workspace) return;
    if (thread.id !== threadId) throw new Error(t("session.spaceThreadMismatch"));
    this.bind(thread, workspace);
    this.verifying.delete(threadId);
  }

  assertVerified(threadId: string): void {
    if (this.verifying.has(threadId)) throw new Error(t("session.spaceCheckFirst"));
  }

  branchFor(thread: WorkspaceThreadIdentity): string | null {
    const workspace = this.bindings.get(thread.id);
    return workspace && samePath(thread.cwd, workspace.workspaceDir) ? workspace.branch : null;
  }

  async start(cwd: string, open: (workspace: PreparedWorkspace, markStartRequested: () => void) => Promise<string>, baseCommit?: string): Promise<string> {
    if (this.busy) throw new Error(t("session.spaceBusy"));
    this.busy = true;
    let attempt = this.attempts.get(cwd);
    try {
      if (attempt?.startRequested) {
        throw new UnconfirmedWorkspaceThread(t("session.spaceThreadUnknown", { path: attempt.prepared?.workspaceDir ?? cwd }));
      }
      if (!attempt || (baseCommit && attempt.baseCommit !== baseCommit)) {
        const graph = baseCommit === undefined ? await fetchFirstGraphPage(this.request, cwd, 1) : null;
        const selected = baseCommit ?? (graph?.repository ? graph.head : null);
        if (!isWorkspaceBaseCommit(selected)) {
          throw new Error(t("session.spaceNeedsCommit"));
        }
        attempt = { requestId: this.newId(), baseCommit: selected, startRequested: false };
        this.attempts.set(cwd, attempt);
      }
      const coordinates = { cwd, requestId: attempt.requestId };
      // Read the durable record first after a failed or lost prepare response.
      let record = await this.request("akra/conversationWorkspace/get", coordinates) as PreparedWorkspace | null;
      if (record === null || record.state === "preparing") {
        record = await this.request("akra/conversationWorkspace/prepare", { ...coordinates, baseCommit: attempt.baseCommit }) as PreparedWorkspace;
      }
      if (!record || record.requestId !== attempt.requestId || record.baseCommit !== attempt.baseCommit
        || typeof record.repositoryDir !== "string" || typeof record.workspaceDir !== "string"
        || !record.workspaceDir || samePath(record.workspaceDir, cwd)
        || samePath(record.workspaceDir, record.repositoryDir) || typeof record.branch !== "string" || !record.branch) {
        throw new Error(t("session.spaceUnverified"));
      }
      if (record.state !== "prepared") throw new Error(t("session.spaceIncomplete", { reason: record.reason ?? record.state }));
      attempt.prepared = record;
      const preparedAttempt = attempt;
      // The caller marks dispatch after its last cancellation/write-permission check.
      const threadId = await open(record, () => { preparedAttempt.startRequested = true; });
      this.attempts.delete(cwd);
      return threadId;
    } catch (error) {
      // A definite refusal made no thread, so the prepared workspace can be used again.
      if (attempt && isDefiniteRejection(error)) attempt.startRequested = false;
      if (attempt?.startRequested && !(error instanceof UnconfirmedWorkspaceThread)) {
        throw new UnconfirmedWorkspaceThread(error instanceof Error ? error.message : String(error), { cause: error });
      }
      throw error;
    } finally {
      this.busy = false;
    }
  }
}
