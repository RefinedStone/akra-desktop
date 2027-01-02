import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { command, type CommandId, COMMANDS, commandForKey, commandMatches, commandText, PALETTE_ORDER, PALETTE_SEARCHED, shellGivesUp } from "../../shared/commands";
import { t } from "../../shared/i18n";
import type { SendKey } from "../../shared/settings";
import type { ThreadSearchResult } from "../../shared/protocol/generated/v2/ThreadSearchResult";
import { focusComposer } from "../conversation/addToDraft";
import { matchRanges } from "../conversation/find";
import { QUESTION_KEYS } from "../conversation/questionNav";
import { Icon, type IconName } from "../design/icons";
import { Overlay } from "../design/Overlay";
import { type Panel, panelText } from "../extensions/panelDefinitions";
import { openCommitActions } from "../git/openCommitActions";
import { nextAttentionPlace, type AttentionPlace } from "../kernel/attentionNavigation";
import { currentFleet } from "../kernel/fleetFeed";
import { experimentalConnection } from "../session/experimentalConnection";
import { CLAUDE_HOST, groupThreadsByCwd, lastUsedAt } from "../session/desktopSession";
import { remoteHostStore, useDesktopStore } from "../session/desktopStore";
import { showsLocalConversation, useLocalStore } from "../session/localConversation";
import { openNewThread } from "../session/newThread";
import { useSettings } from "../session/settingsStore";
import { closePanel, EFFORT_KEYS, MOD_KEY, openPanel, openSettings, showView, TERMINAL_FIND_KEYS, togglePanel, toggleDotsCloud, toggleSidebar, toggleTerminal, toggleTheme, useUiStore, toast } from "../session/uiStore";
import { typedFilter } from "../design/typedFilter";
import { StatusMark } from "../sidebar/Sidebar";
import { claudePlace, useFolderParents, useResumeThreads } from "../sidebar/resumeThreads";
import { CHOOSE_KEYS } from "../sidebar/threadChoice";
import { inOrder, placeName, relativeAge, type ThreadMark } from "../sidebar/threadStatus";
import { notePressed, scrollConversationByKey, selectTextByKey, stepQuestionByKey } from "./pageKeys";
import { findableSettings } from "./SettingsDialog";

interface PaletteEntry {
  id: string;
  icon: IconName;
  label: string;
  hint: string;
  /** 스레드가 마지막으로 바뀐 때이다 (초). */
  updatedAt?: number;
  /** 대화 내용에서 찾은 줄이다. */
  snippet?: string;
  /** 스레드의 상태이다. 할 일이 없는 스레드에는 없다. */
  mark?: ThreadMark;
  matches?(needle: string): boolean;
  /** 이름과 옆 글 말고 더 찾을 글이다. */
  words?: string;
  run(): void;
}

const PALETTE_LIMIT = 50;
/** 글을 쓰기 전에 명령 위에 보일 스레드의 수이다. */
const PALETTE_THREADS = 6;

/** "다음 할 일이나 새 답"이 읽지 않은 답을 연 때의 이동 번호이다. 사람이 다른 곳으로 옮기면 번호가 달라져서 처음부터 돈다. */
let readAt = -1;

/**
 * 명령 표의 id 마다 renderer 가 하는 일이다 (#2840). 표에 없는 동작은 여기에 없다. 새 창은 main 의 기존 메뉴에
 * 요청한다. 메뉴 단축키는 main 이 처리한다. `onNavigate` 는 단축키에서만 준다.
 */
