// 터미널 한 개이다 (R2). xterm.js 로 그리고, main 의 셸과 IPC 로 주고받는다. 탭을 바꿔도 지우지 않고 숨기기만 한다.
import "@xterm/xterm/css/xterm.css";

import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import { useEffect, useRef } from "react";

import type { TerminalBridge } from "../../shared/bridge";
import { shellGivesUp } from "../../shared/commands";
import { t } from "../../shared/i18n";
import { copyText } from "../conversation/copyText";
import { askConfirm } from "../design/askConfirm";
import { useSettings } from "../session/settingsStore";
import { toast, useUiStore } from "../session/uiStore";
import { conversationTerminals } from "./conversationTerminals";
import { shellPath } from "./shellPath";
import { openLinks } from "./terminalLinks";
import { watchCommands } from "./terminalSettled";

export interface TerminalViewProps {
  bridge: TerminalBridge;
  cwd: string | null;
  /** 셸이 열리면 한 번 실행한다. */
  command: string | undefined;
  /** `command` 가 여는 대화이다. 그 대화의 입력창에서 쓰던 글을 여기에 넣을 수 있다. */
  threadId: string | undefined;
  visible: boolean;
  onShow(): void;
  onOpened(info: { cwd: string; shell: string }): void;
  onExited(exitCode: number): void;
  /** 고른 출력이 생기거나 없어졌다. 글은 쓸 때 읽는다: 새 출력이 고른 줄을 바꾸거나 밀어낼 수 있다. */
  onSelection(read: (() => string) | null): void;
  /** 출력에서 찾는 글쇠를 눌렀다. */
  onFind(): void;
  /** 사람이 처음 입력했다. 그때부터 셸은 다른 폴더에 있을 수 있다. */
  onUsed(): void;
}

const WINDOWS = navigator.userAgent.includes("Windows"), MAC = navigator.userAgent.includes("Mac");

/**
 * 복사와 붙여넣기 키이다. xterm 은 Ctrl+글자를 모두 셸로 보내므로 여기서 먼저 고른다. macOS 는 ⌘ 를 쓰므로 바꿀 것이 없다.
 * Windows 는 Ctrl+C (고른 글이 있을 때만), Ctrl+V 이고, 모든 곳에서 Shift 를 더한 키도 된다. 고른 글이 없는 Ctrl+C 는 늘 중단이다.
 */
function clipboardKey(event: KeyboardEvent, selected: boolean): "copy" | "paste" | null {
  if (MAC || !event.ctrlKey || event.altKey || event.metaKey || !(event.shiftKey || WINDOWS)) return null;
  if (event.code === "KeyC") return selected ? "copy" : null;
  return event.code === "KeyV" ? "paste" : null;
}

/** 붙여넣기 전에 보일 글자 수이다. */
const PASTE_PREVIEW = 2_000;

/** 시험이 화면 대신 버퍼를 읽을 수 있게 터미널을 요소에 붙여 둔다 (WebGL 로 그리면 DOM 에 글자가 없다). */
export interface TerminalElement extends HTMLDivElement {
  akraTerminal?: Terminal;
}

/** 터미널 배율은 CSS 로 확대하지 않고 글자 크기에 곱한다: xterm 의 마우스 자리와 열·행 계산이 맞는다. */
function terminalFontSize(): number {
  return Math.round(useSettings.getState().fonts.terminal * (useUiStore.getState().zooms.terminal ?? 1));
}

