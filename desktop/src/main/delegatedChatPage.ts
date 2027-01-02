import { randomUUID } from "node:crypto";

import type { CdpPort, PagePort } from "akra-tunnel-core/chat";
import { CHAT_CONVERSATION } from "../shared/delegatedChat";
import { uploadAllowed } from "./chatUploads";
import type { DelegatedChatWindow } from "./delegatedChatWindow";

const CHAT_ORIGIN = "https://chatgpt.com";
const AUTOMATION_WORLD = 1001;
// Page-detectable domains such as Runtime stay out (plan 37 §12). A new domain states its reason in its PR.
// Image attachments (plan 37 §7.2) add three DOM commands to put this send's own files into the composer's
// input, and three Network commands to read ChatGPT's upload processing stream. Nothing else of either domain.
const CDP_COMMAND = /^(?:(?:Input|Emulation)\.[A-Za-z]+|DOM\.(?:getDocument|querySelector|setFileInputFiles)|Network\.(?:enable|getResponseBody|streamResourceContent))$/;
// Electron can shrink a hidden view's viewport until the page finds no visible button (plan 29-ref H1).
const VIEW_SIZE = { width: 1000, height: 780 };
const MIN_VIEW_SIZE = { width: 320, height: 240 };

const PREFLIGHT_REASONS = new Set([
  "chat_manual_action", "chat_page_unavailable", "chat_navigation_denied",
  "chat_navigation_cancelled", "chat_navigation_timeout", "chat_view_too_small",
]);

async function preflight<T>(fallback: string, action: () => Promise<T>): Promise<T> {
  try {
    return await action();
  } catch (error) {
    const code = error instanceof Error ? error.message : "";
    const reason = PREFLIGHT_REASONS.has(code) ? code : fallback;
    throw Object.assign(new Error(reason), { chatObservation: { phase: "load_failed", reason } });
  }
}

/**
 * The core supplies the only page functions. No generic Javascript IPC, network inspection, or
 * remote-debugging port. The only debugger is `webContents.debugger` on this view, limited to
 * the `CDP_COMMAND` domains; the window detaches it on manual handoff and close (plan 37 §7.1).
 */
