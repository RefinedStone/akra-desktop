import { useEffect, useMemo, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import { useDesktopStore } from "../session/desktopStore";
import { useShownFolder } from "../session/localConversation";
import type { GitHubPullRequest } from "../../shared/bridge";
import { samePath } from "../git/gitGraph";
import { isIsolatedSpace } from "../sidebar/threadStatus";
import { handOffToNewThread, openReview, toast, useUiStore } from "../session/uiStore";
import type { GatewayRequest } from "./notionHub";
import type { DelegationActions } from "./DelegationPanel";
import { GitHubPanel } from "./GitHubPanel";
import { GitHubProjectPanel } from "./GitHubProjectPanel";
import { type IssueDraftTarget, issueDraftTarget } from "./issueDraft";
import { IssueDraftPanel } from "./IssueDraftPanel";
import { Slot } from "../slots";
import { IssueCreationPanel } from "./IssueCreationPanel";
import { type IssueCreationTarget, issueCreationTarget } from "./issueCreation";
import { findFolderForRepository, pullRequestStart, readIssueHandoffPrompt } from "./githubProjects";
import { JiraPanel } from "./JiraPanel";
import { LinearPanel } from "./LinearPanel";
import { createProviderGateway } from "./providerGateway";
import { NotionPanel } from "./NotionPanel";

const WORK_SOURCES = ["GitHub", "Projects", "Jira", "Notion", "Linear"] as const;
type WorkSource = (typeof WORK_SOURCES)[number];

/** 폴더의 GitHub 저장소(`owner/name`)이다. 폴더가 없거나 GitHub 가 아니면 null 이다. */
function useGitHubRepository(cwd: string | null): string | null {
  const [repository, setRepository] = useState<string | null>(null);
  useEffect(() => {
    setRepository(null);
    if (!cwd) return;
    let current = true;
    window.akra.github.repository(cwd).then(
      (found) => current && setRepository(found),
      () => undefined,
    );
    return () => {
      current = false;
    };
  }, [cwd]);
  return repository;
}

const SOURCE_KEY = "akra.work.source";

/** 마지막에 본 업무이다. 패널을 닫았다 열어도 같은 업무를 보인다. */
function savedSource(): WorkSource {
  try {
    const saved = window.localStorage.getItem(SOURCE_KEY);
    return WORK_SOURCES.find((name) => name === saved) ?? "GitHub";
  } catch {
    return "GitHub";
  }
}

/** 누를 때 화면에 있던 폴더(`shown`)부터 사이드바의 작업 폴더까지 `origin` 이 같은 것이다. 없으면 null 이다. */
function folderForRepository(repository: string, shown: string | null): Promise<string | null> {
  const folders = [...(shown ? [shown] : []), ...useDesktopStore.getState().folders.map((folder) => folder.cwd)];
  return findFolderForRepository(repository, folders, (folder) => window.akra.github.repository(folder));
}

/**
 * PR 의 브랜치를 꺼내 둔 폴더에서 새 스레드를 시작한다. 그 폴더가 다른 스레드의 격리 공간이면 그 스레드의 변경 패널을 연다. 거기에 충돌, 실패한
 * 검사, 리뷰를 넘기는 단추가 있다.
 */
async function handOffPullRequest(pull: GitHubPullRequest, shown: string | null, openThread: (threadId: string) => void): Promise<void> {
  const cwd = await folderForRepository(pull.repository, shown);
  const handoff = await window.akra.github.reviewPrompt(pull.url, cwd);
  const { folder } = handoff;
  const thread = folder !== null && isIsolatedSpace(folder) && useDesktopStore.getState().folders.find((known) => samePath(known.cwd, folder))?.threads[0];
  if (thread) {
    openThread(thread.id);
    openReview();
    toast(t("work.threadOpened"));
    return;
  }
  const start = pullRequestStart(handoff, cwd);
  useUiStore.setState({ homeCwd: start.cwd });
  handOffToNewThread(start.text);
}

/** 새 스레드의 입력창을 채운다 (R11). 그 저장소의 폴더가 없으면 고르지 않고, 보낼 때 폴더 선택 창이 열린다. */
async function handOffToRepository(repository: string, shown: string | null, prompt: (cwd: string | null) => Promise<string>): Promise<void> {
  const cwd = await folderForRepository(repository, shown);
  const text = await prompt(cwd);
  useUiStore.setState({ homeCwd: cwd });
  handOffToNewThread(text);
}

export function WorkTab({ reviewJobs, request, onHandOff, onLinearHandOff, onOpenThread }: {
  readonly reviewJobs: Pick<DelegationActions, "detail" | "cancel">;
  request: GatewayRequest;
  onHandOff(text: string): Promise<void>;
  onLinearHandOff(text: string): Promise<void>;
  onOpenThread(threadId: string): void;
}) {
  const providers = useMemo(() => createProviderGateway(request, window.akra.providerCredentials, {
    onChanged: listener => window.akra.onMessage(text => {
      try {
        const message = JSON.parse(text) as { method?: unknown; params?: unknown };
        if (message.method === "akra/providerCredentials/changed") listener(message.params);
      } catch { /* not a credential notification */ }
    }),
    onConnectionChanged: listener => window.akra.onConnectionState(() => listener()),
  }), [request]);
  useEffect(() => { providers.start(); return () => providers.dispose(); }, [providers]);
  const [source, setSource] = useState(savedSource);
  const choose = (name: WorkSource) => {
    setSource(name);
    try { window.localStorage.setItem(SOURCE_KEY, name); } catch { /* 저장하지 못하면 다음에는 GitHub 부터 보인다. */ }
  };
  const workFolder = useShownFolder();
  const currentRepository = useGitHubRepository(workFolder);
  // 고치는 중인 이슈이다 (#2426). 그 글은 이 패널에만 있고 대화 입력창으로 가지 않는다.
  const [editing, setEditing] = useState<IssueDraftTarget | null>(null);
  const [creating, setCreating] = useState<IssueCreationTarget | null>(null);
  const lastPress = useRef(0);
  /** 대상을 읽은 뒤 편집기를 연다. 마지막에 누른 것만 연다: 늦게 온 앞의 답이 열린 편집기의 글을 바꾸지 않는다. */
  const openLatest = async <T,>(read: () => Promise<T>, open: (target: T) => void) => {
    const press = ++lastPress.current;
    const target = await read();
    if (press === lastPress.current) open(target);
  };
  const createIssue = (repository: string) => openLatest(async () => {
    const cwd = await folderForRepository(repository, workFolder);
    const target = cwd ? issueCreationTarget(cwd, repository) : null;
    if (!target) throw new Error(t("work.noFolderForRepository"));
    return target;
  }, setCreating);
  if (creating) return <Slot name="issue-create"><IssueCreationPanel request={request} target={creating} onClose={() => setCreating(null)} openExternal={(url) => window.akra.github.openExternal(url)} /></Slot>;
  if (editing) return <IssueDraftPanel reviewJobs={reviewJobs} request={request} target={editing} onClose={() => setEditing(null)} />;
  return (
    <div className="work-tab">
      <div className="segmented">
        {WORK_SOURCES.map((name) => (
          <button key={name} type="button" className={source === name ? "selected" : undefined} onClick={() => choose(name)} data-testid={`${name.toLowerCase()}-toggle`}>
            {name}
          </button>
        ))}
      </div>
      {source === "GitHub" && <GitHubPanel github={window.akra.github} currentRepository={currentRepository}
        onCreate={async () => { if (currentRepository) await createIssue(currentRepository); }}
        onHandOff={(pull) => handOffPullRequest(pull, workFolder, onOpenThread)}
        onReview={(pull) => handOffToRepository(pull.repository, workFolder, async () => t("work.draftReview", { url: pull.url, number: pull.number, repository: pull.repository }))} />}
      {source === "Projects" && (
        <GitHubProjectPanel
          github={window.akra.github}
          currentRepository={currentRepository}
          onCreate={createIssue}
          onHandOff={async (item) => {
            const { url, repository, number } = item;
            if (url && repository && number !== null) await handOffToRepository(repository, workFolder, (cwd) => readIssueHandoffPrompt(request, url, repository, number, cwd));
          }}
          onEdit={async (item) => {
            const { repository, number } = item;
            if (!repository || number === null) return;
            await openLatest(async () => {
              const cwd = await folderForRepository(repository, workFolder);
              const target = cwd ? issueDraftTarget(cwd, repository, number) : null;
              if (!target) throw new Error(t("work.noFolderForRepository"));
              return target;
            }, setEditing);
          }}
        />
      )}
      {source === "Jira" && <JiraPanel jira={providers.jira} onEdit={workFolder ? issue => openLatest(async () => ({ cwd: workFolder, jira: await providers.jira.draftTarget(issue.key), displayKey: issue.key }), setEditing) : undefined} onHandOff={async (issue) => onHandOff(await providers.jira.issuePrompt(issue.key))} />}
      {source === "Notion" && <NotionPanel request={request} notion={window.akra.notion} onHandOff={onHandOff} />}
      {source === "Linear" && <LinearPanel linear={providers.linear} onHandOff={async (issue) => onLinearHandOff(await providers.linear.issuePrompt(issue.id))} />}
    </div>
  );
}
