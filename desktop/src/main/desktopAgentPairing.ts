import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { clipboard, dialog, type BrowserWindow } from "electron";
import { randomUUID } from "node:crypto";
import { IPC_CHANNELS } from "../shared/bridge";
import type { DesktopAgentAction, DesktopAgentAnswer } from "../shared/desktopAgent";
import { encodeFrame, object, readFrames } from "../browser-mcp/frames";

const PAIRING_MS = 125_000;
const WINDOW_REPLY_MS = 3_000;
const METHODS = ["session/status", "screen/read", "panel/open"] as const;
type Method = typeof METHODS[number];
type AgentReply = { status: DesktopAgentAnswer["status"] | "denied"; result?: object };
const REQUEST_ID = /^[a-zA-Z0-9_-]{1,64}$/;
const ENDPOINT = /^(?:\\\\\.\\pipe\\akra-agent-[0-9a-f]{32}|\/(?:private\/)?tmp\/akra-agent-[0-9a-f]{32}\/agent\.sock)$/;

interface Session {
  owner: number;
  window: BrowserWindow;
  scope: string;
  child: ChildProcessWithoutNullStreams;
  dialog: AbortController;
  timer: NodeJS.Timeout;
  removeFrames: () => void;
  phase: "starting" | "showing_command" | "waiting" | "confirming" | "paired";
  reviewTarget?: string;
  pending?: { id: string; timer: NodeJS.Timeout; resolve: (answer: DesktopAgentAnswer) => void };
}

export class DesktopAgentPairing {
  private readonly scopes = new Map<number, string>();
  private readonly sessions = new Map<number, Session>();
  private readonly holds = new Set<"locked" | "suspended">();
  private readonly sheets = new Set<number>();

  setSheet(owner: number, shown: boolean): void {
    if (shown) this.sheets.add(owner);
    else this.sheets.delete(owner);
  }

  answer(owner: number, id: unknown, value: unknown): void {
    const session = this.sessions.get(owner);
    if (!session || !session.pending || session.pending.id !== id) return;
    this.settle(session, readScreenAnswer(value));
  }

  updateScope(owner: number, scope: string | null): void {
    if (this.scopes.get(owner) === scope) return;
    this.stop(owner);
    if (scope === null) this.scopes.delete(owner);
    else this.scopes.set(owner, scope);
  }

  setHold(reason: "locked" | "suspended", enabled: boolean): void {
    if (enabled) {
      this.holds.add(reason);
      for (const owner of this.sessions.keys()) this.stop(owner);
    } else {
      this.holds.delete(reason);
    }
  }

  start(window: BrowserWindow, launch: { executable: string; env: NodeJS.ProcessEnv; cwd: string }): void {
    const owner = window.webContents.id;
    const scope = this.scopes.get(owner);
    if (!scope || !this.available(window)) {
      void dialog.showMessageBox(window, {
        message: "외부 CLI 연결을 시작할 수 없습니다.",
        detail: "연결된 로컬 작업 창을 연 뒤 다시 시도하세요.",
      });
      return;
    }
    if (this.sessions.get(owner)?.phase === "paired") {
      void dialog.showMessageBox(window, {
        message: "이 창의 외부 CLI 연결이 이미 열려 있습니다.",
        detail: "새 연결이 필요하면 파일 메뉴에서 현재 연결을 끊으세요.",
      });
      return;
    }
    this.stop(owner);
    const child = spawn(launch.executable, ["desktop-agent-bridge"], {
      env: launch.env, cwd: launch.cwd, windowsHide: true, stdio: "pipe",
    });
    const session: Session = {
      owner, window, scope, child, dialog: new AbortController(),
      phase: "starting", timer: setTimeout(() => this.stop(owner), PAIRING_MS),
      removeFrames: () => {},
    };
    this.sessions.set(owner, session);
    const close = () => { if (this.sessions.get(owner) === session) this.stop(owner); };
    session.removeFrames = readFrames(child.stdout, (frame) => {
      void this.receive(session, frame, launch.executable).catch(close);
    }, close, 64 * 1024);
    child.stderr.resume();
    child.once("exit", close);
    child.once("error", close);
    child.stdout.once("end", close);
    child.stdin.once("error", close);
    this.send(session, { type: "configure", methods: METHODS });
  }

  stop(owner: number): void {
    const session = this.sessions.get(owner);
    if (!session) return;
    this.sessions.delete(owner);
    this.settle(session, { status: "stale" });
    clearTimeout(session.timer);
    session.dialog.abort();
    session.removeFrames();
    session.child.stdin.end();
    if (session.child.exitCode === null && session.child.signalCode === null) {
      const timer = setTimeout(() => session.child.kill(), 2_000).unref();
      session.child.once("close", () => clearTimeout(timer));
    }
  }

  private available(window: BrowserWindow): boolean {
    return !this.holds.size && !window.isDestroyed() && window.isVisible() && !window.isMinimized();
  }

  private current(session: Session): boolean {
    return this.sessions.get(session.owner) === session && this.scopes.get(session.owner) === session.scope
      && this.available(session.window);
  }

