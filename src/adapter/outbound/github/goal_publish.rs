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

pub(crate) fn publish(
    directory: &Path,
    goal_id: &str,
    revision: u64,
    repository: &str,
    goal: &str,
    tasks: &[Task],
    confirmed: bool,
) -> Result<Value> {
    let mut db = private_sqlite::open_or_create_strict(directory, FILES, Synchronous::Full)?;
    let (sql, guard) = db.parts();
    guard.verify_identity()?;
    let remote = Github {
        directory,
        create: GithubIssueCreateAdapter::new(directory.to_owned()),
    };
    let plan = Plan::new(goal_id, revision, repository, goal, tasks)?;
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
    Ok(text.chars().take(120).collect())
}

struct Plan {
    key: String,
    revision: u64,
    repo: String,
    titles: Vec<String>,
    issue_keys: Vec<String>,
    depends: Vec<Vec<usize>>,
}

impl Plan {
    fn new(id: &str, revision: u64, repo: &str, goal: &str, tasks: &[Task]) -> Result<Self> {
        GithubIssueTarget::parse(&format!("{repo}#1"))?;
        ensure!(
            !id.is_empty() && !tasks.is_empty() && tasks.len() <= 100,
            "발행 가능한 작업은 1~100개입니다."
        );
        let mut titles = vec![format!("[Epic] {}", title(goal)?)];
        let mut depends = vec![vec![]];
        let mut issue_keys = vec!["epic".to_owned()];
        let mut indices = std::collections::HashMap::new();
        for (task_id, name, previous) in tasks {
            let index = titles.len();
            let mut refs = vec![];
            for dependency in previous {
                let referenced = *indices
                    .get(dependency)
                    .context("선행 작업 순서를 확인하세요.")?;
                ensure!(!refs.contains(&referenced), "선행 작업이 중복됩니다.");
                refs.push(referenced);
            }
            ensure!(
                !task_id.is_empty() && indices.insert(task_id.clone(), index).is_none(),
                "작업 ID를 확인하세요."
            );
            titles.push(format!("[{index}] {}", title(name)?));
            depends.push(refs);
            issue_keys.push(format!("task-{}", hash(task_id)));
        }
        Ok(Self {
            key: hash(id),
            revision,
            repo: repo.to_owned(),
            titles,
            issue_keys,
            depends,
        })
    }

    fn sync(&self, db: &Connection, remote: &dyn Remote, confirmed: bool) -> Result<Value> {
        db.execute_batch("CREATE TABLE IF NOT EXISTS previews(goal TEXT PRIMARY KEY, view TEXT NOT NULL, frozen TEXT);
           CREATE TABLE IF NOT EXISTS intents(goal TEXT NOT NULL, op TEXT NOT NULL, nonce TEXT NOT NULL, number INTEGER, node TEXT, PRIMARY KEY(goal,op));")?;
        let target = Target::read(remote, &self.repo)?;
        let preview = self.preview(&target);
        let stable = hash(&serde_json::to_string(&(
            &target.repo_id,
            &target.actor_id,
            &self.issue_keys,
            &preview,
        ))?);
        let view = hash(&format!("{stable}:{}", self.revision));
        if !confirmed {
            let changed = db.execute(
                "INSERT INTO previews(goal,view) VALUES(?1,?2)
                ON CONFLICT(goal) DO UPDATE SET view=excluded.view WHERE frozen IS NULL OR frozen=?3",
                params![self.key, view, stable],
            )?;
            ensure!(
                changed == 1,
                "이미 게시를 시작한 대상이나 계획이 달라졌습니다. 기존 이슈를 확인하세요."
            );
            return Ok(json!({"preview":preview,"urls":[]}));
        }
        let updated = db.execute(
            "UPDATE previews SET frozen=?3 WHERE goal=?1 AND view=?2 AND (frozen IS NULL OR frozen=?3)",
            params![self.key, view, stable],
        )?;
        ensure!(
            updated == 1,
            "현재 계정·저장소·계획으로 다시 미리보기를 확인하세요."
        );
        let publish = Publication {
            db,
            remote,
            plan: self,
            target,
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
        Ok(json!({"preview":preview,"urls":urls}))
    }

    fn description(&self, index: usize) -> String {
        if index == 0 {
            return format!("Akra 실행 계획 · 하위 작업 {}개", self.titles.len() - 1);
        }
        let refs = self.depends[index]
            .iter()
            .map(|n| n.to_string())
            .collect::<Vec<_>>();
        let prior = if refs.is_empty() {
            "없음".to_string()
        } else {
            refs.join(", ")
        };
        format!("Akra 실행 계획 · 작업 {index}\n\n선행 작업 순번 · {prior}")
    }

    fn preview(&self, target: &Target) -> String {
        let mut preview = format!(
            "{} · {} · {}\n이슈와 상하위·선행 관계를 등록합니다. 본문에 중복 방지용 임의 식별자가 포함됩니다.",
            target.actor, self.repo, target.visibility
        );
        for (index, title) in self.titles.iter().enumerate() {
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
}

struct Issue {
    number: u64,
    id: u64,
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

pub(crate) struct GoalPublisher(pub(crate) std::path::PathBuf);
impl crate::application::port::outbound::goal_port::PublishGoalPort for GoalPublisher {
    fn publish(&self, g: &crate::domain::goal::Goal, repo: &str, confirmed: bool) -> Result<Value> {
        let tasks = g
            .tasks
            .iter()
            .map(|t| (t.id.clone(), t.title.clone(), t.depends_on.clone()))
            .collect::<Vec<_>>();
        publish(&self.0, &g.id, g.revision, repo, &g.goal, &tasks, confirmed)
    }
}

#[cfg(test)]
mod tests;
