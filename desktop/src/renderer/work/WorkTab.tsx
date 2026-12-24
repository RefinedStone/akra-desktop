import { useEffect, useMemo, useState } from "react";
import { openThreadCwd, useDesktopStore } from "../session/desktopStore";
import { handOffToNewThread, useUiStore } from "../session/uiStore";
import type { GatewayRequest } from "./notionHub";
import type { DelegationActions } from "./DelegationPanel";
import { GitHubPanel } from "./GitHubPanel";
import { GitHubProjectPanel } from "./GitHubProjectPanel";
import { type IssueDraftTarget, issueDraftTarget } from "./issueDraft";
import { IssueDraftPanel } from "./IssueDraftPanel";
import { Slot } from "../slots";
import { IssueCreationPanel } from "./IssueCreationPanel";
import { type IssueCreationTarget, issueCreationTarget } from "./issueCreation";
import { findFolderForRepository, readIssueHandoffPrompt } from "./githubProjects";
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

/** 열린 스레드의 폴더부터 사이드바의 작업 폴더까지 `origin` 이 같은 것이다. 없으면 null 이다. */
function folderForRepository(repository: string): Promise<string | null> {
  const state = useDesktopStore.getState();
  const openCwd = openThreadCwd(state);
  const folders = [...(openCwd ? [openCwd] : []), ...state.folders.map((folder) => folder.cwd)];
  return findFolderForRepository(repository, folders, (folder) => window.akra.github.repository(folder));
}

/** 새 스레드의 입력창을 채운다 (R11). 그 저장소의 폴더가 없으면 고르지 않고, 보낼 때 폴더 선택 창이 열린다. */
async function handOffToRepository(repository: string, prompt: (cwd: string | null) => Promise<string>): Promise<void> {
  const cwd = await folderForRepository(repository);
  const text = await prompt(cwd);
  useUiStore.setState({ homeCwd: cwd });
  handOffToNewThread(text);
}

export function WorkTab({ reviewJobs, request, onHandOff, onLinearHandOff }: {
  readonly reviewJobs: Pick<DelegationActions, "detail" | "cancel">;
  request: GatewayRequest;
  onHandOff(text: string): Promise<void>;
  onLinearHandOff(text: string): Promise<void>;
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
  const workFolder = useDesktopStore(openThreadCwd);
  const currentRepository = useGitHubRepository(workFolder);
  // 고치는 중인 이슈이다 (#2426). 그 글은 이 패널에만 있고 대화 입력창으로 가지 않는다.
  const [editing, setEditing] = useState<IssueDraftTarget | null>(null);
  const [creating, setCreating] = useState<IssueCreationTarget | null>(null);
  const createIssue = async (repository: string) => {
    const cwd = await folderForRepository(repository);
    const target = cwd ? issueCreationTarget(cwd, repository) : null;
    if (!target) throw new Error("이 저장소의 작업 폴더가 없습니다. 그 저장소의 폴더를 사이드바에 추가하세요.");
    setCreating(target);
  };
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
        onHandOff={(pull) => handOffToRepository(pull.repository, () => window.akra.github.reviewPrompt(pull.url))} />}
      {source === "Projects" && (
        <GitHubProjectPanel
          github={window.akra.github}
          currentRepository={currentRepository}
          onCreate={createIssue}
          onHandOff={async (item) => {
            const { url, repository, number } = item;
            if (url && repository && number !== null) await handOffToRepository(repository, (cwd) => readIssueHandoffPrompt(request, url, repository, number, cwd));
          }}
          onEdit={async (item) => {
            if (!item.repository || item.number === null) return;
            const cwd = await folderForRepository(item.repository);
            const target = cwd ? issueDraftTarget(cwd, item.repository, item.number) : null;
            if (!target) throw new Error("이 저장소의 작업 폴더가 없습니다. 그 저장소의 폴더를 사이드바에 추가하세요.");
            setEditing(target);
          }}
        />
      )}
      {source === "Jira" && <JiraPanel jira={providers.jira} onEdit={workFolder ? async issue => { const jira=await providers.jira.draftTarget(issue.key); setEditing({cwd:workFolder,jira,displayKey:issue.key}); } : undefined} onHandOff={async (issue) => onHandOff(await providers.jira.issuePrompt(issue.key))} />}
      {source === "Notion" && <NotionPanel request={request} notion={window.akra.notion} onHandOff={onHandOff} />}
      {source === "Linear" && <LinearPanel linear={providers.linear} onHandOff={async (issue) => onLinearHandOff(await providers.linear.issuePrompt(issue.id))} />}
    </div>
  );
}