export function commandHandlers(onNavigate?: (delta: -1 | 1) => void, onOpenThread?: (id: string) => void): Partial<Record<CommandId, () => void>> {
  return {
    "next-attention": () => {
      const { view, remoteHost, navigationRevision } = useUiStore.getState();
      const claude = view === "remote" && remoteHost === CLAUDE_HOST;
      // 패널이 덮은 대화는 보고 있는 것이 아니다. 다시 열면 패널이 비킨다.
      const { openThreadId, threadVisible } = (claude ? remoteHostStore(CLAUDE_HOST) : useDesktopStore).getState();
      const threadId = threadVisible ? openThreadId : null;
      const here: AttentionPlace | null = view === "fleet" ? { view } : (view === "thread" || claude) && threadId ? { view: "thread", threadId } : null;
      const { rows, unread, complete } = currentFleet();
      const next = nextAttentionPlace(rows, unread, here, navigationRevision === readAt);
      if (!next || JSON.stringify(next) === JSON.stringify(here)) {
        toast(!complete ? t("views.nextIncomplete") : next ? t("views.nothingElseToSee") : t("views.nothingToSee"));
      } else if (next.view === "fleet") showView("fleet");
      else {
        onOpenThread?.(next.threadId);
        if (unread.includes(next.threadId)) readAt = useUiStore.getState().navigationRevision;
      }
    },
    palette: () => useUiStore.setState((state) => ({ overlay: state.overlay === "palette" ? null : "palette" })),
    "new-thread": () => openNewThread(),
    "new-window": () => window.akra.newWindow(),
    sidebar: toggleSidebar,
    "right-panel": () => (useUiStore.getState().panel ? closePanel() : openPanel("review")),
    terminal: toggleTerminal,
    // 패널을 보고 있으면 그 패널의 찾기 칸으로 간다. 아니면 대화의 찾기 막대를 연다. 이미 열려 있으면 입력란으로 포커스를 옮긴다.
    find: () => {
      const { view, panelMaximized } = useUiStore.getState();
      const conversation = view === "thread" || view === "remote";
      const field = (inPanel || panelMaximized || !conversation) && [...document.querySelectorAll<HTMLInputElement>(PANEL_FIND)].find((each) => each.checkVisibility({ visibilityProperty: true }));
      if (field) {
        // 떠 있는 창이 닫힌 다음에야 그 뒤의 칸이 초점을 받는다.
        flushSync(() => useUiStore.setState({ overlay: null }));
        return field.select();
      }
      if (!conversation) return;
      useUiStore.setState({ findOpen: true, overlay: null, panelMaximized: false });
      document.querySelector<HTMLInputElement>("[data-find-input]")?.select();
    },
    composer: () => {
      // 현황판에는 입력창이 없다.
      if (!document.querySelector('[data-testid="composer-input"]')) return;
      useUiStore.setState({ panelMaximized: false, overlay: null });
      focusComposer();
    },
    back: () => onNavigate?.(-1),
    forward: () => onNavigate?.(1),
    fleet: () => showView("fleet"),
    review: () => togglePanel("review"),
    "graph-actions": openCommitActions,
    graph: () => togglePanel("graph"),
    kernel: () => togglePanel("kernel"),
    issues: () => togglePanel("issues"),
    browser: () => togglePanel("browser"),
    tunnel: () => togglePanel("tunnel"),
    delegation: () => togglePanel("delegation"),
    "saved-views": () => togglePanel("saved-views"),
    work: () => togglePanel("work"),
    docs: () => togglePanel("docs"),
    skills: () => togglePanel("skills"),
    "new-features": () => useUiStore.setState({ overlay: "new-features" }),
    theme: toggleTheme,
    settings: () => openSettings(),
    shortcuts: () => useUiStore.setState({ overlay: "shortcuts" }),
    diagnostics: () => useUiStore.setState({ overlay: "diagnostics" }),
  };
}

function paletteCommands(ids: readonly CommandId[], onOpenThread: (id: string) => void): PaletteEntry[] {
  const handlers = commandHandlers(undefined, onOpenThread);
  return ids.map((id) => {
    const spec = command(id);
    return {
      id,
      icon: (spec.paletteIcon ?? "bolt") as IconName,
      label: spec.paletteTitle ?? spec.title,
      hint: spec.keyLabel ? `${MOD_KEY}${spec.keyLabel}` : "",
      matches: (needle) => commandMatches(spec, needle),
      words: commandText(spec),
      run: () => handlers[id]?.(),
    };
  });
}

const SEARCH_MIN_LENGTH = 2;
const SEARCH_DELAY_MS = 250;

