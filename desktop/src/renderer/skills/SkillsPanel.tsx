// 설치된 스킬 패널이다 (#2383): 어디서 설치됐는지, 고른 채널에 업데이트가 있는지, 무엇이 바뀌는지, 적용과 롤백.
// 목록의 Codex 행은 `skills/list` 에서, Claude Code 행은 main 이 디스크에서 읽는다. 파일은 main 만 쓴다.
// 이름이나 날짜로 출처를 짐작하지 않는다: 사용자가 출처를 연결하기 전에는 "출처 연결" 단추만 있다.
import { locale, t } from "../../shared/i18n";
import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";

import type { SkillsListResponse } from "../../shared/protocol/generated/v2/SkillsListResponse";
import type {
  CodexSkillInput,
  SkillActionResult,
  SkillCheckFailureKind,
  SkillManagement,
  SkillPreview,
  SkillPreviewFile,
  SkillRow,
  SkillsBridge,
  SkillSourceInput,
  SkillTrackingPolicy,
} from "../../shared/skills";

const SkillFileDiff = lazy(() => import("./SkillFileDiff"));

const MANAGEMENT_LABEL: Record<Exclude<SkillManagement, "copy">, string> = {
  plugin: t("skills.managedPlugin"),
  system: t("skills.managedSystem"),
  admin: t("skills.managedAdmin"),
  symlink: t("skills.managedLink"),
  git: t("skills.managedGit"),
  external: t("skills.managedOutside"),
};
const SCOPE_LABEL = { user: t("skills.scopeUser"), project: t("common.project"), system: t("common.system"), admin: t("skills.scopeAdmin") } as const;
const FAILURE_LABEL: Record<SkillCheckFailureKind, string> = {
  offline: t("skills.offline"),
  rateLimited: t("skills.rateLimited"),
  moved: t("skills.moved"),
  missing: t("skills.missing"),
  noRelease: t("skills.noRelease"),
  invalid: t("skills.invalid"),
};
const CHANGE_LABEL = { add: t("skills.fileAdded"), modify: t("skills.fileModified"), delete: t("skills.fileDeleted") } as const;

function policyLabel(policy: SkillTrackingPolicy): string {
  return policy.kind === "release" ? t("skills.stableRelease") : policy.kind === "branch" ? t("skills.branchNamed", { branch: policy.branch }) : t("skills.pinnedAt", { ref: policy.ref.slice(0, 12) });
}

function shortCommit(commit: string | null): string {
  return commit ? commit.slice(0, 12) : t("common.unknown");
}

/** 상태 표시이다. 가장 최근 확인이 실패했으면 "최신"이라고 하지 않는다. */
function statusLabel(row: SkillRow): string {
  if (row.management !== "copy") return t("common.readOnly");
  const entry = row.entry;
  switch (row.state.status) {
    case "sourceUnknown":
      return t("skills.sourceUnknown");
    case "notChecked":
      return t("skills.notChecked");
    case "checkFailed":
      return FAILURE_LABEL[entry?.lastFailure?.kind ?? "invalid"];
    case "baselineUnknown":
      return t("skills.versionUnknown");
    case "pinned":
      return t("skills.pinned");
    case "latest":
      return t("skills.latest", { policy: entry ? policyLabel(entry.source.policy) : "" });
    case "updateAvailable":
      return t("skills.updateAvailable");
  }
}

function LinkForm({ row, busy, onSubmit, onCancel }: { row: SkillRow; busy: boolean; onSubmit(source: SkillSourceInput): void; onCancel(): void }) {
  const source = row.entry?.source;
  const [repository, setRepository] = useState(source?.repository ?? "");
  const [subPath, setSubPath] = useState(source?.subPath ?? "");
  const [kind, setKind] = useState<SkillTrackingPolicy["kind"]>(source?.policy.kind ?? "release");
  const [ref, setRef] = useState(source?.policy.kind === "branch" ? source.policy.branch : source?.policy.kind === "pinned" ? source.policy.ref : "");
  const policy: SkillTrackingPolicy = kind === "release" ? { kind } : kind === "branch" ? { kind, branch: ref } : { kind, ref };
  return (
    <form
      className="work-form skill-form"
      data-testid="skill-link-form"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit({ repository, subPath, policy });
      }}
    >
      <label>
        {t("skills.repositoryField")}
        <input value={repository} onChange={(event) => setRepository(event.target.value)} placeholder="owner/name" data-testid="skill-link-repository" required />
      </label>
      <label>
        {t("skills.folderField")}
        <input value={subPath} onChange={(event) => setSubPath(event.target.value)} placeholder="skills/name" data-testid="skill-link-subpath" />
      </label>
      <label>
        {t("skills.policyField")}
        <select value={kind} onChange={(event) => setKind(event.target.value as SkillTrackingPolicy["kind"])} data-testid="skill-link-policy">
          <option value="release">{t("skills.policyStable")}</option>
          <option value="branch">{t("skills.policyBranch")}</option>
          <option value="pinned">{t("skills.policyPinned")}</option>
        </select>
      </label>
      {kind !== "release" && (
        <label>
          {kind === "branch" ? t("skills.branch") : t("skills.refField")}
          <input value={ref} onChange={(event) => setRef(event.target.value)} data-testid="skill-link-ref" required />
        </label>
      )}
      <p className="muted">{t("skills.linkHint")}</p>
      <span className="work-actions skill-actions">
        <button type="submit" disabled={busy} data-testid="skill-link-submit">
          {busy ? t("skills.checking") : t("skills.link")}
        </button>
        <button type="button" onClick={onCancel}>
          {t("common.close")}
        </button>
      </span>
    </form>
  );
}

