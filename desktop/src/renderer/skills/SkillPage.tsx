// 스킬 하나의 쪽이다 (plan 63): 하는 일, 설치된 자리와 버전, `SKILL.md` 의 본문. 목록을 덮는다.
import { lazy, type ReactNode, Suspense, useEffect, useRef, useState } from "react";

import { locale, t } from "../../shared/i18n";
import type { SkillActionResult, SkillCheckFailureKind, SkillManagement, SkillPreview, SkillPreviewFile, SkillReadResult, SkillRow, SkillsBridge, SkillSourceInput, SkillTrackingPolicy } from "../../shared/skills";
import { Markdown } from "../conversation/Markdown";
import { useReturnFocus } from "../design/useReturnFocus";
import { contentDiffers, type SkillGroup, usableInstall } from "./skillGroups";

const SkillFileDiff = lazy(() => import("./SkillFileDiff"));

export const RUNTIME_LABEL = { codex: "Codex", claude: "Claude Code" } as const;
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
      <div className="git-buttons">
        <button type="submit" className="primary" disabled={busy} data-testid="skill-link-submit">
          {busy ? t("skills.checking") : t("skills.link")}
        </button>
        <button type="button" onClick={onCancel}>
          {t("common.close")}
        </button>
      </div>
    </form>
  );
}