  private async receive(session: Session, frame: unknown, executable: string): Promise<void> {
    if (!this.current(session) || !object(frame)) {
      this.stopIfCurrent(session);
      return;
    }
    if (session.phase === "starting" && frame.type === "ready" && typeof frame.endpoint === "string" &&
      ENDPOINT.test(frame.endpoint)) {
      session.phase = "showing_command";
      const command = pairingCommand(executable, frame.endpoint, process.platform);
      const result = await dialog.showMessageBox(session.window, {
        message: "이 창에 외부 CLI 연결",
        detail: (process.platform === "win32" ? "PowerShell" : "터미널") +
          "에서 복사한 명령을 실행하세요. 터미널과 이 창의 짝짓기 번호가 같을 때만 허용하세요.",
        buttons: ["터미널 명령 복사", "취소"],
        defaultId: 0, cancelId: 1, signal: session.dialog.signal,
      });
      if (this.current(session) && result.response === 0) {
        session.phase = "waiting";
        clipboard.writeText(command);
      } else {
        this.stopIfCurrent(session);
      }
      return;
    }
    if (session.phase === "waiting" && frame.type === "pair" && typeof frame.code === "string" &&
      /^[0-9]{6}$/.test(frame.code)) {
      session.phase = "confirming";
      clearTimeout(session.timer);
      session.timer = setTimeout(() => this.stopIfCurrent(session), PAIRING_MS);
      const result = await dialog.showMessageBox(session.window, {
        message: "이 창의 외부 CLI 연결을 허용합니까?",
        detail: "짝짓기 번호 " + frame.code + "\n이 창의 상태와 화면 종류를 읽고 변경 검토 패널을 열 수 있습니다.",
        buttons: ["허용", "거부"],
        defaultId: 1, cancelId: 1, signal: session.dialog.signal,
      });
      if (!this.current(session)) {
        this.stopIfCurrent(session);
        return;
      }
      const allow = result.response === 0;
      if (allow) {
        session.phase = "paired";
        clearTimeout(session.timer);
      }
      this.send(session, { type: "decision", code: frame.code, allow });
      this.audit("session/pair", allow ? "done" : "denied");
      return;
    }
    if (session.phase === "paired" && frame.type === "request" && typeof frame.request_id === "string" &&
      REQUEST_ID.test(frame.request_id) && isMethod(frame.method)) {
      const reply = await this.request(session, frame.method, frame.params);
      if (this.current(session)) {
        this.send(session, { type: "answer", request_id: frame.request_id, ...reply });
        this.audit(frame.method, reply.status);
      } else {
        this.stopIfCurrent(session);
      }
      return;
    }
    this.stopIfCurrent(session);
  }

  private async request(session: Session, method: Method, params: unknown): Promise<AgentReply> {
    if (method === "session/status") return { status: params == null ? "done" : "denied" };
    const target = session.reviewTarget;
    if (method === "screen/read") {
      delete session.reviewTarget;
      if (params != null) return { status: "denied" };
    } else {
      if (!object(params) || Object.keys(params).length !== 1 || typeof params.target_id !== "string") {
        return { status: "denied" };
      }
      if (!target || params.target_id !== target) return { status: "stale" };
    }
    if (this.sheets.has(session.owner) || !session.window.isEnabled() ||
      session.window.getChildWindows().some((window) => window.isModal() && window.isVisible())) {
      return { status: "needs_user" };
    }
    if (session.pending) return { status: "busy" };

    const answer = await this.requestWindow(session, method);
    if (answer.status !== "done") return answer;
    if (method === "panel/open") {
      if (!answer.reviewOpen) return { status: "needs_user" };
      return { status: "done", result: { panel_id: target, open: true } };
    }

    if (answer.reviewAvailable) session.reviewTarget = randomUUID();
    const panels = session.reviewTarget
      ? [{ id: session.reviewTarget, kind: "review", open: answer.reviewOpen }]
      : [];
    return { status: "done", result: { view: answer.view, panels } };
  }

  private requestWindow(session: Session, method: DesktopAgentAction["method"]): Promise<DesktopAgentAnswer> {
    const id = randomUUID();
    const deadline = Date.now() + WINDOW_REPLY_MS;
    return new Promise((resolve) => {
      const timer = setTimeout(() => this.settle(session, { status: "timeout" }), WINDOW_REPLY_MS);
      session.pending = { id, timer, resolve };
      session.window.webContents.send(IPC_CHANNELS.desktopAgentAction, { id, scope: session.scope, method, deadline });
    });
  }

  private settle(session: Session, answer: DesktopAgentAnswer): void {
    const pending = session.pending;
    if (!pending) return;
    delete session.pending;
    clearTimeout(pending.timer);
    pending.resolve(answer);
  }

  private send(session: Session, frame: object): void {
    if (this.current(session)) session.child.stdin.write(encodeFrame(frame));
  }

  private stopIfCurrent(session: Session): void {
    if (this.sessions.get(session.owner) === session) this.stop(session.owner);
  }

  private audit(method: string, status: string): void {
    console.info("[akra] desktop agent", { actor: "external_cli", method, status, at: new Date().toISOString() });
  }
}

function isMethod(method: unknown): method is Method {
  return METHODS.some((allowed) => allowed === method);
}

function readScreenAnswer(value: unknown): DesktopAgentAnswer {
  if (!object(value)) return { status: "stale" };
  if (value.status === "needs_user" || value.status === "user_editing" || value.status === "timeout") {
    return { status: value.status };
  }
  if (value.status !== "done" || (value.view !== "home" && value.view !== "thread" && value.view !== "fleet") ||
    typeof value.reviewAvailable !== "boolean" || typeof value.reviewOpen !== "boolean") {
    return { status: "stale" };
  }
  return { status: "done", view: value.view, reviewAvailable: value.reviewAvailable, reviewOpen: value.reviewOpen };
}

function pairingCommand(executable: string, endpoint: string, platform: NodeJS.Platform): string {
  if (platform === "win32") {
    const quote = (value: string) => "'" + value.replaceAll("'", "''") + "'";
    return "& " + quote(executable) + " desktop-agent-connect " + quote(endpoint);
  }
  const quote = (value: string) => "'" + value.replaceAll("'", "'\\''") + "'";
  return quote(executable) + " desktop-agent-connect " + quote(endpoint);
}
