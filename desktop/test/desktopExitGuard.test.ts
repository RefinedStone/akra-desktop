import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import type { BrowserWindow } from "electron";
import { expect, it, vi } from "vitest";
import { DesktopAgentPairing } from "../src/main/desktopAgentPairing";
import { DesktopExitGuard, unsavedTexts, type WindowWork } from "../src/main/desktopExitGuard";

const { spawn, ask, confirm } = vi.hoisted(() => ({ spawn: vi.fn(), ask: vi.fn(), confirm: vi.fn() }));
vi.mock("node:child_process", () => ({ spawn }));
vi.mock("electron", () => ({
  app: {}, Menu: {}, Tray: {}, clipboard: { writeText: vi.fn() },
  dialog: { showMessageBoxSync: ask, showMessageBox: confirm },
}));

const owner = (id: number, send = vi.fn()) => ({
  id, isDestroyed: () => false, isVisible: () => true, isMinimized: () => false,
  isEnabled: () => true, getChildWindows: () => [],
  webContents: { id, send, isDestroyed: () => false },
}) as unknown as BrowserWindow;

it("keeps every affected owner and work kind visible after eight browser threads", () => {
  const browser = Array.from({ length: 10 }, (_, i) => "browser-" + i);
  const guard = new DesktopExitGuard(id => ({
    reservations: 0, commands: 0, unsaved: [], browser: id === 1 ? browser : [], cli: id === 2, terminals: id === 2 ? 2 : 0, ui: id === 2 ? ["ui-9"] : [],
  }));
  ask.mockReturnValueOnce(0);
  expect(guard.allow([owner(1), owner(2), owner(3)], true)).toBe(false);
  const { detail } = ask.mock.lastCall![1];
  expect(detail).toContain("창 1 · 내장 브라우저 · 대화 browser-0 외 9건");
  expect(detail).toContain("창 2 · 화면 조작 요청 · 대화 ui-9");
  expect(detail).toContain("외부 CLI 화면 요청·승인 대기 (트레이로 숨겨도 연결 종료)");
  expect(detail).toContain("내장 터미널 2개");
  expect(detail).not.toContain("창 3");
});

it("asks before a close ends the commands that agents started", () => {
  const guard = new DesktopExitGuard(() => ({ reservations: 0, commands: 2, unsaved: [], browser: [], cli: false, terminals: 0, ui: [] }));
  ask.mockReturnValueOnce(0);
  expect(guard.allow([owner(1)], true)).toBe(false);
  expect(ask.mock.lastCall![1].detail).toContain("에이전트가 켜 둔 명령 2개 (창을 닫고 1분 뒤에 종료될 수 있음)");
});

it("asks for explicit discard of memory-only reservations but never for an empty queue", () => {
  const work = { reservations: 0, commands: 0, unsaved: [], browser: [], cli: false, terminals: 0, ui: [] };
  const guard = new DesktopExitGuard(() => work);
  ask.mockClear();
  expect(guard.allow([owner(1)], false)).toBe(true);
  expect(ask).not.toHaveBeenCalled();
  work.reservations = 2;
  ask.mockReturnValueOnce(0).mockReturnValueOnce(1);
  expect(guard.allow([owner(1)], true)).toBe(false);
  expect(ask.mock.lastCall![1].detail).toContain("예약 입력 2건 (창을 닫으면 목록 삭제)");
  expect(guard.allow([owner(1)], true)).toBe(true);
});

it("asks before a close, quit or reload drops unsaved text, says which text, and a reload ignores other work", () => {
  const work: WindowWork = { reservations: 2, commands: 0, unsaved: [], browser: [], cli: false, terminals: 1, ui: [] };
  const guard = new DesktopExitGuard(() => work);
  ask.mockClear();
  expect(guard.allowReload(owner(1))).toBe(true);
  expect(ask).not.toHaveBeenCalled();
  work.unsaved = ["issue", "commit"];
  ask.mockReturnValueOnce(0).mockReturnValueOnce(0).mockReturnValueOnce(1);
  expect(guard.allow([owner(1)], false)).toBe(false);
  expect(ask.mock.lastCall![1].detail).toContain("쓰던 이슈 글, 쓰던 커밋 메시지 (저장되지 않아 사라짐)");
  expect(guard.allowReload(owner(1))).toBe(false);
  expect(guard.allowReload(owner(1))).toBe(true);
});

it("takes only the known kinds of unsaved text from a window", () => {
  expect(unsavedTexts(["commit", "commit", "secret text", 1, "issue"])).toEqual(["issue", "commit"]);
  for (const value of ["commit", true, null, { length: 1 }]) expect(unsavedTexts(value)).toEqual([]);
});

it("only counts a paired CLI while a window request or explicit confirmation is pending", async () => {
  const pairing = new DesktopAgentPairing();
  const send = vi.fn();
  const stdout = new PassThrough();
  const frame = (data: object) => stdout.write(JSON.stringify(data) + "\n");
  spawn.mockReturnValueOnce(Object.assign(new EventEmitter(), {
    stdin: new PassThrough(), stderr: new PassThrough(), stdout, exitCode: 0,
  }));
  confirm.mockResolvedValueOnce({ response: 0 }).mockResolvedValueOnce({ response: 0 });
  pairing.updateScope(1, "fixture");
  pairing.start(owner(1, send), { executable: "fixture", cwd: ".", env: {} });
  try {
    frame({ type: "ready", endpoint: "/tmp/akra-agent-" + "a".repeat(32) + "/agent.sock" });
    await new Promise<void>(resolve => setImmediate(resolve));
    frame({ type: "pair", code: "123456" });
    await new Promise<void>(resolve => setImmediate(resolve));
    expect(pairing.hasPendingWork(1)).toBe(false);
    frame({ type: "request", request_id: "r", method: "theme/prepare", params: { theme: "dark" } });
    expect(pairing.hasPendingWork(1)).toBe(true);
    expect(pairing.hasPendingWork(2)).toBe(false);

    let deny!: () => void;
    confirm.mockImplementationOnce(() => new Promise(resolve => { deny = () => resolve({ response: 1 }); }));
    pairing.answer(1, send.mock.lastCall![1].id, { status: "prepared", current: "light", requested: "dark" });
    await vi.waitFor(() => expect(confirm).toHaveBeenCalledTimes(3));
    expect(pairing.hasPendingWork(1)).toBe(true);
    deny();
    await new Promise<void>(resolve => setImmediate(resolve));
    expect(pairing.hasPendingWork(1)).toBe(false);
    expect(send).toHaveBeenCalledTimes(1);
    frame({ type: "request", request_id: "b", method: "screen/read" });
    expect(pairing.hasPendingWork(1)).toBe(true);
    pairing.stop(1);
    expect(pairing.hasPendingWork(1)).toBe(false);
  } finally {
    pairing.stop(1);
  }
});