function PreviewFile({ file, open }: { file: SkillPreviewFile; open: boolean }) {
  return (
    <details className="skill-file" data-testid="skill-preview-file" open={open}>
      <summary>
        <span className="work-badge">{CHANGE_LABEL[file.change]}</span> {file.path}{" "}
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

/** 원본에서 바뀐 것과 바꾸는 단추이다. 단추는 긴 차이에 밀리지 않게 위에 있다. 첫 파일은 펴 둔다. */
function PreviewView({ row, preview, busy, onApply, onClose }: { row: SkillRow; preview: SkillPreview; busy: boolean; onApply(): void; onClose(): void }) {
  return (
    <div className="skill-preview" data-testid="skill-preview">
      <div className="muted">
        {t("skills.commitChange", { from: shortCommit(preview.currentCommit), to: shortCommit(preview.targetCommit) })}
      </div>
      {row.state.localModified && <p className="work-changed">{t("skills.localLost")}</p>}
      <div className="git-buttons">
        <button type="button" className="primary" onClick={onApply} disabled={busy} data-testid="skill-apply">
          {busy ? t("skills.replacing") : t("skills.replaceWith", { commit: shortCommit(preview.targetCommit) })}
        </button>
        <button type="button" onClick={onClose}>
          {t("common.close")}
        </button>
      </div>
      {preview.files.map((file, index) => (
        <PreviewFile key={file.path} file={file} open={index === 0} />
      ))}
      <p className="muted">{t("skills.replaceHint")}</p>
    </div>
  );
}

/** 목록이 가진 작업의 상태이다. 쪽을 닫아도 돌던 작업은 이어진다. */
export interface SkillWork {
  skills: SkillsBridge;
  /** 행마다 따로 둔다: 한 스킬의 작업이 끝날 때 다른 스킬의 단추를 건드리지 않는다. */
  busy: ReadonlySet<string>;
  messages: Record<string, string>;
  /** 이 패널에서 파일을 바꾼 설치이다. 진행 중인 세션이 새 내용을 쓰는지는 확인할 수 없다. */
  replaced: ReadonlySet<string>;
  /** 끝났으면 `true` 이다. `replaces` 이면 Codex 가 디스크를 다시 읽는다. */
  act(row: SkillRow, action: () => Promise<SkillActionResult>, replaces?: boolean): Promise<boolean>;
  preview(row: SkillRow): Promise<SkillPreview | null>;
}

/** 설치 하나의 자리, 버전, 할 수 있는 일이다. */
function Install({ row, work }: { row: SkillRow; work: SkillWork }) {
  const [view, setView] = useState<"link" | SkillPreview | null>(null);
  const { entry, state } = row;
  const { skills } = work;
  const writable = row.management === "copy" && row.scanError === null;
  const busy = work.busy.has(row.key);
  const preview = view === "link" ? null : view;
  const close = (done: boolean) => { if (done) setView(null); };
  return (
    <li data-testid="skill-install" data-skill={`${row.identity.runtime}:${row.identity.scope}:${row.name}`}>
      <div className="work-meta">
        <strong>{RUNTIME_LABEL[row.identity.runtime]}</strong>
        <span className="work-badge">{SCOPE_LABEL[row.identity.scope]}</span>
        <span className={`work-badge skill-status-${row.management === "copy" ? state.status : "readOnly"}`} data-testid="skill-status">
          {statusLabel(row)}
        </span>
        {state.localModified && <span className="work-badge work-changed" data-testid="skill-modified">{t("skills.localModified")}</span>}
        {row.enabled === false && <span className="work-badge">{t("skills.offInCodex")}</span>}
      </div>
      <div className="muted skill-path">{row.identity.installPath}</div>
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
      {state.status === "baselineUnknown" && <div className="muted">{t("skills.baselineUnknown")}</div>}
      {work.replaced.has(row.key) && <div className="muted" role="status" data-testid="skill-reload-note">{t("skills.replaced")}</div>}
      {work.messages[row.key] && <div className="error" role="alert" data-testid="skill-message">{work.messages[row.key]}</div>}
      {writable && !preview && (
        <div className="git-buttons">
          {state.canReplace && (
            <button type="button" className={state.status === "updateAvailable" ? "primary" : undefined} onClick={() => void work.preview(row).then((next) => { if (next) setView(next); })} disabled={busy} data-testid="skill-preview-open">
              {t("skills.preview")}
            </button>
          )}
          {row.hasSnapshot && row.localHash && (
            <button type="button" onClick={() => void work.act(row, () => skills.rollback(row.identity, row.localHash ?? ""), true).then(close)} disabled={busy} data-testid="skill-rollback">
              {t("skills.rollback")}
            </button>
          )}
          {entry && (
            <button type="button" onClick={() => void work.act(row, () => skills.check(row.identity)).then(close)} disabled={busy} data-testid="skill-check">
              {busy ? t("skills.checking") : t("skills.checkNow")}
            </button>
          )}
          <button type="button" onClick={() => setView(view === "link" ? null : "link")} disabled={busy} data-testid="skill-link">
            {entry ? t("skills.changeSource") : t("skills.link")}
          </button>
        </div>
      )}
      {view === "link" && <LinkForm row={row} busy={busy} onSubmit={(source) => void work.act(row, () => skills.link(row.identity, source)).then(close)} onCancel={() => setView(null)} />}
      {preview && (
        <PreviewView
          row={row}
          preview={preview}
          busy={busy}
          onApply={() => {
            const { targetCommit, targetHash, localHash } = preview;
            void work.act(row, () => skills.apply(row.identity, { commit: targetCommit, targetHash, localHash }), true).then(close);
          }}
          onClose={() => setView(null)}
        />
      )}
    </li>
  );
}

/** `SKILL.md` 의 본문과 파일 목록이다. 설치 파일이 바뀌면 다시 읽는다. */
function SkillText({ row, skills }: { row: SkillRow; skills: SkillsBridge }) {
  const [read, setRead] = useState<SkillReadResult | null>(null);
  const { identity, key, localHash } = row;
  useEffect(() => {
    let current = true;
    void skills.read(identity).catch((error: unknown) => ({ ok: false as const, message: String(error) })).then((result) => { if (current) setRead(result); });
    return () => { current = false; };
    // 목록을 다시 읽으면 `identity` 는 새 객체이다. 같은 설치는 `key` 가 같다.
  }, [skills, key, localHash]);
  if (!read) return <p className="muted">{t("common.loading")}</p>;
  if (!read.ok) return <p className="muted" data-testid="skill-unread">{t("skills.unread", { reason: read.message })}</p>;
  return (
    <>
      <div data-testid="skill-text">{read.text ? <Markdown text={read.text} images={false} internalLinks={false} /> : <p className="muted">{t("skills.noText")}</p>}</div>
      <details>
        <summary className="muted">{t(read.more ? "skills.filesMore" : "skills.files", { count: read.files.length })}</summary>
        <ul className="skill-files">{read.files.map((path) => <li key={path}>{path}</li>)}</ul>
      </details>
    </>
  );
}

export function SkillPage({ group, work, use, onBack }: { group: SkillGroup; work: SkillWork; /** 대화에 넣는 단추 또는 넣을 수 없는 까닭이다. */ use: ReactNode; onBack(): void }) {
  const { installs } = group;
  const differs = contentDiffers(installs);
  const [chosen, setChosen] = useState<string | null>(null);
  const shown = installs.find((row) => row.key === chosen) ?? usableInstall(installs) ?? installs[0]!;
  const page = useRef<HTMLElement>(null);
  useReturnFocus(true);
  useEffect(() => { page.current?.focus(); }, []);
  return (
    <section
      ref={page}
      className="skills-page"
      tabIndex={-1}
      aria-label={group.name}
      data-testid="skill-page"
      onKeyDown={(event) => {
        // 글을 쓰는 칸의 Escape 는 쪽을 닫지 않는다: 쓰던 글이 없어진다.
        if (event.key !== "Escape" || event.defaultPrevented || (event.target instanceof Element && event.target.closest("form"))) return;
        event.preventDefault();
        event.stopPropagation();
        onBack();
      }}
    >
      <div className="git-cover-head">
        <button type="button" onClick={onBack} data-testid="skill-back">{t("skills.back")}</button>
        <strong>{group.name}</strong>
      </div>
      <div className="git-cover-body">
        <div className="git-buttons">{use}</div>
        <p>{group.description || t("skills.noDescription")}</p>
        <ul className="skill-installs">{installs.map((row) => <Install key={row.key} row={row} work={work} />)}</ul>
        {differs && (
          <div className="git-buttons" data-testid="skill-differs">
            <strong className="work-changed">{t("skills.differs")}</strong>
            <div className="segmented" role="group" aria-label={t("skills.shownText")}>
              {installs.map((row) => <button key={row.key} type="button" className={row === shown ? "selected" : undefined} aria-pressed={row === shown} title={row.identity.installPath} onClick={() => setChosen(row.key)}>{RUNTIME_LABEL[row.identity.runtime]}</button>)}
            </div>
          </div>
        )}
        <SkillText key={shown.key} row={shown} skills={work.skills} />
      </div>
    </section>
  );
}
