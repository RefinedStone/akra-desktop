import { useEffect, useState, useSyncExternalStore } from "react";
import { create } from "zustand";
import { t } from "../../shared/i18n";
import { Composer, type ComposerActions } from "../conversation/Composer";
import { runComposerAction } from "../conversation/composerAction";
import type { ImageAttachment } from "../conversation/imageAttachments";
import type { WorkingTree } from "../conversation/WorkingTreePanel";
import { Icon } from "../design/icons";
import { Picker } from "../design/Picker";
import { fetchFirstGraphPage, type GitGraphPage, type GitRef, shortSha } from "../git/gitGraph";
import { isFetching, RemoteFetch } from "../git/RemoteFetch";
import { useDesktopStore } from "../session/desktopStore";
import { isWorkspaceBaseCommit, UnconfirmedWorkspaceThread } from "../session/isolatedWorkspace";
import { HOME_DRAFT, openReview, toast, useUiStore } from "../session/uiStore";
import { StatusMark } from "../sidebar/Sidebar";
import { usePcThreads } from "../sidebar/pcThreads";
import { useResumeThreads } from "../sidebar/resumeThreads";
import { folderName, isIsolatedSpace, isProjectless, relativeAge } from "../sidebar/threadStatus";
import { Slot } from "../slots";
import type { GatewayRequest } from "../work/notionHub";
import { folderState } from "./folderState";
import { StartChecks } from "./StartChecks";
import { NEW_THREAD, type ThreadModelSettings } from "../session/nextTurnSettings";
import { WorkspaceRecovery } from "./WorkspaceRecovery";

const CHOOSE_FOLDER = t("views.chooseFolder");
const RECENT_COUNT = 7;
/** 폴더의 이름이 먼저 보인다. 자리가 없으면 뒤의 경로만 줄인다. */
const folderLabel = (option: string) => option === CHOOSE_FOLDER ? option
  : <><span className="picker-name">{folderName(option)}</span><span className="picker-path">{option}</span></>;

/** `wanted` 는 취소하지 않았는지, `watched` 는 준비 화면을 보고 있는지이다. 대화를 만들면 `started` 를 부른다. */
interface StartWatch { wanted(): boolean; watched(): boolean; started(): void }
type StartIsolated = (cwd: string, baseCommit: string, text: string, images: readonly ImageAttachment[],
  settings: ThreadModelSettings, watch: StartWatch) => Promise<boolean>;
type WorkspaceStart = {
  cwd: string; branch: string; text: string; imageCount: number; cancel(): void;
  error?: string; retryable?: boolean; retry?: () => void;
};
/**
 * 격리 공간을 준비하는 요청이다. 다른 화면에 가도 준비는 이어진다. 돌아오면 그사이 다른 폴더를 골랐어도 준비 화면이 보인다.
 * 새 대화의 글은 하나라서, 입력창을 보이면 같은 글을 두 번 보낼 수 있다.
 */
const useStarting = create<{ starting: WorkspaceStart | null }>(() => ({ starting: null }));
const setStarting = (starting: WorkspaceStart | null) => useStarting.setState({ starting });
const refKey = (ref: GitRef) => `${ref.kind}:${ref.name}`;
/** 브랜치가 수백 개인 저장소에서도 대개 고르는 것이 먼저 보인다. */
const isUsualBase = (ref: GitRef) => /^(?:main|master|dev|develop|trunk)$/.test(ref.kind === "remote_branch" ? ref.name.slice(ref.name.indexOf("/") + 1) : ref.name);
const BASE_GROUPS: readonly (readonly [string, (ref: GitRef) => boolean])[] = [
  [t("views.baseCommon"), isUsualBase],
  [t("views.baseLocal"), (ref) => ref.kind === "local_branch" && !isUsualBase(ref)],
  [t("views.baseRemote"), (ref) => ref.kind === "remote_branch" && !isUsualBase(ref)],
];
/** 지금 브랜치의 이름이다. 브랜치가 없으면 커밋의 짧은 이름이다. */
const headName = (graph: GitGraphPage | undefined) => graph?.refs.find((ref) => ref.head)?.name ?? (graph?.head ? shortSha(graph.head) : "HEAD");

const never = () => () => undefined;

