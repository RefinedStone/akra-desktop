import type { IssueConfirmationResponse } from "./issueConfirmation";

export type ConfirmationKind = "decision" | "mode" | "autonomy" | "binding_resume" | "criterion_waiver" | "comment_request";
export interface ConfirmationDisplay {
  message: string;
  detail: string;
  confirm_label: string;
}

/** 커널이 보낸 글과, 같은 글을 화면의 말로 만드는 값이다. 값은 main 이 확인한다. */
export interface SentConfirmation extends ConfirmationDisplay {
  text?: unknown;
}

/** main이 만든 private utility channel 전용이다. renderer에는 이 채널을 전달하지 않는다. */
export type ConfirmationControl =
  | { type: "begin"; kind: ConfirmationKind; input: unknown; endpoint: string; executable: string }
  | { type: "answer"; approved: boolean }
  | { type: "submit"; allowed: boolean }
  | { type: "cancel" }
  | { type: "dispose" };

/** 등록, intent, proof, Gateway frame은 이 계약에 없다. */
export type ConfirmationEvent =
  | { type: "ready" }
  | { type: "prompt"; display: SentConfirmation }
  | { type: "will-submit" }
  | { type: "result"; response: IssueConfirmationResponse }
  | { type: "failed" };
