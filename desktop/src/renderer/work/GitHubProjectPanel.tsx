// GitHub Project 패널이다 (R11). Project 하나의 열린 이슈·PR 과 초안을 Status 별로 보여 주고, 저장소로 거른다.
// 기본 필터는 열린 스레드의 저장소이다. 열 때와 "새로 고침" 때만 읽고, 읽는 동안 앞의 목록을 둔다. "스레드로 넘기기" 는 이슈 내용으로 새 스레드의
// 입력창만 채운다. 보내기는 사용자가 한다.
import { type FormEvent, useState } from "react";

import type { GitHubBridge, GitHubProjectItem } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { GhLoginButton } from "./GhLoginButton";
import { filterByRepository, groupByStatus, repositoriesOf } from "./githubProjects";
import { useAction } from "./useAction";
import { useLastRead } from "./useLastRead";

const PROJECT_KEY = "akra.githubProject";

/** 저장한 Project (`owner/번호` 또는 주소)이다. 저장소를 쓸 수 없으면 null 이다. */
function loadProjectRef(): string | null {
  try {
    return window.localStorage.getItem(PROJECT_KEY);
  } catch {
    return null;
  }
}

/** 저장하지 못해도 이번 화면에서는 쓴다. 다음에 열 때 다시 묻는다. */
function saveProjectRef(project: string): void {
  try {
    window.localStorage.setItem(PROJECT_KEY, project);
  } catch {
    // 저장소를 쓸 수 없는 환경이다.
  }
}

/** "전체" 의 선택값이다. 저장소 이름(`owner/name`)에는 `*` 가 들어갈 수 없다. */
const ALL = "*";

/** 마지막으로 고른 저장소와, 고를 때 열려 있던 대화의 저장소이다. 이슈를 고치고 돌아와도 남고, 다른 저장소의 대화를 열면 쓰지 않는다. */
let lastChoice: { here: string | null; repository: string } | null = null;

const KIND_LABEL: Record<GitHubProjectItem["kind"], string> = { issue: t("work.issue"), pullRequest: "PR", draft: t("work.draft") };

function ProjectForm({ initial, onSave, onCancel }: { initial: string; onSave(project: string): void; onCancel?(): void }) {
  const [value, setValue] = useState(initial);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (value.trim()) onSave(value.trim());
  };
  return (
    <form className="work-section work-form" onSubmit={submit} data-testid="github-project-form">
      <p className="muted">{t("work.projectHint")}</p>
      <label>
        Project
        <input value={value} onChange={(event) => setValue(event.target.value)} placeholder={t("work.projectExample")} required />
      </label>
      <button type="submit">{t("work.save")}</button>
      {onCancel && (
        <button type="button" onClick={onCancel}>
          {t("common.cancel")}
        </button>
      )}
    </form>
  );
}

function ItemRow({
  item,
  github,
  onHandOff,
  onEdit,
  onOpenRestore,
}: {
  item: GitHubProjectItem;
  github: GitHubBridge;
  onHandOff(item: GitHubProjectItem): Promise<void>;
  onEdit?(item: GitHubProjectItem): Promise<void>;
  onOpenRestore?(issueUrl: string): Promise<void>;
}) {
  const { busy, error, run } = useAction();
  const act = (action: (item: GitHubProjectItem) => Promise<void>) => run(() => action(item));
  const url = item.url;
  return (
    <li className="work-item" data-testid="github-project-item">
      {url ? (
        <button type="button" className="work-link" onClick={() => github.openExternal(url)} title={url}>
          {item.title}
        </button>
      ) : (
        <span>{item.title}</span>
      )}
      <div className="work-meta">
        {item.repository && (
          <span className="muted">
            {item.repository}#{item.number}
          </span>
        )}
        <span className="work-badge">{KIND_LABEL[item.kind]}</span>
        {item.kind === "issue" && (
          <button type="button" onClick={() => void act(onHandOff)} disabled={busy} data-testid="github-project-hand-off">
            {busy ? t("common.loading") : t("work.toThread")}
          </button>
        )}
        {item.kind === "issue" && onEdit && (
          <button type="button" onClick={() => void act(onEdit)} disabled={busy} data-testid="github-project-edit">
            {t("work.edit")}
          </button>
        )}
        {item.kind === "issue" && url && onOpenRestore && (
          <button type="button" onClick={() => void run(() => onOpenRestore(url))} disabled={busy} data-testid="github-project-open-restore" title={t("work.localCopyHint")}>
            {t("work.localCopy")}
          </button>
        )}
      </div>
      {error && <div className="error">{error}</div>}
    </li>
  );
}

