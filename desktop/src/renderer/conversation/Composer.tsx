// 입력창 (P3 §6.2). 위에는 승인 요청과 계획 진행을 붙인다 (R10). Enter 는 보내기, Shift+Enter 는 줄바꿈이다.
// 턴이 진행 중이면 보내기는 steer 가 되고 중단 버튼이 보인다. 연결이 끊기면 입력을 막는다 (§6.5).
// `home` 이면 새 스레드 화면의 입력창이다. 보내면 새 스레드를 만들고 첫 메시지를 보낸다.
import { type KeyboardEvent, type ReactNode, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { flushSync } from "react-dom";

import type { CommandId, CommandSpec } from "../../shared/commands";
import { locale, t } from "../../shared/i18n";
import type { TurnPlanStep } from "../../shared/protocol/generated/v2/TurnPlanStep";
import { Icon } from "../design/icons";
import { ConversationStoreContext, useConversationStore, useDesktopStore } from "../session/desktopStore";
import { localThreadCwd } from "../session/localConversation";
import type { NextPromptController, PromptSnapshot, PromptSource } from "../session/nextPrompt";
import { useSettings } from "../session/settingsStore";
import { clearSentDraft, HOME_DRAFT, migrateThreadDraft, MOD_KEY, setDraft as setDraftFor, toast, useUiStore } from "../session/uiStore";
import { putBackLater } from "../session/undoOrder";
import { currentFileTarget, type ManifestRequest } from "./attachmentSource";
import { AttachmentError, fileMessage, targetKey } from "./fileAttachment";
import { viewingLabel } from "./viewingLabel";
import { useCurrentViewing } from "./viewingLocation";
import { attachmentBatch } from "./attachmentBatch";
import { FileAttachments } from "./FileAttachments";
import { AttachmentReceipts } from "./AttachmentReceipts";
import { TurnContextReview } from "./TurnContextReview";
import type { TurnContextApproval, TurnContextProposal, TurnContextScope } from "../session/turnContext";
import { blockedSendLabel, blockingGoal, GOAL_WORK_IN_PROGRESS, type Goal } from "../session/goalControl";
import { refreshGoals, useGoalFeed } from "../session/goalFeed";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { asksPermission } from "./approvals";
import { isNewLineKey, isReserveKey, isSendKey, recallCursor } from "./composerKeys";
import { InsertedText } from "./insertedText";
import { useCompositionCommit } from "./useCompositionCommit";
import { slashCommandQuery, matchingSlashCommands } from "./slashCommands";
import { type ActiveMention, activeMention, applyMention, insertPaths, sameMention } from "./fileMention";
import { attachImages, changeImages, IMAGE_TYPES, type ImageAttachment, MAX_IMAGES, pastedFiles, useImageDrafts, withoutSent } from "./imageAttachments";
import { isSentComposerDraft, runComposerAction, useComposerRequests } from "./composerAction";
import { holdDraft } from "./holdDraft";
import { PlanList } from "./ConversationView";
import { loadPrompts, rememberPrompt } from "./promptHistory";
import { contextPercent, isTurnInProgress } from "./transcript";
import type { NextTurnQueue, QueuedAttachment } from "../session/nextTurnQueue";
import { QueuedInputs } from "./QueuedInputs";
import { NEW_THREAD, type NextTurnSettingsController } from "../session/nextTurnSettings";
import type { ThreadCompactionController } from "../session/threadCompaction";
import { AddImageButton, ComposerAddMenu } from "./ComposerAddMenu";
import { FileRangeForm } from "./FileRangeForm";
import { NextTurnChips, NextTurnNotice } from "./NextTurnChips";
import { CompactionStatus, ContextButton } from "./ThreadCompactionControl";
import { AgentArmedMark } from "../agentUi/AgentArmedMark";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { isAgentFilling } from "../agentUi/fill";
import { useArmedAction } from "../agentUi/invoke";

export interface ComposerActions {
  manifestRequest?: ManifestRequest;
  /** 팔레트와 같은 앱 명령을 실행한다. 모델 메시지를 보내지 않는다 (#2837). */
  runCommand?(id: CommandId): void;
  /** 대화 폴더의 파일을 찾는다 (#2837). 없으면 `@` 후보를 보이지 않는다. */
  searchFiles?(query: string): Promise<string[]>;
  /** 글을 쓰기 시작했다. 보기만 하던 대화이면 이때 연결한다. */
  onWrite?(): void;
  modelSettings?: NextTurnSettingsController;
  /** 수동 문맥 압축이다. 로컬 대화에만 있다. */
  compaction?: ThreadCompactionController;
  nextPrompt?: NextPromptController;
  canPredict?(source: PromptSource): boolean;
  /** false 이면 다음 턴 설정에 승인·sandbox 정책을 보이지 않는다. ChatGPT PoC host 는 모델과 추론 수준만 고른다. */
  policySettings?: boolean;
  openGoal?(goal: Goal): void;
  queue?: NextTurnQueue;
  queueMessage?(text: string, attachment?: QueuedAttachment, images?: readonly string[]): void;
  resumeQueuedMessages?(): void;
  /** 예약한 글과 이미지를 열린 대화의 초안 뒤에 다시 넣는다. 이미지의 자리가 없어 넣지 않았으면 false 이다. */
  reuseInput?(text: string, images: readonly string[]): boolean;
  /** `images` 는 첨부한 이미지의 data URL 이다 (#2838). */
  sendMessage(text: string, images?: readonly string[], beforeSend?: (id: number) => void, approval?: TurnContextApproval): Promise<string | void>;
  proposeTurnContext?(scope: TurnContextScope): Promise<TurnContextProposal>;
  interrupt(): Promise<void>;
  /** false 이면 진행 중인 턴에 추가 지시(steer)를 보내지 않는다. 쓰기를 허용한 원격 호스트이다 (plan 37 A2). */
  steer?: boolean;
  /** 새 스레드를 만들고 첫 메시지를 보낸다. 사용자가 폴더 고르기를 취소하면 false 이다. */
  startThread(text: string, images: readonly ImageAttachment[], acceptRetry?: () => void): Promise<boolean>;
}

const MAX_INPUT_HEIGHT_PX = 220;
/** 글쇠를 누를 때마다 찾지 않게 잠깐 기다린다. */
const MENTION_SEARCH_DELAY_MS = 120;
const noQueueSubscription = () => () => {};
const noPrompt = (): PromptSnapshot | null => null;
const NO_IMAGES: readonly ImageAttachment[] = [];
/** 이 안에서 누른 글자 키는 그 칸의 것이다. 입력창으로 옮기지 않는다. */
const TYPING_TARGETS = "input, textarea, select, button, a[href], [contenteditable], .terminal-body, .right-panel, .overlay, dialog";

/** 이 안에서 붙여 넣는 것은 그 칸의 것이다. 단추에는 붙여 넣을 곳이 없으므로 입력창으로 간다. */
const PASTE_TARGETS = "input, textarea, select, [contenteditable], .terminal-dock, .right-panel, .dot-dock, .overlay, dialog";

/** 두 번째 Esc 를 기다리는 시간이다. */
const STOP_KEY_MS = 3_000;

function PlanStrip({ steps }: { steps: readonly TurnPlanStep[] }) {
  const [open, setOpen] = useState(false);
  const done = steps.filter((step) => step.status === "completed").length;
  const active = steps.find((step) => step.status === "inProgress");
  return (
    <div className="plan-strip">
      <button type="button" className="plan-strip-line" onClick={() => setOpen(!open)} aria-expanded={open}>
        <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
        <span className="plan-progress">
          {t("conversation.planCount", { done, total: steps.length })}
        </span>
        <span className="plan-bar">
          <span style={{ width: `${(done / steps.length) * 100}%` }} />
        </span>
        {active && <span className="plan-active">{active.step}</span>}
      </button>
      {open && <PlanList steps={steps} />}
    </div>
  );
}

function ContextRing({ percent }: { percent: number }) {
  const circumference = 2 * Math.PI * 7;
  return (
    <span className="context-ring" title={t("conversation.contextUsed", { percent })} data-testid="context-ring">
      <svg width="18" height="18" viewBox="0 0 18 18">
        <circle cx="9" cy="9" r="7" fill="none" stroke="var(--line-strong)" strokeWidth="2" />
        <circle cx="9" cy="9" r="7" fill="none" stroke="var(--accent)" strokeWidth="2" strokeDasharray={circumference} strokeDashoffset={circumference * (1 - percent / 100)} transform="rotate(-90 9 9)" strokeLinecap="round" />
      </svg>
      {percent}%
    </span>
  );
}

/** 보내기 단추 뒤의 것 (plan 45 의 "dot 에 보내기") 이 받는 초안이다. */
export interface ComposerDraft {
  readonly text: string;
  /** 이미지나 포함할 파일이 있다. */
  readonly attached: boolean;
  /** 보낼 때 부른다. 돌려준 함수는 그 뒤에 초안이 바뀌지 않았을 때만 초안을 비운다. */
  hold(): () => void;
}

export function Composer({ actions, home = false, above, remoteDraftKey, mode, editor, after }: { mode?: ReactNode; editor?: ReactNode; actions: ComposerActions; home?: boolean; above?: ReactNode; remoteDraftKey?: string; after?: (draft: ComposerDraft) => ReactNode }) {
  const [error, setError] = useState<string | null>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  // 원격 보기에서는 그 호스트의 저장소를 읽는다 (plan 37 A2). 로컬에서는 기본값인 로컬 저장소이다.
  const connected = useConversationStore((state) => state.connection?.phase === "connected");
  const transcript = useConversationStore((state) => (home ? null : state.transcript));
  // 다른 Codex 앱이 쓰기 잠금을 가진 스레드는 읽기만 한다. 로컬 대화는 `editor` 자리에 잠금 카드를 보인다.
  const writerElsewhere = useConversationStore((state) => !home && state.writerElsewhere);
  const inProgress = isTurnInProgress(transcript);
  const steerBlocked = inProgress && actions.steer === false;
  const livePlan = inProgress ? (transcript?.turns.at(-1)?.plan ?? null) : null;
  const percent = contextPercent(transcript);
  // 초안은 화면 저장소에 둔다. 보기를 바꾸거나 업무 패널이 글을 넘겨도 같은 값을 본다.
  const target = !home && !remoteDraftKey && actions.manifestRequest ? currentFileTarget(false, false) : null;
  const openThreadId = useConversationStore((state) => (home ? null : state.openThreadId));
  const legacyKey = remoteDraftKey ?? (home ? HOME_DRAFT : (openThreadId ?? ""));
  const draftKey = target ? targetKey(target) : legacyKey;
  const draft = useUiStore((state) => state.drafts[draftKey] ?? "");
  const files = useUiStore(s => s.fileLists[draftKey]);
  const memoryOnly = useUiStore(s => s.memoryOnly[draftKey]);
  useEffect(() => {
    migrateThreadDraft(legacyKey, draftKey);
  }, [legacyKey, draftKey]);
  const sending = useComposerRequests((state) => state.pendingKeys.includes(draftKey));
  /** 사람이 글을 바꿨다. 앞의 글에 대한 오류는 지운다. */
  const setDraft = (text: string) => { setError(null); setDraftFor(draftKey, text); };
  const inserted = useMemo(() => new InsertedText(useUiStore.getState().drafts[draftKey] ?? ""), [draftKey]);
  useLayoutEffect(() => inserted.shown(draft), [inserted, draft]);
  /** 대화를 읽는 중이다. 큰 대화는 몇 초가 걸리므로 그동안에도 초안을 쓴다. 초안의 자리를 아직 모르면 읽은 뒤에 쓴다. */
  const opening = useConversationStore((state) => !home && !state.transcript && !state.transcriptError && state.openThreadId !== null)
    && (!!remoteDraftKey || !actions.manifestRequest || !!target);
  /** 글도 쓸 수 없다. 연결만 끊겼으면 초안은 이 기기에 있으므로 이어서 쓴다. 그때 막는 것은 요청을 보내는 일이다. */
  const locked = (!home && !transcript && !opening) || writerElsewhere;
  const readOnly = !connected || locked || opening;
  const [rejected, setRejected] = useState<{ id?: string; checkedAt: number } | null>(null);
  const checkingBlock = useGoalFeed(state => !!rejected && state.checkedAt === rejected.checkedAt);
  const blocker = useGoalFeed(state => {
    if (!actions.openGoal || !transcript) return undefined;
    const match = state.goals?.find(goal => goal.id === rejected?.id);
    return (match && blockingGoal([match], transcript.threadId)) || blockingGoal(state.goals, transcript.threadId);
  });
  const editingGoal = !!editor;
  const blocked = readOnly || sending || checkingBlock || !!blocker || editingGoal;
  const disabled = blocked || steerBlocked;
  const hasReservation = useSyncExternalStore(actions.queue?.subscribe ?? noQueueSubscription, () =>
    actions.queue?.snapshot(transcript?.threadId ?? "").items.some(item => item.attachment?.scope === draftKey) ?? false);

  /** 이 대화를 열 때 포커스가 있던 곳이다. 첫 포커스는 거기에서 가져온다. */
  const opener = useRef<Element | null>(null);
  useEffect(() => { opener.current = document.activeElement; }, [openThreadId, home]);
  useEffect(() => {
    if (disabled && !opening) return;
    const active = document.activeElement;
    // 전송 답이나 재접속으로 다시 쓸 수 있게 됐을 때, 사용자가 다른 칸에 둔 포커스를 가져오지 않는다.
    const free = !active || active === document.body || active === opener.current
      || (active.closest(".composer") !== null && !active.matches("input, textarea, select"));
    opener.current = null;
    // 현황판에서 목표를 직접 열면 목표 조작에 둔 포커스를 유지한다.
    if (free && !active?.closest(".goal-panel")) input.current?.focus();
  }, [transcript?.threadId, home, disabled, opening]);

  // 진행 중인 턴은 Esc 를 두 번 눌러 멈춘다. 메뉴를 닫으려고 누른 한 번으로는 멈추지 않는다.
  // 어느 턴에서 눌렀는지 적는다. 다른 스레드로 가면 처음부터 센다.
  const runningTurn = inProgress ? transcript?.turns.at(-1)?.id ?? null : null;
  const [armedTurn, setArmedTurn] = useState<string | null>(null);
  const stopArmed = armedTurn !== null && armedTurn === runningTurn;
  useEffect(() => {
    if (armedTurn === null) return;
    const timer = window.setTimeout(() => setArmedTurn(null), STOP_KEY_MS);
    return () => window.clearTimeout(timer);
  }, [armedTurn]);
  const pressStopKey = useRef<() => void>(() => undefined);
  pressStopKey.current = () => {
    if (!runningTurn || !connected || sending) return;
    setArmedTurn(stopArmed ? null : runningTurn);
    if (stopArmed) void run(actions.interrupt);
  };
  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      // 목록이나 찾기 막대를 닫은 Esc 는 세지 않는다. 한글을 조합하는 중의 Esc 는 입력기의 것이다.
      if (event.key !== "Escape" || event.repeat || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      const { overlay, findOpen } = useUiStore.getState();
      // 최대화한 패널에 가린 대화의 턴은 멈추지 않는다.
      if (overlay !== null || findOpen || !input.current?.checkVisibility()) return;
      if (event.target !== input.current && event.target instanceof Element && event.target.closest(TYPING_TARGETS)) return;
      pressStopKey.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // 대화 영역에서 글자를 치거나 붙여 넣으면 입력창으로 옮긴다 (#2839). 입력 칸, 터미널, 패널, 대화 상자의 키와 단추의 글자는 그대로 둔다.
  useEffect(() => {
    if (disabled && !opening) return;
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.isComposing) return;
      // 붙여넣기는 이 키의 기본 동작이라서, 지금 옮긴 초점이 받는다.
      const pastes = (event.ctrlKey || event.metaKey) && event.code === "KeyV";
      if (!pastes && (event.ctrlKey || event.metaKey || event.key.length !== 1 || event.key.trim().length === 0)) return;
      const target = event.target;
      if (target instanceof Element && target.closest(pastes ? PASTE_TARGETS : TYPING_TARGETS)) return;
      input.current?.focus();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [disabled, opening]);

  // 내용에 맞춰 입력창 높이를 늘린다. 다 보이지 않는 긴 글(붙여넣은 로그, 이슈에서 넘긴 글)은 크게 펼칠 수 있다.
  const [overflowing, setOverflowing] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const fit = useCallback(() => {
    const element = input.current;
    if (!element) return;
    element.style.height = "auto";
    element.style.height = `${expanded ? element.scrollHeight : Math.min(element.scrollHeight, MAX_INPUT_HEIGHT_PX)}px`;
    setOverflowing(element.scrollHeight > element.clientHeight + 1);
  }, [expanded]);
  useLayoutEffect(() => {
    fit();
    if (!draft) setExpanded(false);
  }, [draft, editingGoal, fit]);
  // 창이나 패널의 폭이 바뀌면 줄이 다시 나뉜다. 다음 그림에서 재서 관찰이 되풀이되지 않게 한다.
  useEffect(() => {
    if (!input.current) return;
    const observer = new ResizeObserver(() => requestAnimationFrame(fit));
    observer.observe(input.current);
    return () => observer.disconnect();
  }, [editingGoal, fit]);

  // 답을 기다리는 동안 다른 화면으로 옮기면 이 입력창은 없다. 그때의 오류는 알림으로 보인다.
  const shown = useRef(true);
  useEffect(() => {
    shown.current = true;
    return () => { shown.current = false; };
  }, []);
  const run = async (action: () => Promise<void>) => {
    setError(null);
    setRejected(null);
    try {
      await runComposerAction(draftKey, action);
    } catch (cause) {
      if (shown.current && actions.openGoal && cause instanceof JsonRpcError && cause.code === GOAL_WORK_IN_PROGRESS) {
        const data = cause.data as { goalId?: unknown } | undefined;
        setRejected({ id: typeof data?.goalId === "string" ? data.goalId : undefined,
          checkedAt: useGoalFeed.getState().checkedAt });
        refreshGoals();
        return;
      }
      const reason = cause instanceof Error ? cause.message : String(cause);
      if (shown.current) setError(reason);
      else toast(t("conversation.failedAway", { title: transcript?.title || t("common.newThread"), reason }));
    }
  };

  // 이미지 첨부이다 (#2838). 글의 초안 키는 연결을 읽은 뒤에 바뀔 수 있어, 바뀌지 않는 스레드 id 로 둔다.
  const attachments = useImageDrafts((state) => state.images[legacyKey]) ?? NO_IMAGES;
  const ime = useCompositionCommit();
  const prediction = !home ? actions.nextPrompt : undefined;
  const conversationStore = useContext(ConversationStoreContext);
  const prompt = useSyncExternalStore(prediction?.subscribe ?? noQueueSubscription, prediction?.snapshot ?? noPrompt);
  const revision = useUiStore(state => state.draftRevisions[draftKey] ?? 0);
  const hasApproval = useConversationStore(state => state.pendingApprovals.length > 0);
  const waitingFor = useConversationStore(state => {
    const pending = state.pendingApprovals.filter(approval => approval.threadId === state.openThreadId);
    return pending.length === 0 ? null : pending.some(asksPermission) ? "approval" : "question";
  });
  const threadVisible = useDesktopStore(state => state.threadVisible);
  const currentView = useUiStore(state => state.view);
  const queueHasItems = useSyncExternalStore(actions.queue?.subscribe ?? noQueueSubscription, () =>
    !!actions.queue?.snapshot(transcript?.threadId ?? "").items.length);
  const settings = useSyncExternalStore(actions.modelSettings?.subscribe ?? noQueueSubscription,
    () => actions.modelSettings?.snapshot(transcript?.threadId ?? "") ?? null);
  // "보는 중" 칩이다 (#3165). 사용자가 켜야만 열린 패널의 위치가 다음 메시지에 실린다. 보낸 뒤에는 꺼진다.
  const viewing = useCurrentViewing();
  const [viewingOn, setViewingOn] = useState(false);
  const sentViewing = !home && viewingOn ? viewing : null;
  // 패널을 닫아 위치가 없어지면 선택도 끈다. 다시 연 패널의 위치가 저절로 실리지 않게 한다.
  useEffect(() => {
    if (!viewing) setViewingOn(false);
  }, [viewing]);
  // "읽는 중", "여는 중"은 그 일이 끝나면 사실이 아니다. 다른 까닭은 사람이 글이나 첨부를 바꿀 때 지운다.
  const readingImages = useImageDrafts((state) => (state.reading[legacyKey] ?? 0) > 0);
  useEffect(() => {
    setError((shown) => (shown === t("conversation.readingImages") && !readingImages) || (shown === t("conversation.sendWhenOpen") && !opening) ? null : shown);
  }, [readingImages, opening]);
  const attachFiles = (files: readonly File[]) => {
    prediction?.invalidate();
    setError(null);
    if (!takesPaths) attachImages(legacyKey, files, setError);
    else void takeFiles(files);
  };
  /** 이미지는 붙이고, 다른 파일과 폴더는 경로를 글에 넣는다. */
  const takeFiles = async (files: readonly File[]) => {
    const found = await Promise.all(files.map(async (file) => ({ file, path: IMAGE_TYPES.includes(file.type) ? "" : await window.akra.filePath(file) })));
    const paths = found.flatMap(({ path }) => path ? [path] : []);
    attachImages(legacyKey, found.flatMap(({ file, path }) => path ? [] : [file]), setError);
    if (paths.length === 0) return;
    const written = useUiStore.getState().drafts[draftKey] ?? "";
    const next = insertPaths(written, input.current?.selectionStart ?? written.length, paths,
      home ? useUiStore.getState().homeCwd : localThreadCwd());
    // 함께 놓은 그림을 거절한 까닭은 남긴다.
    flushSync(() => setDraftFor(draftKey, next.text));
    input.current?.focus();
    input.current?.setSelectionRange(next.caret, next.caret);
  };
  const attachRef = useRef(attachFiles);
  attachRef.current = attachFiles;
  const [dropping, setDropping] = useState(false);
  // 경로는 이 PC 의 것이다. 파일이 다른 곳에 있는 원격 대화에는 넣지 않는다.
  const takesPaths = !remoteDraftKey || !!actions.searchFiles;
  // 대화 창 어디에 놓아도 이 입력창에 붙는다. 터미널, 오른쪽 패널, 앞에 뜬 창, 옆 칸의 다른 대화는 제외한다.
  useEffect(() => {
    const accepts = (event: DragEvent) => event.dataTransfer?.types.includes("Files")
      && !(event.target instanceof Element && event.target.closest(".terminal-body, .right-panel, .dot-dock, .overlay, dialog"));
    const over = (event: DragEvent) => {
      const accepted = !!accepts(event);
      setDropping(accepted);
      if (!accepted) return;
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
    };
    // 창 밖으로 나가면 들어갈 요소가 없다.
    const leave = (event: DragEvent) => { if (!event.relatedTarget) setDropping(false); };
    const drop = (event: DragEvent) => {
      setDropping(false);
      if (!accepts(event)) return;
      event.preventDefault();
      if (editingGoal) {
        setError(t("conversation.attachInComposer"));
        return;
      }
      attachRef.current([...(event.dataTransfer?.files ?? [])]);
    };
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }, [editingGoal]);

  /** 읽는 중인 이미지가 있으면 보내지 않는다. 보내면 그 이미지가 빠지고 다음 초안에 붙는다.
   * 예약에서 돌아온 이미지는 한도를 넘을 수 있다. 버리지 않고, 사람이 뺄 때까지 보내지 않는다. */
  const refuseImages = (): boolean => {
    const reading = (useImageDrafts.getState().reading[legacyKey] ?? 0) > 0;
    if (reading) setError(t("conversation.readingImages"));
    else if (attachments.length > MAX_IMAGES) setError(t("conversation.imagesOver", { max: MAX_IMAGES, count: attachments.length - MAX_IMAGES }));
    return reading || attachments.length > MAX_IMAGES;
  };
  const send = (approval?: TurnContextApproval) => {
    if (refuseImages()) return;
    const text = draft;
    const textRevision = useUiStore.getState().draftTextRevisions[draftKey] ?? 0;
    const sent = attachments;
    const location = sentViewing;
    const images = sent.map((image) => image.url);
    const included = files?.some(item => item.included);
    if (text.trim().length === 0 && images.length === 0 && !included) return;
    if (opening) setError(t("conversation.sendWhenOpen"));
    if (disabled || hasReservation) return;
    const accept = () => {
      rememberPrompt(text);
      changeImages(legacyKey, (current) => withoutSent(current, sent));
      const current = useUiStore.getState();
      // 같은 글로 되돌아온 새 초안도 이전 전송의 응답으로 지우지 않는다.
      if ((current.draftTextRevisions[draftKey] ?? 0) === textRevision
        && isSentComposerDraft(current.drafts[draftKey], text)) clearDraft();
    };
    void run(async () => {
      if (home) {
        if (await actions.startThread(text, sent, accept)) accept();
        return;
      } else {
        if (included && target && actions.manifestRequest) {
          const batch = attachmentBatch(target, actions.manifestRequest);
          await batch.preflight(false);
          batch.assertUnchangedDraft();
          const submission = batch.prepareSubmission(location);
          const turn = await actions.sendMessage(submission.wire, images, submission.beforeSend, approval).catch(error => {
            submission.failed(error);
            throw error;
          });
          if (typeof turn !== "string" || !turn.trim()) {
            submission.failed();
            throw new AttachmentError(t("conversation.turnUnknownDraft"));
          }
          submission.accepted(turn);
          changeImages(legacyKey, current => withoutSent(current, sent));
          setViewingOn(false);
          rememberPrompt(text);
          return;
        }
        const turn = await actions.sendMessage(location ? fileMessage(text, [], location) : text, images, undefined, approval);
        if (approval && !turn) throw new Error(t("conversation.turnUnknown"));
        setViewingOn(false);
      }
      accept();
    });
  };

  /**
   * ↑ / ↓ 로 불러온 이전 프롬프트이다 (plan 26 I1). 입력창이 비었거나 불러온 글이 그대로일 때만 옮긴다: 사용자가 글을
   * 고치면 화살표는 다시 커서를 옮긴다.
   */
  const recalled = useRef<{ cursor: number; text: string } | null>(null);
  const recall = (direction: "older" | "newer"): boolean => {
    const browsing = recalled.current !== null && recalled.current.text === draft;
    if (!browsing && (draft !== "" || direction === "newer")) return false;
    const prompts = loadPrompts();
    const cursor = recallCursor(prompts.length, browsing ? (recalled.current?.cursor ?? null) : null, direction);
    const text = cursor === null ? "" : (prompts[cursor] ?? "");
    recalled.current = cursor === null ? null : { cursor, text };
    closeMention();
    closeSlash();
    setDraft(text);
    return true;
  };

  // `/` 명령은 초안 전체가 명령일 때만 연다. 경로나 문장 속의 `/` 는 일반 입력이다.
  const [slash, setSlash] = useState<{ text: string; commands: CommandSpec[]; cursor: number } | null>(null);
  const slashAt = useRef<string | null>(null);
  const dismissedSlash = useRef<string | null>(null);
  const slashList = useRef<HTMLUListElement>(null);
  const visibleSlash = !disabled && slash?.text === draft ? slash : null;
  useEffect(() => {
    slashList.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [visibleSlash?.cursor]);
  const closeSlash = () => setSlash(null);
  const updateSlash = (text: string, start: number, end: number) => {
    dismissedSlash.current = null;
    const query = actions.runCommand ? slashCommandQuery(text, start, end) : null;
    slashAt.current = query;
    const commands = query === null ? [] : matchingSlashCommands(query);
    setSlash(commands.length > 0 ? { text, commands, cursor: 0 } : null);
  };
  const chooseSlash = (id: CommandId) => {
    const element = input.current;
    if (disabled || !visibleSlash || !actions.runCommand || !element) return;
    // 초안/커서가 바뀐 뒤의 클릭이나 오래된 후보로 다른 글을 지우지 않는다.
    if (useUiStore.getState().drafts[draftKey] !== visibleSlash.text
      || slashCommandQuery(element.value, element.selectionStart, element.selectionEnd) === null
      || !visibleSlash.commands.some((spec) => spec.id === id)) return;
    clearDraft();
    actions.runCommand(id);
  };

  // `@` 파일 언급이다 (#2837). 입력이 바뀔 때마다 번호를 올려서 늦게 온 결과(이전 글, 다른 대화)를 버린다.
  // 입력창은 스레드마다 새로 만들므로, 떠난 스레드의 결과는 이 번호로 막힌다.
  const [mention, setMention] = useState<{ at: ActiveMention; files: string[]; cursor: number } | null>(null);
  const mentionSeq = useRef(0);
  // 마지막으로 찾기 시작한 언급이다. 커서만 움직여 언급이 바뀌면 (onSelect) 다시 찾거나 닫는다.
  const mentionAt = useRef<ActiveMention | null>(null);
  useEffect(() => () => {
    mentionSeq.current += 1;
  }, []);
  const closeMention = () => {
    mentionSeq.current += 1;
    mentionAt.current = null;
    setMention(null);
  };
  /** 초안을 코드로 비운다. 열린 후보와 진행 중인 찾기도 버린다. */
  const clearDraft = () => {
    dismissedSlash.current = null;
    closeSlash();
    slashAt.current = null;
    closeMention();
    // 빼 둔 첨부가 남아도 다른 창의 새 글을 덮지 않는다.
    clearSentDraft(draftKey, "", []);
  };
  const updateMention = (text: string, caret: number) => {
    const seq = ++mentionSeq.current;
    const at = actions.searchFiles ? activeMention(text, caret) : null;
    mentionAt.current = at;
    if (!at || !actions.searchFiles) {
      setMention(null);
      return;
    }
    const search = actions.searchFiles;
    window.setTimeout(() => {
      if (mentionSeq.current !== seq) return;
      search(at.query).then(
        (files) => { if (mentionSeq.current === seq) setMention(files.length > 0 ? { at, files, cursor: 0 } : null); },
        () => { if (mentionSeq.current === seq) setMention(null); },
      );
    }, MENTION_SEARCH_DELAY_MS);
  };
  const chooseMention = (path: string) => {
    if (!mention) return;
    const caret = input.current?.selectionStart ?? draft.length;
    // 후보를 연 뒤 커서가 언급 밖으로 나갔으면 바꾸지 않는다. 바꾸면 커서까지의 글이 지워진다.
    const at = activeMention(draft, caret);
    closeMention();
    if (!at || at.start !== mention.at.start) return;
    const next = applyMention(draft, at, caret, path);
    // 다음 프레임까지 미루면 그사이 친 글자가 다른 자리에 들어간다.
    flushSync(() => setDraft(next.text));
    input.current?.setSelectionRange(next.caret, next.caret);
  };

  // The captured draft revision is compared again at resolution and acceptance.
  // Reading the current stores (rather than an old render) also fences another UI surface's edit.
  const livePromptContext = useRef({ draftKey, attachments: attachments.length, viewing: viewingOn, disabled, visibleSlash, mention, settings });
  livePromptContext.current = { draftKey, attachments: attachments.length, viewing: viewingOn, disabled, visibleSlash, mention, settings };
  const promptGuard = (source: PromptSnapshot["source"], at: number, key: string, settingsAt: typeof settings) => {
    const open = conversationStore.getState(), ui = useUiStore.getState(), context = livePromptContext.current;
    return open.connection?.phase === "connected"
      && (remoteDraftKey ? ui.view === "remote" : open.threadVisible && ui.view === "thread")
      && open.openThreadId === source.threadId && open.transcript?.turns.at(-1)?.id === source.turnId
      && open.transcript.turns.at(-1)?.status === "completed" && !open.writerElsewhere && open.pendingApprovals.length === 0
      && context.draftKey === key && !context.disabled && !context.attachments && !context.viewing && !context.visibleSlash && !context.mention
      && !ime.composing.current && !useImageDrafts.getState().reading[legacyKey] && !document.hidden
      && (ui.drafts[key] ?? "") === "" && (ui.draftRevisions[key] ?? 0) === at && !ui.fileLists[key]?.length
      && !useComposerRequests.getState().pendingKeys.includes(key) && !actions.queue?.snapshot(source.threadId).items.length
      && (actions.modelSettings?.snapshot(source.threadId) ?? null) === settingsAt
      && actions.canPredict?.(source) === true;
  };
  useEffect(() => {
    if (!prediction || prompt?.phase !== "offered") return;
    const key = draftKey, at = revision, settingsAt = settings;
    prediction.start(prompt, () => promptGuard(prompt.source, at, key, settingsAt));
  }, [prediction, prompt, draftKey, revision, settings]);
  useEffect(() => {
    if (prompt && prompt.phase !== "offered") prediction?.validate();
  }, [prediction, prompt, revision, disabled, draftKey, hasApproval, settings, attachments.length, viewingOn, inProgress, visibleSlash, mention, transcript, files, queueHasItems, threadVisible, currentView]);
  useEffect(() => {
    const hide = () => { if (document.hidden) prediction?.invalidate(); };
    document.addEventListener("visibilitychange", hide);
    return () => document.removeEventListener("visibilitychange", hide);
  }, [prediction]);
  const acceptPrompt = () => {
    if (!prompt || !prediction || ime.composing.current) return false;
    const focus = document.activeElement;
    return prediction.accept(prompt, text => {
      setDraft(text);
      input.current?.focus();
    }, () => input.current !== null && document.activeElement === focus);
  };
  const promptText = prompt && prediction?.canAccept(prompt) ? prompt.candidate : undefined;

  const sendKey = useSettings((state) => state.sendKey);
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (ime.isCommitKey(event, !visibleSlash && !mention && isNewLineKey(event, sendKey))) return;
    // 글자가 아니라 글쇠 자리로 찾는다: macOS 의 ⌥ 는 다른 글자를 만들고, 한글 입력 상태의 글자도 다르다.
    // 바꿀 수 없는 입력창에서는 글쇠의 원래 동작을 남긴다.
    if (nextTurn && !nextTurn.disabled && event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && (event.code === "Comma" || event.code === "Period")) {
      event.preventDefault();
      nextTurn.controller.stepEffort(nextTurn.threadId, event.code === "Comma" ? -1 : 1);
      return;
    }
    // 자판마다 Z 와 Y 의 자리가 다르다. 한글 입력 상태에서 글자를 알 수 없을 때만 자리를 본다.
    const letter = /^[a-z]$/i.test(event.key) ? event.key.toLowerCase() : event.code.slice(3).toLowerCase();
    if ((event.ctrlKey || event.metaKey) && !event.altKey && (letter === "z" || letter === "y")) {
      const redo = letter === "y" || event.shiftKey, field = event.currentTarget, before = field.value;
      event.preventDefault();
      // 브라우저에 남은 기록이 먼저이다. 코드가 값을 바꾼 뒤에는 그 앞의 기록을 실행해도 글이 그대로이다.
      document.execCommand(redo ? "redo" : "undo");
      if (field.value !== before) return;
      const text = redo ? inserted.redo(before) : inserted.undo(before);
      if (text === null) return;
      closeMention();
      setDraft(text);
      return;
    }
    const plain = !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey
      && !event.nativeEvent.isComposing && event.keyCode !== 229;
    if (visibleSlash && plain) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const step = event.key === "ArrowDown" ? 1 : -1;
        setSlash({ ...visibleSlash, cursor: (visibleSlash.cursor + step + visibleSlash.commands.length) % visibleSlash.commands.length });
        return;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        event.preventDefault();
        chooseSlash(visibleSlash.commands[visibleSlash.cursor]!.id);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        dismissedSlash.current = visibleSlash.text;
        closeSlash();
        return;
      }
    }
    if (mention && !event.nativeEvent.isComposing) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const step = event.key === "ArrowDown" ? 1 : -1;
        setMention({ ...mention, cursor: (mention.cursor + step + mention.files.length) % mention.files.length });
        return;
      }
      // `Ctrl/⌘+Enter` 는 후보가 열려 있어도 예약이거나 보내기이다.
      if ((event.key === "Enter" && !event.ctrlKey && !event.metaKey) || event.key === "Tab") {
        event.preventDefault();
        chooseMention(mention.files[mention.cursor]!);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closeMention();
        return;
      }
    }
    if (plain && !ime.composing.current && event.key === "Tab" && promptText && acceptPrompt()) {
      event.preventDefault();
      return;
    }
    if (plain && event.key === "Escape" && promptText) {
      event.preventDefault(); prediction?.invalidate(); return;
    }
    if (isSendKey(event, sendKey)) {
      event.preventDefault();
      if (sendReserves) reserve();
      else send();
      return;
    }
    if (isReserveKey(event, sendKey)) {
      event.preventDefault();
      if (!canReserve) send();
      else if (reserveProblem && !blocked) setError(reserveProblem);
      else reserve();
      return;
    }
    if (plain && (event.key === "ArrowUp" || event.key === "ArrowDown") && recall(event.key === "ArrowUp" ? "older" : "newer")) {
      event.preventDefault();
    }
  };

  const poc = !!remoteDraftKey && !!actions.openGoal;
  const threadId = home ? undefined : transcript?.threadId;
  const settingsFor = home ? NEW_THREAD : threadId;
  const nextTurn = settingsFor && actions.modelSettings ? { controller: actions.modelSettings, threadId: settingsFor, disabled: !connected || writerElsewhere } : null;
  const compaction = threadId && actions.compaction ? { controller: actions.compaction, threadId } : null;
  // 목표를 고치는 동안에는 입력창이 없다. 변경 패널의 피드백을 계속 받도록 그 위에 보인다.
  const fileCards = target && actions.manifestRequest && <FileAttachments key={draftKey} target={target} request={actions.manifestRequest} disabled={!connected || !transcript} viewing={sentViewing} />;
  const canReserve = !home && !!actions.queueMessage && (inProgress || queueHasItems);
  // 진행 중인 턴에 글을 더할 수 없는 대화에서는 보내기가 예약이다.
  const sendReserves = steerBlocked && canReserve;
  const sendTitle = sendReserves ? t("conversation.sendLater") : steerBlocked ? t("conversation.waitingAnswer") : inProgress ? t("conversation.sendSteer") : t("conversation.sendNow");
  const sendArmed = useArmedAction("composer/send");
  const reserveProblem = hasReservation ? t("conversation.alreadyQueued")
    : attachments.length > 0 && files?.some(item => item.included) ? t("conversation.queueMixed")
      : sentViewing ? t("conversation.queueViewing") : null;
  const reserve = () => {
    if (refuseImages()) return;
    const queue = actions.queueMessage;
    const included = files?.some(item => item.included);
    // 예약은 칩의 위치를 싣지 않는다. 켜 둔 칩이 조용히 빠지지 않게 예약을 막는다.
    if (blocked || reserveProblem || (!draft.trim() && !included && attachments.length === 0) || !queue) return;
    void run(async () => {
      if (included && target && actions.manifestRequest) {
        const batch = attachmentBatch(target, actions.manifestRequest);
        if (useUiStore.getState().memoryOnly[batch.scope]) throw new AttachmentError(t("conversation.draftNotSaved"));
        await batch.preflight(true);
        batch.assertUnchangedDraft();
        queue(batch.text, { scope: batch.scope, prepare: async signal => {
          await batch.preflight(true, signal);
          return batch.prepareSubmission();
        } });
      } else {
        queue(draft, undefined, attachments.map((image) => image.url));
        changeImages(legacyKey, (current) => withoutSent(current, attachments));
        clearDraft();
      }
      rememberPrompt(draft);
    });
  };
  // AI 화면 조작의 표면이다 (plan 36 AU10). 대화 화면에만 둔다. 편집 대상은 초안 키이다: 대화가 바뀌면 AI 입력 표시와
  // 준비가 풀린다. 다음 턴 설정은 고르면 바로 적용되므로 data-agent-deny 아래에 둔다.
  const surface = home ? {} : { "data-agent-surface": "composer", "data-agent-target": draftKey };
  return (
    <div className="composer-area" data-poc={poc ? (editor ? "goal" : "chat") : undefined} {...surface}>
      <div className="column">
        {above}
        {!home && transcript && actions.queue && actions.resumeQueuedMessages && <QueuedInputs key={draftKey} queue={actions.queue} threadId={transcript.threadId} scope={draftKey} resume={actions.resumeQueuedMessages} rewrite={actions.reuseInput} />}
        {livePlan && livePlan.length > 0 && <PlanStrip steps={livePlan} />}
        {!connected && <p className="muted">{t("conversation.offline")}</p>}
        {!editor && blocker && actions.openGoal && (draft.trim() || attachments.length > 0 || rejected) ? <div className="composer-blocked" data-testid="blocked-send">
          <span role="status"><strong title={blocker.goal}>{blocker.goal}</strong> · {blockedSendLabel(blocker)}</span>
          <button type="button" className="button" disabled={sending} onClick={() => {
            actions.openGoal?.(blocker);
          }}>{t("conversation.openTask")}</button>
        </div> : !editor && checkingBlock && <p role="status">{t("conversation.notSentGoal")}</p>}
        {!editor && rejected && !blocker && !checkingBlock && <p role="status">{t("conversation.notSentDraft")}</p>}
        {error && <p className="error">{error}</p>}
        {target && <AttachmentReceipts scope={draftKey} target={target} />}
        {memoryOnly && <p role="alert">{t("conversation.onlyThisWindow")}</p>}
        {compaction && <CompactionStatus key={compaction.threadId} {...compaction} />}
        {editor && fileCards}
        {editor && <div data-agent-deny style={{ display: "contents" }}>{editor}</div>}
        {editor && inProgress && !writerElsewhere && <button type="button" className="button" disabled={!connected || sending}
          onClick={() => void run(actions.interrupt)} data-testid="composer-interrupt">{t("conversation.stopTurn")}</button>}
        {!editor && <div className="composer">
          {dropping && <p className="composer-drop" data-testid="composer-drop">{!takesPaths ? t("conversation.dropImages") : t("conversation.dropFiles")}</p>}
          {nextTurn && <div data-agent-deny style={{ display: "contents" }}><NextTurnNotice key={nextTurn.threadId} {...nextTurn} /></div>}
          {fileCards}
          {visibleSlash && (
            <ul ref={slashList} id="composer-slash-commands" className="mention-list slash-command-list" role="listbox" aria-label={t("conversation.appCommands")} data-testid="slash-command-list">
              {visibleSlash.commands.map((spec, index) => (
                <li key={spec.id} id={`slash-command-${spec.id}`} role="option" aria-selected={index === visibleSlash.cursor}>
                  <button type="button" className={index === visibleSlash.cursor ? "selected" : undefined}
                    onMouseDown={(event) => event.preventDefault()} onClick={() => chooseSlash(spec.id)}>
                    <code>/{spec.id}</code> {spec.title}
                  </button>
                </li>
              ))}
            </ul>
          )}
          {mention && (
            <ul className="mention-list" role="listbox" aria-label={t("conversation.mentionFile")} data-testid="mention-list">
              {mention.files.map((path, index) => (
                <li key={path} role="option" aria-selected={index === mention.cursor}>
                  <button type="button" className={index === mention.cursor ? "selected" : undefined}
                    onMouseDown={(event) => event.preventDefault()} onClick={() => chooseMention(path)}>{path}</button>
                </li>
              ))}
            </ul>
          )}
          {attachments.length > 0 && (
            <ul className="attachments" data-testid="attachments">
              {attachments.map((image) => (
                <li key={image.id} className="attachment">
                  <img src={image.url} alt={image.name} />
                  <button type="button" className="icon-button" title={t("conversation.removeNamed", { name: image.name })} aria-label={t("conversation.removeNamed", { name: image.name })}
                    onClick={() => {
                      setError(null);
                      const putBack = putBackLater(attachments, image, (item) => item.id);
                      changeImages(legacyKey, (current) => current.filter((item) => item.id !== image.id));
                      toast(t("conversation.imageRemoved"), () => changeImages(legacyKey, putBack));
                    }} data-testid="attachment-remove">
                    <Icon name="close" size={12} />
                  </button>
                </li>
              ))}
            </ul>
          )}
          {!home && viewing && (
            <div className="composer-viewing">
              <button type="button" className={viewingOn ? "chip-button selected" : "chip-button"} aria-pressed={viewingOn}
                title={`${viewingOn ? t("conversation.leaveOutPlace") : t("conversation.attachPlace")}: ${JSON.stringify(viewing)}`} onClick={() => setViewingOn((on) => !on)}
                disabled={disabled} data-testid="viewing-chip">
                {t("conversation.viewing", { place: viewingLabel(viewing) })}
              </button>
            </div>
          )}
          <textarea
            ref={input}
            className={expanded ? "expanded" : undefined}
            value={draft}
            rows={1}
            {...ime.props}
            onCompositionStart={() => { ime.props.onCompositionStart(); prediction?.invalidate(); }}
            onChange={(event) => {
              prediction?.invalidate();
              if (!home) actions.onWrite?.();
              setDraft(event.target.value);
              if (isAgentFilling()) {
                // 모델이 넣은 글의 `@` 는 파일 찾기 요청을 보내지 않는다 (plan 36 §5.3 조건 1). 지금 언급을 기억해 두어
                // 뒤따르는 onSelect 도 찾지 않는다. 사용자가 그 글을 고치면 보통처럼 찾는다.
                closeMention();
                mentionAt.current = activeMention(event.target.value, event.target.selectionStart);
              } else {
                inserted.typed(event.target.value, (event.nativeEvent as InputEvent).inputType?.startsWith("history") ?? false);
                updateMention(event.target.value, event.target.selectionStart);
              }
              updateSlash(event.target.value, event.target.selectionStart, event.target.selectionEnd);
            }}
            onSelect={(event) => {
              const { value, selectionStart, selectionEnd } = event.currentTarget;
              if (!sameMention(activeMention(value, selectionStart), mentionAt.current)) updateMention(value, selectionStart);
              if (slashCommandQuery(value, selectionStart, selectionEnd) !== slashAt.current) updateSlash(value, selectionStart, selectionEnd);
            }}
            onKeyDown={onKeyDown}
            onFocus={(event) => {
              const { value, selectionStart, selectionEnd } = event.currentTarget;
              // 단순 포커스 이탈은 후보를 복원한다. Escape로 닫은 같은 초안은 그대로 둔다.
              if (dismissedSlash.current !== value) updateSlash(value, selectionStart, selectionEnd);
            }}
            onBlur={() => { ime.props.onBlur(); closeSlash(); }}
            aria-controls={visibleSlash ? "composer-slash-commands" : undefined}
            aria-activedescendant={visibleSlash ? `slash-command-${visibleSlash.commands[visibleSlash.cursor]!.id}` : undefined}
            onPaste={(event) => {
              const files = pastedFiles([...event.clipboardData.files], event.clipboardData.getData("text/plain"));
              if (files.length === 0) return;
              event.preventDefault();
              attachFiles(files);
            }}
            placeholder={writerElsewhere ? t("conversation.writerElsewhere") : sendReserves ? t("conversation.writeForLater") : steerBlocked ? t("conversation.afterTurn") : inProgress && waitingFor === "approval" ? t("conversation.answerApproval") : inProgress && waitingFor ? t("conversation.answerQuestion") : inProgress ? t("conversation.writeSteer") : promptText ?? (poc ? t("conversation.messageChatgpt") : t("conversation.whatToDo"))}
            aria-label={t("conversation.messageBox")}
            disabled={locked || (home && sending)}
            data-testid="composer-input"
            {...(home ? {} : { "data-agent-field": "message" })}
          />
          {(overflowing || expanded) && <div className="composer-bar" data-agent-deny>
            <span className="muted">{t("conversation.draftSize", { lines: draft.split("\n").length, characters: draft.length.toLocaleString(locale()) })}</span>
            <button type="button" className="subtle-button" aria-expanded={expanded} data-testid="composer-expand" onClick={() => {
              setExpanded(!expanded);
              input.current?.focus();
            }}>{expanded ? t("conversation.smaller") : t("conversation.larger")}</button>
          </div>}
          {promptText && <div className="composer-bar" data-agent-deny>
            <button type="button" className="subtle-button" aria-label={t("conversation.acceptSuggestion")} data-testid="next-prompt-accept" onClick={acceptPrompt}>{t("conversation.useSuggestion")}</button>
            <span className="muted" aria-live="polite">{promptText}</span>
            <button type="button" className="subtle-button" aria-label={t("conversation.closeSuggestion")} onClick={() => prediction?.invalidate()}>{t("common.close")}</button>
          </div>}
          {!home && <AgentFillMark name="composer/message" />}
          <div className="composer-bar">
            {(home || remoteDraftKey) && <div data-agent-deny style={{ display: "contents" }}><AddImageButton images={attachFiles} disabled={sending || !connected || locked} /></div>}
            {target && actions.manifestRequest && <div data-agent-deny style={{ display: "contents" }}>
              <ComposerAddMenu key={draftKey} disabled={!connected || locked} items={{
                images: attachFiles,
                fileRange: (done) => <FileRangeForm target={target} request={actions.manifestRequest!} turnId={transcript?.turns.at(-1)?.id ?? null} disabled={readOnly} done={done} />,
                documents: !inProgress && actions.proposeTurnContext ? <TurnContextReview threadId={target.threadId} revision={revision}
                  attachedPaths={(files ?? []).filter(item => item.included && targetKey(item.origin) === draftKey).map(item => item.filePath)}
                  disabled={disabled || hasReservation}
                  canSend={Boolean(draft.trim() || attachments.length || files?.some(item => item.included))}
                  propose={actions.proposeTurnContext} send={send} /> : null,
              }} />
            </div>}
            {nextTurn && <div data-agent-deny style={{ display: "contents" }}><NextTurnChips key={nextTurn.threadId} {...nextTurn} policy={actions.policySettings !== false} onOpen={home ? undefined : actions.onWrite} /></div>}
            {mode && <div data-agent-deny style={{ display: "contents" }}>{mode}</div>}
            {!home && waitingFor && <button type="button" className="subtle-button" data-agent-deny
              onClick={() => input.current?.closest(".composer-area")?.querySelector<HTMLElement>(waitingFor === "approval" ? "[data-approval-decisions], .approval-card .approval-form button"
                // 질문의 글에 든 링크와 복사 단추가 아니라 답하는 자리로 간다.
                : ".question-card .approval-form :is(a.approval-url, input:checked, textarea, select, input:not([type=radio]), button):not(.markdown *)")?.focus()}>
              {waitingFor === "approval" ? t("conversation.toApproval") : t("conversation.toQuestion")}
            </button>}
            {canReserve && !sendReserves &&
              <button type="button" className="subtle-button" title={reserveProblem ?? t("conversation.queueHint", { key: sendKey === "enter" ? MOD_KEY : `${MOD_KEY}⇧` })} disabled={disabled || !!reserveProblem || (!draft.trim() && !attachments.length && !files?.some(item => item.included))} onClick={reserve} data-testid="composer-queue">
                {inProgress ? t("conversation.sendLater") : t("conversation.addToQueue")}
              </button>}
            <div className="bar-end">
              {compaction ? <div data-agent-deny style={{ display: "contents" }}><ContextButton key={compaction.threadId} {...compaction} percent={percent} ring={percent === null ? null : <ContextRing percent={percent} />} /></div>
                : percent !== null && <ContextRing percent={percent} />}
              {inProgress && (
                <button type="button" className={stopArmed ? "round-button stop armed" : "round-button stop"} title={t("conversation.stopHint")} aria-label={t("conversation.stop")} onClick={() => void run(actions.interrupt)} disabled={!connected || sending} data-testid="composer-interrupt">
                  <span className="stop-square" />{stopArmed ? <span role="status">{t("conversation.escAgain")}</span> : poc && t("conversation.stop")}
                </button>
              )}
              <button type="button" className={sendArmed ? "round-button send agent-armed" : "round-button send"} title={sendTitle} aria-label={sendTitle} onClick={() => sendReserves ? reserve() : send()} disabled={(sendReserves ? blocked : disabled) || hasReservation || (draft.trim().length === 0 && attachments.length === 0 && !files?.some(item => item.included))} data-testid="composer-send"
                {...(home ? {} : { "data-agent-action": "send", "data-agent-class": "commit" })}>
                {sending ? t("conversation.working") : sendTitle}<Icon name="arrowUp" />
              </button>
              {!home && <AgentArmedMark name="composer/send" />}
              {!home && after?.({ text: draft, attached: attachments.length > 0 || !!files?.some(item => item.included),
                hold: () => holdDraft(draftKey, clearDraft) })}
            </div>
          </div>
        </div>}
      </div>
    </div>
  );
}
