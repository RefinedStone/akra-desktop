import { t } from "../../shared/i18n";
import type { GatewayRequest } from "../work/notionHub";

interface WorkspaceInventoryEntry {
  readonly record: {
    readonly requestId: string;
    readonly workspaceDir: string;
    readonly repositoryDir: string;
    readonly branch: string;
    readonly baseCommit: string;
    readonly state: "preparing" | "prepared" | "preserved";
    readonly reason: string | null;
  };
  readonly currentHead: string | null;
  readonly reasons: readonly string[];
  readonly cleanupAllowed: false;
}

export interface WorkspaceInventoryPage {
  readonly items: readonly WorkspaceInventoryEntry[];
  readonly nextAfter: string | null;
}

class WorkspaceInventoryError extends Error {
  constructor() { super(t("session.spacesUnverified")); }
}

function isEntry(value: unknown): value is WorkspaceInventoryEntry {
  if (typeof value !== "object" || value === null || !("record" in value)) return false;
  const record = value.record;
  return typeof record === "object" && record !== null
    && "requestId" in record && typeof record.requestId === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(record.requestId)
    && "workspaceDir" in record && typeof record.workspaceDir === "string" && record.workspaceDir.length > 0
    && "repositoryDir" in record && typeof record.repositoryDir === "string"
    && "branch" in record && typeof record.branch === "string"
    && "baseCommit" in record && typeof record.baseCommit === "string"
    && "state" in record && ["preparing", "prepared", "preserved"].some(state => state === record.state)
    && "reason" in record && (record.reason === null || typeof record.reason === "string")
    && "currentHead" in value && (value.currentHead === null || typeof value.currentHead === "string")
    && "reasons" in value && Array.isArray(value.reasons) && value.reasons.every(reason => typeof reason === "string")
    && "cleanupAllowed" in value && value.cleanupAllowed === false;
}

export async function readWorkspaceInventory(
  request: GatewayRequest,
  query: { readonly cwd: string; readonly after: string | null },
): Promise<WorkspaceInventoryPage> {
  const value = await request<unknown>("akra/conversationWorkspace/inventory", query);
  if (typeof value !== "object" || value === null
    || !("items" in value) || !Array.isArray(value.items) || !value.items.every(isEntry)
    || !("nextAfter" in value) || !(value.nextAfter === null || typeof value.nextAfter === "string")) {
    throw new WorkspaceInventoryError();
  }
  if (value.nextAfter !== null && (!/^[A-Za-z0-9_-]{1,128}$/.test(value.nextAfter)
    || value.nextAfter === query.after || value.nextAfter !== value.items.at(-1)?.record.requestId)) {
    throw new WorkspaceInventoryError();
  }
  return { items: value.items, nextAfter: value.nextAfter };
}

export function workspaceRecoveryReason(reason: string): string {
  switch (reason) {
    case "thread_ownership_unconfirmed": return t("session.spaceOwner");
    case "remote_retention_unconfirmed": return t("session.spaceRemote");
    case "preparation_not_confirmed": return t("session.spacePending");
    case "workspace_missing": return t("session.spaceNoPath");
    case "workspace_identity_unconfirmed":
    case "created_workspace_identity_unconfirmed": return t("session.spaceRepository");
    case "branch_changed": return t("session.spaceBranch");
    case "head_changed": return t("session.spaceHead");
    case "tracked_changes": return t("session.spaceDirty");
    case "git_operation_in_progress": return t("session.spaceGitRunning");
    case "untracked_files_unconfirmed": return t("session.spaceUntracked");
    case "workspace_status_unconfirmed": return t("session.spaceState");
    case "worktree_creation_incomplete": return t("session.spaceUnfinished");
    default: return t("session.spaceUnknownReason");
  }
}
