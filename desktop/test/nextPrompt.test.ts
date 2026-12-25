import { describe, expect, it, vi } from "vitest";
import { completedPromptSource, matchesPromptSource, NEXT_PROMPT_TTL_MS, NextPromptController, type PromptSource } from "../src/renderer/session/nextPrompt";
import { applyNotifications, type Transcript, type TurnView } from "../src/renderer/conversation/transcript";

const source: PromptSource = { threadId: "t1", turnId: "turn-1", user: "오류 분석", assistant: "수정 완료", userItemId: "u1", finalItemId: "a1" };
const flush = async () => { await Promise.resolve(); await Promise.resolve(); };
function deferred() {
  let reply!: (value: unknown) => void;
  const promise = new Promise<unknown>(resolve => { reply = resolve; });
  return { promise, reply };
}
const turn = (items: TurnView["items"], status: TurnView["status"] = "completed"): TurnView => ({
  id: source.turnId, status, items, errorMessage: null, diff: null, plan: null, startedAt: null, durationMs: null,
});
const user = { type: "userMessage" as const, id: "u1", clientId: null,
  content: [{ type: "text" as const, text: source.user, text_elements: [] }] };
const final = { type: "agentMessage" as const, id: "a1", text: source.assistant,
  phase: "final_answer" as const, moderation: null, memoryCitation: null, delivery: null, questions: null };
