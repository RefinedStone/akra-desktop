import React, { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { setLanguage } from "../../shared/i18n";
import { DEFAULT_SETTINGS } from "../../shared/settings";
import { useSettings } from "../session/settingsStore";
import { MOD_KEY } from "../session/modifierKey";
import { AkraWorkspace } from "./AkraWorkspace";
import { installAkraSurface, useAkraSurface, type AkraSurfaceSource } from "./akraSurface";

const snapshot = { works: [], said: [] };
const source: AkraSurfaceSource = {
  getSnapshot: () => snapshot, subscribe: () => () => {},
  say: async () => {}, answer: async () => {}, stop: async () => {},
  listen: async () => {}, openRoom: async () => {},
};
const render = () => renderToStaticMarkup(createElement(AkraWorkspace, { source, workspace: "/fixture" }));
let dispose: () => void;
beforeEach(() => {
  dispose = installAkraSurface(source);
  useSettings.setState(DEFAULT_SETTINGS);
  // Server rendering otherwise reads Zustand's initial snapshot rather than the current fixture.
  vi.spyOn(React, "useSyncExternalStore").mockImplementation((_subscribe, getSnapshot) => getSnapshot());
});
afterEach(() => { dispose(); useSettings.setState(DEFAULT_SETTINGS); setLanguage("ko"); vi.restoreAllMocks(); });

it.each(["ko", "en"] as const)("shows the current send setting in the %s normal button without changing its name", language => {
  setLanguage(language);
  const name = language === "ko" ? "말하기" : "Send";
  expect(render()).toContain('title="' + name + ' (Enter)"');
  expect(render()).toMatch(new RegExp('data-testid="akra-send">' + name + "</button>"));
  useSettings.setState({ sendKey: "mod-enter" });
  expect(render()).toContain('title="' + name + " (" + (MOD_KEY === "⌘" ? "⌘" : "Ctrl") + '+Enter)"');
  useSettings.setState({ sendKey: "enter" });
  expect(render()).toContain('title="' + name + ' (Enter)"');
});

it("keeps the ordinary hint while sending or disabled, without changing the sending label", () => {
  useAkraSurface.setState({ draft: "fixture", sending: true });
  const pending = render();
  expect(pending).toContain('title="말하기 (Enter)"');
  expect(pending).toContain('disabled="" data-testid="akra-send">보내는 중…</button>');
  useAkraSurface.setState({ sending: false, sendFailed: "unknown" });
  expect(render()).toContain('disabled="" data-testid="akra-send">말하기</button>');
});

it("does not advertise the normal send shortcut on the separate explicit resend button", () => {
  useAkraSurface.setState({ draft: "fixture", sendFailed: "unknown", resends: { say: { id: "retry" } } });
  const html = render();
  expect(html).toContain(">다시 보내기</button>");
  expect(html).not.toContain('data-testid="akra-send"');
  expect(html).not.toContain('title="말하기');
});