export function createDelegatedChatPage(window: DelegatedChatWindow, stopAccountId?: string): PagePort {
  if (window.isManual) throw new Error("chat_manual_action");
  const contents = window.getContents();
  const generation = window.automationGeneration;
  const signal = window.automationSignal;
  let phase = "unknown";
  const reported = new Set<string>();
  function assertActive() {
    if (window.isManual || generation !== window.automationGeneration || contents.isDestroyed()) {
      throw new Error("chat_manual_action");
    }
  }
  function assertChatPage() {
    assertActive();
    if (!contents.getURL().startsWith(`${CHAT_ORIGIN}/`)) throw new Error("chat_page_unavailable");
  }
  const isolated = (code: string) => contents.executeJavaScriptInIsolatedWorld(AUTOMATION_WORLD, [{ code }]);
  /** Logs each distinct observation once per page. Only a confirmed stop is a warning. */
  async function report(reason: string, diagnosticPhase = phase, terminal = false) {
    assertChatPage();
    const key = JSON.stringify([reason, diagnosticPhase, terminal]);
    if (reported.has(key)) return;
    reported.add(key);
    const structure = await isolated(`(${delegatedChatDiagnostic.toString()})()`).catch(() => ({ unavailable: true }));
    assertChatPage();
    const line = JSON.stringify({ reason, phase: diagnosticPhase, ...structure, terminal });
    if (terminal) console.warn("[akra] delegated chat diagnostic", line);
    else console.debug("[akra] delegated chat observation", line);
  }
  // A hidden view that never had OS focus reports no focus to the page (plan 29-ref H2) and drops the press of a
  // click (#3535). A new document or a debugger detach can clear both settings, and a new Web Host starts without them.
  const prepareView = async () => {
    // Electron can terminate the process when it emulates a view that never loaded a page. `load` prepares that view.
    if (!contents.getURL()) return;
    // This command goes first: it refuses a replaced port and a person's view before and after its own wait.
    await cdp.sendCommand("Emulation.setFocusEmulationEnabled", { enabled: true });
    window.enableAutomationEmulation(contents, {
      screenPosition: "desktop", screenSize: VIEW_SIZE, viewPosition: { x: 0, y: 0 }, viewSize: VIEW_SIZE,
      deviceScaleFactor: 0, scale: 1,
    });
  };
  const cdp = delegatedChatCdp(contents, assertActive, assertChatPage, prepareView);
  return {
    assertActive,
    evaluate: (fn, args) => preflight("chat_page_read_failed", async () => {
      assertChatPage();
      const value = await isolated(`(${fn.toString()})(${JSON.stringify(args)})`);
      assertChatPage();
      if (typeof value?.phase === "string") phase = value.phase;
      const diagnosticPhase = phase;
      if (value?.ready === false) await report("chat_not_ready", diagnosticPhase);
      if (value?.clicked === false) await report("chat_send_not_clicked", diagnosticPhase);
      assertChatPage();
      return value;
    }),
    ...(stopAccountId && {
      async evaluateBoundStop(fn, args, permit) {
        assertChatPage();
        if (permit.signal.aborted || Date.now() >= permit.expiresAtMs) throw new Error("chat_stop_revoked");
        const key = randomUUID();
        // The page script waits for the account, so this mark reaches the page before a late click.
        const revoke = () => {
          if (!contents.isDestroyed()) void isolated(`globalThis.akraRevokedStop=${JSON.stringify(key)}`).catch(() => {});
        };
        permit.signal.addEventListener("abort", revoke, { once: true });
        try {
          const input = JSON.stringify({ args, key, accountId: stopAccountId, expiresAtMs: permit.expiresAtMs });
          const value = await isolated(`(${stopWithAccount.toString()})(${fn.toString()},${input})`);
          assertChatPage();
          return value;
        } finally {
          permit.signal.removeEventListener("abort", revoke);
        }
      },
    } satisfies Pick<PagePort, "evaluateBoundStop">),
    insertText(text) {
      assertChatPage();
      return contents.insertText(text);
    },
    focus: () => preflight("chat_view_focus_failed", async () => {
      assertActive();
      // The core focuses the composer inside the page. Do not bring the host window forward.
      // `attach` also refuses a port that a newer page replaced. It prepares only a view it attached now.
      await cdp.attach("1.3");
      await prepareView();
      const [width, height] = await isolated("[innerWidth, innerHeight]");
      assertActive();
      if (!(width >= MIN_VIEW_SIZE.width && height >= MIN_VIEW_SIZE.height)) {
        await report("chat_view_too_small", phase, true);
        throw new Error("chat_view_too_small");
      }
    }),
    load: url => preflight("chat_navigation_failed", async () => {
      assertActive();
      if (url !== `${CHAT_ORIGIN}/` && url !== `${CHAT_ORIGIN}/?temporary-chat=true` && !CHAT_CONVERSATION.test(url)) {
        throw new Error("chat_navigation_denied");
      }
      await loadUntilDomReady(contents, url, { signal });
      if (cdp.isAttached()) await prepareView();
    }),
    url() {
      assertActive();
      return contents.getURL();
    },
    cdp,
  };
}

/**
 * Runs in the page. The page reads its own account and then clicks in the same task: after the last `await`
 * nothing can change the account, the document, the turn or the deadline before the click (#3787).
 * A navigation ends this script with its document.
 */
export async function stopWithAccount<A>(
  stop: (args: A) => unknown, { args, key, accountId, expiresAtMs }: { args: A; key: string; accountId: string; expiresAtMs: number },
): Promise<unknown> {
  const response = await fetch("/api/auth/session", {
    credentials: "include", redirect: "error", cache: "no-store", signal: AbortSignal.timeout(1_500),
  });
  const session = response.ok ? await response.json() as { account?: { id?: unknown } } | null : null;
  if (session?.account?.id !== accountId || (globalThis as { akraRevokedStop?: string }).akraRevokedStop === key
    || Date.now() >= expiresAtMs) return { clicked: false };
  return stop(args);
}