function PreviewFile({ file }: { file: SkillPreviewFile }) {
  return (
    <details className="skill-file" data-testid="skill-preview-file">
      <summary>
        <span className={`work-badge skill-change-${file.change}`}>{CHANGE_LABEL[file.change]}</span> {file.path}{" "}
        {file.behavior && (
          <span className="work-badge work-changed" title={t("skills.behaviorHint")} data-testid="skill-behavior">
            {t("skills.behavior")}
          </span>
        )}
      </summary>
      {file.oldText === null || file.newText === null ? (
        <p className="muted">{t("skills.binary")}</p>
      ) : (
        <Suspense fallback={<p className="muted">{t("skills.readingDiff")}</p>}>
          <SkillFileDiff path={file.path} oldText={file.oldText} newText={file.newText} />
        </Suspense>
      )}
    </details>
  );
}

function PreviewView({ row, preview, busy, onApply, onClose }: { row: SkillRow; preview: SkillPreview; busy: boolean; onApply(): void; onClose(): void }) {
  return (
    <div className="skill-preview" data-testid="skill-preview">
      <div className="work-meta">
        <span>
          {t("skills.source", { repository: preview.source.repository })}
          {preview.source.subPath && `/${preview.source.subPath}`}
        </span>
        <span>
          {t("skills.commitChange", { from: shortCommit(preview.currentCommit), to: shortCommit(preview.targetCommit) })}
        </span>
        <span>
          {t("skills.target", { runtime: row.identity.runtime === "codex" ? "Codex" : "Claude Code", scope: SCOPE_LABEL[row.identity.scope] })}
        </span>
      </div>
      <p className="muted">
        {t("skills.replaceHint")}
      </p>
      {preview.files.map((file) => (
        <PreviewFile key={file.path} file={file} />
      ))}
      <span className="work-actions skill-actions">
        <button type="button" onClick={onApply} disabled={busy} data-testid="skill-apply">
          {busy ? t("skills.replacing") : t("skills.replaceWith", { commit: shortCommit(preview.targetCommit) })}
        </button>
        <button type="button" onClick={onClose}>
          {t("common.close")}
        </button>
      </span>
    </div>
  );
}

type OpenView = { mode: "link" } | { mode: "preview"; preview: SkillPreview };