export function TerminalView({ bridge, cwd, command, threadId, visible, onShow, onOpened, onExited, onSelection, onFind, onUsed }: TerminalViewProps) {
  const containerRef = useRef<TerminalElement>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const idRef = useRef<number | null>(null);
  const callbacks = useRef({ onShow, onOpened, onExited, onSelection, onFind, onUsed });
  callbacks.current = { onShow, onOpened, onExited, onSelection, onFind, onUsed };

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const terminal = new Terminal({
      fontFamily: 'ui-monospace, "Cascadia Mono", Consolas, "Malgun Gothic", monospace',
      fontSize: terminalFontSize(),
      cursorBlink: true,
      scrollback: 10_000,
      allowProposedApi: false,
    });
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    terminal.open(container);
    container.akraTerminal = terminal;
    let folder: string | null = null;
    openLinks(terminal, container, {
      find: (names) => folder === null ? Promise.resolve([]) : window.akra.findAnswerFiles(folder, names),
      open: (path, line) => void window.akra.openAnswerFile(folder ?? "", path, line)
        .catch((error: unknown) => toast(t("app.openFailed", { reason: error instanceof Error ? error.message : String(error), path }))),
    });
    let newLine = false;
    terminal.attachCustomKeyEventHandler((event) => {
      // Claude Code 의 입력창에서 Shift+Enter 이다. xterm 은 Enter 와 같게 보내서 쓰던 글을 보낸다. 보통 셸에서는 줄바꿈이 실행이라서 바꾸지 않는다.
      if (event.type === "keydown") newLine = threadId !== undefined && event.key === "Enter" && event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey;
      if (event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey && shellGivesUp(event.code, MAC || threadId !== undefined)) return false;
      // Ctrl+F 는 셸과 Claude Code 의 것이다. 다른 터미널 앱처럼 Shift 를 더한다.
      if (event.code === "KeyF" && !event.altKey && (MAC ? event.metaKey && !event.ctrlKey : event.ctrlKey && event.shiftKey)) {
        event.preventDefault();
        event.stopPropagation();
        if (event.type === "keydown") callbacks.current.onFind();
        return false;
      }
      const key = clipboardKey(event, terminal.hasSelection());
      if (key === "copy") {
        event.preventDefault();
        if (event.type === "keydown") {
          copyText(terminal.getSelection(), t("terminal.copied"));
          terminal.clearSelection();
        }
      }
      // 붙여넣기는 브라우저의 기본 동작에 맡긴다. xterm 이 그 paste 이벤트를 받는다.
      return key === null;
    });
    let selected = false;
    const syncSelection = () => {
      if (terminal.hasSelection() === selected) return;
      selected = !selected;
      callbacks.current.onSelection(selected ? () => terminal.getSelection() : null);
    };
    // xterm 은 두 때에 선택 이벤트를 보내지 않는다: 새 출력이 고른 줄을 스크롤백 밖으로 밀어낼 때, 그리고 선택을 푼 뒤
    // 같은 글을 다시 고를 때. 그래서 출력을 받은 뒤와 마우스를 놓은 뒤에도 맞춘다.
    const selection = [terminal.onSelectionChange(syncSelection), terminal.onWriteParsed(syncSelection)];
    const syncAfterMouse = () => window.setTimeout(syncSelection);
    document.addEventListener("mouseup", syncAfterMouse);
    // PowerShell 과 cmd 는 붙여 넣은 줄을 받는 대로 실행한다. 묶음 붙여넣기를 켠 프로그램은 사람이 Enter 를 누를 때까지 실행하지 않는다.
    const paste = (event: ClipboardEvent) => {
      const text = event.clipboardData?.getData("text/plain") ?? "";
      if (terminal.modes.bracketedPasteMode || !/[\r\n]/.test(text)) return;
      event.preventDefault();
      event.stopPropagation();
      // 한 줄이면 끝의 줄바꿈만 뺀다. 실행은 사람이 한다.
      const line = text.replace(/[\r\n]+$/, "");
      if (!/[\r\n]/.test(line)) return terminal.paste(line);
      const shown = line.length > PASTE_PREVIEW ? `${line.slice(0, PASTE_PREVIEW)}…` : line;
      void askConfirm(t("terminal.askPaste", { count: line.split(/\r\n|\r|\n/).length, text: shown }), t("terminal.paste")).then((run) => {
        if (run && !disposed) terminal.paste(text);
      });
    };
    // 끌어 놓은 파일은 경로만 넣는다. 실행은 사용자가 한다.
    const dragOver = (event: DragEvent) => {
      if (event.dataTransfer?.types.includes("Files")) event.preventDefault();
    };
    const drop = (event: DragEvent) => {
      const files = [...(event.dataTransfer?.files ?? [])];
      if (files.length === 0) return;
      event.preventDefault();
      void Promise.all(files.map((file) => window.akra.filePath(file))).then((paths) => {
        const written = paths.flatMap((path) => shellPath(path, WINDOWS) ?? []);
        if (disposed || written.length === 0) return;
        terminal.paste(`${written.join(" ")} `);
        terminal.focus();
      });
    };
    const conversation = {
      show() {
        callbacks.current.onShow();
        terminal.focus();
      },
      take(text: string) {
        // 묶음 붙여넣기를 켠 프로그램에만 넣는다. 아니면 글의 줄마다 실행된다.
        if (idRef.current === null || !terminal.modes.bracketedPasteMode) return false;
        terminal.paste(text);
        this.show();
        return true;
      },
    };
    if (threadId) conversationTerminals.set(threadId, conversation);
    container.addEventListener("paste", paste, true);
    container.addEventListener("dragover", dragOver);
    container.addEventListener("drop", drop);
    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => webgl.dispose());
      terminal.loadAddon(webgl);
    } catch {
      // WebGL 을 쓸 수 없으면 기본 DOM 렌더러로 그린다.
    }
    fitRef.current = fit;
    fit.fit();

    let disposed = false;
    const commands = watchCommands();
    const unsubscribeData = bridge.onData((id, data) => {
      if (id !== idRef.current) return;
      terminal.write(data);
      commands.output();
    });
    const unsubscribeExit = bridge.onExit((id, exitCode) => {
      if (id !== idRef.current) return;
      terminal.write(`\r\n${t("terminal.shellEnded", { code: exitCode })}\r\n`);
      idRef.current = null;
      callbacks.current.onExited(exitCode);
    });
    let used = false;
    /** 셸이 시작되기 전에 친 글이다. 시작하면 보낸다. 시작했거나 못 했으면 null 이다. */
    let early: string | null = "";
    const input = terminal.onData((sent) => {
      // Claude Code 가 어느 터미널에서나 줄바꿈으로 받는 Ctrl+J 이다. 키를 가로채면 조합하던 마지막 한글보다 앞서 간다.
      const data = newLine && sent === "\r" ? "\n" : sent;
      // ESC 로 시작하는 것은 xterm 이 셸에 스스로 하는 대답이거나, Enter 없이는 실행되지 않는 키이다.
      if (!used && !data.startsWith("\x1b")) {
        used = true;
        callbacks.current.onUsed();
      }
      commands.input(data);
      if (idRef.current !== null) bridge.write(idRef.current, data);
      else if (early !== null) early += data;
    });
    const resize = terminal.onResize(({ cols, rows }) => {
      if (idRef.current !== null) bridge.resize(idRef.current, cols, rows);
    });

    void bridge.open({ cwd, cols: terminal.cols, rows: terminal.rows }).then((result) => {
      if (disposed) {
        if (result.ok) bridge.close(result.id);
        return;
      }
      const typed = early;
      early = null;
      if (!result.ok) {
        terminal.write(`${t("terminal.shellFailed", { reason: result.message })}\r\n`);
        return;
      }
      idRef.current = result.id;
      folder = result.cwd;
      callbacks.current.onOpened({ cwd: result.cwd, shell: result.shell });
      // 폴더가 없으면 셸은 홈 폴더에서 열린다. 거기서는 실행하지 않는다.
      const there = cwd === null || result.cwd === cwd;
      if (command && there) terminal.input(`${command}\r`);
      if (typed && there) bridge.write(result.id, typed);
      if ((command || typed) && !there) terminal.write(`${t("terminal.folderMissing", { path: cwd! })}\r\n`);
    });

    // 터미널 글자 크기 설정이나 터미널 배율이 바뀌면 열과 행을 다시 맞춘다 (plan 26 Z4, #2629).
    const refit = () => {
      const fontSize = terminalFontSize();
      if (terminal.options.fontSize === fontSize) return;
      terminal.options.fontSize = fontSize;
      if (container.offsetParent !== null) fit.fit();
    };
    const unsubscribeSettings = useSettings.subscribe(refit);
    const unsubscribeZoom = useUiStore.subscribe(refit);

    const observer = new ResizeObserver(() => {
      if (container.offsetParent !== null) fit.fit();
    });
    observer.observe(container);

    return () => {
      disposed = true;
      if (threadId && conversationTerminals.get(threadId) === conversation) conversationTerminals.delete(threadId);
      observer.disconnect();
      unsubscribeSettings();
      unsubscribeZoom();
      unsubscribeData();
      commands.stop();
      unsubscribeExit();
      input.dispose();
      for (const listener of selection) listener.dispose();
      document.removeEventListener("mouseup", syncAfterMouse);
      container.removeEventListener("paste", paste, true);
      container.removeEventListener("dragover", dragOver);
      container.removeEventListener("drop", drop);
      resize.dispose();
      if (idRef.current !== null) bridge.close(idRef.current);
      idRef.current = null;
      terminal.dispose();
    };
  }, [bridge]); // 터미널은 처음 연 cwd 로 계속 쓴다. cwd 가 바뀌어도 다시 열지 않는다.

  // 숨겨 둔 탭을 다시 보이면 크기를 다시 맞추고 입력을 받게 한다.
  useEffect(() => {
    if (visible) {
      fitRef.current?.fit();
      containerRef.current?.akraTerminal?.focus();
    }
  }, [visible]);

  return <div className="terminal-view" ref={containerRef} data-testid="terminal-view" hidden={!visible} />;
}
