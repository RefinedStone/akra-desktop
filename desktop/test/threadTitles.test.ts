import { describe, expect, it } from "vitest";
import { fileMessage } from "../src/renderer/conversation/fileAttachment";
import { ProvisionalThreadTitles, provisionalThreadTitle, threadDisplayTitle, UNTITLED_THREAD } from "../src/renderer/session/threadTitles";

describe("display-only provisional thread titles", () => {
  it("preserves authoritative names and uses one bounded first meaningful line for fallback", () => {
    expect(threadDisplayTitle("내가 정한 이름", "다른 이름")).toBe("내가 정한 이름");
    expect(threadDisplayTitle("  ", "\n  Kotlin Kafka #2796\nadditional details")).toBe("Kotlin Kafka #2796");
    expect(threadDisplayTitle(null, "hello")).toBe(UNTITLED_THREAD);
    const wire = fileMessage('"결제" 를 봐\n둘째 줄', [], { kind: "commit", cwd: "/repo", commit: "a".repeat(40) });
    expect(threadDisplayTitle(null, wire)).toBe('"결제" 를 봐');
    expect(threadDisplayTitle(null, '{\n  "instruction": "bad \\q escape",\n  "viewing": {}\n}')).toBe("{");
    expect(threadDisplayTitle(null, wire.slice(0, wire.indexOf("kind")))).toBe('"결제" 를 봐');
    expect(provisionalThreadTitle("\n# Files mentioned by the user:\n\n## a.txt: C:/a.txt\n\n## My request:\n표를 고치세요")).toBe("표를 고치세요");
    expect(provisionalThreadTitle("hello!\nFix Kafka #123")).toBe("Fix Kafka #123");
    expect(provisionalThreadTitle("안녕하세요!\nKafka consumer 수정")).toBe("Kafka consumer 수정");
    expect(provisionalThreadTitle("hello\u202e")).toBeNull();
    expect(provisionalThreadTitle("hello\n```rs\nfn main() {}")).toBeNull();
    expect(provisionalThreadTitle("hello\nfix Kafka\npassword: abc")).toBeNull();
    const cluster = "👩🏽‍💻";
    expect(provisionalThreadTitle(cluster.repeat(50))).toBe(cluster.repeat(35) + "…");
    expect(provisionalThreadTitle("작업\u202e 확인")).toBe("작업 확인");
  });

  it("does not display obvious credential-bearing or code-fence input as a title", () => {
    for (const text of ["api_key=example", "Bearer test-token", "설정\npassword: abc", "https://user:pass@example.org", "```rs\nfn main() {}"]) {
      expect(provisionalThreadTitle(text)).toBeNull();
    }
  });

  it("only accepts a meaningful input for a newly registered unnamed local thread", () => {
    const titles = new ProvisionalThreadTitles();
    titles.register("old", "외부 이름", "");
    titles.register("existing", null, "기존 대화");
    titles.register("new", null, "");
    expect(titles.accepted("old", "덮어쓰지 않음")).toBeNull();
    expect(titles.accepted("existing", "덮어쓰지 않음")).toBeNull();
    expect(titles.accepted("new", "안녕하세요!")).toBeNull();
    expect(titles.accepted("new", "Kafka consumer 리뷰 #2796")).toBe("Kafka consumer 리뷰 #2796");
    expect(titles.accepted("new", "second task")).toBeNull();
    expect(titles.preview("new", null, "")).toBe("Kafka consumer 리뷰 #2796");
    expect(titles.preview("another", null, "서버 미리보기")).toBe("서버 미리보기");
  });

  it("replaces only the pending candidate and rejects invalid or stale model output", () => {
    const titles = new ProvisionalThreadTitles();
    titles.register("fresh", null, "");
    expect(titles.accepted("fresh", "Kafka 관련 오류 원인 분석")).not.toBeNull();
    const ticket = titles.beginGeneration("fresh")!;
    expect(titles.beginGeneration("fresh")).toBeUndefined();
    expect(titles.finishGeneration("fresh", ticket, "Kafka 오류 분석")).toBe("Kafka 오류 분석");
    expect(titles.finishGeneration("fresh", ticket, "late")).toBeNull();
    expect(titles.candidate("fresh")).toBe("Kafka 오류 분석");
    for (const action of ["rename", "external", "archive", "reset"] as const) {
      const current = new ProvisionalThreadTitles();
      current.register("fresh", null, "");
      current.accepted("fresh", "first task");
      const pending = current.beginGeneration("fresh")!;
      if (action === "rename") current.stopGenerating("fresh");
      if (action === "external") current.preview("fresh", "manual", "");
      if (action === "archive") current.forget("fresh");
      if (action === "reset") current.clear();
      expect(current.finishGeneration("fresh", pending, "late response")).toBeNull();
    }
    titles.register("bad", null, "");
    titles.accepted("bad", "original");
    expect(titles.finishGeneration("bad", titles.beginGeneration("bad")!, "first\nsecond")).toBeNull();
    expect(titles.candidate("bad")).toBe("original");
  });

  it("does not revive generation after an authoritative name or lifecycle event arrives before registration", () => {
    for (const action of ["manual", "external", "archive", "already-named", "already-existing"] as const) {
      const titles = new ProvisionalThreadTitles();
      if (action === "manual") titles.stopGenerating("fresh");
      if (action === "external") titles.preview("fresh", "external name", "");
      if (action === "archive") titles.forget("fresh");
      if (action === "already-named") titles.register("fresh", "server name", "");
      if (action === "already-existing") titles.register("fresh", null, "existing preview");
      titles.register("fresh", null, "");
      expect(titles.accepted("fresh", "late first input")).toBeNull();
      expect(titles.beginGeneration("fresh")).toBeUndefined();
    }
  });

  it("does not reserve another model attempt after a completed, failed or manually cancelled attempt", () => {
    for (const result of ["title", null, "manual"] as const) {
      const titles = new ProvisionalThreadTitles();
      titles.register("fresh", null, "");
      titles.accepted("fresh", "first task");
      const ticket = titles.beginGeneration("fresh")!;
      if (result === "manual") titles.stopGenerating("fresh");
      titles.finishGeneration("fresh", ticket, result);
      titles.register("fresh", null, "");
      expect(titles.accepted("fresh", "duplicate first input")).toBeNull();
      expect(titles.beginGeneration("fresh")).toBeUndefined();
    }
  });

  it("a manual attempt, external name, archive or reconnect prevents late provisional updates", () => {
    const titles = new ProvisionalThreadTitles();
    titles.register("manual", null, "");
    titles.stopGenerating("manual");
    expect(titles.accepted("manual", "late")).toBeNull();
    titles.register("external", null, "");
    expect(titles.accepted("external", "first task")).toBe("first task");
    expect(titles.preview("external", "실제 이름", "server")).toBe("server");
    expect(titles.preview("external", null, "server")).toBe("server");
    titles.register("archived", null, "");
    titles.forget("archived");
    expect(titles.accepted("archived", "late")).toBeNull();
    titles.register("reconnect", null, "");
    titles.clear();
    expect(titles.accepted("reconnect", "late")).toBeNull();
  });

  it("bounds per-renderer thread history with LRU eviction and rejects evicted completions", () => {
    const titles = new ProvisionalThreadTitles();
    let firstTicket: symbol | undefined;
    let recentTicket: symbol | undefined;
    for (let i = 0; i <= 2048; i += 1) {
      const id = "thread-" + i;
      titles.register(id, null, "");
      titles.accepted(id, "task " + i);
      const ticket = titles.beginGeneration(id)!;
      if (i === 0) firstTicket = ticket;
      if (i === 2048) recentTicket = ticket;
    }

    expect(titles.candidate("thread-2048")).toBe("task 2048");
    for (let i = 2049; i <= 4095; i += 1) {
      const id = "thread-" + i;
      titles.register(id, null, "");
      titles.accepted(id, "task " + i);
      titles.beginGeneration(id);
    }

    expect(titles.finishGeneration("thread-0", firstTicket!, "stale")).toBeNull();
    expect(titles.candidate("thread-0")).toBeUndefined();
    expect(titles.finishGeneration("thread-2048", recentTicket!, "recent result")).toBe("recent result");

    const state = titles as unknown as {
      eligible: Set<string>;
      registeredOrRetired: Set<string>;
      attempted: Set<string>;
      displayed: Map<string, string>;
      pending: Map<string, symbol>;
    };
    for (const size of [state.eligible.size, state.registeredOrRetired.size, state.attempted.size,
      state.displayed.size, state.pending.size]) {
      expect(size).toBeLessThanOrEqual(2048);
    }

    const waiting = new ProvisionalThreadTitles();
    for (let i = 0; i <= 4096; i += 1) waiting.register("waiting-" + i, null, "");
    const waitingState = waiting as unknown as { eligible: Set<string>; registeredOrRetired: Set<string> };
    expect(waitingState.eligible.size).toBeLessThanOrEqual(2048);
    expect(waitingState.registeredOrRetired.size).toBeLessThanOrEqual(2048);
  });
});