/** 켜 둔 Claude Code 의 대화이다. */
export interface ClaudeSearch { search(term: string): Promise<ThreadSearchResult[]>; open(threadId: string): void; /** 보기만 하는 연결에는 없다. */ start?: (() => void) | undefined }
/** `claude` 가 null 이면 Codex 의 대화이다. */
type Hit = ThreadSearchResult & { claude: ClaudeSearch | null };
type SearchText = (term: string) => Promise<ThreadSearchResult[]>;
const NO_HITS: ThreadSearchResult[] = [];

/** 입력을 멈추면 한쪽에서 찾는다. undefined 는 찾는 중이고 null 은 답하지 않은 것이다. */
function useSearchAnswer(wanted: string, search: SearchText | undefined): ThreadSearchResult[] | null | undefined {
  const [answer, setAnswer] = useState<{ wanted: string; search: SearchText; hits: ThreadSearchResult[] | null } | null>(null);
  useEffect(() => {
    if (!wanted || !search) return;
    let current = true;
    const show = (hits: ThreadSearchResult[] | null) => { if (current) setAnswer({ wanted, search, hits }); };
    const timer = window.setTimeout(() => { search(wanted).then(show, () => show(null)); }, SEARCH_DELAY_MS);
    return () => { current = false; window.clearTimeout(timer); };
  }, [wanted, search]);
  if (!wanted || !search) return NO_HITS;
  return answer?.wanted === wanted && answer.search === search ? answer.hits : undefined;
}

/** 두 앱의 대화 내용에서 찾는다. 한쪽이 늦어도 다른 쪽의 결과는 보인다. */
function useConversationSearch(term: string, clientVersion: string, claude: ClaudeSearch | null) {
  const wanted = term.length >= SEARCH_MIN_LENGTH ? term : "";
  const searchCodex = useCallback<SearchText>((text) => experimentalConnection(window.akra.remote, clientVersion).search(text), [clientVersion]);
  const codex = useSearchAnswer(wanted, searchCodex);
  const others = useSearchAnswer(wanted, claude?.search);
  const hits = useMemo(() => [...(codex ?? NO_HITS).map<Hit>((hit) => ({ ...hit, claude: null })), ...(others ?? NO_HITS).map<Hit>((hit) => ({ ...hit, claude }))]
    .sort((left, right) => lastUsedAt(right.thread) - lastUsedAt(left.thread)), [codex, others, claude]);
  /** 답하지 않은 쪽을 말하는 글이다. */
  const missed = codex === null && (others === null || !claude) ? t("views.searchTextMissed")
    : codex === null || others === null ? t("views.searchAppMissed", { app: codex === null ? "Codex" : "Claude Code" }) : null;
  return { searching: codex === undefined || others === undefined, hits, missed };
}

/** 대화 내용에서 찾은 스레드 한 줄이다. 누르면 그 대화를 열고 찾은 자리로 간다. */
function searchEntry({ thread, snippet, claude }: Hit, term: string, parents: ReadonlyMap<string, string>, onOpenThread: (id: string) => void): PaletteEntry {
  const folders = groupThreadsByCwd([thread]);
  return {
    id: `found-${thread.id}`, icon: "message", label: folders[0]!.threads[0]!.title, hint: (claude ? claudePlace : placeName)(thread.cwd, parents), updatedAt: lastUsedAt(thread), snippet,
    run: () => {
      if (claude) claude.open(thread.id);
      else {
        // 오래된 대화는 사이드바의 목록에 없을 수 있다.
        useDesktopStore.getState().mergeFolders(folders);
        onOpenThread(thread.id);
      }
      useUiStore.setState({ findRequest: term });
    },
  };
}

function inFirstMessage({ thread, snippet }: ThreadSearchResult): boolean {
  return thread.preview.replace(/\s+/g, " ").includes(snippet.replace(/^\.\.\. | \.\.\.$/g, ""));
}

function Snippet({ text, term }: { text: string; term: string }) {
  const match = matchRanges(text, term.toLowerCase())[0];
  return <span className="palette-snippet">{match ? <>{text.slice(0, match.start)}<mark>{text.slice(match.start, match.end)}</mark>{text.slice(match.end)}</> : text}</span>;
}

