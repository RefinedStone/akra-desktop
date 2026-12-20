import type { DelegatedChatSession } from "../shared/delegatedChat";
import type { ChatImage } from "./chatImages";

export type ChatMethod = "status" | "submit" | "observe" | "readResult" | "stop" | "resolveApproval";
/** One choice for one observed ChatGPT tool approval card. "Always allow" is never offered. */
export interface ChatApprovalChoice {
  cardId: string;
  decision: "allow_once" | "deny";
}
export interface ChatNativeApproval {
  app: string;
  tool: string | null;
  details: string | null;
  expiresAtMs: number;
}
export interface ChatDispatchOptions {
  session?: DelegatedChatSession;
  expectedAccountId?: string;
  requireAccountMatch?: boolean;
  previousGoalTurn?: string;
  maxResumes?: number;
  model?: string;
  effort?: number;
  /** The ChatGPT app to mention before sending (plan 37 C2). */
  connector?: { name: string; appId: string };
  /** Images to upload before the text, checked by `decodeChatImages`. */
  attachments?: ChatImage[];
  approval?: ChatApprovalChoice;
  nativeApproval?: ChatNativeApproval;
}
export type ChatReport =
  | { type: "checkpoint"; message: string }
  | { type: "result"; result: string };
export type ChatDispatch = (
  method: ChatMethod, jobId: string, instruction?: string, options?: ChatDispatchOptions,
  report?: (value: ChatReport) => void,
) => Promise<unknown>;

export type ChatWorkerRequest = {
  id: number;
  method: ChatMethod;
  jobId: string;
  instruction?: string;
  options?: ChatDispatchOptions;
};

export type ChatWorkerMessage =
  | { type: "start"; endpoint: string }
  | { type: "result"; id: number; value: unknown }
  | { type: "error"; id: number }
  | { type: "callback"; jobId: string; report: ChatReport }
  | { type: "dispose" };
