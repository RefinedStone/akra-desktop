// 화면 아래의 터미널 영역이다 (R2). 탭으로 여러 터미널을 연다. 새 탭은 화면의 작업 폴더에서, 없으면 홈 폴더에서 연다.
// 스레드를 바꿔도 터미널은 그대로 둔다. 위 막대의 버튼, Ctrl+`, Ctrl/⌘+J 로 보이거나 숨긴다 (`useShortcuts`).
import type { Terminal } from "@xterm/xterm";
import { useEffect, useRef, useState } from "react";

import type { TerminalBridge } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { useReturnFocus } from "../design/useReturnFocus";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostStore } from "../session/desktopStore";
import { useShownFolder } from "../session/localConversation";
import { TERMINAL_FIND_KEYS, toast, useUiStore } from "../session/uiStore";
import { folderName } from "../sidebar/threadStatus";
import { conversationTerminals } from "./conversationTerminals";
import { TerminalFind } from "./TerminalFind";
import { type TerminalElement, TerminalView } from "./TerminalView";

/** 이 탭을 닫기 전에 물을 말이다. 이 탭에서 연 Claude 가 쉬는 때에는 묻지 않는다. */
function closeQuestion({ threadId }: TerminalTab): string | null {
  if (!threadId || !conversationTerminals.has(threadId)) return null;
  const { terminals } = remoteHostStore(CLAUDE_HOST).getState();
  if (!terminals) return t("terminal.closeUnknown");
  return (terminals[threadId] ?? "open") === "open" ? null : t("terminal.closeBusy");
}

interface TerminalTab {
  key: number;
  cwd: string | null;
  /** 셸이 열리면 바로 실행한다. */
  command: string | undefined;
  /** `command` 가 여는 대화이다. */
  threadId: string | undefined;
  title: string;
  exited: boolean;
  /** 사람이 입력한 적이 있다. `cd` 를 했을 수 있어서 `cwd` 를 믿을 수 없다. */
  used: boolean;
  /** 이 탭에서 지금 고른 출력을 읽는다. 고른 것이 없으면 없다. */
  selection: (() => string) | null;
}