interface PageElement {
  getBoundingClientRect(): { width: number; height: number };
  getAttribute(name: string): string | null;
  disabled?: boolean;
}
declare const document: { querySelectorAll(selector: string): Iterable<PageElement>; hasFocus(): boolean; visibilityState: string };
declare const innerWidth: number;
declare const innerHeight: number;
declare function getComputedStyle(node: PageElement): { visibility: string; display: string };

/**
 * Runs in the page. Counts, sizes, and button states only: never text, URLs, tokens, or
 * conversation IDs. The selectors follow the core's `chat-dom.mjs`.
 */
export function delegatedChatDiagnostic() {
  const selectors = {
    composer: '#prompt-textarea,[data-lexical-editor][contenteditable="true"],div.ProseMirror[contenteditable="true"]',
    // 번역 안 함: ChatGPT 화면의 단추를 찾는 선택자이다
    send: 'button[data-testid="send-button"],button#composer-submit-button,button[aria-label="Send prompt"],button[aria-label="메시지 보내기"]',
    stop: '[data-testid="stop-button"]',
    user: '[data-message-author-role="user"],[data-chatgpt-search-unit-key$=":user"],[data-user-message-bubble]',
    assistant: '[data-message-author-role="assistant"],[data-chatgpt-search-unit-key$=":assistant"],' +
      '[data-content-search-unit-key]:has(> [data-conversation-role="assistant"])',
    banner: '[role="alert"],[role="status"]',
    challenge: 'iframe[src*="challenges.cloudflare.com"],[data-testid="challenge-running"]',
  };
  const visible = (node: PageElement) => {
    const box = node.getBoundingClientRect(), style = getComputedStyle(node);
    return box.width > 0 && box.height > 0 && style.visibility !== "hidden" && style.display !== "none";
  };
  const enabled = (node: PageElement) => !node.disabled && node.getAttribute("aria-disabled") !== "true";
  const counts: Record<string, { count: number; visible: number; enabled: number }> = {};
  for (const [name, selector] of Object.entries(selectors)) {
    const nodes = [...document.querySelectorAll(selector)];
    counts[name] = { count: nodes.length, visible: nodes.filter(visible).length, enabled: nodes.filter(enabled).length };
  }
  return {
    viewport: { width: innerWidth, height: innerHeight },
    focused: document.hasFocus(),
    visibility: document.visibilityState,
    selectors: counts,
  };
}

const cdpOwners = new WeakMap<object, () => void>();

/**
 * Command parameters can hold typed text. Never log them. Input needs the chat page; Emulation
 * prepares the view itself. Only the newest page of the current automation generation owns the
 * debugger listeners.
 */
function delegatedChatCdp(
  contents: Pick<Electron.WebContents, "debugger" | "isDestroyed">,
  assertActive: () => void,
  assertChatPage: () => void,
  prepareView: () => Promise<void>,
): CdpPort {
  const debug = contents.debugger;
  const listeners: Array<[string, (...args: unknown[]) => void, (...args: unknown[]) => void]> = [];
  const dispose = () => {
    for (const [event, listener] of listeners.splice(0)) debug.off(event as never, listener);
    if (cdpOwners.get(contents) === dispose) cdpOwners.delete(contents);
  };
  cdpOwners.get(contents)?.();
  cdpOwners.set(contents, dispose);
  const assertOwner = () => {
    assertActive();
    if (cdpOwners.get(contents) !== dispose) throw new Error("chat_manual_action");
  };
  return {
    /** The core awaits this before it reads a click target. */
    attach(version) {
      assertOwner();
      if (debug.isAttached()) return;
      debug.attach(version);
      return prepareView();
    },
    isAttached: () => !contents.isDestroyed() && debug.isAttached(),
    async sendCommand(method, params) {
      assertOwner();
      if (!CDP_COMMAND.test(method)) throw new Error("chat_cdp_denied");
      if (method.startsWith("Input.") || method === "DOM.setFileInputFiles") assertChatPage();
      // Only the files Desktop wrote for the running send can be uploaded, never another local file.
      if (method === "DOM.setFileInputFiles" && !uploadAllowed(params?.files)) throw new Error("chat_cdp_denied");
      const result = await debug.sendCommand(method, params);
      assertOwner();
      return result;
    },
    on(event, listener) {
      assertOwner();
      const scoped = (...args: unknown[]) => {
        try { assertOwner(); } catch { dispose(); return; }
        listener(...args);
      };
      listeners.push([event, scoped, listener]);
      return debug.on(event as never, scoped);
    },
    off(event, listener) {
      const index = listeners.findIndex(([name, , original]) => name === event && original === listener);
      if (index < 0) return;
      const [, scoped] = listeners.splice(index, 1)[0]!;
      debug.off(event as never, scoped);
    },
  };
}

