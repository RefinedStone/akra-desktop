import type { PagePort } from "akra-tunnel-core/chat";
import { CHAT_CONVERSATION } from "../shared/delegatedChat";
import type { DelegatedChatWindow } from "./delegatedChatWindow";

const CHAT_ORIGIN = "https://chatgpt.com";
const AUTOMATION_WORLD = 1001;

/** The core supplies the only page functions. No debugger, generic Javascript IPC, or network inspection. */
export function createDelegatedChatPage(window: DelegatedChatWindow): PagePort {
  if (window.isManual) throw new Error("chat_manual_action");
  const contents = window.getContents();
  const generation = window.automationGeneration;
  const signal = window.automationSignal;
  function assertActive() {
    if (window.isManual || generation !== window.automationGeneration || contents.isDestroyed()) {
      throw new Error("chat_manual_action");
    }
  }
  function assertChatPage() {
    assertActive();
    if (!contents.getURL().startsWith(`${CHAT_ORIGIN}/`)) throw new Error("chat_page_unavailable");
  }
  return {
    assertActive,
    async evaluate(fn, args) {
      assertChatPage();
      const value = await contents.executeJavaScriptInIsolatedWorld(AUTOMATION_WORLD, [
        { code: `(${fn.toString()})(${JSON.stringify(args)})` },
      ]);
      assertActive();
      return value;
    },
    insertText(text) {
      assertChatPage();
      return contents.insertText(text);
    },
    focus() {
      assertActive();
      // The core focuses the composer inside the page. Do not bring the host window forward.
    },
    load(url) {
      assertActive();
      if (url !== `${CHAT_ORIGIN}/` && url !== `${CHAT_ORIGIN}/?temporary-chat=true` && !CHAT_CONVERSATION.test(url)) {
        throw new Error("chat_navigation_denied");
      }
      return loadUntilDomReady(contents, url, { signal });
    },
    url() {
      assertActive();
      return contents.getURL();
    },
  };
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