/** `panels` 는 지금 쓸 수 있는 패널이다. 명령 표에 없는 것(목표, dot 일, 확장)도 이름으로 연다. */
export function CommandPalette({ onOpenThread, startChat, panels, clientVersion, claude }: {
  claude: ClaudeSearch | null; clientVersion: string; panels: readonly Panel[]; onOpenThread(threadId: string): void; startChat(mode: "chat" | "goal"): void;
}) {
  const live = useResumeThreads();
  // 명령 창이 열려 있는 동안은 순서를 지킨다. 상태가 바뀌어 줄이 움직이면 Enter 가 다른 스레드를 연다.
  const [order] = useState(() => live.map(({ thread }) => thread.id));
  const threads = useMemo(() => [...live].sort(inOrder(order, ({ thread }) => thread.id)).map<PaletteEntry>(({ thread, mark, place }) => ({
    id: thread.id, icon: "message", label: thread.title, hint: place, updatedAt: thread.updatedAt, run: () => onOpenThread(thread.id), ...(mark !== "idle" && { mark }),
    matches: (needle) => needle.split(/\s+/).every((word) => `${thread.title} ${place}`.toLowerCase().includes(word)),
  })), [live, order, onOpenThread]);
  // 글을 쓰기 전에 보일 스레드이다. 지금 보는 스레드로는 갈 일이 없다. 새 스레드가 생겨도 더하지 않는다. 더하면 명령이 밀린다.
  const shownStore = useLocalStore();
  const [first] = useState(() => {
    const here = showsLocalConversation(useUiStore.getState()) ? shownStore.getState().openThreadId : null;
    return order.filter((id) => id !== here).slice(0, PALETTE_THREADS);
  });
  const [query, setQuery] = useState("");
  // 번호가 아니라 id 로 기억한다. 목록이 바뀌어도 고른 줄이 그대로이다. null 이면 첫 줄이다.
  const [chosen, setChosen] = useState<string | null>(null);
  const list = useRef<HTMLUListElement>(null);
  // 포커스는 입력에 남으므로 브라우저가 고른 줄을 따라 스크롤하지 않는다. 스크롤로 줄이 마우스 밑에 와도 고르지 않게
  // 줄은 mouseenter 가 아니라 mousemove 로 고른다.
  const move = (index: number) => {
    setChosen(entries[index]?.id ?? null);
    list.current?.children[index]?.scrollIntoView({ block: "nearest" });
  };
  const term = query.trim();
  const { searching, hits, missed } = useConversationSearch(term, clientVersion, claude);
  // 찾은 대화는 사이드바의 목록에 없을 수 있다.
  const parents = useFolderParents(useMemo(() => hits.map(({ thread }) => thread), [hits]));
  const named = useMemo(() => {
    const start = claude?.start;
    const chat: PaletteEntry[] = [
      ...(start ? [{ id: "claude-new", icon: "message", label: t("common.chatWithClaude"), hint: t("common.newConversation"), run: start } satisfies PaletteEntry] : []),
      { id: "chatgpt-new", icon: "message", label: t("common.chatWithChatgpt"), hint: t("common.newConversation"), run: () => startChat("chat") },
      { id: "chatgpt-goal", icon: "stack", label: t("views.startGoalChatgpt"), hint: t("views.newGoal"), run: () => startChat("goal") },
    ];
    const dots: PaletteEntry[] = [{ id: "dots-cloud", icon: "sparkle", label: t("views.toggleDots"), hint: "", run: () => void toggleDotsCloud() }];
    const tools = panels.filter(({ id }) => !COMMANDS.some((spec) => spec.id === id)).map<PaletteEntry>((panel) => {
      const words = panelText(panel);
      return { id: panel.id, icon: panel.icon, label: t("views.panelNamed", { name: panel.label }), hint: "", words, matches: (text) => words.toLowerCase().includes(text), run: () => togglePanel(panel.id) };
    });
    const commands = [...paletteCommands(PALETTE_ORDER, onOpenThread), ...tools, ...chat, ...dots];
    const needle = query.trim().toLowerCase();
    if (!needle) return [...threads.filter(({ id }) => first.includes(id)), ...commands];
    // 이름으로 찾은 명령과 스레드 뒤, 대화 내용에서 찾은 줄의 앞이다. 앞에 두면 익숙한 낱말의 Enter 가 다른 일을 한다.
    const settings = findableSettings().map<PaletteEntry>(({ id, group, label, words = "" }) => ({
      id: `setting-${id}`, icon: "sliders", label, hint: t("common.settings"), words, matches: (text) => words.toLowerCase().includes(text), run: () => openSettings(group),
    }));
    return typedFilter([...commands, ...threads, ...paletteCommands(PALETTE_SEARCHED, onOpenThread), ...settings], query, (entry) => entry.label.toLowerCase().includes(needle) || !!entry.matches?.(needle),
      ({ label, hint, words }) => [label, hint, words].join("\n")).slice(0, PALETTE_LIMIT);
  }, [threads, first, query, onOpenThread, startChat, panels, claude]);
  /** 글을 쓰기 전에 스레드 다음에 오는 첫 명령의 자리이다. */
  const firstCommand = term ? -1 : named.findIndex(({ id }) => id === PALETTE_ORDER[0]);
  // 이름은 대개 첫 글이다. 이름으로 찾은 스레드의 첫 글에서 찾은 줄은 다시 보이지 않는다.
  const found = useMemo(() => hits.filter((hit) => !named.some(({ id }) => id === hit.thread.id) || !inFirstMessage(hit)).map((hit) => searchEntry(hit, term, parents, onOpenThread)), [hits, named, term, parents, onOpenThread]);
  const entries = [...named, ...found];
  const cursor = Math.max(0, entries.findIndex(({ id }) => id === chosen));
  // 늦게 온 쪽의 결과가 위에 들어와도 고른 줄은 그대로이다. 바뀌면 Enter 가 다른 대화를 연다.
  const firstId = entries[0]?.id ?? null;
  useEffect(() => { if (chosen === null) setChosen(firstId); }, [chosen, firstId]);
  const close = () => useUiStore.setState({ overlay: null });
  const run = (entry: PaletteEntry | undefined) => {
    if (!entry) return;
    close();
    entry.run();
  };
  return (
    <Overlay close={close}>
      <div className="palette" role="dialog" aria-modal="true" aria-label={t("common.palette")} onClick={(event) => event.stopPropagation()} data-testid="palette">
        <div className="palette-input">
          <Icon name="search" />
          <input
            autoFocus
            value={query}
            placeholder={t("views.palettePlaceholder")}
            aria-label={t("common.palette")}
            onChange={(event) => {
              setQuery(event.target.value);
              setChosen(null);
              list.current?.children[0]?.scrollIntoView({ block: "nearest" });
            }}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown") {
                event.preventDefault();
                move(Math.max(0, Math.min(cursor + 1, entries.length - 1)));
              } else if (event.key === "ArrowUp") {
                event.preventDefault();
                move(Math.max(cursor - 1, 0));
              } else if (event.key === "Enter" && !event.nativeEvent.isComposing) {
                // 포커스를 먼저 돌려주므로, 막지 않으면 이 Enter 가 초안에 줄바꿈을 넣는다.
                event.preventDefault();
                run(entries[cursor]);
              }
            }}
          />
          <kbd>esc</kbd>
        </div>
        <ul ref={list}>
          {entries.map((entry, index) => (
            <li key={entry.id}>
              {index === named.length && <h4 className="palette-heading">{t("views.conversationText")}</h4>}
              {index === 0 && firstCommand > 0 && <h4 className="palette-heading">{t("common.threads")}</h4>}
              {index === firstCommand && index > 0 && <h4 className="palette-heading">{t("common.commands")}</h4>}
              <button type="button" className={index === cursor ? "selected" : undefined} onMouseMove={() => setChosen(entry.id)} onClick={() => run(entry)}>
                {entry.mark ? <StatusMark mark={entry.mark} /> : <Icon name={entry.icon} />}
                {entry.snippet ? <span className="palette-found"><span className="palette-title">{entry.label}</span><Snippet text={entry.snippet} term={term} /></span> : <span>{entry.label}</span>}
                <span className="palette-hint">{entry.hint}</span>
                {entry.updatedAt !== undefined && <span className="palette-age">{relativeAge(entry.updatedAt, Date.now())}</span>}
              </button>
            </li>
          ))}
          {searching ? <li className="empty-row">{t("views.searchingText")}</li>
            : missed ? <li className="empty-row">{missed}</li>
            : entries.length === 0 && <li className="empty-row">{t("views.noResults")}</li>}
        </ul>
      </div>
    </Overlay>
  );
}