export function detachDelegatedChatDebugger(contents: Pick<Electron.WebContents, "debugger" | "isDestroyed"> | undefined): void {
  if (contents && !contents.isDestroyed() && contents.debugger.isAttached()) contents.debugger.detach();
}

/**
 * ChatGPT can keep a subresource open, so `loadURL` may never settle. The document is usable at
 * `dom-ready`; the core then polls the composer until it is ready.
 */
const activeLoads = new WeakMap<object, () => void>();
const LOAD_DEADLINE_MS = 30_000;

export function loadUntilDomReady(
  contents: Pick<Electron.WebContents, "loadURL" | "on" | "off" | "getURL" | "isDestroyed">,
  url: string,
  { signal, timeoutMs = LOAD_DEADLINE_MS }: { signal?: AbortSignal; timeoutMs?: number } = {},
): Promise<void> {
  activeLoads.get(contents)?.();
  return new Promise((resolve, reject) => {
    if (signal?.aborted || contents.isDestroyed()) {
      reject(new Error("chat_navigation_cancelled"));
      return;
    }
    let started = false;
    let committed = false;
    let settled = false;
    const finish = (error?: unknown) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      contents.off("did-start-navigation", navigation);
      contents.off("did-navigate", commit);
      contents.off("dom-ready", ready);
      contents.off("destroyed", cancel);
      contents.off("render-process-gone", cancel);
      signal?.removeEventListener("abort", cancel);
      if (activeLoads.get(contents) === cancel) activeLoads.delete(contents);
      if (error !== undefined) reject(error);
      else resolve();
    };
    const cancel = () => finish(new Error("chat_navigation_cancelled"));
    const navigation = (_event: Electron.Event, target: string, inPage: boolean, mainFrame: boolean) => {
      if (!mainFrame || inPage) return;
      // Any subsequent main-frame navigation supersedes this request.
      if (started || target !== url) { cancel(); return; }
      started = true;
    };
    const commit = (_event: Electron.Event, target: string) => {
      if (!started || target !== url) { cancel(); return; }
      committed = true;
    };
    const ready = () => {
      if (!started || !committed) return;
      if (signal?.aborted || contents.isDestroyed() || contents.getURL() !== url) cancel();
      else finish();
    };
    const timer = setTimeout(() => finish(new Error("chat_navigation_timeout")), timeoutMs);
    activeLoads.set(contents, cancel);
    contents.on("did-start-navigation", navigation);
    contents.on("did-navigate", commit);
    contents.on("dom-ready", ready);
    contents.on("destroyed", cancel);
    contents.on("render-process-gone", cancel);
    signal?.addEventListener("abort", cancel, { once: true });
    try {
      // Keep a rejection handler attached even after dom-ready settles the promise.
      contents.loadURL(url).then(() => {
        if (!settled) {
          if (started && committed) ready();
          else cancel();
        }
      }, error => finish(error));
    } catch (error) { finish(error); }
  });
}
