import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { clipboard, dialog, type BrowserWindow } from "electron";
import { randomUUID } from "node:crypto";
import { IPC_CHANNELS } from "../shared/bridge";
import { MAX_DESKTOP_AGENT_REVIEW_ITEMS, type DesktopAgentAnswer, type DesktopAgentGuard, type DesktopAgentProposal,
  type DesktopAgentRequest, type DesktopAgentReviewItem, type DesktopAgentReviewRequest } from "../shared/desktopAgent";
import { encodeFrame, object, readFrames } from "../browser-mcp/frames";
import { t } from "../shared/i18n";

const PAIRING_MS = 125_000;
const WINDOW_REPLY_MS = 3_000;
const PREPARATION_MS = 45_000;
const METHODS = ["session/status", "screen/read", "panel/open", "theme/read", "theme/prepare", "thread/prepare", "review/read", "review/navigate"] as const;
type Method = typeof METHODS[number];
type AgentReply = { status: DesktopAgentGuard | "done" | "awaiting_user"; result?: object };
const REQUEST_ID = /^[a-zA-Z0-9_-]{1,64}$/;
const ITEM_ID = /^[a-f0-9-]{36}$/;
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
  reviewItems?: Set<string>;
  confirmation?: { id: string; expiresAt: number; abort: AbortController };
  confirmationResult?: { id: string; status: AgentReply["status"] };
  pending?: { id: string; timer: NodeJS.Timeout; resolve: (answer: DesktopAgentAnswer) => void };
}

export class DesktopAgentPairing {
  private readonly scopes = new Map<number, string>();
  private readonly sessions = new Map<number, Session>();
  private readonly holds = new Set<"locked" | "suspended">();
  private readonly sheets = new Set<number>();

  /** Hiding the window ends the pairing. An idle connection is not active work. */
  hasPendingWork(owner: number): boolean {
    const session = this.sessions.get(owner);
    return Boolean(session?.pending || (session?.confirmation && !session.confirmation.abort.signal.aborted));
  }

  setSheet(owner: number, shown: boolean): void {
    if (shown) this.sheets.add(owner);
    else this.sheets.delete(owner);
  }

