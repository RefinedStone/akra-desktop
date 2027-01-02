import { expect, it } from "vitest";

import type { ProjectView, Said, Work, WorkView } from "../../shared/akraWork";
import type { ListContextResult, ProjectPlace } from "../../shared/projectContext";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { canPick, charCount, contextFailure, dayOf, hidesText, pieceAt, projectOfWork, saidNumber, talkedProjects, talkPlace, workProjectName } from "./contextView";
import { projectContext } from "./manyProjects";

const line = (number: number, extra: Partial<Said>): Said => ({ number, who: "akra", text: "", at: 0, workId: null, workspace: "/fixture", answers: [], ...extra });
const offer = (...ids: string[]) => ids.map((projectId) => ({ projectId, name: projectId }));

it("hides a text when the full or short id of a seen project is locked or unknown", () => {
  const id = (of: string) => `project-${of.repeat(64)}`;
  const context = (locked: boolean): ListContextResult => ({ pieces: [], projects: [["a", false], ["b", locked]].map(([of, isLocked]) =>
    ({ talks: 1, project: { id: id(of as string), name: "", aliases: [], places: [], locked: isLocked as boolean, generation: 1 } })) });
  const hides = (locked: boolean, ...seen: string[]) => hidesText(context(locked), { pastProjects: { text: seen } } as unknown as WorkView, "text");
  for (const seen of [id("b"), "bbbbbbbb"]) expect([hides(false, id("a"), seen), hides(true, id("a"), seen)]).toEqual([false, true]);
  for (const unknown of ["cccccccc", "*", ""]) expect(hides(false, "aaaaaaaa", unknown)).toBe(true);
});

it("checks borrowed decisions against source locks without adding tabs or reviving forgotten names", () => {
  const id = "project-source-12345678";
  const tab: ProjectView = { id: "target", name: "새 일", generation: 0, state: "deciding", reason: "answer", workIds: [] };
  const source = (locked: boolean, generation = 0, key = id) =>
    ({ talks: 1, project: { id: key, name: "지난 일", aliases: [], places: [], locked, generation } });
  const visible = (projects: ListContextResult["projects"], tabs = [tab], stale?: true) =>
    projectContext({ projects, pieces: [], stale }, tabs);
  const hidden = (value: ReturnType<typeof projectContext>, ref = id) =>
    hidesText(value, { pastProjects: { ask: [ref] } } as unknown as WorkView, "ask");
  const borrower = visible([source(false)]);
  expect(hidden(borrower)).toBe(false);
  expect(hidden(borrower, "12345678")).toBe(false);
  expect(borrower?.projects).toEqual([]);
  expect(JSON.stringify(borrower)).not.toContain("지난 일");
  expect(hidden(visible([source(true)]))).toBe(true);
  expect(hidden(visible([]))).toBe(true);
  expect(hidden(visible([source(false, 1)]))).toBe(true);
  expect(hidden(visible([source(false)], [tab], true))).toBe(true);
  expect(hidden(visible([source(false)], [{ ...tab, id, name: null }]))).toBe(true);
  expect(hidden(visible([source(false)], [{ ...tab, id, generation: 1 }]))).toBe(true);
  expect(hidden(visible([source(false), source(true, 0, "other-12345678")]), "12345678")).toBe(true);
});

it("splits a source at its first two colons only", () => {
  expect(talkPlace('codex:thread-1:["turn:1","item:2"]')).toEqual({ provider: "codex", threadId: "thread-1", turnId: "turn:1" });
  expect(talkPlace("claude:talk-1:item-1")).toEqual({ provider: "claude", threadId: "talk-1", turnId: null });
  expect(talkPlace("codex:thread-1:[]")).toEqual({ provider: "codex", threadId: "thread-1", turnId: null });
  for (const wrong of ["", "codex", "codex::x", "web:thread:x", "12"]) expect(talkPlace(wrong)).toBeNull();
  expect(["12", "0", "1:2", "-1", ""].map(saidNumber)).toEqual([12, null, null, null, null]);
});

it("closes a question after a pick or a newer question with the same project in the same folder", () => {
  const ask = line(2, { projectCandidates: offer("a", "b") });
  expect(canPick([line(1, { who: "me", projectId: "a" }), ask, line(3, { who: "me" })], ask)).toBe(true);
  expect(canPick([ask, line(3, { who: "me", projectId: "b" })], ask)).toBe(false);
  expect(canPick([ask, line(3, { projectCandidates: offer("b", "c") })], ask)).toBe(false);
  // 번호가 있으면 그 물음에만 답한 말이다. 다른 창에서 앞의 물음에 답했을 수 있다.
  expect([1, 2].map((questionNumber) => canPick([ask, line(3, { who: "me", projectId: "b", questionNumber })], ask))).toEqual([true, false]);
  // 다른 폴더의 말과 다른 후보는 이 물음의 답이 아니다.
  expect(canPick([ask, line(3, { who: "me", projectId: "a", workspace: "/other" }), line(4, { who: "me", projectId: "c" }), line(5, { projectCandidates: offer("c", "d") })], ask)).toBe(true);
});

