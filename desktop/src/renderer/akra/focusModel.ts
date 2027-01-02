import type { CalledBot, ProjectView, Question, WorkView } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import { hidesText, type KnownContext } from "./contextView";
import { sameProject } from "./manyProjects";

export const finished = (view: WorkView) => view.work.stage === "done" || view.work.stage === "stopped";

/** A short display label only; never use it in an RPC or to identify a work. */
export function shortLabel(text: string, limit = 42): string {
  const chars = [...text.replace(/\s+/gu, " ").trim()];
  return chars.length > limit ? chars.slice(0, limit - 1).join("") + "…" : chars.join("");
}

export function technicalQuestion(view: WorkView, question: Question): boolean {
  return Array.isArray(view.technicalQuestionIds) && view.technicalQuestionIds.includes(question.id);
}

/** The V3 ledger's generation and membership are authoritative. A legacy unassigned card
 * may already have been redacted and must not reveal a former project or its controls. */
export function visibleWork(view: WorkView, project?: ProjectView): boolean {
  if (view.work.projectId) return !!project && sameProject(project, view.work.projectId) &&
    project.workIds.includes(view.work.id) && project.name !== null && project.reason !== "unreadable";
  // 번역 안 함: Gateway locked-name marker is a protocol value, not screen text.
  return !project && view.work.project !== "(잠긴 프로젝트)";
}

export function currentBots(view: WorkView): readonly CalledBot[] {
  if (finished(view) || view.notStarted) return [];
  return (view.bots ?? []).filter(bot => ["sending", "thrown", "looking", "again", "quiet"].includes(bot.state) &&
    (bot.chunkId === null || view.work.chunks.some(chunk => chunk.id === bot.chunkId && (bot.role !== "build" || chunk.attemptId === bot.attemptId) &&
      chunk.state !== "merged" && chunk.state !== "dropped")));
}

/** Count only accepted/observed attempts; a sending reservation is not a confirmed execution. */
export function runningWorks(views: readonly WorkView[]): number | null {
  if (views.some(view => !finished(view) && !view.notStarted && view.bots === undefined)) return null;
  return views.filter(view => currentBots(view).some(bot => bot.state !== "sending")).length;
}

export function technicalStatus(view: WorkView) {
  if (view.work.budget.sendsLeft === 0) return "akra.focus.budget" as const;
  const bots = currentBots(view).filter(bot => ["explore", "research", "read"].includes(bot.role));
  if (bots.some(bot => bot.state !== "sending")) return "akra.focus.technicalRunning" as const;
  if (bots.length) return "akra.focus.technicalDispatching" as const;
  return "akra.focus.technicalDeferred" as const;
}

export function workTitle(view: WorkView, project?: ProjectView): string {
  return visibleWork(view, project) ? shortLabel(view.work.goal) || t("akra.focus.untitled") : t("akra.focus.hiddenWork");
}

export function pullNumbers(view: WorkView, context: KnownContext): number[] {
  return [...new Set(view.work.chunks.flatMap(chunk => chunk.state !== "dropped" && chunk.pull && !hidesText(context, view, chunk.id)
    ? [chunk.pull.number] : []))];
}

export function preferredWork(views: readonly WorkView[]): WorkView | undefined {
  return views.find(view => !finished(view)) ?? views[0];
}

/** Dropped chunks are not part of the denominator. */
export function chunkProgress(view: WorkView): { merged: number; total: number } {
  const valid = view.work.chunks.filter(chunk => chunk.state !== "dropped");
  return { merged: valid.filter(chunk => chunk.state === "merged").length, total: valid.length };
}

export function awaitingPullReview(view: WorkView, context: KnownContext): boolean {
  return !finished(view) && view.bots !== undefined && view.work.chunks.some(chunk => chunk.state === "checking" &&
    chunk.pull !== null && !hidesText(context, view, chunk.id) &&
    !currentBots(view).some(bot => bot.role === "review" && (bot.chunkId === null || bot.chunkId === chunk.id)));
}
