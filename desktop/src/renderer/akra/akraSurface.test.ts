import raw from "../../../../tests/fixtures/akra_work_contract_v1.json?raw";
import React, { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";

import contextRaw from "../../../../tests/fixtures/project_context_contract_v1.json?raw";
import type { Chunk, Decision, ReadResult, Said } from "../../shared/akraWork";
import { setLanguage } from "../../shared/i18n";
import type { ListContextResult } from "../../shared/projectContext";
import { activeWork, AkraWriteNotSent, answerQuestion, inTalkOrder, restoreDraft, sendDraft, setDraft, foldKey, installAkraSurface, pieceKey, saveEdit, setPartOpen, startEdit, typeEdit, useAkraSurface, type AkraSurfaceSource } from "./akraSurface";
import type { ContextSource } from "./contextSource";
import { SheetBody } from "./SheetBody";
import { EMPTY_KERNEL_VIEW } from "../kernel/kernelConnection";
import { AkraWorkspace } from "./AkraWorkspace";

const fixture = JSON.parse(raw);
const samples = fixture.methods.read.results as Record<string, ReadResult>;
function source(snapshot: ReadResult): AkraSurfaceSource {
  return { getSnapshot: () => snapshot, subscribe: () => () => {}, say: async () => {}, answer: async () => {}, listen: async () => {}, stop: async () => {}, openRoom: async () => {} };
}
afterEach(() => { setLanguage("ko"); useAkraSurface.setState({ source: null, openedAt: null, draft: "", sending: false, sendFailed: null, answers: {}, folds: {} }); });

describe("Akra sheet contract", () => {
  it("offers parallel execution only for a handed Codex build in the attached repository", () => {
    const snapshot = samples.feature!;
    const { work } = snapshot.works[0]!;
    const chunk = { ...work.chunks[0]!, state: "building" as const, attemptId: "build1", pull: null };
    const workspace = "C:\\work\\project";
    const repository = { ...work.repository!, workspace: "C:/work/project" };
    const render = (enabled: boolean, folder = workspace, engine: "codex" | "dot" = "codex", mode = "ready") => {
      const view = { work: { ...work, repository, chunks: [chunk] }, dotRoom: null,
        bots: [{ engine, role: "build" as const, state: "thrown" as const, attemptId: mode === "stale" ? "old" : "build1", chunkId: chunk.id }] };
      const kernel = { ...EMPTY_KERNEL_VIEW, workspace: folder, phase: "attached" as const, parallel: { enabled },
        parallelControl: { ...EMPTY_KERNEL_VIEW.parallelControl, uncertain: mode === "unknown", pending: mode === "pending" ? "enable" as const : null } };
      return renderToStaticMarkup(createElement(AkraWorkspace, {
        source: source({ ...snapshot, works: [view], ...(mode === "many" ? { projects: [] } : {}) }), workspace, parallel: { kernel, start: vi.fn(), refresh: vi.fn() },
      }));
    };
    expect(render(false)).toContain("병렬 실행 대기 중");
    expect(render(false)).toContain("병렬 실행 켜기");
    expect(render(false, workspace, "codex", "stale")).not.toContain("akra-parallel-wait");
    expect(render(false, workspace, "codex", "many")).not.toContain("akra-parallel-wait");
    const unknown = render(false, workspace, "codex", "unknown");
    expect(unknown).toContain("새로 고침");
    expect(unknown).not.toContain("병렬 실행 켜기");
    expect(render(false, workspace, "codex", "pending")).toMatch(/<button type="button" disabled=""/);
    expect(render(true)).not.toContain("akra-parallel-wait");
    expect(render(false, "/other")).not.toContain("akra-parallel-wait");
    expect(render(false, workspace, "dot")).not.toContain("akra-parallel-wait");
  });
  it.each(["feature", "research", "bug", "question"])("renders the shared %s fixture with one product renderer", (name) => {
    const snapshot = samples[name]!;
    const html = renderToStaticMarkup(createElement(AkraWorkspace, { source: source(snapshot), workspace: null }));
    expect(html).toContain('data-testid="akra-talk"');
    expect(html).toContain(snapshot.said[0]!.text);
    expect(html.includes('data-testid="akra-sheet"')).toBe(name !== "question");
    expect(html).not.toMatch(/sample-model|sample-account|attemptId|sendsLeft|headSha|receipt|Codex|Claude/);
    expect(html.includes('data-testid="akra-open-room"')).toBe(snapshot.works.some((view) => view.dotRoom !== null));
  });

  it("says that Akra cannot reply until the Gateway says that it answers", () => {
    const note = (snapshot: ReadResult) => renderToStaticMarkup(createElement(AkraWorkspace, { source: source(snapshot), workspace: null }))
      .match(/data-testid="akra-note">([^<]*)</)?.[1];
    const { answering: _answering, ...older } = samples.question!;
    expect(note(older)).toBe("말은 저장됩니다. Akra는 아직 답할 수 없습니다.");
    expect(note({ ...older, answering: false })).toBe(note(older));
    expect(note(samples.question!)).toBe("하는 중에도 말할 수 있습니다.");
    setLanguage("en");
    expect(note(older)).toBe("Your messages are saved. Akra can’t reply yet.");
  });

  it("shows that Akra listens or could not reply, and only a failure offers a retry", () => {
    const view = (snapshot: ReadResult) => renderToStaticMarkup(createElement(AkraWorkspace, { source: source(snapshot), workspace: null }));
    const now = view({ ...samples.question!, listening: "now" });
    expect(now).toContain("Akra가 듣는 중입니다…");
    expect(now).not.toContain('data-testid="akra-listen"');
    const failed = view({ ...samples.question!, listening: "failed" });
    expect(failed).toContain("Akra가 답하지 못했습니다.");
    expect(failed).toMatch(/data-testid="akra-listen">다시 시도</);
    // 켜지 않은 곳이 답하지 못한 것은 실패가 아니다.
    const off = view({ ...samples.question!, answering: false, listening: "failed" });
    expect(off).toContain("Akra는 아직 답할 수 없습니다.");
    expect(off).not.toContain('data-testid="akra-listen"');
    // 옛 Codex 는 지금 판과 할 일을 말한다. 기획만 쉬어도 보인다. 다시 듣는 동안에는 듣는다고 한다.
    for (const listening of ["failed", undefined] as const) {
      const old = view({ ...samples.question!, listening, oldCodex: "0.144.0" });
      expect(old).toContain("Codex 0.145.0 이상이 필요합니다. 지금은 0.144.0입니다. Codex를 업데이트해 주세요.");
      expect(old).toContain('data-testid="akra-listen"');
    }
    expect(view({ ...samples.question!, listening: "now", oldCodex: "0.144.0" })).toContain("Akra가 듣는 중입니다…");
    // 가장 낮은 판은 넘었다. 전역 AGENTS.md 를 뺄 수 없는 판이다.
    expect(view({ ...samples.question!, oldCodex: "0.178.0" })).toContain("전역 AGENTS.md가 있으면 Codex 0.179.0 이상이 필요합니다. 지금은 0.178.0입니다. Codex를 업데이트해 주세요.");
    setLanguage("en");
    expect(view({ ...samples.question!, oldCodex: "0.144.0" })).toContain("This needs Codex 0.145.0 or later. You have 0.144.0. Please update Codex.");
    expect(view({ ...samples.question!, listening: "failed" })).toMatch(/couldn’t reply.*>Retry</);
  });

  it("does not call a noted work deciding before anyone starts it", () => {
    const deciding = samples.deciding!;
    const noted = { ...deciding, works: deciding.works.map((view) => ({ ...view, notStarted: true })) };
    const html = renderToStaticMarkup(createElement(AkraWorkspace, { source: source(noted), workspace: null }));
    expect(html).toMatch(/data-testid="akra-stage"[^>]*>아직 시작하지 않음</);
  });

  it.each([
    { language: "ko", latest: "최근 대화", stages: ["정하는 중", "하는 중", "확인 중"], notStarted: "아직 시작하지 않음" },
    { language: "en", latest: "Latest conversation", stages: ["Deciding", "Doing", "Checking"], notStarted: "Not started yet" },
  ] as const)("uses the sheet's stage and not-started priority in the $language work picker", ({ language, latest, stages, notStarted }) => {
    setLanguage(language);
    const snapshot = samples.feature!;
    const base = snapshot.works[0]!;
    for (const [index, stage] of (["deciding", "doing", "checking"] as const).entries()) {
      for (const pending of [undefined, false, true]) {
        const view = { ...base, notStarted: pending, work: { ...base.work, stage } };
        const neighbor = { ...base, work: { ...base.work, id: "neighbor" } };
        const html = renderToStaticMarkup(createElement(AkraWorkspace, {
          source: source({ ...snapshot, works: [view, neighbor] }), workspace: null,
        }));
        const label = pending ? notStarted : stages[index];
        expect(html).toContain('<option value="" selected="">' + latest + '</option>');
        expect(html).toContain('<option value="' + view.work.id + '">' + view.work.project + " · " + view.work.goal + " · " + label + '</option>');
        expect(html).toMatch(new RegExp('data-testid="akra-stage"[^>]*>' + label + '<'));
      }
    }
  });

  it("keeps the work picker's visibility and terminal-work filtering unchanged", () => {
    const snapshot = samples.feature!;
    const base = snapshot.works[0]!;
    const render = (works: ReadResult["works"]) => renderToStaticMarkup(createElement(AkraWorkspace, {
      source: source({ ...snapshot, works }), workspace: null,
    }));
    expect(render([base])).not.toContain('data-testid="akra-work-select"');
    const html = render([
      base,
      { ...base, work: { ...base.work, id: "active", stage: "checking" } },
      { ...base, work: { ...base.work, id: "finished", stage: "done" } },
      { ...base, work: { ...base.work, id: "halted", stage: "stopped" } },
    ]);
    expect(html).toContain('<option value="active">');
    expect(html).not.toMatch(/<option value="(?:finished|halted)">/);
  });

  it("does not reopen an old sheet after a short question, even when old works remain", () => {
    expect(activeWork({ ...samples.question!, works: samples.feature!.works })).toBeNull();
    const unordered = { ...samples.feature!, said: [...samples.feature!.said].reverse() };
    expect(activeWork(unordered)?.work.id).toBe("w-1");
  });

  it("puts a late source under its own answer and keeps the work of the newer one", () => {
    const feature = samples.feature!, last = Math.max(...feature.said.map((line) => line.number));
    const answer = (number: number, workId: string | null, more = {}) => ({ ...feature.said.at(-1)!, number, who: "akra" as const, workId, answers: [], text: `말 ${number}`, ...more });
    // 일이 없는 답의 출처가, 일이 있는 다음 답보다 늦게 왔다.
    const said = [answer(last + 1, null), answer(last + 2, "w-1"), answer(last + 3, null, { questionNumber: last + 1 })];
    const snapshot = { ...feature, said };
    expect(activeWork(snapshot)?.work.id).toBe("w-1");
    expect(inTalkOrder(said).map((line) => line.number - last)).toEqual([1, 3, 2]);
    const html = renderToStaticMarkup(createElement(AkraWorkspace, { source: source(snapshot), workspace: null }));
    expect([1, 3, 2].map((it) => html.indexOf(`>말 ${last + it}<`)).every((at, index, all) => at > (all[index - 1] ?? 0))).toBe(true);
  });

  it("keeps stage and existing room for empty parts, but never invents a missing work", () => {
    const snapshot = samples.feature!;
    expect(activeWork({ ...snapshot, works: [] })).toBeNull();
    const noParts = { ...samples.deciding!, works: samples.deciding!.works.map((view) => ({ ...view, work: { ...view.work, sheet: [] } })) };
    const html = renderToStaticMarkup(createElement(AkraWorkspace, { source: source(noParts), workspace: null }));
    expect(html).toContain('data-testid="akra-sheet"');
    expect(html).toContain('data-testid="akra-stage"');
    expect(html).toContain("정하는 중");
    expect(html).not.toContain('data-testid="akra-open-room"');
    expect(html).toContain('data-testid="akra-choice"');
    const doing = { ...snapshot, works: snapshot.works.map((view) => ({ ...view, work: { ...view.work, sheet: [] } })) };
    const active = renderToStaticMarkup(createElement(AkraWorkspace, { source: source(doing), workspace: null }));
    expect(active).toContain("하는 중");
    expect(active).toContain('data-testid="akra-open-room"');
  });

  it("falls back to escaped text without exposing unknown payload internals", () => {
    const view = samples.feature!.works[0]!;
    const render = (body: unknown) => renderToStaticMarkup(createElement(SheetBody, { body, view, context: null }));
    const html = render({ kind: "future", text: "<script>not executable</script>", engine: "secret-engine", receipt: "private" });
    expect(html).toContain("&lt;script&gt;");
    expect(html).not.toContain("<script>");
    expect(html).not.toMatch(/secret-engine|private/);
    expect(render({ kind: "future", receipt: "private" })).toContain("이 부품은 아직 표시할 수 없습니다.");
    expect(render(null)).toContain("이 부품은 아직 표시할 수 없습니다.");
    expect(render({ kind: "list", rows: [{ kind: "chunk", chunkId: "missing" }, null] })).toContain("아직 표시");
    expect(render({ kind: "table", columns: [null], rows: [null, [null]] })).not.toContain("null");
  });

  it("resolves only referenced chunks and decisions, with translated states", () => {
    setLanguage("en");
    const snapshot = samples.feature!;
    const html = renderToStaticMarkup(createElement(AkraWorkspace, { source: source(snapshot), workspace: null }));
    expect(html).toContain("Merged"); expect(html).toContain("Fixing");
    expect(html).toContain("You can keep talking while work continues.");
    const deciding = renderToStaticMarkup(createElement(AkraWorkspace, { source: source(samples.deciding!), workspace: null }));
    expect(deciding).toContain("Researching"); expect(deciding).toContain("Please decide");
  });

  it.each(["ko", "en"] as const)("shows only the referenced chunk's linked PR beside its state in %s", (language) => {
    setLanguage(language);
    const work = structuredClone(samples.feature!.works[0]!.work);
    const linked = { ...work.chunks[0]!, pull: { ...work.chunks[0]!.pull!, number: 123 } };
    const candidate = { ...work.chunks[1]!, pull: null, candidates: [{ pull: { ...linked.pull, number: 999 } }] };
    const body = { kind: "list", rows: [{ kind: "chunk", chunkId: linked.id }, { kind: "chunk", chunkId: candidate.id }] };
    const render = (chunks: readonly Chunk[] = [linked, candidate]) => renderToStaticMarkup(createElement(SheetBody, { body, view: { work: { ...work, chunks }, dotRoom: null }, context: null }));
    const html = render();
    expect(html).toContain('<span class="akra-state">' + (language === "ko" ? "합침" : "Merged") + ' · PR #123</span>');
    expect(html).not.toMatch(/PR #999|PR #42|<a\b|href=|role="link"|tabindex=/);
    expect((html.match(/PR #/g) ?? [])).toHaveLength(1);
    expect(render([{ ...linked, attemptId: "new-attempt", pull: null }, candidate])).not.toContain("PR #");
  });

  it("is off by default and old cleanup cannot remove a newer binding", () => {
    expect(useAkraSurface.getState().source).toBeNull();
    const first = source(samples.feature!), second = source(samples.bug!);
    const dispose = installAkraSurface(first);
    installAkraSurface(second); dispose();
    expect(useAkraSurface.getState().source).toBe(second);
  });

  it("preserves human folds independently of work revision and part id collisions", () => {
    installAkraSurface(source(samples.feature!));
    setPartOpen("w-1", "decisions", true); setPartOpen("w-2", "decisions", false);
    useAkraSurface.setState({ openedAt: null });
    expect(useAkraSurface.getState().folds[foldKey("w-1", "decisions")]).toBe(true);
    expect(useAkraSurface.getState().folds[foldKey("w-2", "decisions")]).toBe(false);
    expect(foldKey("a/b", "c")).not.toBe(foldKey("a", "b/c"));
  });
});

it("keeps an in-flight submission locked across navigation and preserves newer words", async () => {
  let release!: () => void;
  const say = vi.fn(() => new Promise<void>((resolve) => { release = resolve; }));
  const current = { ...source(samples.feature!), say };
  installAkraSurface(current);
  useAkraSurface.setState({ draft: "first" });
  const pending = sendDraft(current, "/work");
  useAkraSurface.setState({ openedAt: null, draft: "next words" });
  await sendDraft(current, "/work");
  expect(say).toHaveBeenCalledTimes(1);
  expect(useAkraSurface.getState().sending).toBe(true);
  release(); await pending;
  expect(useAkraSurface.getState().draft).toBe("next words");
  expect(useAkraSurface.getState().sending).toBe(false);
});

it("a late send completion cannot clear another source's draft", async () => {
  let release!: () => void;
  const first = { ...source(samples.feature!), say: () => new Promise<void>((resolve) => { release = resolve; }) };
  installAkraSurface(first); useAkraSurface.setState({ draft: "old" });
  const pending = sendDraft(first, null);
  const second = source(samples.bug!);
  installAkraSurface(second); useAkraSurface.setState({ draft: "new" });
  release(); await pending;
  expect(useAkraSurface.getState().source).toBe(second);
  expect(useAkraSurface.getState().draft).toBe("new");
});

it("keeps failed text and prevents duplicate question answers before a new snapshot", async () => {
  const answer = vi.fn(async () => {});
  const current = { ...source(samples.deciding!), answer, say: async () => { throw new Error("lost response"); } };
  installAkraSurface(current); useAkraSurface.setState({ draft: "keep me" });
  await sendDraft(current, null);
  expect(useAkraSurface.getState().sendFailed).toBe("unknown");
  expect(useAkraSurface.getState().draft).toBe("keep me");
  const params = { workId: "w-1", questionId: "q-place", optionId: "below" };
  await answerQuestion(current, "question", params);
  useAkraSurface.setState({ openedAt: null });
  await answerQuestion(current, "question", params);
  expect(answer).toHaveBeenCalledTimes(1);
});

it("locks unknown sends and choices across navigation, but permits proven pre-dispatch retry", async () => {
  const say = vi.fn(async () => { throw new Error("response lost after send"); });
  const answer = vi.fn(async () => { throw new Error("response lost after answer"); });
  const current = { ...source(samples.deciding!), say, answer };
  installAkraSurface(current); useAkraSurface.setState({ draft: "do not duplicate" });
  await sendDraft(current, null); useAkraSurface.setState({ openedAt: null });
  await sendDraft(current, null);
  expect(say).toHaveBeenCalledTimes(1);
  const params = { workId: "w-1", questionId: "q-place", optionId: "below" };
  await answerQuestion(current, "question", params); await answerQuestion(current, "question", params);
  expect(answer).toHaveBeenCalledTimes(1);
  expect(useAkraSurface.getState().answers.question).toBe("unknown");
  const rejected = vi.fn(async () => { throw new AkraWriteNotSent("not dispatched"); });
  const next = { ...source(samples.feature!), say: rejected };
  installAkraSurface(next); useAkraSurface.setState({ draft: "safe retry" });
  await sendDraft(next, null); await sendDraft(next, null);
  expect(rejected).toHaveBeenCalledTimes(2);
  expect(useAkraSurface.getState().sendFailed).toBe("rejected");
});


it("preserves the same words retyped while the earlier draft is sending (ABA)", async () => {
  let release!: () => void;
  const current = { ...source(samples.feature!), say: () => new Promise<void>((resolve) => { release = resolve; }) };
  installAkraSurface(current); setDraft("계속");
  const pending = sendDraft(current, null);
  setDraft(""); setDraft("계속");
  release(); await pending;
  expect(useAkraSurface.getState().draft).toBe("계속");
  expect(useAkraSurface.getState().sending).toBe(false);
  const next = sendDraft(current, null);
  release(); await next;
  expect(useAkraSurface.getState().draft).toBe("");
});

it("an older disposer cannot remove a reinstalled identical source", () => {
  const current = source(samples.feature!);
  const disposeOld = installAkraSurface(current);
  const disposeNew = installAkraSurface(current);
  setDraft("new binding");
  disposeOld();
  expect(useAkraSurface.getState().source).toBe(current);
  expect(useAkraSurface.getState().draft).toBe("new binding");
  disposeNew();
  expect(useAkraSurface.getState().source).toBeNull();
});

it.each(["success", "rejected", "unknown"])("ignores a %s send completion from the previous same-source installation", async (outcome) => {
  const writes: { resolve: () => void; reject: (error: Error) => void }[] = [];
  const current = { ...source(samples.feature!), say: () => new Promise<void>((resolve, reject) => { writes.push({ resolve, reject }); }) };
  installAkraSurface(current); setDraft("same");
  const old = sendDraft(current, null);
  installAkraSurface(current); setDraft("same");
  const fresh = sendDraft(current, null);
  if (outcome === "success") writes[0]!.resolve();
  else writes[0]!.reject(outcome === "rejected" ? new AkraWriteNotSent() : new Error("lost response"));
  await old;
  expect(useAkraSurface.getState().sending).toBe(true);
  expect(useAkraSurface.getState().sendFailed).toBeNull();
  expect(useAkraSurface.getState().draft).toBe("same");
  writes[1]!.resolve(); await fresh;
  expect(useAkraSurface.getState().sending).toBe(false);
  expect(useAkraSurface.getState().draft).toBe("");
});

it.each(["success", "rejected", "unknown"])("ignores a %s answer completion from the previous same-source installation", async (outcome) => {
  const writes: { resolve: () => void; reject: (error: Error) => void }[] = [];
  const current = { ...source(samples.deciding!), answer: () => new Promise<void>((resolve, reject) => { writes.push({ resolve, reject }); }) };
  const params = { workId: "w-1", questionId: "q-place", optionId: "below" };
  installAkraSurface(current);
  const old = answerQuestion(current, "question", params);
  installAkraSurface(current);
  const fresh = answerQuestion(current, "question", params);
  if (outcome === "success") writes[0]!.resolve();
  else writes[0]!.reject(outcome === "rejected" ? new AkraWriteNotSent() : new Error("lost response"));
  await old;
  expect(useAkraSurface.getState().answers.question).toBe("pending");
  writes[1]!.resolve(); await fresh;
  expect(useAkraSurface.getState().answers.question).toBe("sent");
});


it.each(["\n\nfirst\n\n\nsecond\n\n", "\r\n\r\nfirst\r\n\r\nsecond\r\n\r\n"])("sends draft line breaks unchanged: %j", async (draft) => {
  const say = vi.fn(async () => {});
  const current = { ...source(samples.feature!), say };
  installAkraSurface(current); setDraft(draft);
  expect(useAkraSurface.getState().draft).toBe(draft);
  await sendDraft(current, "/work");
  expect(say).toHaveBeenCalledExactlyOnceWith({ text: draft, workspace: "/work" }, undefined);
  expect(useAkraSurface.getState().draft).toBe("");
});

it.each(["", " \t\r\n\n "])("does not send whitespace-only draft %j, even with a recovered resend offer", async (draft) => {
  const say = vi.fn(async () => {});
  const current = { ...source(samples.feature!), say };
  installAkraSurface(current); setDraft(draft);
  await sendDraft(current, null);
  expect(useAkraSurface.getState()).toMatchObject({ draft, sending: false, sendFailed: null });
  useAkraSurface.setState({ sendFailed: "unknown", resends: { say: { id: "recovered" } } });
  await sendDraft(current, null, "recovered");
  expect(say).not.toHaveBeenCalled();
  expect(useAkraSurface.getState()).toMatchObject({ draft, sending: false, sendFailed: "unknown" });
});

it("resends the original line breaks and workspace while keeping the newer draft unchanged", async () => {
  let release!: () => void;
  const say = vi.fn(() => new Promise<void>((resolve) => { release = resolve; }));
  const current = { ...source(samples.feature!), say };
  const original = "\n\noriginal\n\n\nmessage\n\n", draft = "\nnew\n\ndraft\n";
  installAkraSurface(current); setDraft(original);
  const submitted = { params: { text: original, workspace: "/original" }, revision: useAkraSurface.getState().draftRevision };
  useAkraSurface.setState({ sendFailed: "unknown", resends: { say: { id: "resend", submitted } } });
  setDraft(draft);
  const pending = sendDraft(current, "/changed", "resend");
  expect(say).toHaveBeenCalledExactlyOnceWith(submitted.params, "resend");
  release(); await pending;
  expect(useAkraSurface.getState()).toMatchObject({ draft, sending: false, sendFailed: null });
});

it.each([
  { original: "same", draft: "\n\nsame\n\n" },
  { original: "\noriginal\n\nmessage\n", draft: "\nnew\n\ndraft\n" },
])("keeps the rejected resend and new draft separately using raw text: %j", async ({ original, draft }) => {
  const say = vi.fn(async () => { throw new AkraWriteNotSent("not dispatched"); });
  const current = { ...source(samples.feature!), say };
  installAkraSurface(current); setDraft(original);
  const submitted = { params: { text: original, workspace: "/original" }, revision: useAkraSurface.getState().draftRevision };
  useAkraSurface.setState({ sendFailed: "unknown", resends: { say: { id: "resend", submitted } } });
  setDraft(draft);
  await sendDraft(current, "/changed", "resend");
  expect(say).toHaveBeenCalledExactlyOnceWith(submitted.params, "resend");
  expect(useAkraSurface.getState()).toMatchObject({ draft, savedDraft: original, sendFailed: "rejected" });
  restoreDraft();
  expect(useAkraSurface.getState()).toMatchObject({ draft: original, savedDraft: draft, sendFailed: null });
  expect(say).toHaveBeenCalledTimes(1);
});


it.each([
  { original: "same", draft: "\n\nsame\n\n", showOriginal: true },
  { original: "\n\nsame\n\n", draft: "\n\nsame\n\n", showOriginal: false },
])("compares the resend notice with the raw draft: %j", ({ original, draft, showOriginal }) => {
  const current = source(samples.question!);
  installAkraSurface(current); setDraft(draft);
  useAkraSurface.setState({ sendFailed: "unknown", resends: { say: {
    id: "resend", submitted: { params: { text: original, workspace: null }, revision: 0 },
  } } });
  // The server renderer normally uses the store's initial snapshot. Read the current fixture instead.
  const snapshot = vi.spyOn(React, "useSyncExternalStore").mockImplementation((_subscribe, getSnapshot) => getSnapshot());
  try {
    const html = renderToStaticMarkup(createElement(AkraWorkspace, { source: current, workspace: null }));
    expect(html.includes("다시 보낼 글은")).toBe(showOriginal);
  } finally { snapshot.mockRestore(); }
});

describe("project context", () => {
  const listed = JSON.parse(contextRaw).methods.list.result as ListContextResult;
  const { said, bots } = fixture.projectContext as { said: Said; bots: NonNullable<ReadResult["works"][number]["bots"]> };
  const ask: Said = { ...said, readPieces: [], projectCandidates: [...said.projectCandidates!, { projectId: "p-other", name: "다른 프로젝트" }] };
  const talk: ReadResult = { ...samples.question!, said: [...samples.question!.said, said, { ...ask, number: 9 }] };
  function view(snapshot: ReadResult, context?: ListContextResult | null) {
    const surface = source(snapshot);
    return renderToStaticMarkup(createElement(AkraWorkspace, { workspace: null, source: context === undefined ? surface : { ...surface, context: {
      getSnapshot: () => context, subscribe: () => () => {}, refresh: async () => {}, lends: async () => [], edit: async () => {}, pin: async () => {}, remove: async () => {}, openTalk: async () => true,
    } } }));
  }
  const project = (locked: boolean): ListContextResult => ({ ...listed, projects: listed.projects.map((each) => ({ ...each, project: { ...each.project, locked } })) });

  it("does not save a mark of a hidden name after other names were hidden during the edit", async () => {
    const [first] = listed.pieces, edits: string[] = [];
    const as = (text: string): ListContextResult => ({ ...listed, pieces: [{ ...first!, piece: { ...first!.piece, text } }] });
    let context = as("(잠긴 프로젝트) 처럼 한다");
    const from = { getSnapshot: () => context, edit: async ({ text }: { text: string }) => { edits.push(text); } } as unknown as ContextSource;
    const save = async (text: string) => {
      const key = pieceKey(first!.piece);
      typeEdit(key, { text });
      await saveEdit(from, key);
      return useAkraSurface.getState().edits[key]?.failure;
    };
    startEdit(context.pieces[0]!.piece);
    // 그 사이에 하나를 풀고 다른 것을 잠갔다. 표시의 수는 같다.
    context = as("가게 처럼 (잠긴 프로젝트)");
    expect(await save("(잠긴 프로젝트) 처럼 만든다")).toBe("akra.context.failed.hidden");
    expect(await save("새로 만든다")).toBeUndefined();
    startEdit(context.pieces[0]!.piece);
    expect(await save("가게 (잠긴 프로젝트)")).toBeUndefined();
    expect(edits).toEqual(["새로 만든다", "가게 (잠긴 프로젝트)"]);
  });

  it("changes nothing while it is off, and adds only the structure button to a talk without read context", () => {
    for (const snapshot of [talk, ...Object.values(samples)]) expect(view(snapshot, null)).toBe(view(snapshot));
    const button = /<button type="button" aria-pressed="false" data-testid="akra-map-toggle">[^<]*<\/button>/;
    // 이 일들의 폴더는 목록에 없다. 잠긴 프로젝트일 수 있으므로 이름만 다르다.
    const unnamed = (snapshot: ReadResult): ReadResult => ({ ...snapshot, works: snapshot.works.map((each) => ({ ...each, work: { ...each.work, project: "프로젝트 이름 미확인" } })) });
    for (const snapshot of Object.values(samples)) expect(view(snapshot, listed).replace(button, "")).toBe(view(unnamed(snapshot)));
  });

  it("keeps an earlier quote from a known project and hides the lost source and the mixed answer", () => {
    const then = { ...said.readPieces![0]!, text: "그때의 글", status: "current" as const, sourceKind: "talk" as const, sourceRef: "codex:thread-1:[]" };
    const gone = { ...then, text: "잊은 프로젝트의 글", pieceId: "gone", projectId: "p-gone" };
    const html = view({ ...talk, works: [{ ...samples.feature!.works[0]!, bots }], said: [{ ...said, text: "두 곳을 보고 한 답", readPieces: [then, gone] }] }, listed);
    const read = html.match(/data-testid="akra-read">.*?<\/details>/)![0];
    expect(read).toContain("샘플 프로젝트 맥락 2개");
    expect(read.match(/그때의 글/g)).toHaveLength(1);
    expect(read).toContain("잠긴 프로젝트의 맥락입니다.");
    expect(html).not.toMatch(/잊은 프로젝트의 글|두 곳을 보고 한 답/);
    expect(html).toContain("지금은 이전 답변을 표시할 수 없습니다.");
    expect(html).toContain("다시 봐야 함");
    expect(html.replace(/<[^>]*>/g, " ")).not.toMatch(/봇|조각|토막|장부|색인|Codex|Claude|dot|p-example|p-gone|thread-1/);
  });

  it("withholds an old reply and the panel while the context is stale, then shows the original again", () => {
    const reply = { ...said, text: "확인할 인용 답변" };
    const current = { ...talk, said: [reply] };
    const stale = { ...listed, stale: true as const };
    for (const context of [null, undefined, stale, project(true), { ...listed, projects: [] }]) {
      const html = view(current, context);
      expect(html).not.toContain(reply.text);
      expect(html).not.toContain(reply.readPieces![0]!.text);
      expect(html).not.toContain("샘플 프로젝트 맥락");
    }
    expect(view(current, listed)).toContain(reply.text);
  });

  it("never names a locked project, and offers only projects that can be picked", () => {
    const open = view({ ...talk, said: [ask] }, listed);
    expect(open).toMatch(/data-testid="akra-project-p-example">샘플 프로젝트</);
    // 고르지 않은 물음이 둘이어도 새 물음의 단추는 누를 수 있다. 고른 말이 물음의 번호를 함께 보낸다.
    expect(view(talk, listed).match(/<button[^>]*data-testid="akra-project-p-example"/g)!.map((button) => button.includes("disabled"))).toEqual([true, false]);
    expect(open).not.toContain("akra-project-p-other");
    const html = view({ ...talk, works: samples.feature!.works.map((each) => ({ ...each, work: { ...each.work, project: "fixture/booking", repository: { ...each.work.repository!, workspace: "C:/fixture/sample" } } })) }, project(true));
    expect(html).toContain("잠긴 프로젝트 맥락 1개");
    expect(html).toContain("잠긴 프로젝트가 있습니다.");
    expect(html).toMatch(/<option value="w-1"[^>]*>잠긴 프로젝트 · /);
    for (const secret of ["샘플 프로젝트", "fixture/booking", "샘플 파일의 현재 상태", "샘플은 로컬에", "sample.txt"]) expect(html).not.toContain(secret);
  });

  // 잠금, 잊음, 꺼짐과 아직 읽지 않음, 다시 읽지 못함이다.
  const unknown = [project(true), { ...listed, projects: [] }, null, { ...project(false), stale: true as const }];

  it("shows a decision only while each project that its writer saw is known to be unlocked", () => {
    const sample = samples.feature!.works[0]!.work;
    // 봇이 답을 물음에 풀어 적었다.
    const past = { ...sample.decisions[0]!, id: "d-past", ask: "내 컴퓨터에만 둘까요?", answer: "빌린 답", source: "빌린 출처", by: "past" as const };
    const sheet = (context: ListContextResult | null, decision: Decision = past, projects: readonly string[] = ["p-example"]) => renderToStaticMarkup(createElement(SheetBody, {
      body: { kind: "facts", rows: [{ kind: "decision", decisionId: past.id }] }, context,
      view: { work: { ...sample, decisions: [decision] }, dotRoom: null, pastProjects: { [past.id]: projects } },
    }));
    expect(sheet(project(false))).toMatch(/내 컴퓨터에만 둘까요\?.*빌린 답.*빌린 출처/);
    for (const context of unknown) {
      expect(sheet(context)).toMatch(/숨긴 질문.*지금은 이전 답변을 표시할 수 없습니다\./);
      expect(sheet(context)).not.toMatch(/내 컴퓨터|빌린/);
      // 물음은 봇의 글이지만 사람이 한 답은 그대로 보인다.
      const answered = sheet(context, { ...past, by: "person", answer: "고친 답" });
      expect(answered).toMatch(/숨긴 질문.*고친 답/);
      expect(answered).not.toContain("내 컴퓨터");
      // 보기 전에 물었다.
      expect(sheet(context, past, [])).toContain("내 컴퓨터에만 둘까요?");
    }
    setLanguage("en");
    expect(sheet(null)).toContain("This past answer cannot be shown now.");
  });

  it("hides each part, chunk and question whose writer saw a project that cannot be shown", () => {
    const sample = samples.feature!.works[0]!;
    const copy = "내 컴퓨터에만 남긴다", chunk = { ...sample.work.chunks[0]!, title: copy, note: copy };
    const bodies = {
      text: { kind: "text", text: copy }, list: { kind: "list", rows: [{ kind: "chunk", chunkId: chunk.id }, { kind: "text", text: copy, mark: null, note: copy }] },
      table: { kind: "table", columns: [copy], rows: [[copy]] },
      facts: { kind: "facts", rows: [{ kind: "value", name: copy, value: copy, source: copy, mark: null }] }, future: { kind: "future", text: copy },
      made: { kind: "list", rows: [{ kind: "chunk", chunkId: chunk.id }] }, before: { kind: "text", text: "보기 전에 쓴 글" },
    };
    const { pastProjects } = fixture.projectContext as { pastProjects: Record<string, string[]> };
    const seen = Object.values(pastProjects)[0]!;
    const decision = { ...sample.work.decisions[0]!, id: "d-open", ask: copy, answer: null, by: "person" as const };
    const question = { id: "q-open", text: copy, decisionId: decision.id, options: [{ id: "o-1", label: copy }] };
    const work = { ...sample.work, decisions: [decision], questions: [question], chunks: [chunk], sheet: Object.entries(bodies).map(([id, body]) => ({ id, title: id === "facts" || id === "made" ? null : copy + id, folded: false, body: body as never })) };
    const projects = Object.fromEntries([...Object.keys(bodies).filter((id) => id !== "made" && id !== "before"), chunk.id, decision.id].map((id) => [id, seen]));
    const html = (context: ListContextResult) => view({ ...samples.feature!, works: [{ ...sample, work, pastProjects: projects }] }, context);
    expect(html(project(false)).split(copy).length - 1).toBeGreaterThan(15);
    for (const context of unknown.filter((each) => each !== null)) {
      // 보기 전에 쓴 부분의 이름만 남는다.
      expect(html(context).split(copy)).toHaveLength(2);
      expect(html(context)).toContain("보기 전에 쓴 글");
      expect(html(context).split("이전 답변을 표시할 수 없어 관련 내용도 숨겼습니다.")).toHaveLength(7);
      expect(html(context)).toContain("이전 답변을 표시할 수 없어 이 질문도 숨겼습니다. 맥락이 켜져 있는지, 프로젝트가 잠겨 있는지 확인해 주세요.");
      expect(html(context)).not.toContain("akra-pick-");
    }
  });
});
