// 대화 안 찾기이다 (plan 26 R1). 긴 대화는 보이는 턴만 그리므로, 화면이 아니라 대화 기록에서 찾는다.
import { shownBlocks } from "./answerMarkdown";
import type { TurnView } from "./transcript";
import { HEARTBEAT_LABEL } from "../../shared/appRequest";
import { heartbeatRequest } from "./heartbeat";
import { codeCall, shownAgentText, stepDetail, stepSummary, turnBlocks, userAttachments, userText, type StepItem } from "./turnBlocks";

type Item = TurnView["items"][number];

/** 문단 안의 줄바꿈은 화면에서 빈칸이다. 글자의 자리는 바뀌지 않는다. */
export const oneLine = (text: string): string => text.replace(/\s/g, " ");
/** 찾는 글이다. 화면에서 복사한 글에는 다른 빈칸이 있을 수 있다. */
export const findNeedle = (query: string): string => oneLine(query.trim().toLowerCase());

/** 화면에 보이는 답의 글이다. 덩어리 사이는 줄바꿈이고, 찾는 글은 그것을 넘지 못한다. 소문자로 준다. */
export const shownAnswer = (markdown: string): string => shownBlocks(markdown).map((block) => oneLine(block).toLowerCase()).join("\n");

/** 아이템은 바뀌면 새 객체이다. 답을 한 번만 해석한다. */
const known = new WeakMap<Item, string>();

function heartbeatText(item: Item): string {
  const request = heartbeatRequest(item);
  return request ? `${oneLine(request)}\n${HEARTBEAT_LABEL}`.toLowerCase() : "";
}

function itemText(item: Item, items: readonly Item[]): string {
  const before = known.get(item);
  if (before !== undefined) return before;
  const text = item.type === "agentMessage" ? shownAnswer(shownAgentText(item.text, items)) : item.type === "plan" ? shownAnswer(item.text)
    : item.type === "userMessage" ? [userText(item), ...userAttachments(item).flatMap((shown) => "image" in shown ? [] : "pasted" in shown ? [shown.pasted] : [shown.label, shown.note ?? ""])]
      .map((part) => oneLine(part).toLowerCase()).join("\n") : heartbeatText(item);
  known.set(item, text);
  return text;
}

const knownSteps = new WeakMap<StepItem, string>();
const knownWork = new WeakMap<TurnView["items"], string>();

/** 바꾼 파일의 경로이다. Windows 의 경로는 `/` 로도 준다. */
function changedPaths(step: StepItem, asWritten: boolean): string[] {
  const paths = step.type === "fileChange" ? step.changes.flatMap(({ path, kind }) => (kind.type === "update" && kind.move_path ? [path, kind.move_path] : [path])) : [];
  return asWritten ? paths : paths.map((path) => path.replaceAll("\\", "/"));
}

/** 찾은 단계의 한 줄이다. 파일 변경의 줄은 이름만 보이고 길면 잘리므로, 거기에 없는 파일은 전체 경로로 보인다. */
export function foundLine(step: StepItem, needle: string): string {
  const line = stepSummary(step), has = (text: string) => oneLine(text).toLowerCase().includes(needle);
  if (step.type !== "fileChange" || (has(line) && !line.endsWith("…"))) return line;
  return changedPaths(step, needle.includes("\\")).filter(has).join(", ") || line;
}

/** 작업 단계의 한 줄과, 바꾼 파일의 경로와, 펼치면 보이는 명령, 코드, 지시이다. 출력은 넣지 않는다. 소문자로 준다. */
export function stepText(step: StepItem): string {
  const before = knownSteps.get(step);
  if (before !== undefined) return before;
  const { command, request } = stepDetail(step);
  const text = [stepSummary(step), ...changedPaths(step, true), ...changedPaths(step, false), command, codeCall(step)?.code, request].flatMap((part) => (part ? [oneLine(part).toLowerCase()] : [])).join("\n");
  knownSteps.set(step, text);
  return text;
}

/** 단계로 그린 아이템만 본다. 질문 카드나 그림이 된 도구 호출은 단계가 아니다. */
function workText(items: TurnView["items"]): string {
  const before = knownWork.get(items);
  if (before !== undefined) return before;
  const text = turnBlocks(items).flatMap((block) => (block.type === "activity" ? block.steps.map(stepText) : [])).join("\n");
  knownWork.set(items, text);
  return text;
}

/** 작업 단계에 `query` 가 있는 턴의 자리이다. */
export function findWork(turns: readonly TurnView[], query: string): number[] {
  const needle = findNeedle(query);
  if (needle.length === 0) return [];
  return turns.flatMap((turn, index) => (workText(turn.items).includes(needle) ? [index] : []));
}

/** 사용자 글이나 에이전트 답에 `query` 가 있는 턴의 자리이다. 대소문자를 가리지 않는다. 빈 글이면 없다. */
export function findTurns(turns: readonly TurnView[], query: string): number[] {
  const needle = findNeedle(query);
  if (needle.length === 0) return [];
  return turns.flatMap((turn, index) => (turn.items.some((item) => itemText(item, turn.items).includes(needle)) ? [index] : []));
}

/** `text` 안에서 `needle` 이 시작하는 자리이다. 둘 다 소문자로 준다. */
export function matchOffsets(text: string, needle: string): number[] {
  const offsets: number[] = [];
  if (needle.length === 0) return offsets;
  for (let from = text.indexOf(needle); from !== -1; from = text.indexOf(needle, from + needle.length)) {
    offsets.push(from);
  }
  return offsets;
}

/** 검색 결과를 원문 텍스트의 UTF-16 범위로 돌려준다. */
export function matchRanges(text: string, needle: string): Array<{ start: number; end: number }> {
  if (needle.length === 0) return [];
  const starts: number[] = [];
  const ends: number[] = [];
  let originalOffset = 0;
  for (const character of text) {
    const nextOffset = originalOffset + character.length;
    for (let unit = 0; unit < character.toLowerCase().length; unit += 1) {
      starts.push(originalOffset);
      ends.push(nextOffset);
    }
    originalOffset = nextOffset;
  }
  // 전체 문자열을 변환해야 그리스어 어말 시그마 같은 문맥 규칙도 유지된다.
  return matchOffsets(text.toLowerCase(), needle).map((offset) => ({
    start: starts[offset]!,
    end: ends[offset + needle.length - 1]!,
  }));
}
