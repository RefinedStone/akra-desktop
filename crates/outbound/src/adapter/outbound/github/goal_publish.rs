//! Optional, explicitly confirmed publication of a goal. Never updates remote issue text.
//! A durable claim precedes every mutation. Lost replies lead only to re-observation.
use std::path::Path;

use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::GithubIssueCreateAdapter;
use super::issue_snapshot::{ensure_node_id, run_gh_api};
use super::resource_version::GithubIssueTarget;
use crate::application::port::outbound::issue_create_port::{IssueCreatePort, IssueCreateRequest};
use crate::domain::goal::PublicationSelection;
use crate::domain::issue_creation::{IssueCreationApproval, IssueRepositoryReference};
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_secret_spans::secret_spans;
use crate::domain::issue_work::{
    IssueFieldHash, IssueProjectScope, IssueProvider, IssueSharedCopy,
};
use crate::private_sqlite::{self, DatabaseFiles, Synchronous};

const FILES: DatabaseFiles = DatabaseFiles::new(
    "goal-publish.sqlite3",
    "goal-publish.sqlite3-journal",
    "goal-publish.sqlite3-wal",
    "goal-publish.sqlite3-shm",
);
type Task = (String, String, Vec<String>);

fn publish(directory: &Path, plan: &Plan, confirmed: bool) -> Result<Value> {
    let mut db = private_sqlite::open_or_create_strict(directory, FILES, Synchronous::Full)?;
    let (sql, guard) = db.parts();
    guard.verify_identity()?;
    let remote = Github {
        directory,
        create: GithubIssueCreateAdapter::new(directory.to_owned()),
    };
    let result = plan.sync(sql, &remote, confirmed)?;
    guard.verify_identity()?;
    Ok(result)
}

trait Remote {
    fn api(&self, path: &str, post: Option<(&str, u64)>) -> Result<Value>;
    fn create(&self, request: IssueCreateRequest) -> Result<(u64, String)>;
}

struct Github<'a> {
    directory: &'a Path,
    create: GithubIssueCreateAdapter,
}

impl Remote for Github<'_> {
    fn api(&self, path: &str, post: Option<(&str, u64)>) -> Result<Value> {
        let mut args = vec![path.to_owned()];
        if let Some((field, id)) = post {
            args.extend([
                "--method".into(),
                "POST".into(),
                "-F".into(),
                format!("{field}={id}"),
            ]);
        }
        let data = run_gh_api(self.directory, &args).map_err(|_| {
            anyhow::anyhow!("GitHub 요청 결과를 확인하지 못했습니다. 같은 계획을 다시 조회하세요.")
        })?;
        serde_json::from_slice(&data).context("GitHub 응답 형식을 확인하세요.")
    }

    fn create(&self, request: IssueCreateRequest) -> Result<(u64, String)> {
        let response = self.create.create_issue(request)?;
        Ok((
            response.created.locator.number,
            response.created.issue.issue_id,
        ))
    }
}

fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn title(text: &str) -> Result<String> {
    let text = text.lines().next().unwrap_or_default().trim();
    ensure!(
        !text.is_empty()
            && secret_spans(IssueTextField::Title, text).is_empty()
            && !text.chars().any(|c| c.is_control()
                || "/\\@<>".contains(c)
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            && !text.to_ascii_lowercase().contains("akra-chat:")
            && !text.to_ascii_lowercase().contains("bindingtoken"),
        "공개할 제목에서 경로·인증 정보·멘션을 제거한 뒤 다시 검토하세요."
    );
    // GitHub 은 제목 끝의 공백을 지운다. 남기면 게시한 이슈를 우리 것으로 알아보지 못한다.
    let title: String = text.chars().take(120).collect();
    Ok(title.trim_end().to_owned())
}

struct Plan {
    key: String,
    revision: u64,
    plan_version: Option<u64>,
    legacy_compatible: bool,
    repo: String,
    titles: Vec<String>,
    issue_keys: Vec<String>,
    task_ids: Vec<Option<String>>,
    ranks: Vec<usize>,
    reuse: Vec<Option<u64>>,
    depends: Vec<Vec<usize>>,
}

impl Plan {
    fn new(
        id: &str,
        revision: u64,
        repo: &str,
        goal: &str,
        tasks: &[Task],
        selection: Option<&PublicationSelection>,
    ) -> Result<Self> {
        GithubIssueTarget::parse(&format!("{repo}#1"))?;
        ensure!(
            !id.is_empty() && !tasks.is_empty() && tasks.len() <= 100,
            "발행 가능한 작업은 1~100개입니다."
        );
        let mut titles = vec![format!("[Epic] {}", title(goal)?)];
        let mut depends = vec![vec![]];
        let mut issue_keys = vec!["epic".to_owned()];
        let mut task_ids = vec![None];
        let mut ranks = vec![0];
        let mut reuse = vec![selection.and_then(|selection| selection.epic_issue)];
        let mut indices = std::collections::HashMap::new();
        let mut chosen = std::collections::HashMap::new();
        let mut reused_numbers = std::collections::HashSet::new();
        if let Some(epic) = reuse[0] {
            ensure!(epic > 0, "기존 Epic 번호를 확인하세요.");
            reused_numbers.insert(epic);
        }
        if let Some(selection) = selection {
            ensure!(
                selection.tasks.len() <= tasks.len(),
                "승인한 계획의 작업만 선택하세요."
            );
            for task in &selection.tasks {
                ensure!(
                    chosen
                        .insert(task.task_id.as_str(), task.issue_number)
                        .is_none(),
                    "같은 작업을 중복 선택했습니다."
                );
                if let Some(number) = task.issue_number {
                    ensure!(
                        number > 0 && reused_numbers.insert(number),
                        "기존 이슈 번호를 확인하세요. 각 이슈를 한 번만 선택할 수 있습니다."
                    );
                }
            }
        }
        for (offset, (task_id, name, previous)) in tasks.iter().enumerate() {
            let existing = match chosen.remove(task_id.as_str()) {
                Some(value) => value,
                None if selection.is_some() => continue,
                None => None,
            };
            let index = titles.len();
            let mut refs = vec![];
            for dependency in previous {
                let referenced = *indices
                    .get(dependency)
                    .context("발행할 작업의 선행 단계도 선택하세요.")?;
                ensure!(!refs.contains(&referenced), "선행 작업이 중복됩니다.");
                refs.push(referenced);
            }
            ensure!(
                !task_id.is_empty() && indices.insert(task_id.clone(), index).is_none(),
                "작업 ID를 확인하세요."
            );
            let rank = offset + 1;
            titles.push(format!("[{rank}] {}", title(name)?));
            depends.push(refs);
            issue_keys.push(format!("task-{}", hash(task_id)));
            task_ids.push(Some(task_id.clone()));
            ranks.push(rank);
            reuse.push(existing);
        }
        ensure!(chosen.is_empty(), "승인한 계획에 없는 작업입니다.");
        let legacy_compatible = titles.len() == tasks.len() + 1 && reused_numbers.is_empty();
        Ok(Self {
            key: hash(id),
            revision,
            plan_version: None,
            legacy_compatible,
            repo: repo.to_owned(),
            titles,
            issue_keys,
            task_ids,
            ranks,
            reuse,
            depends,
        })
    }

    fn sync(&self, db: &Connection, remote: &dyn Remote, confirmed: bool) -> Result<Value> {
        db.execute_batch("CREATE TABLE IF NOT EXISTS previews(goal TEXT PRIMARY KEY, view TEXT NOT NULL, frozen TEXT);
           CREATE TABLE IF NOT EXISTS intents(goal TEXT NOT NULL, op TEXT NOT NULL, nonce TEXT NOT NULL, number INTEGER, node TEXT, PRIMARY KEY(goal,op));")?;
        let target = Target::read(remote, &self.repo)?;
        let reused = self
            .reuse
            .iter()
            .map(|number| {
                number
                    .map(|number| ExistingIssue::read(remote, &self.repo, number))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let preview = self.preview(&target, &reused);
        let (shown, preview_text) = self.shown(&target, &reused);
        let legacy_stable = hash(&serde_json::to_string(&(
            &target.repo_id,
            &target.actor_id,
            &self.issue_keys,
            &preview,
        ))?);
        let stable = if let Some(version) = self.plan_version {
            let snapshots: Vec<_> = reused
                .iter()
                .map(|issue| issue.as_ref().map(|issue| &issue.fingerprint))
                .collect();
            hash(&serde_json::to_string(&(
                &legacy_stable,
                version,
                snapshots,
            ))?)
        } else {
            legacy_stable.clone()
        };
        // A full selection with no reused issues renders the exact prior publication.
        let compatible_frozen = self.legacy_compatible.then_some(legacy_stable);
        let view = hash(&format!("{stable}:{}", self.revision));
        if !confirmed {
            let changed = db.execute(
                "INSERT INTO previews(goal,view) VALUES(?1,?2)
                ON CONFLICT(goal) DO UPDATE SET view=excluded.view
                WHERE frozen IS NULL OR frozen=?3 OR frozen=?4",
                params![self.key, view, stable, compatible_frozen],
            )?;
            ensure!(
                changed == 1,
                "이미 게시를 시작한 대상이나 계획이 달라졌습니다. 기존 이슈를 확인하세요."
            );
            return Ok(json!({
                "preview": shown, "previewText": preview_text, "urls": [], "links": self.recorded_links(db)?,
                "repository": self.repo, "planVersion": self.plan_version,
            }));
        }
        let updated = db.execute(
            "UPDATE previews SET frozen=COALESCE(frozen,?3)
            WHERE goal=?1 AND view=?2 AND (frozen IS NULL OR frozen=?3 OR frozen=?4)",
            params![self.key, view, stable, compatible_frozen],
        )?;
        ensure!(
            updated == 1,
            "계정·저장소·계획 또는 기존 이슈가 달라졌습니다. 다시 미리보세요."
        );
        let publish = Publication {
            db,
            remote,
            plan: self,
            target,
            reused,
        };
        let mut issues = vec![];
        for index in 0..self.titles.len() {
            let issue = publish.issue(index)?;
            if index > 0 {
                publish.link(&issues[0], &issue, "sub_issues", "sub_issue_id")?;
                for prior in &self.depends[index] {
                    publish.link(
                        &issue,
                        &issues[*prior],
                        "dependencies/blocked_by",
                        "issue_id",
                    )?;
                }
            }
            issues.push(issue);
        }
        let urls = issues
            .iter()
            .map(|issue| format!("https://github.com/{}/issues/{}", self.repo, issue.number))
            .collect::<Vec<_>>();
        Ok(json!({
            "preview": shown, "previewText": preview_text, "urls": urls, "links": self.recorded_links(db)?,
            "repository": self.repo, "planVersion": self.plan_version,
        }))
    }

    fn recorded_links(&self, db: &Connection) -> Result<Vec<Value>> {
        let mut query =
            db.prepare("SELECT number FROM intents WHERE goal=? AND op=? AND number IS NOT NULL")?;
        let mut links = vec![];
        for (index, op) in self.issue_keys.iter().enumerate() {
            let mut rows = query.query(params![self.key, op])?;
            if let Some(row) = rows.next()? {
                let number: u64 = row.get(0)?;
                links.push(json!({
                    "taskId": self.task_ids[index], "number": number,
                    "url": format!("https://github.com/{}/issues/{number}", self.repo),
                }));
            }
        }
        Ok(links)
    }

    fn description(&self, index: usize) -> String {
        if index == 0 {
            return format!("Akra 실행 계획 · 하위 작업 {}개", self.titles.len() - 1);
        }
        let refs = self.depends[index]
            .iter()
            .map(|n| self.ranks[*n].to_string())
            .collect::<Vec<_>>();
        let prior = if refs.is_empty() {
            "없음".to_string()
        } else {
            refs.join(", ")
        };
        format!(
            "Akra 실행 계획 · 작업 {}\n\n선행 작업 순번 · {prior}",
            self.ranks[index]
        )
    }

    /// 화면에 보이는 미리보기이다. 안내는 영어와 값으로 보내고, 게시할 글은 게시하는 그대로 보낸다.
    fn shown(&self, target: &Target, reused: &[Option<ExistingIssue>]) -> (String, Value) {
        let head = format!("{} · {} · {}", target.actor, self.repo, target.visibility);
        let mut english = format!(
            "{head}\nAkra creates the issues and links them as parent, sub-issue, and prerequisite. The body has a random identifier that prevents duplicates."
        );
        let mut issues = vec![];
        for (index, title) in self.titles.iter().enumerate() {
            let kept = reused[index].as_ref();
            let body = (kept.is_none() || index > 0).then(|| self.description(index));
            english.push_str(&format!("\n\n{title}"));
            if let Some(kept) = kept {
                english.push_str(&format!(
                    "\nExisting #{} · {} · Body not changed",
                    kept.number, kept.title
                ));
            }
            if let Some(body) = &body {
                english.push_str(&format!("\n{body}"));
            }
            issues.push(json!({
                "title": title, "body": body,
                "kept": kept.map(|kept| json!({"number": kept.number, "title": kept.title})),
            }));
        }
        (english, json!({"head": head, "issues": issues}))
    }

    /// 확인한 내용의 해시에 들어가는 글이다. 이미 게시를 시작한 목표에는 이 글의 해시가 저장되어 있으므로,
    /// 한 글자도 바꾸지 않는다. 화면에는 `shown` 을 보낸다.
    fn preview(&self, target: &Target, reused: &[Option<ExistingIssue>]) -> String {
        let mut preview = format!(
            "{} · {} · {}\n이슈와 상하위·선행 관계를 등록합니다. 본문에 중복 방지용 임의 식별자가 포함됩니다.",
            target.actor, self.repo, target.visibility
        );
        for (index, title) in self.titles.iter().enumerate() {
            if let Some(existing) = &reused[index] {
                preview.push_str(&format!(
                    "\n\n{title}\n기존 #{} · {} · 본문 유지",
                    existing.number, existing.title
                ));
                if index > 0 {
                    preview.push_str(&format!("\n{}", self.description(index)));
                }
                continue;
            }
            preview.push_str(&format!("\n\n{title}\n{}", self.description(index)));
        }
        preview
    }
}

#[derive(PartialEq)]
struct Target {
    repo_id: String,
    actor_id: u64,
    actor: String,
    visibility: String,
}
impl Target {
    fn read(remote: &dyn Remote, repo: &str) -> Result<Self> {
        let user = remote.api("user", None)?;
        let repository = remote.api(&format!("repos/{repo}"), None)?;
        ensure!(
            repository["full_name"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(repo))
                && repository["archived"] == false
                && repository["has_issues"] == true
                && ["push", "triage", "admin"]
                    .iter()
                    .any(|k| repository["permissions"][*k] == true),
            "저장소와 이슈 관리 권한을 확인하세요."
        );
        let actor = user["login"]
            .as_str()
            .context("GitHub 계정을 확인하세요.")?;
        let repo_id = repository["node_id"]
            .as_str()
            .context("GitHub 저장소 ID를 확인하세요.")?;
        ensure_node_id(actor)?;
        ensure_node_id(repo_id)?;
        Ok(Self {
            repo_id: repo_id.to_owned(),
            actor_id: user["id"].as_u64().context("계정 ID가 없습니다.")?,
            actor: actor.to_owned(),
            visibility: repository["visibility"]
                .as_str()
                .context("저장소 공개 범위를 확인하세요.")?
                .to_owned(),
        })
    }
}

struct Publication<'a> {
    db: &'a Connection,
    remote: &'a dyn Remote,
    plan: &'a Plan,
    target: Target,
    reused: Vec<Option<ExistingIssue>>,
}

struct Issue {
    number: u64,
    id: u64,
}

#[derive(PartialEq, Eq)]
struct ExistingIssue {
    number: u64,
    id: u64,
    node: String,
    title: String,
    fingerprint: String,
}

impl ExistingIssue {
    fn read(remote: &dyn Remote, repo: &str, number: u64) -> Result<Self> {
        let actual = remote.api(&format!("repos/{repo}/issues/{number}"), None)?;
        let url = format!("https://github.com/{repo}/issues/{number}");
        ensure!(
            actual.get("pull_request").is_none()
                && actual["state"] == "open"
                && actual["number"] == number
                && actual["html_url"]
                    .as_str()
                    .is_some_and(|value| value.eq_ignore_ascii_case(&url)),
            "대상 저장소에서 열려 있는 이슈를 선택하세요."
        );
        let node = actual["node_id"]
            .as_str()
            .context("기존 이슈 식별자가 없습니다.")?;
        ensure_node_id(node)?;
        let id = actual["id"].as_u64().context("기존 이슈 ID가 없습니다.")?;
        let title = actual["title"]
            .as_str()
            .context("기존 이슈 제목을 확인하세요.")?;
        let fingerprint = hash(&serde_json::to_string(&(node, id, title, &actual["body"]))?);
        Ok(Self {
            number,
            id,
            node: node.to_owned(),
            title: title.to_owned(),
            fingerprint,
        })
    }
}

impl Publication<'_> {
    // Each autocommitted unique row fences all processes, including after a crash before POST.
    fn reserve(&self, op: &str) -> Result<bool> {
        ensure!(
            Target::read(self.remote, &self.plan.repo)? == self.target,
            "GitHub 계정·저장소 또는 권한이 변경되었습니다."
        );
        Ok(self.db.execute(
            "INSERT OR IGNORE INTO intents(goal,op,nonce) VALUES(?1,?2,?3)",
            params![
                self.plan.key,
                op,
                format!("{:032x}", rand::random::<u128>())
            ],
        )? == 1)
    }

    fn issue(&self, index: usize) -> Result<Issue> {
        let op = self.plan.issue_keys[index].as_str();
        if let Some(existing) = &self.reused[index] {
            ensure!(
                ExistingIssue::read(self.remote, &self.plan.repo, existing.number)? == *existing,
                "기존 이슈가 변경되었습니다. 게시를 멈췄습니다."
            );
            self.reserve(op)?;
            self.remember(op, existing.number, &existing.node)?;
            return Ok(Issue {
                number: existing.number,
                id: existing.id,
            });
        }
        let fresh = self.reserve(op)?;
        let (nonce, mut number, mut node): (String, Option<u64>, Option<String>) =
            self.db.query_row(
                "SELECT nonce,number,node FROM intents WHERE goal=? AND op=?",
                params![self.plan.key, op],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
        let copy = IssueSharedCopy {
            title: self.plan.titles[index].clone(),
            body: format!(
                "{}\n\n<!-- akra-goal-{nonce} -->",
                self.plan.description(index)
            ),
        };
        if fresh {
            let repo = IssueRepositoryReference {
                provider: IssueProvider::GitHub,
                server_id: "github.com".into(),
                repository_id: self.target.repo_id.clone(),
                project_scope: IssueProjectScope {
                    workspace_dir: self.plan.key.clone(),
                },
            };
            let approval = IssueCreationApproval {
                repository: repo.clone(),
                intent_id: nonce.clone(),
                shared_copy_hash: IssueFieldHash::of_fields(&copy.title, &copy.body),
                policy_version: "akra-goal-reviewed-titles-v1".into(),
                template_version: None,
            };
            let (created, identity) = self
                .remote
                .create(IssueCreateRequest {
                    repository: repo,
                    intent_id: nonce,
                    approval,
                    shared_copy: copy.clone(),
                })
                .context(
                    "게시 응답이 불확실합니다. 같은 목표를 다시 확인하면 기존 이슈를 조회합니다.",
                )?;
            self.remember(op, created, &identity)?;
            number = Some(created);
            node = Some(identity);
        }
        let repo = &self.plan.repo;
        let number = match number {
            Some(n) => n,
            None => {
                // A title or an empty search cannot authorize a second create. Recover only
                // from a unique author-bound random marker AND the unchanged approved copy.
                let rows = self.remote.api(
                    &format!(
                        "repos/{repo}/issues?state=all&creator={}&per_page=100",
                        self.target.actor
                    ),
                    None,
                )?;
                let matches = rows
                    .as_array()
                    .context("이슈 목록을 확인하세요.")?
                    .iter()
                    .filter(|v| self.matches(v, &copy))
                    .collect::<Vec<_>>();
                ensure!(
                    matches.len() == 1,
                    "이슈 생성 결과가 불확실합니다. 최근 100건을 확인했으며 추가 게시를 보류합니다."
                );
                node = matches[0]["node_id"].as_str().map(str::to_owned);
                matches[0]["number"]
                    .as_u64()
                    .context("기존 이슈의 번호를 확인하세요.")?
            }
        };
        let node = node.context("이슈 식별자가 없습니다.")?;
        ensure_node_id(&node)?;
        let actual = self
            .remote
            .api(&format!("repos/{repo}/issues/{number}"), None)?;
        let url = format!("https://github.com/{repo}/issues/{number}");
        ensure!(
            self.matches(&actual, &copy)
                && actual["number"] == number
                && actual["node_id"] == node
                && actual["html_url"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&url)),
            "기존 GitHub 이슈의 내용·상태·소유자가 변경되었습니다. 자동 게시를 멈췄습니다."
        );
        self.remember(op, number, &node)?;
        Ok(Issue {
            number,
            id: actual["id"]
                .as_u64()
                .context("GitHub 이슈 ID를 확인하세요.")?,
        })
    }

    fn remember(&self, op: &str, number: u64, node: &str) -> Result<()> {
        ensure!(self.db.execute("UPDATE intents SET number=?3,node=?4 WHERE goal=?1 AND op=?2 AND (number IS NULL OR (number=?3 AND node=?4))",
            params![self.plan.key,op,number,node])?==1,"이슈 식별자 충돌입니다.");
        Ok(())
    }

    fn matches(&self, value: &Value, copy: &IssueSharedCopy) -> bool {
        value.get("pull_request").is_none()
            && value["state"] == "open"
            && value["user"]["id"] == self.target.actor_id
            && value["title"] == copy.title
            && value["body"]
                .as_str()
                .is_some_and(|s| s.replace("\r\n", "\n") == copy.body)
    }

    fn link(&self, parent: &Issue, child: &Issue, kind: &str, field: &str) -> Result<()> {
        let endpoint = format!("repos/{}/issues/{}/{kind}", self.plan.repo, parent.number);
        let op = format!("{}-{kind}-{}", parent.id, child.id);
        let connected = || -> Result<bool> {
            let list = self.remote.api(&format!("{endpoint}?per_page=100"), None)?;
            Ok(list
                .as_array()
                .context("GitHub 이슈 연결 목록을 확인하세요.")?
                .iter()
                .any(|v| v["id"] == child.id && v["number"] == child.number))
        };
        if !connected()? {
            ensure!(
                self.reserve(&op)?,
                "기존 이슈 연결을 확인하지 못했습니다. 연결 변경 여부를 검토하세요."
            );
            self.remote.api(&endpoint, Some((field, child.id)))?;
            ensure!(
                connected()?,
                "GitHub 연결 결과가 불확실합니다. 기존 관계를 다시 조회하세요."
            );
        } else {
            // A human may have created this relationship. Remember it as observed so
            // a later explicit deletion never becomes a new automatic POST.
            self.db.execute(
                "INSERT OR IGNORE INTO intents(goal,op,nonce) VALUES(?,?,'observed')",
                params![self.plan.key, op],
            )?;
        }
        Ok(())
    }
}

pub struct GoalPublisher(pub std::path::PathBuf);
impl crate::application::port::outbound::goal_port::PublishGoalPort for GoalPublisher {
    fn publish(
        &self,
        g: &crate::domain::goal::Goal,
        repo: &str,
        confirmed: bool,
        selection: Option<&PublicationSelection>,
    ) -> Result<Value> {
        let tasks = g
            .tasks
            .iter()
            .map(|t| (t.id.clone(), t.title.clone(), t.depends_on.clone()))
            .collect::<Vec<_>>();
        let mut plan = Plan::new(&g.id, g.revision, repo, &g.goal, &tasks, selection)?;
        plan.plan_version = selection.map(|_| g.plan_version);
        publish(&self.0, &plan, confirmed)
    }
}

#[cfg(test)]
mod tests;