/** 명령 표에 없는 입력 규칙이다. 단축키 창에만 보인다. */
const inputKeys = (sendKey: SendKey): ReadonlyArray<readonly [string, string]> => [
  ["↑ · ↓", t("views.keyPreviousPrompt")],
  ["PgUp · PgDn", t("views.keyPage")],
  [QUESTION_KEYS.join(" · "), t("views.keyQuestions")],
  [sendKey === "enter" ? "⏎" : `${MOD_KEY}⏎`, t("views.keySend")],
  [sendKey === "enter" ? "⇧⏎" : "⏎", t("views.keyNewLine")],
  [sendKey === "enter" ? `${MOD_KEY}⏎` : `${MOD_KEY}⇧⏎`, t("views.keySendAfter")],
  ["Esc Esc", t("views.keyStop")],
  [EFFORT_KEYS, t("views.keyEffort")],
  ["F2", t("views.keyRename")],
  ["F3 · ⇧F3", t("views.keyFindNext")],
  [`${MOD_KEY}⏎`, t("views.keyAllow")],
  [`${MOD_KEY}⌫`, t("views.keyDeny")],
];

const shortcuts = (sendKey: SendKey): ReadonlyArray<readonly [string, string]> => [
  ...COMMANDS.filter((spec) => (spec.keys || spec.accelerator) && spec.keyLabel).map((spec) => [`${MOD_KEY}${spec.keyLabel}`, spec.title] as const),
  ...inputKeys(sendKey),
  [CHOOSE_KEYS, t("views.keyChoose")],
  [TERMINAL_FIND_KEYS, t("terminal.find")],
  [`${MOD_KEY}W`, t("views.keyClose")],
];