export function SkillsPanel({
  cwd,
  connected,
  skills,
  listCodexSkills,
  onSkillsChanged,
}: {
  /** 프로젝트 범위를 읽을 작업 폴더이다. */
  cwd: string | null;
  connected: boolean;
  skills: SkillsBridge;
  listCodexSkills(cwd: string | null, forceReload: boolean): Promise<SkillsListResponse>;
  /** `skills/changed` 알림이다: 로컬 파일이 바뀌었다는 신호이다. 원격 업데이트 신호가 아니다. */
  onSkillsChanged(listener: () => void): () => void;
}) {
  const [rows, setRows] = useState<SkillRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [codexError, setCodexError] = useState<string | null>(null);
  /** 행마다 따로 둔다: 한 스킬의 작업이 끝날 때 다른 스킬의 폼, 미리보기와 버튼을 건드리지 않는다. */
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const [open, setOpen] = useState<Record<string, OpenView | null>>({});
  const [messages, setMessages] = useState<Record<string, string>>({});
  /** 이 패널에서 파일을 바꾼 설치이다. 진행 중인 세션이 새 내용을 쓰는지는 확인할 수 없다. */
  const [replaced, setReplaced] = useState<ReadonlySet<string>>(new Set());
  const [search, setSearch] = useState("");
  const generation = useRef(0);

  const load = useCallback(
    async (forceReload: boolean) => {
      generation.current += 1;
      const current = generation.current;
      let codex: CodexSkillInput[] = [];
      let codexFailure: string | null = null;
      try {
        const response = await listCodexSkills(cwd, forceReload);
        codex = response.data.flatMap((entry) => entry.skills.map((skill) => ({ name: skill.name, description: skill.description, path: skill.path, scope: skill.scope, enabled: skill.enabled, pluginId: skill.pluginId })));
      } catch (failure) {
        codexFailure = failure instanceof Error ? failure.message : String(failure);
      }
      try {
        const listed = await skills.list({ cwd, codex });
        if (current !== generation.current) return;
        setRows(listed);
        setError(null);
        setCodexError(codexFailure);
      } catch (failure) {
        if (current === generation.current) setError(failure instanceof Error ? failure.message : String(failure));
      }
    },
    [cwd, skills, listCodexSkills],
  );

  useEffect(() => {
    void load(false);
    return onSkillsChanged(() => void load(false));
  }, [load, onSkillsChanged, connected]);

  const markBusy = (key: string, running: boolean) =>
    setBusy((keys) => {
      const next = new Set(keys);
      if (running) next.add(key);
      else next.delete(key);
      return next;
    });
  const show = (key: string, view: OpenView | null) => setOpen((all) => ({ ...all, [key]: view }));

  const act = async (row: SkillRow, action: () => Promise<SkillActionResult>, replaces = false): Promise<void> => {
    markBusy(row.key, true);
    try {
      const result = await action();
      setMessages((all) => ({ ...all, [row.key]: result.ok || result.cancelled ? "" : result.message }));
      if (result.ok) show(row.key, null);
      if (result.ok && replaces) setReplaced((keys) => new Set(keys).add(row.key));
      // 파일을 바꾼 뒤에는 Codex 가 캐시 대신 디스크를 다시 읽게 한다.
      await load(result.ok && replaces);
    } finally {
      markBusy(row.key, false);
    }
  };

  const showPreview = async (row: SkillRow): Promise<void> => {
    markBusy(row.key, true);
    try {
      const result = await skills.preview(row.identity);
      setMessages((all) => ({ ...all, [row.key]: result.ok ? "" : result.message }));
      show(row.key, result.ok ? { mode: "preview", preview: result.preview } : null);
    } finally {
      markBusy(row.key, false);
    }
  };

  const renderRow = (row: SkillRow) => {
    const entry = row.entry;
    const writable = row.management === "copy" && row.scanError === null;
    const isBusy = busy.has(row.key);
    const view = open[row.key];
    const linkButton = (
      <button type="button" className="skill-link" onClick={() => show(row.key, view?.mode === "link" ? null : { mode: "link" })} disabled={isBusy} data-testid="skill-link">
        {entry ? t("skills.changeSource") : t("skills.link")}
      </button>
    );
    return (
      <li key={row.key} className="work-item skill-row" data-testid="skill-row" data-skill={`${row.identity.runtime}:${row.identity.scope}:${row.name}`}>
        <div className="work-meta">
          <strong>{row.name}</strong>
          <span className="work-badge">{SCOPE_LABEL[row.identity.scope]}</span>
          {/* "출처 연결" 단추가 출처가 없음을 이미 말한다. */}
          {(row.management !== "copy" || row.state.status !== "sourceUnknown") && <span className={`work-badge skill-status-${row.management === "copy" ? row.state.status : "readOnly"}`} data-testid="skill-status">
            {statusLabel(row)}
          </span>}
          {row.state.localModified && (
            <span className="work-badge work-changed" data-testid="skill-modified">
              {t("skills.localModified")}
            </span>
          )}
          {row.enabled === false && <span className="work-badge">{t("skills.offInCodex")}</span>}
          {/* 이름이 같은 설치를 구별한다. 전체 경로는 설명을 펴면 보인다. */}
          <span className="muted" title={row.identity.installPath}>{row.identity.installPath.split(/[\\/]/).slice(-3, -1).join("/")}</span>
          {writable && !entry && linkButton}
        </div>
        <details className="skill-about">
          <summary>{row.description || t("skills.noDescription")}</summary>
          <div className="muted skill-path">{row.identity.installPath}</div>
        </details>
        {row.management !== "copy" && <div className="muted">{MANAGEMENT_LABEL[row.management]}</div>}
        {/* 설치한 스킬은 그대로 쓸 수 있다. 오류가 아니다. */}
        {row.scanError && <div className="muted">{t("skills.scanError", { reason: row.scanError })}</div>}
        {entry && (
          <div className="muted" data-testid="skill-source">
            {entry.source.repository}
            {entry.source.subPath && `/${entry.source.subPath}`}
            {` · ${policyLabel(entry.source.policy)} · `}
            {t("skills.installedCommit", { commit: shortCommit(entry.installedCommit) })}
            {entry.installedCommit && entry.installedManifestHash === row.localHash && ` ${t("skills.bundleMatches")}`}
          </div>
        )}
        {entry?.lastSuccess && (
          <div className="muted">
            {entry.lastFailure ? t("skills.lastSuccess") : t("skills.checkedAt")} {new Date(entry.lastSuccess.at).toLocaleString(locale())} · {entry.lastSuccess.ref} → {shortCommit(entry.lastSuccess.commit)}
          </div>
        )}
        {entry?.lastFailure && (
          <div className="error" data-testid="skill-failure">
            {t("skills.failureNote", { time: new Date(entry.lastFailure.at).toLocaleString(locale()), reason: entry.lastFailure.message })}
          </div>
        )}
        {row.state.status === "baselineUnknown" && <div className="muted">{t("skills.baselineUnknown")}</div>}
        {replaced.has(row.key) && (
          <div className="muted" data-testid="skill-reload-note">
            {t("skills.replaced")}
          </div>
        )}
        {messages[row.key] && (
          <div className="error" data-testid="skill-message">
            {messages[row.key]}
          </div>
        )}
        {writable && (entry || row.hasSnapshot) && (
          <span className="work-actions skill-actions">
            {entry && linkButton}
            {entry && (
              <button type="button" onClick={() => void act(row, () => skills.check(row.identity))} disabled={isBusy} data-testid="skill-check">
                {isBusy ? t("skills.checking") : t("skills.checkNow")}
              </button>
            )}
            {row.state.canReplace && (
              <button type="button" onClick={() => void showPreview(row)} disabled={isBusy} data-testid="skill-preview-open">
                {t("skills.preview")}
              </button>
            )}
            {row.hasSnapshot && row.localHash && (
              <button type="button" onClick={() => void act(row, () => skills.rollback(row.identity, row.localHash ?? ""), true)} disabled={isBusy} data-testid="skill-rollback">
                {t("skills.rollback")}
              </button>
            )}
          </span>
        )}
        {view?.mode === "link" && <LinkForm row={row} busy={isBusy} onSubmit={(source) => void act(row, () => skills.link(row.identity, source))} onCancel={() => show(row.key, null)} />}
        {view?.mode === "preview" && (
          <PreviewView
            row={row}
            preview={view.preview}
            busy={isBusy}
            onApply={() => {
              const { targetCommit, targetHash, localHash } = view.preview;
              void act(row, () => skills.apply(row.identity, { commit: targetCommit, targetHash, localHash }), true);
            }}
            onClose={() => show(row.key, null)}
          />
        )}
      </li>
    );
  };

  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  // 폼이나 미리보기를 편 줄은 찾는 말과 달라도 남긴다: 쓰던 글을 버리지 않는다.
  const shown = (rows ?? []).filter((row) => open[row.key] || words.every((word) => `${row.name} ${row.description} ${row.identity.installPath}`.toLowerCase().includes(word)));
  const sections = [
    { title: "Codex", note: t("skills.codexNote"), rows: shown.filter((row) => row.identity.runtime === "codex") },
    { title: "Claude Code", note: t("skills.diskNote"), rows: shown.filter((row) => row.identity.runtime === "claude") },
  ].filter((section) => words.length === 0 || section.rows.length > 0);
  return (
    <aside className="work-panel" data-testid="skills-panel">
      <div className="work-header">
        <strong>{t("skills.title")}</strong>
        <span className="muted">{t("skills.subtitle")}</span>
        <span className="work-actions">
          <button type="button" onClick={() => void load(true)} data-testid="skills-refresh">
            {t("common.refresh")}
          </button>
        </span>
      </div>
      {error && (
        <div className="error work-section" data-testid="skills-error">
          {error}
        </div>
      )}
      {codexError && (
        <p className="muted work-section" data-testid="skills-codex-error">
          {t("skills.codexUnreadable", { reason: codexError })}
        </p>
      )}
      {rows !== null && rows.length > 0 && (
        <div className="work-section">
          <input type="search" className="skill-search" placeholder={t("skills.findPlaceholder")} aria-label={t("skills.find")} value={search} data-testid="skills-search"
            onChange={(event) => setSearch(event.target.value)} onKeyDown={(event) => {
              if (event.key !== "Escape" || !search || event.nativeEvent.isComposing) return;
              event.preventDefault();
              event.stopPropagation();
              setSearch("");
            }} />
        </div>
      )}
      <div className="work-scroll">
        {words.length > 0 && shown.length === 0 && <p className="muted work-section" data-testid="skills-none">{t("skills.noMatch")}</p>}
        {rows === null && !error && <p className="muted work-section">{t("common.loading")}</p>}
        {rows !== null &&
          sections.map((section) => (
            <section key={section.title} className="work-section" data-testid="skills-section">
              <h3>
                {section.title} ({section.rows.length}) · {section.note}
              </h3>
              <ul>{section.rows.map(renderRow)}</ul>
            </section>
          ))}
      </div>
    </aside>
  );
}