it("follows the project of the latest line that has one", () => {
  const piece = (projectId: string) => ({ pieceId: "x", projectId, kind: "fact", status: "current", ask: null, text: "", sourceKind: "said", sourceRef: "1", sourceVersion: null, seenAt: 0 }) as const;
  expect(talkedProjects([line(1, { readPieces: [piece("a")] }), line(2, { readPieces: [piece("b"), piece("a")] }), line(3, {})])).toEqual(["b", "a"]);
  expect(talkedProjects([line(1, { readPieces: [piece("b")] }), line(2, { who: "me", projectId: "a" })])).toEqual(["a", "b"]);
  expect(talkedProjects([line(1, {})])).toEqual([]);
});

it("joins a work to the only project of its folder, and never by its name or repository id", () => {
  const repository = (id: string, workspace: string): ProjectPlace => ({ kind: "repository", repositoryId: id, workspace });
  const context = (...projects: [id: string, locked: boolean, ...places: ProjectPlace[]][]): ListContextResult => ({ pieces: [], projects: projects.map(([id, locked, ...places]) =>
    ({ talks: 1, project: { id, name: "booking", aliases: [], places, locked, generation: 1 } })) });
  const work = (workspace: string | null) => ({ project: "sample/booking", repository: workspace === null ? null : { id: "R_1", workspace, baseBranch: "main" } }) as Work;
  const locked = context(["a", true, { kind: "folder", path: "/other" }, repository("mark-1", "C:\\work\\booking")], ["b", false, { kind: "folder", path: "/notes" }]);
  expect(["C:/work/booking", "/notes", "C:/work/booking/.worktrees/one", "/booking", "", null].map((folder) => projectOfWork(locked, work(folder))?.id)).toEqual(["a", "b", undefined, undefined, undefined, undefined]);
  // 이름과 id 가 같아도 폴더가 다르면 모른다. 한 폴더에 프로젝트가 둘이어도 모른다.
  expect(projectOfWork(locked, { ...work("/elsewhere"), project: "booking", repository: { id: "mark-1", workspace: "/elsewhere", baseBranch: "main" } })).toBeUndefined();
  const twice = context(["a", true, repository("mark-1", "/work")], ["b", false, { kind: "folder", path: "/work" }]);
  expect(projectOfWork(twice, work("/work"))).toBeUndefined();

  expect(["C:/work/booking", "/notes", "/elsewhere", null].map((folder) => workProjectName(locked, work(folder)))).toEqual(["잠긴 프로젝트", "sample/booking", "알 수 없는 프로젝트", "알 수 없는 프로젝트"]);
  expect(workProjectName(null, work("C:/work/booking"))).toBe("sample/booking");
  // 아직 읽지 못했거나 다시 읽지 못했으면, 그 사이에 잠갔을 수 있다.
  expect([undefined, { ...locked, stale: true as const }].map((context) => workProjectName(context, work("/notes")))).toEqual(["프로젝트 확인 중", "프로젝트 확인 중"]);
  // 새 저장소라고 Gateway 가 확인한 폴더만 이름이 보인다. 목록에 있는 폴더이면 목록을 따른다.
  const fresh = { ...locked, newFolders: ["C:/work/new", "C:/work/booking"] };
  expect(["C:\\work\\new", "C:/work/new/.worktrees/one", "/elsewhere", "C:/work/booking", null].map((folder) => workProjectName(fresh, work(folder)))).toEqual(["sample/booking", "알 수 없는 프로젝트", "알 수 없는 프로젝트", "잠긴 프로젝트", "알 수 없는 프로젝트"]);
  expect(workProjectName({ ...fresh, stale: true }, work("C:/work/new"))).toBe("프로젝트 확인 중");
});

it("puts talks in the order they were held, and falls back to the day they were read", () => {
  expect([{ seenAt: 9, saidAt: 2 }, { seenAt: 3 }, { seenAt: 9, saidAt: 0 }].map(pieceAt)).toEqual([2, 3, 0]);
});

it("names the day of this computer, with the year when it is not this year", () => {
  const newYear = new Date(2026, 0, 1), day = (...at: [number, number, number, number, number]) => dayOf(new Date(...at).getTime(), newYear);
  expect([day(2026, 0, 1, 0, 0), day(2026, 0, 1, 23, 59)]).toEqual(["1월 1일", "1월 1일"]);
  expect(day(2025, 11, 31, 23, 59)).toBe("2025년 12월 31일");
});

it("says why a change did not happen without repeating the Gateway text", () => {
  const code = (message: string, number = -32000) => contextFailure(new JsonRpcError(number, message));
  expect(["project_context_disabled", "project_context_stale", "project_context_ask_person", "piece_missing", "invalid_piece", "secret_in_text", "hidden_names", "cannot_cover"].map((each) => code(each)))
    .toEqual(["off", "changed", "ask", "missing", "invalid", "secret", "hidden", "refused"].map((each) => `akra.context.failed.${each}`));
  expect([code("project storage error", -32603), contextFailure(new Error("timeout"))]).toEqual(["akra.context.failed.unknown", "akra.context.failed.unknown"]);
  expect(charCount("가😀")).toBe(2);
});