export function ShortcutsDialog() {
  const sendKey = useSettings((state) => state.sendKey);
  const close = () => useUiStore.setState({ overlay: null });
  return (
    <Overlay close={close}>
      <div className="dialog" role="dialog" aria-modal="true" aria-label={t("common.shortcuts")} onClick={(event) => event.stopPropagation()}>
        <header>
          <strong>{t("common.shortcuts")}</strong>
          <button type="button" className="icon-button" title={t("common.close")} onClick={close}>
            <Icon name="close" />
          </button>
        </header>
        <dl>
          {shortcuts(sendKey).map(([keys, label]) => (
            <div key={label}>
              <dt>
                <kbd>{keys}</kbd>
              </dt>
              <dd>{label}</dd>
            </div>
          ))}
        </dl>
      </div>
    </Overlay>
  );
}

/** 오른쪽 패널의 찾기 칸이다. */
const PANEL_FIND = ".right-panel :is(input[type=search], [role=search] input, .review-search input)";
/** 마지막으로 누르거나 초점을 둔 곳이 오른쪽 패널이다. 패널의 글을 누르면 초점은 어디에도 없으므로 따로 기억한다. */
let inPanel = false;
const noteArea = ({ target }: Event) => { inPanel = target instanceof Element && target.closest(".right-panel") !== null; };

/** 맨 위에 뜬 것을 닫는다: 대화 상자(`Esc` 와 같다), 없으면 오른쪽 패널. 닫을 것이 없으면 false 이다. */
function closeTopmost(): boolean {
  const dialog = document.activeElement?.closest<HTMLDialogElement>("dialog:modal") ?? [...document.querySelectorAll<HTMLDialogElement>("dialog:modal")].at(-1);
  if (dialog) dialog.requestClose();
  else if (document.querySelector(".right-panel:not([inert])")) closePanel();
  else return false;
  return true;
}