export function GitHubProjectPanel({
  github,
  currentRepository,
  onCreate,
  onHandOff,
  onEdit,
  onOpenRestore,
}: {
  github: GitHubBridge;
  /** 열린 스레드 폴더의 `owner/name` 이다. 모르면 null 이다. */
  currentRepository: string | null;
  onCreate?(repository: string): Promise<void>;
  onHandOff(item: GitHubProjectItem): Promise<void>;
  /** 이슈의 제목과 본문을 고치는 패널을 연다 (#2426). 열 수 없으면 오류를 던진다. */
  onEdit?(item: GitHubProjectItem): Promise<void>;
  /** 이슈의 로컬 복원본 창을 연다 (#2427). */
  onOpenRestore?(issueUrl: string): Promise<void>;
}) {
  const createAction = useAction();
  const [projectRef, setProjectRef] = useState<string | null>(loadProjectRef);
  const [editing, setEditing] = useState(false);
  const { value: loaded, failure, reading, refresh, scroll } = useLastRead(projectRef ? `project ${projectRef}` : null, () => github.project(projectRef!));
  const [choice, setChoice] = useState(lastChoice);
  // null 이면 아직 고르지 않았다. 그때는 현재 저장소(없으면 전체)를 보여 준다.
  const chosen = choice?.here === currentRepository ? choice.repository : null;
  const choose = (repository: string | null) => setChoice(lastChoice = repository === null ? null : { here: currentRepository, repository });

  const save = (project: string) => {
    saveProjectRef(project);
    setProjectRef(project);
    setEditing(false);
    choose(null);
  };

  if (!projectRef || editing) {
    return (
      <aside className="work-panel" data-testid="github-project-panel">
        <div className="work-header">
          <strong>GitHub Project</strong>
        </div>
        <ProjectForm initial={projectRef ?? ""} onSave={save} onCancel={projectRef ? () => setEditing(false) : undefined} />
      </aside>
    );
  }

  const repositories = loaded ? repositoriesOf(loaded.items) : [];
  // `origin` 의 대소문자는 GitHub 의 이름과 다를 수 있다. 선택 상자는 대소문자를 구분하므로 목록의 이름으로 바꾼다.
  const wanted = chosen ?? currentRepository ?? ALL;
  const selected = wanted === ALL ? ALL : (repositories.find((name) => name.toLowerCase() === wanted.toLowerCase()) ?? wanted);
  const repository = selected === ALL ? null : selected;
  if (repository && !repositories.includes(repository)) repositories.unshift(repository);
  const shown = loaded ? filterByRepository(loaded.items, repository) : [];

  return (
    <aside className="work-panel" data-testid="github-project-panel">
      <div className="work-header">
        <strong>{loaded?.title || "GitHub Project"}</strong>
        <span className="work-actions">
          <button type="button" onClick={refresh} disabled={reading}>
            {reading ? t("common.loading") : t("common.refresh")}
          </button>
          <button type="button" onClick={() => setEditing(true)} data-testid="github-project-change">
            {t("work.change")}
          </button>
        </span>
      </div>
      {failure !== null && (
        <div className="error work-section" data-testid="github-project-error">
          {[t("work.projectUnreadable"), loaded && t("work.lastReadBelow"), failure].filter(Boolean).join(" ")} <GhLoginButton failure={failure} onRetry={refresh} />
        </div>
      )}
      {loaded && (
        <div className="work-scroll" {...scroll}>
          <div className="work-section work-form">
            <label>
              {t("work.repository")}
              <select value={selected} onChange={(event) => choose(event.target.value)} data-testid="github-project-filter">
                <option value={ALL}>{t("work.all")}</option>
                {repositories.map((name) => (
                  <option key={name} value={name}>
                    {currentRepository && name.toLowerCase() === currentRepository.toLowerCase() ? t("work.currentRepository", { name }) : name}
                  </option>
                ))}
              </select>
            </label>
            {onCreate && <button type="button" disabled={!repository || createAction.busy}
              onClick={() => repository && void createAction.run(() => onCreate(repository))}
              data-testid="github-project-create">{t("work.newIssue")}</button>}
            {onCreate && !repository && <p className="muted">{t("work.chooseRepository")}</p>}
            {createAction.error && <div className="error">{createAction.error}</div>}
          </div>
          {shown.length === 0 && <p className="muted work-section">{t("work.noOpenItems")}</p>}
          {groupByStatus(shown).map((group) => (
            <section className="work-section" key={group.status ?? ALL} data-testid="github-project-group">
              <h3>
                {group.status ?? t("work.noStatus")} ({group.items.length})
              </h3>
              <ul>
                {group.items.map((item, index) => (
                  <ItemRow key={item.url ?? `draft-${index}`} item={item} github={github} onHandOff={onHandOff} onEdit={onEdit} onOpenRestore={onOpenRestore} />
                ))}
              </ul>
            </section>
          ))}
          {(loaded.closedCount > 0 || loaded.truncated) && (
            <p className="muted work-section">
              {loaded.closedCount > 0 ? t("work.closedHidden", { count: loaded.closedCount }) : ""}
              {loaded.truncated ? ` ${t("work.itemsPart")}` : ""}
            </p>
          )}
        </div>
      )}
    </aside>
  );
}