  answer(owner: number, id: unknown, value: unknown): void {
    const session = this.sessions.get(owner);
    if (!session || !session.pending || session.pending.id !== id) return;
    this.settle(session, readWindowAnswer(value));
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
        message: t("main.cliUnavailable"),
        detail: t("main.cliUnavailableHint"),
      });
      return;
    }
    if (this.sessions.get(owner)?.phase === "paired") {
      void dialog.showMessageBox(window, {
        message: t("main.cliAlready"),
        detail: t("main.cliAlreadyHint"),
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
    session.confirmation?.abort.abort();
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
        message: t("main.cliConnect"),
        detail: t("main.cliRunCommand", { shell: process.platform === "win32" ? "PowerShell" : t("main.theTerminal") }),
        buttons: [t("main.cliCopyCommand"), t("common.cancel")],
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
        message: t("main.cliAsk"),
        detail: t("main.cliAskDetail", { code: frame.code }),
        buttons: [t("common.allow"), t("common.deny")],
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
    if (method === "session/status") {
      if (params != null) return { status: "denied" };
      const confirmation = session.confirmation;
      const result = session.confirmationResult;
      if (confirmation) return { status: "done", result: { preparation: {
        id: confirmation.id, status: "awaiting_user", expires_at: new Date(confirmation.expiresAt).toISOString(),
      } } };
      if (result) return { status: "done", result: { preparation: result } };
      return { status: "done" };
    }
    if (session.pending || session.confirmation) return { status: "busy" };
    if (this.blockedWindow(session)) return { status: "needs_user" };

    if (method === "theme/read") {
      if (params != null) return { status: "denied" };
      const answer = await this.requestWindow(session, { method });
      return answer.status === "theme"
        ? { status: "done", result: { theme: answer.theme } }
        : guardReply(answer);
    }
    if (method === "theme/prepare" || method === "thread/prepare") {
      const proposal = readProposal(method, params);
      return proposal ? this.prepare(session, proposal) : { status: "denied" };
    }
    if (method === "review/read" || method === "review/navigate") {
      const request = readReviewRequest(method, params);
      if (!request) return { status: "denied" };
      if (request.method === "review/read") delete session.reviewItems;
      else if (!session.reviewItems?.has(request.targetId)) return { status: "stale" };
      const answer = await this.requestWindow(session, request);
      if (request.method === "review/read" && answer.status === "review") {
        session.reviewItems = new Set(answer.items.map((item) => item.item_id));
        return { status: "done", result: { items: answer.items } };
      }
      if (request.method === "review/navigate" && answer.status === "review_item" && answer.item.item_id === request.targetId) {
        return { status: "done", result: answer.item };
      }
      return guardReply(answer);
    }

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
    const answer = await this.requestWindow(session, { method });
    if (answer.status !== "done") return guardReply(answer);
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

  private blockedWindow(session: Session): boolean {
    return this.sheets.has(session.owner) || !session.window.isEnabled() ||
      session.window.getChildWindows().some((window) => window.isModal() && window.isVisible());
  }

  private async prepare(session: Session, proposal: DesktopAgentProposal): Promise<AgentReply> {
    const confirmation = { id: randomUUID(), expiresAt: Date.now() + PREPARATION_MS, abort: new AbortController() };
    const answer = await this.requestWindow(session, {
      method: "action/prepare", preparationId: confirmation.id, expiresAt: confirmation.expiresAt, proposal,
    });
    if (answer.status !== "prepared") return guardReply(answer);
    if (!this.current(session)) return { status: "stale" };
    if (this.blockedWindow(session)) return { status: "needs_user" };
    delete session.confirmationResult;
    session.confirmation = confirmation;
    setImmediate(() => void this.confirm(session, confirmation, proposal.kind, answer));
    return { status: "awaiting_user", result: {
      preparation_id: confirmation.id, expires_at: new Date(confirmation.expiresAt).toISOString(),
    } };
  }

  private async confirm(
    session: Session,
    confirmation: NonNullable<Session["confirmation"]>,
    kind: DesktopAgentProposal["kind"],
    action: Extract<DesktopAgentAnswer, { status: "prepared" }>,
  ): Promise<void> {
    if (!this.current(session)) return;
    const timer = setTimeout(() => confirmation.abort.abort(), Math.max(0, confirmation.expiresAt - Date.now()));
    let status: AgentReply["status"] = "stale";
    try {
      const { response } = await dialog.showMessageBox(session.window, {
        message: kind === "theme" ? t("main.cliTheme") : t("main.cliThread"),
        detail: t("main.cliProposal", { current: action.current, requested: action.requested }),
        buttons: [kind === "theme" ? t("main.apply") : t("common.open"), t("common.cancel")],
        defaultId: 1, cancelId: 1, signal: confirmation.abort.signal,
      });
      if (!this.current(session)) return;
      if (Date.now() >= confirmation.expiresAt) status = "timeout";
      else if (response !== 0) status = "denied";
      else if (this.blockedWindow(session)) status = "needs_user";
      else {
        const result = await this.requestWindow(session, { method: "action/apply", preparationId: confirmation.id });
        status = result.status === "applied" ? "done" : guardReply(result).status;
      }
    } catch {
      if (Date.now() >= confirmation.expiresAt) status = "timeout";
    } finally {
      clearTimeout(timer);
      delete session.confirmation;
      if (this.current(session)) session.confirmationResult = { id: confirmation.id, status };
      this.audit("action/apply", status);
    }
  }

  private requestWindow(session: Session, request: DesktopAgentRequest): Promise<DesktopAgentAnswer> {
    const id = randomUUID();
    const deadline = Date.now() + WINDOW_REPLY_MS;
    return new Promise((resolve) => {
      const timer = setTimeout(() => this.settle(session, { status: "timeout" }), WINDOW_REPLY_MS);
      session.pending = { id, timer, resolve };
      session.window.webContents.send(IPC_CHANNELS.desktopAgentAction, { ...request, id, scope: session.scope, deadline });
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

function readWindowAnswer(value: unknown): DesktopAgentAnswer {
  if (!object(value)) return { status: "stale" };
  if (value.status === "needs_user" || value.status === "user_editing" || value.status === "timeout" ||
    value.status === "busy" || value.status === "denied") {
    return { status: value.status };
  }
  if (value.status === "theme" && (value.theme === "light" || value.theme === "dark")) {
    return { status: "theme", theme: value.theme };
  }
  if (value.status === "prepared" && typeof value.current === "string" && value.current.length <= 160 &&
    typeof value.requested === "string" && value.requested.length <= 160) {
    return { status: "prepared", current: value.current, requested: value.requested };
  }
  if (value.status === "applied") return { status: "applied" };
  if (value.status === "review" && Array.isArray(value.items) && value.items.length <= MAX_DESKTOP_AGENT_REVIEW_ITEMS) {
    const items = value.items.map(readReviewItem);
    if (items.every((item) => item !== undefined)) return { status: "review", items };
  }
  if (value.status === "review_item") {
    const item = readReviewItem(value.item);
    if (item) return { status: "review_item", item };
  }
  if (value.status !== "done" || (value.view !== "home" && value.view !== "thread" && value.view !== "fleet") ||
    typeof value.reviewAvailable !== "boolean" || typeof value.reviewOpen !== "boolean") {
    return { status: "stale" };
  }
  return { status: "done", view: value.view, reviewAvailable: value.reviewAvailable, reviewOpen: value.reviewOpen };
}

function readReviewRequest(method: DesktopAgentReviewRequest["method"], params: unknown): DesktopAgentReviewRequest | undefined {
  if (method === "review/read") return params == null ? { method } : undefined;
  if (!object(params) || typeof params.target_id !== "string" || !ITEM_ID.test(params.target_id)) return undefined;
  const targetId = params.target_id;
  const size = Object.keys(params).length;
  if (size === 2 && (params.action === "select" || params.action === "open")) {
    return { method, targetId, navigation: { kind: params.action } };
  }
  if (size === 4 && params.action === "line" && (params.side === "old" || params.side === "new") &&
    typeof params.line === "number" && Number.isSafeInteger(params.line) && params.line > 0) {
    return { method, targetId, navigation: { kind: "line", side: params.side, line: params.line } };
  }
}

function readReviewItem(value: unknown): DesktopAgentReviewItem | undefined {
  if (!object(value) || typeof value.item_id !== "string" || !ITEM_ID.test(value.item_id)) return undefined;
  if (value.line !== null && (typeof value.line !== "number" || !Number.isSafeInteger(value.line) || value.line < 1)) return undefined;
  if (value.status !== "closed" && value.status !== "open" && value.status !== "selected") return undefined;
  return { item_id: value.item_id, line: value.line, status: value.status };
}

function readProposal(method: "theme/prepare" | "thread/prepare", params: unknown): DesktopAgentProposal | undefined {
  if (!object(params) || Object.keys(params).length !== 1) return undefined;
  if (method === "theme/prepare") {
    if (params.theme === "light" || params.theme === "dark") return { kind: "theme", theme: params.theme };
  } else if (typeof params.thread_id === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(params.thread_id)) {
    return { kind: "thread", threadId: params.thread_id };
  }
}

function guardReply(answer: DesktopAgentAnswer): AgentReply {
  switch (answer.status) {
    case "needs_user":
    case "user_editing":
    case "stale":
    case "timeout":
    case "busy":
    case "denied":
      return { status: answer.status };
    default:
      return { status: "stale" };
  }
}

function pairingCommand(executable: string, endpoint: string, platform: NodeJS.Platform): string {
  if (platform === "win32") {
    const quote = (value: string) => "'" + value.replaceAll("'", "''") + "'";
    return "& " + quote(executable) + " desktop-agent-connect " + quote(endpoint);
  }
  const quote = (value: string) => "'" + value.replaceAll("'", "'\\''") + "'";
  return quote(executable) + " desktop-agent-connect " + quote(endpoint);
}