/** 다른 데스크톱 앱에서 익은 글쇠이다: F3 은 다음 자리(Shift 는 앞 자리), Alt+화살표는 뒤로와 앞으로. 터미널에서는 셸의 것이고, macOS 의 Option+화살표는 낱말로 옮긴다. */
function pressedWindowKey(event: KeyboardEvent, onNavigate: (delta: -1 | 1) => void): boolean {
  if (event.metaKey || event.ctrlKey || (event.target instanceof Element && event.target.closest(".terminal-body"))) return false;
  if (event.key === "F3" && !event.altKey) {
    const bar = (document.activeElement?.closest(".answer-document") ?? document).querySelector(".find-bar");
    if (bar) bar.querySelector<HTMLButtonElement>(`[data-find-step="${event.shiftKey ? -1 : 1}"]`)?.click();
    else commandHandlers().find?.();
    return true;
  }
  if (!event.altKey || event.shiftKey || MOD_KEY === "⌘" || (event.key !== "ArrowLeft" && event.key !== "ArrowRight")) return false;
  onNavigate(event.key === "ArrowLeft" ? -1 : 1);
  return true;
}

/** 전역 단축키이다. 입력창에 글을 쓰는 중에도 동작한다. `onNavigate` 는 이동 기록에서 뒤(-1)나 앞(1)으로 간다. */
export function useShortcuts(onNavigate: (delta: -1 | 1) => void, onOpenThread?: (id: string) => void): void {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // 앱 메뉴의 Ctrl+W 는 창을 닫고, 마지막 창이면 앱을 끝낸다. 글쇠를 누르고 있어도 창까지 닫지 않는다.
      if (event.code === "KeyW" && (event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey
        && !(event.target instanceof Element && event.target.closest(".terminal-body") && !event.metaKey)) {
        if (event.repeat || closeTopmost()) event.preventDefault();
        return;
      }
      // 명령 창과 단축키 창에서는 단축키로 닫거나 다른 것을 연다.
      if (document.querySelector("dialog:modal:not(.overlay)")) return;
      scrollConversationByKey(event);
      stepQuestionByKey(event);
      selectTextByKey(event);
      if (event.key === "Escape") {
        const { overlay, findOpen } = useUiStore.getState();
        if (overlay !== null || findOpen) event.preventDefault();
        useUiStore.setState(({ overlay }) => (overlay === null ? { findOpen: false } : { overlay: null }));
        return;
      }
      if (pressedWindowKey(event, onNavigate)) { event.preventDefault(); return; }
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return;
      // 터미널 안의 Ctrl 조합은 셸의 것이다 (Ctrl+K, Ctrl+N 등). 터미널을 여닫는 글쇠만 받는다.
      const inTerminal = event.target instanceof Element && event.target.closest(".terminal-body") !== null;
      if (inTerminal && !event.metaKey && !shellGivesUp(event.code, MOD_KEY === "⌘")) return;
      // 글자가 아니라 글쇠 자리로 찾는다. 한글 입력 상태에서는 `event.key` 가 한글 자모이다.
      const id = commandForKey(event.code);
      const actions = commandHandlers(onNavigate, onOpenThread);
      const action = id ? actions[id] : undefined;
      if (action) {
        event.preventDefault();
        action();
      }
    };
    // 마우스의 뒤로(3)와 앞으로(4) 단추이다.
    const onMouse = (event: MouseEvent) => {
      if (event.button !== 3 && event.button !== 4) return;
      event.preventDefault();
      onNavigate(event.button === 3 ? -1 : 1);
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mouseup", onMouse);
    window.addEventListener("pointerdown", noteArea, true);
    window.addEventListener("pointerdown", notePressed, true);
    window.addEventListener("focusin", noteArea, true);
    return () => {
      window.removeEventListener("pointerdown", noteArea, true);
      window.removeEventListener("pointerdown", notePressed, true);
      window.removeEventListener("focusin", noteArea, true);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mouseup", onMouse);
    };
  }, [onNavigate, onOpenThread]);
}