describe("live next prompt candidate", () => {
  it("keeps the generation limits and the phase rule away from a native suggestion only", () => {
    const { phase: _, ...unlabelled } = final;
    const long = { ...unlabelled, text: "답".repeat(9000) } as typeof final;
    expect(completedPromptSource("t1", turn([user, long]), source.user)).toBeNull();
    const native = completedPromptSource("t1", turn([user, long]), source.user, "테스트 추가")!;
    expect(native).toMatchObject({ finalItemId: "a1", native: "테스트 추가" });
    expect(matchesPromptSource(native, "t1", turn([user, long]))).toBe(true);
    expect(matchesPromptSource(native, "t1", turn([user, { ...long, text: "다른 답" }]))).toBe(false);
    expect(completedPromptSource("t1", turn([user, { ...final, phase: "commentary" }]), source.user, "테스트 추가")).toBeNull();
  });
  it("uses exactly accepted user and final message, never commentary, reasoning, or other user content", () => {
    expect(completedPromptSource("t1", turn([user, {...final, id:"comment", phase:"commentary", text:"private notes"},
      {type:"reasoning", id:"r", summary:["internal"], content:["internal"]}, final]), source.user)).toEqual(source);
    expect(completedPromptSource("t1", turn([user, final], "failed"), source.user)).toBeNull();
    expect(completedPromptSource("t1", turn([user, final], "interrupted"), source.user)).toBeNull();
    expect(completedPromptSource("t1", turn([user, {...user, id:"steer"}, final]), source.user)).toBeNull();
    expect(completedPromptSource("t1", turn([user, {...final, phase:"commentary"}]), source.user)).toBeNull();
    expect(completedPromptSource("t1", turn([user, final]), "different")).toBeNull();
  });
  it("only generates for mounted composer, one request per offer, acceptance returns text without a send", async () => {
    const d = deferred();
    const generate = vi.fn(() => d.promise);
    const controller = new NextPromptController(generate);
    controller.offer(source);
    expect(controller.snapshot()).toBeNull();
    const unsubscribe = controller.subscribe(() => {});
    controller.offer(source);
    const offered = controller.snapshot()!;
    controller.start(offered, () => true);
    controller.start(offered, () => true);
    expect(generate).toHaveBeenCalledTimes(1);
    d.reply({ status:"completed", candidate:"테스트도 추가해 줘" });
    await flush();
    const ready = controller.snapshot()!;
    const insert = vi.fn();
    expect(controller.accept(ready, insert, () => true)).toBe(true);
    expect(insert).toHaveBeenCalledWith("테스트도 추가해 줘");
    expect(controller.accept(ready, insert, () => true)).toBe(false);
    expect(generate).toHaveBeenCalledTimes(1);
    unsubscribe();
  });
  it("rechecks evidence once before inserting and preserves changes during the check", async () => {
    const contextToken = "a".repeat(32);
    for (const outcome of ["fresh", "stale", "draft", "focus", "disconnected"] as const) {
      let confirm!: (value: boolean) => void;
      const check = vi.fn(() => new Promise<boolean>(resolve => { confirm = resolve; }));
      const controller = new NextPromptController(async () => ({status:"completed", candidate:"Follow-up", contextToken}), undefined, check);
      const unsubscribe = controller.subscribe(() => {});
      let revision = 0, focused = true;
      const hasFocus = () => focused;
      controller.offer(source);
      controller.start(controller.snapshot()!, () => revision === 0);
      await flush();
      const ready = controller.snapshot()!;
      const insert = vi.fn();
      expect(controller.accept(ready, insert, hasFocus)).toBe(true);
      expect(controller.accept(ready, insert, hasFocus)).toBe(false);
      expect(check).toHaveBeenCalledExactlyOnceWith(contextToken);
      expect(insert).not.toHaveBeenCalled();
      if (outcome === "draft") revision++;
      if (outcome === "focus") focused = false;
      if (outcome === "disconnected") controller.invalidate();
      confirm(outcome !== "stale");
      await flush();
      expect(insert.mock.calls).toEqual(outcome === "fresh" ? [["Follow-up"]] : []);
      expect(controller.snapshot()).toBeNull();
      unsubscribe();
    }
  });
  it("drops stale result after invalidation, draft revision changes, disconnect or unmount", async () => {
    for (const action of ["clear", "revision", "unmount"] as const) {
      const d = deferred(); const controller = new NextPromptController(() => d.promise);
      const unsubscribe = controller.subscribe(() => {});
      let revision = 0;
      controller.offer(source); controller.start(controller.snapshot()!, () => revision === 0);
      if (action === "clear") controller.invalidate();
      if (action === "revision") revision++;
      if (action === "unmount") unsubscribe();
      d.reply({status:"completed", candidate:"늦은 제안"});
      await flush();
      expect(controller.snapshot()).toBeNull();
      unsubscribe();
    }
  });
  it("expires pending and ready suggestions and rejects acceptance at the deadline before the timer runs", async () => {
    vi.useFakeTimers();
    try {
      for (const phase of ["pending", "ready", "acceptBoundary"] as const) {
        let now = 0;
        const d = deferred();
        const controller = new NextPromptController(() => d.promise, () => now);
        const unsubscribe = controller.subscribe(() => {});
        controller.offer(source);
        controller.start(controller.snapshot()!, () => true);
        if (phase !== "pending") {
          d.reply({status:"completed", candidate:"테스트 추가"});
          await flush();
          expect(controller.canAccept(controller.snapshot()!)).toBe(true);
        }
        now = NEXT_PROMPT_TTL_MS;
        if (phase === "acceptBoundary") {
          expect(controller.canAccept(controller.snapshot()!)).toBe(false);
          expect(controller.accept(controller.snapshot()!, vi.fn(), () => true)).toBe(false);
        } else {
          vi.advanceTimersByTime(NEXT_PROMPT_TTL_MS);
          if (phase === "pending") {
            d.reply({status:"completed", candidate:"늦은 후보"});
            await flush();
          }
        }
        expect(controller.snapshot()).toBeNull();
        unsubscribe();
      }
      expect(vi.getTimerCount()).toBe(0);
    } finally { vi.useRealTimers(); }
  });
  it("retains first-seen item order across old duplicates, phase replacement, and partial terminal events", () => {
    const transcript: Transcript = { threadId:"t1", title:"fixture", cwd:"/work", status:null, turns:[],
      olderTurnsCursor:null, tokenUsage:null };
    const notice = (method:string, item: TurnView["items"][number]) => ({
      method, params:{threadId:"t1",turnId:source.turnId,item}
    });
    const terminal = (items: TurnView["items"]) => ({
      method:"turn/completed",params:{threadId:"t1",turn:{id:source.turnId,status:"completed",items,error:null}}
    });
    const old = {...final,id:"old",text:"old"};
    const latest = {...final,id:"latest",text:"latest"};
    const completed = applyNotifications(transcript, [
      {method:"turn/started",params:{threadId:"t1",turn:{id:source.turnId,status:"inProgress",items:[],error:null}}},
      notice("item/started",user), notice("item/started",{...old,text:""}),
      notice("item/completed",old), notice("item/completed",latest),
      terminal([]), notice("item/completed",{...old,text:"old changed"}),
    ]);
    expect(completedPromptSource("t1",completed.turns.at(-1)!,source.user)?.assistant).toBe("latest");
    const changed = applyNotifications(completed,[notice("item/started",{...latest,phase:"commentary"})]);
    expect(completedPromptSource("t1",changed.turns.at(-1)!,source.user)?.assistant).toBe("old changed");
    const secondUser = applyNotifications(changed,[notice("item/started",{...user,id:"another"}),terminal([old])]);
    expect(completedPromptSource("t1",secondUser.turns.at(-1)!,source.user)).toBeNull();
  });
  it("matches source identity and content, not merely the completed turn id", () => {
    expect(matchesPromptSource(source, "t1", turn([user, final]))).toBe(true);
    expect(matchesPromptSource(source, "t1", turn([user, {...final, text:"다른 결과"}]))).toBe(false);
    expect(matchesPromptSource(source, "t1", turn([user, {...final, id:"a2"}]))).toBe(false);
    expect(matchesPromptSource(source, "t1", turn([user, {...user, id:"u2"}, final]))).toBe(false);
  });
  it("invalid output and nonempty draft guard never create a suggestion", async () => {
    const generate = vi.fn(async () => ({status:"completed", candidate:"두 줄\n제안"}));
    const controller = new NextPromptController(generate);
    controller.subscribe(() => {});
    controller.offer(source); controller.start(controller.snapshot()!, () => false);
    expect(generate).not.toHaveBeenCalled();
    controller.offer(source); controller.start(controller.snapshot()!, () => true);
    await flush();
    expect(controller.snapshot()).toBeNull();
  });
});