/** `onQuote` 는 고른 출력을 열린 대화의 초안에 넣는다. 넣을 대화가 없으면 없다. */
export function TerminalDock({ bridge, onQuote }: { bridge: TerminalBridge; onQuote?(text: string): void }) {
  const threadCwd = useShownFolder();
  const open = useUiStore((state) => state.terminalOpen);
  useReturnFocus(open);
  const [tabs, setTabs] = useState<TerminalTab[]>([]);
  const [activeKey, setActiveKey] = useState<number | null>(null);
  const nextKey = useRef(1);
  const tabRow = useRef<HTMLElement>(null);
  // 탭이 두 줄을 넘으면 고른 탭이 보이지 않을 수 있다. 막대의 폭이나 탭의 이름이 바뀌어도 줄이 바뀐다.
  useEffect(() => {
    const row = tabRow.current;
    if (!open || !row) return;
    const observer = new ResizeObserver(() => row.querySelector(".selected")?.scrollIntoView({ block: "nearest" })); // 처음 볼 때도 부른다.
    observer.observe(row);
    return () => observer.disconnect();
  }, [open, activeKey, tabs]);

  const addTab = (cwd = threadCwd, command?: string, threadId?: string) => {
    const key = nextKey.current++;
    setTabs((current) => [...current, { key, cwd, command, threadId, title: cwd ? folderName(cwd) : t("terminal.home"), exited: false, used: false, selection: null }]);
    setActiveKey(key);
  };

  /** 찾는 막대가 보는 터미널이다. 탭을 바꾸거나 숨기면 닫는다. */
  const [finding, setFinding] = useState<Terminal | null>(null);
  const body = useRef<HTMLDivElement>(null), findField = useRef<HTMLInputElement>(null);
  const shown = () => body.current?.querySelector<TerminalElement>(".terminal-view:not([hidden])")?.akraTerminal ?? null;
  const find = () => { if (finding) findField.current?.select(); else setFinding(shown()); };
  useEffect(() => setFinding(null), [open, activeKey]);

  const latest = useRef(tabs);
  latest.current = tabs;
  const closeTab = async (closing: TerminalTab) => {
    const question = closeQuestion(closing);
    if (question && !await askConfirm(question, t("terminal.close"))) return;
    // 묻는 동안 다른 탭이 바뀌었을 수 있다.
    const remaining = latest.current.filter((tab) => tab.key !== closing.key);
    setTabs(remaining);
    if (activeKey === closing.key) setActiveKey(remaining.at(-1)?.key ?? null);
    if (remaining.length === 0) useUiStore.setState({ terminalOpen: false });
  };

  const updateTab = (key: number, change: Partial<TerminalTab>) =>
    setTabs((current) => current.map((tab) => (tab.key === key ? { ...tab, ...change } : tab)));

  const selection = tabs.find((tab) => tab.key === activeKey)?.selection;
  const quote = () => {
    const text = selection?.() ?? "";
    if (text.trim()) onQuote?.(text);
    else toast(t("terminal.selectionGone"));
  };

  const request = useUiStore((state) => state.terminalRequest);
  const followed = useRef<typeof request>(null);
  useEffect(() => {
    if (!open) return;
    if (request && request !== followed.current) {
      followed.current = request;
      const there = !request.command && tabs.find((tab) => tab.cwd === request.folder && !tab.exited && !tab.used);
      if (there) setActiveKey(there.key); else addTab(request.folder, request.command, request.threadId);
    } else if (tabs.length === 0) addTab(); // 터미널을 열었는데 탭이 없으면 하나를 만든다.
  }, [open, request]); // 열거나 폴더를 요청할 때만 본다.

  return (
    <section className="terminal-dock" hidden={!open} data-zoom-scope="terminal" data-testid="terminal-dock">
      <header>
        <nav ref={tabRow} className="terminal-tabs" aria-label={t("terminal.tabs")}>
          {tabs.map((tab, index) => {
            const name = `${index + 1}: ${tab.command ? `${tab.command.split(" ")[0]} · ` : ""}${tab.title}`;
            return (
              <span key={tab.key} className={tab.key === activeKey ? "terminal-tab selected" : "terminal-tab"}>
                <button type="button" onClick={() => setActiveKey(tab.key)} aria-pressed={tab.key === activeKey} title={`${name}\n${tab.cwd ?? t("terminal.homeFolder")}`} data-testid="terminal-tab">
                  <span>{name}</span>{tab.exited ? ` ${t("terminal.ended")}` : ""}
                </button>
                <button type="button" className="terminal-close" onClick={() => void closeTab(tab)} title={t("terminal.closeNumbered", { number: index + 1 })} data-testid="terminal-close">
                  <Icon name="close" size={11} />
                </button>
              </span>
            );
          })}
        </nav>
        <button type="button" className="icon-button" onClick={() => addTab()} title={t("terminal.new")} data-testid="terminal-add">
          <Icon name="plus" size={14} />
        </button>
        <span className="bar-spacer" />
        {onQuote && selection && (
          <button type="button" className="subtle-button" onClick={quote} data-testid="terminal-quote">{t("terminal.quote")}</button>
        )}
        <button type="button" className="icon-button" title={`${t("terminal.find")} (${TERMINAL_FIND_KEYS})`} onClick={find} data-testid="terminal-find-open">
          <Icon name="search" size={14} />
        </button>
        <button type="button" className="icon-button" title={t("terminal.hide")} onClick={() => useUiStore.setState({ terminalOpen: false })} data-testid="terminal-hide">
          <Icon name="close" size={14} />
        </button>
      </header>
      {finding && <TerminalFind terminal={finding} field={findField} onClose={() => { setFinding(null); finding.focus(); }} />}
      <div className="terminal-body" ref={body}>
        {tabs.map((tab) => (
          <TerminalView
            key={tab.key}
            bridge={bridge}
            cwd={tab.cwd}
            command={tab.command}
            threadId={tab.threadId}
            onShow={() => { setActiveKey(tab.key); useUiStore.setState({ terminalOpen: true }); }}
            visible={open && tab.key === activeKey}
            onOpened={({ cwd }) => updateTab(tab.key, { title: folderName(cwd) })}
            onExited={() => updateTab(tab.key, { exited: true })}
            onSelection={(read) => updateTab(tab.key, { selection: read })}
            onFind={find}
            onUsed={() => updateTab(tab.key, { used: true })}
          />
        ))}
      </div>
    </section>
  );
}