/** 새 스레드의 기본값을 읽는다. Codex 의 설정은 폴더마다 다를 수 있다. */
function useNewThreadDefaults(settings: ComposerActions["modelSettings"], cwd: string | null): void {
  // 목록이 offline 이 아니면 접속을 시작하는 인사가 끝났다. 그 전의 요청은 거절된다.
  const online = useSyncExternalStore(settings?.subscribe ?? never, () => !!settings && settings.catalogSnapshot().phase !== "offline");
  useEffect(() => {
    if (!online) return;
    const load = () => void settings?.loadDefaults(cwd);
    load();
    // Codex 앱에서 모델이나 권한을 바꾸고 왔을 수 있다. 스레드는 바뀐 기본값으로 시작한다.
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, [settings, cwd, online]);
}

/** 지워진 폴더(병합한 워크트리 등)이다. Codex 는 없는 폴더에도 스레드를 만들고, 그 스레드의 명령은 모두 실패한다. */
function useMissingFolders(cwds: readonly string[]): ReadonlySet<string> {
  const [missing, setMissing] = useState<ReadonlySet<string>>(new Set());
  // 스레드가 끝날 때마다 바뀌는 순서로는 다시 읽지 않는다.
  const key = JSON.stringify([...cwds].sort());
  useEffect(() => {
    let current = true, running = false, again = false;
    // 하나씩 묻고, 도는 동안에는 새로 시작하지 않는다. 끊긴 네트워크의 폴더를 겹쳐 물어 main 의 파일 읽기를 막지 않는다.
    const check = async () => {
      again = running;
      if (running) return;
      running = true;
      do {
        again = false;
        for (const cwd of JSON.parse(key) as string[]) {
          const exists = await window.akra.folderExists(cwd);
          if (!current) return;
          setMissing((known) => known.has(cwd) !== exists ? known : new Set(exists ? [...known].filter((item) => item !== cwd) : [...known, cwd]));
        }
      } while (again);
      running = false;
    };
    const start = () => void check();
    start();
    // 다른 앱에서 폴더를 지우거나 되돌리고 왔을 수 있다.
    window.addEventListener("focus", start);
    return () => { current = false; window.removeEventListener("focus", start); };
  }, [key]);
  return missing;
}

export function useMissingFolder(cwd: string | null): boolean {
  const missing = useMissingFolders(cwd === null ? [] : [cwd]);
  return cwd !== null && missing.has(cwd);
}

/** 기존 폴더에서 시작하면 그 폴더의 지금 상태에서 시작한다. 누르면 변경 패널에서 먼저 정리할 수 있다. */
function FolderState({ tree }: { readonly tree: WorkingTree }) {
  const state = folderState(tree);
  if (!state) return null;
  return <button type="button" className="chip-button" title={t("views.folderChanges")} data-testid="home-folder-state" onClick={() => openReview()}>
    <Icon name="branch" size={12} /><span className="picker-name">{state.length > 0 ? state.join(" · ") : t("common.loading")}</span>
  </button>;
}

export function Home({ tree, startChat, startClaude, actions, request, onLogin, onChooseFolder, onOpenThread, onStartIsolated }: {
  /** 고른 폴더의 작업 트리이다. */
  readonly tree: WorkingTree;
  readonly startChat: (mode: "chat" | "goal") => void;
  /** 쓰던 글을 그 폴더의 새 Claude 대화로 옮긴다. Claude Code 를 켜지 않았으면 없다. */
  readonly startClaude: ((cwd: string) => Promise<void>) | undefined;
  readonly actions: ComposerActions;
  readonly request: GatewayRequest;
  readonly onLogin: () => void;
  readonly onChooseFolder: () => Promise<string | null>;
  readonly onOpenThread: (threadId: string) => void;
  readonly onStartIsolated: StartIsolated;
}) {
  const homeCwd = useUiStore((state) => state.homeCwd);
  // Git 이 아닌 폴더에는 격리 공간을 만들 수 없다. 고른 값은 다음 Git 폴더를 위해 그대로 둔다.
  const plainFolder = tree.panel.phase === "loaded" && !tree.panel.result.ok && !!tree.panel.result.outsideRepository;
  const chosenMode = useUiStore((state) => state.homeWorkspaceMode);
  const workspaceMode = plainFolder ? "existing" : chosenMode;
  const connection = useDesktopStore(state => state.connection);
  useNewThreadDefaults(actions.modelSettings, homeCwd);
  const missing = useMissingFolder(homeCwd);
  const isolated = workspaceMode === "isolated" ? homeCwd : null;
  const [baseResult, setBaseResult] = useState<{cwd: string; connection: typeof connection; graph?: GitGraphPage; error?: string} | null>(null);
  const [baseRead, setBaseRead] = useState(0);
  const baseChoice = useUiStore((state) => state.homeBase);
  const starting = useStarting((state) => state.starting);
  const navigationRevision = useUiStore((state) => state.navigationRevision);
  // 실패를 보고 떠났거나 "새 대화" 를 다시 눌렀으면 쓰던 글을 보인다.
  useEffect(() => () => { if (useStarting.getState().starting?.error) setStarting(null); }, [navigationRevision]);
  const [startingClaude, setStartingClaude] = useState(false);
  useEffect(() => {
    setBaseResult(null);
    if (!isolated || connection?.phase !== "connected") return;
    let current = true;
    void fetchFirstGraphPage(request, isolated, 1).then(
      graph => { if (current) setBaseResult({cwd: isolated, connection, graph}); },
      error => { if (current) setBaseResult({cwd: isolated, connection, error: String(error instanceof Error ? error.message : error)}); },
    );
    return () => { current = false; };
  }, [isolated, connection, request, baseRead]);
  const base = baseResult?.cwd === isolated && baseResult.connection === connection ? baseResult : null;
  const names = (base?.graph?.refs ?? []).filter(ref => (ref.kind === "local_branch" || ref.kind === "remote_branch") && isWorkspaceBaseCommit(ref.target));
  const chosen = baseChoice?.cwd === isolated ? baseChoice : null;
  const branch = chosen?.key ? names.find(ref => refKey(ref) === chosen.key) : undefined;
  const baseCommit = base?.graph?.repository ? (chosen?.key ? branch?.target : base.graph.head) : null;
  const summary = tree.branch.phase === "loaded" && tree.branch.summary.ok ? tree.branch.summary : null;
  const { folders } = usePcThreads();
  const recent = useResumeThreads().slice(0, RECENT_COUNT);
  const usedFolders = folders.map((folder) => folder.cwd).filter((cwd) => !isIsolatedSpace(cwd) && !isProjectless(cwd));
  const gone = useMissingFolders(usedFolders);
  const options = [...new Set([...(homeCwd ? [homeCwd] : []), ...usedFolders.filter((cwd) => !gone.has(cwd))])];
  const choose = (value: string) => {
    if (value !== CHOOSE_FOLDER) {
      useUiStore.setState({ homeCwd: value });
      return;
    }
    void onChooseFolder().then((cwd) => cwd && useUiStore.setState({ homeCwd: cwd }));
  };
  const openClaude = async () => {
    setStartingClaude(true);
    try {
      const cwd = homeCwd ?? await onChooseFolder();
      if (!cwd) return;
      useUiStore.setState({ homeCwd: cwd });
      await startClaude?.(cwd);
    } finally {
      setStartingClaude(false);
    }
  };
  const start: ComposerActions["startThread"] = async (text, images, acceptRetry) => {
    // 권한은 폴더의 기본값과 비교해 확인한다. 폴더가 없으면 폴더부터 고르고, 그 폴더의 기본값을 본 뒤에 보낸다.
    const policy = actions.modelSettings?.snapshot(NEW_THREAD).policyDraft;
    if (!homeCwd && policy && (policy.approvalPolicy !== null || policy.sandbox !== null)) {
      choose(CHOOSE_FOLDER);
      return false;
    }
    // 스레드를 만들기 전에 확인한다. 만든 뒤에 거절하면 빈 스레드가 남는다.
    const problem = actions.modelSettings?.validationReason(NEW_THREAD);
    if (problem) throw new Error(problem);
    // 지금 시작하면 가져오기 전의 커밋에서 시작한다.
    if (homeCwd && isFetching(homeCwd)) throw new Error(t("views.fetchingWait"));
    if (workspaceMode !== "isolated") return actions.startThread(text, images);
    if (!isolated) {
      choose(CHOOSE_FOLDER);
      return false;
    }
    if (!isWorkspaceBaseCommit(baseCommit)) throw new Error(t("views.baseUnchecked"));
    // 준비하는 동안 다른 폴더의 화면으로 가면 고른 모델과 권한이 바뀐다. 보낼 때의 것을 쓴다.
    const settings = actions.modelSettings?.snapshot(NEW_THREAD);
    if (!settings) throw new Error(t("app.checkGateway"));
    const running = useStarting.getState().starting;
    if (running && !running.error) throw new Error(t("session.spaceBusy"));
    const key = chosen?.key;
    let commit: string | undefined;
    let cancelled = false;
    const wanted = () => !cancelled;
    const watched = () => useUiStore.getState().view === "home";
    let attempt: WorkspaceStart = { cwd: isolated, branch: branch?.name ?? headName(base?.graph), text, imageCount: images.length,
      cancel() { cancelled = true; setStarting(null); } };
    // 입력창이 없어도 첫 메시지를 보낼 때까지 같은 글을 다시 보내지 못하게 한다.
    const retry = () => void runComposerAction(HOME_DRAFT, async () => { if (await run()) acceptRetry?.(); });
    const run = async () => {
      if (!wanted()) return false;
      setStarting(attempt);
      try {
        // 홈을 연 뒤에 커밋이 생겼을 수 있어 시작할 때 다시 읽는다. 다시 시도는 처음 읽은 커밋을 쓴다.
        if (!commit) {
          const graph = await fetchFirstGraphPage(request, isolated, 1);
          if (!wanted()) return false;
          const tip = key ? graph.refs.find(ref => refKey(ref) === key)?.target : graph.head;
          if (!isWorkspaceBaseCommit(tip)) throw new Error(t("views.baseMissingCommit"));
          commit = tip;
          // 홈을 연 뒤에 브랜치를 바꿨을 수 있다. 시작하는 커밋의 이름을 보인다.
          if (!key) setStarting(attempt = { ...attempt, branch: headName(graph) });
        }
        return await onStartIsolated(isolated, commit, text, images, settings, { wanted, watched, started: () => { if (wanted()) setStarting(null); } });
      } catch (error) {
        if (!wanted()) return false;
        const reason = error instanceof Error ? error.message : String(error);
        if (watched()) {
          const retryable = !(error instanceof UnconfirmedWorkspaceThread);
          setStarting({ ...attempt, error: reason, retryable, retry: retryable ? retry : undefined });
        } else {
          setStarting(null);
          toast(t("views.startFailedAway", { reason }));
        }
        return false;
      }
    };
    return run();
  };
  if (starting) return (
    <section className="conversation" aria-label={t("common.newThread")} data-testid="workspace-start">
      <div className="turn">
        <div className="user-message">{starting.text}{starting.imageCount > 0 && <span className="muted"> {t("views.imageCount", { count: starting.imageCount })}</span>}</div>
        <p role={starting.error ? "alert" : "status"}>{starting.error
          ? `${starting.retryable ? t("views.spaceFailed") : t("views.threadUnconfirmed")} ${starting.error}`
          : t("views.spacePreparing", { folder: folderName(starting.cwd), branch: starting.branch })}</p>
        <div className="offer-buttons">
          {starting.retry && <button type="button" className="button" onClick={starting.retry}>{t("common.retry")}</button>}
          <button type="button" className="button" onClick={starting.cancel}>{t("views.backToNewThread")}</button>
        </div>
      </div>
    </section>
  );
  return (
    <div className="home" data-testid="home">
      <div className="home-inner">
        <h1>{t("views.homeTitle")}</h1>
        <Slot name="home-start"><StartChecks onLogin={onLogin} onChooseFolder={() => choose(CHOOSE_FOLDER)} /></Slot>
        <div className="home-pickers">
          <Picker icon={<Icon name="folder" size={12} />} value={homeCwd ?? CHOOSE_FOLDER} options={options} onChange={choose} label={folderLabel} search={t("views.findFolder")} last={CHOOSE_FOLDER} />
          {missing && <span className="badge badge-warn" role="status" data-testid="home-folder-missing">{t("views.folderMissing")}</span>}
          <label>{t("views.place")} <select aria-label={t("views.place")} value={workspaceMode} onChange={event => useUiStore.setState({ homeWorkspaceMode: event.target.value === "isolated" ? "isolated" : "existing" })}>
            <option value="existing">{t("views.placeFolder")}</option>
            <option value="isolated" disabled={plainFolder}>{plainFolder ? t("views.spaceGitOnly") : t("common.isolatedSpace")}</option>
          </select></label>
          {plainFolder && chosenMode === "isolated" && <span className="badge" role="status" data-testid="home-space-skipped">{t("views.spaceSkipped")}</span>}
          {homeCwd && !isolated && <FolderState tree={tree} />}
          {isolated && <label>{t("views.baseBranch")} <select aria-label={t("views.baseBranch")} value={chosen?.key ?? ""} disabled={!base?.graph?.head}
            onChange={event => {
              const ref = names.find(candidate => refKey(candidate) === event.currentTarget.value);
              useUiStore.setState({ homeBase: ref ? {cwd: isolated, key: refKey(ref), name: ref.name} : null });
            }}>
            <option value="">{base?.graph?.head ? `${names.some(ref => ref.head) ? t("views.currentBranch") : t("views.currentCommit")} · ${headName(base.graph)}` : t("views.currentHead")}</option>
            {chosen && !branch && <option value={chosen.key} disabled>{t("views.refMissing", { name: chosen.name })}</option>}
            {BASE_GROUPS.map(([label, belongs]) => [label, names.filter(belongs)] as const).filter(([, refs]) => refs.length > 0).map(([label, refs]) => <optgroup key={label} label={label}>
              {refs.map(ref => <option key={refKey(ref)} value={refKey(ref)}>{ref.name}</option>)}
            </optgroup>)}
          </select></label>}
        </div>
        {isolated ? <RemoteFetch key={`fetch:${isolated}`} cwd={isolated} onFetched={() => { setBaseRead(value => value + 1); tree.refresh(); }} />
          : homeCwd && <RemoteFetch key={`receive:${homeCwd}`} cwd={homeCwd} receive={summary?.remoteBranch != null && !summary.pushesElsewhere} onFetched={() => tree.refresh()} />}
        {isolated && !base && connection?.phase === "connected" && <p role="status">{t("views.baseLoading")}</p>}
        {isolated && base && !base.graph?.head && <p role="status">
          {base.error ?? t("views.baseNone")} <button type="button" className="button" onClick={() => setBaseRead(value => value + 1)}>{t("common.refresh")}</button>
        </p>}
        <Composer key={homeCwd ?? ""} actions={{...actions, startThread: start}} home />
        <div className="chat-entry" role="group" aria-label={t("views.otherApps")}>
          {startClaude && <button type="button" className="button" disabled={startingClaude || workspaceMode === "isolated"} onClick={() => void openClaude()} data-testid="home-claude"
            title={workspaceMode === "isolated" ? t("views.spaceCodexOnly") : t("views.claudeStartHint")}><Icon name="message" size={15} />{t("common.chatWithClaude")}</button>}
          <button type="button" className="button" onClick={() => startChat("chat")}><Icon name="message" size={15} />{t("common.chatWithChatgpt")}</button>
          <button type="button" className="button" onClick={() => startChat("goal")}><Icon name="stack" size={15} />{t("common.startGoal")}</button>
        </div>
        {recent.length > 0 && <h3>{t("views.continue")}</h3>}
        <ul className="recent" data-testid="resume-threads">
          {recent.map(({ thread, mark, reason, place }) => (
            <li key={thread.id}>
              <button type="button" onClick={() => onOpenThread(thread.id)}>
                <StatusMark mark={mark} />
                <span className="recent-title">{thread.title}
                  {reason && <span className="thread-sub thread-reason" title={reason}>{reason}</span>}
                </span>
                <span className="muted">{place}</span>
                <span className="muted">{relativeAge(thread.updatedAt, Date.now())}</span>
              </button>
            </li>
          ))}
        </ul>
        {homeCwd && <WorkspaceRecovery key={`recovery:${homeCwd}`} cwd={homeCwd} request={request} onOpenThread={onOpenThread} />}
      </div>
    </div>
  );
}
