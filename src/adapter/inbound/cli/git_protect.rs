use crate::application::port::inbound::git_operator_port::GitProtectionChange;
use crate::domain::git_protection::GitLeasePreview;
use anyhow::{Context, Result, bail, ensure};
use std::ffi::OsString;
use std::io::{IsTerminal, Write};
mod approval;

/// 확인 창은 글에 맞춰 커지고 스크롤이 없다. 커밋을 많이 쓰면 입력 칸이 화면 밖으로 나간다.
const SHOWN_COMMITS: usize = 5;
/// `GitLeasePreview::lost` 는 커밋을 이만큼까지만 담는다.
const LISTED_COMMITS: usize = 100;

pub(crate) const USAGE: &str = "akra git protect <list|review|add PATTERN|remove PATTERN> [--remote NAME] | akra git force-push <REMOTE> <BRANCH>";
pub(crate) fn run(args: &[OsString], stdout: &mut impl Write, desktop: bool) -> Result<i32> {
    let args = args
        .iter()
        .map(|a| a.to_str().context("invalid argument encoding"))
        .collect::<Result<Vec<_>>>()?;
    let cwd = std::env::current_dir()?;
    let cwd = cwd.to_str().context("non-unicode workspace")?;
    ensure!(![crate::application::port::planning_task_tool_contract::PLANNING_TOOL_PARENT_THREAD_ID_ENV,crate::application::port::planning_task_tool_contract::PLANNING_TOOL_PARENT_TURN_ID_ENV,"CODEX_THREAD_ID"].iter().any(|k|std::env::var_os(k).is_some()),"Git protection cannot be changed by an agent turn");
    let interactive =
        desktop || (std::io::stdin().is_terminal() && std::io::stderr().is_terminal());
    let git = crate::composition::production::build_git_operator();
    match args.as_slice() {
        ["protect", rest @ ..] => {
            let (rest, remote) = match rest {
                [a @ .., "--remote", remote] => (a, *remote),
                _ => (rest, "origin"),
            };
            let (verb, rule) = match rest {
                [v @ ("list" | "review")] => (*v, None),
                [v @ ("add" | "remove"), r] => (*v, Some(*r)),
                _ => bail!(USAGE),
            };
            ensure!(
                interactive || verb == "list",
                "policy changes require an interactive operator"
            );
            let dest = git.destination(cwd, remote)?;
            let shown = serde_json::to_string_pretty(&dest)?;
            if verb != "list" {
                let expected = rule.unwrap_or(remote);
                approval::confirm(
                    &format!("Git 보호 목록: {verb} {}", rule.unwrap_or("")),
                    &shown,
                    expected,
                )?;
                let change = match (verb, rule) {
                    ("review", None) => GitProtectionChange::Review,
                    ("add", Some(rule)) => GitProtectionChange::Add(rule.to_owned()),
                    ("remove", Some(rule)) => GitProtectionChange::Remove(rule.to_owned()),
                    _ => unreachable!(),
                };
                git.edit(cwd, &dest, change)?;
                writeln!(stdout, "보호 설정을 저장했습니다.")?;
            } else {
                writeln!(stdout, "{shown}")?;
            }
        }
        ["group-preview", branch] => {
            let p = git.plan(cwd, "origin", branch)?;
            writeln!(
                stdout,
                "{}",
                serde_json::json!({"url":p.destination.url,"branch":p.branch,"sha":p.remote_sha})
            )?;
        }
        ["group-publish", _] | ["force-push", _, _] => {
            ensure!(
                interactive,
                "a reviewed lease push requires an interactive operator"
            );
            let plan = match args.as_slice() {
                ["group-publish", id] => git.group_publication(cwd, id)?,
                ["force-push", remote, branch] => git.plan(cwd, remote, branch)?,
                _ => unreachable!(),
            };
            let (target, lost) = force_push_text(&plan);
            approval::confirm(&target, &lost, &plan.branch)?;
            git.execute(cwd, &plan)?;
            writeln!(stdout, "완료")?;
        }
        _ => bail!(USAGE),
    }
    Ok(0)
}

/// 강제 push 의 확인 창에 보일 대상과 원격에서 빠지는 커밋이다.
fn force_push_text(plan: &GitLeasePreview) -> (String, String) {
    let target = format!(
        "강제 push: {}\n목적지: {}\n검토한 원격 SHA: {}\n로컬 SHA: {}",
        plan.destination.url, plan.branch, plan.remote_sha, plan.local_sha
    );
    let mut lost = "원격에서 빠지는 커밋:".to_owned();
    for commit in plan.lost.lines().take(SHOWN_COMMITS) {
        lost.push('\n');
        lost.extend(commit.chars().filter(|c| !c.is_control()).take(80));
    }
    let count = plan.lost.lines().count();
    if count > SHOWN_COMMITS {
        let more = if count < LISTED_COMMITS {
            ""
        } else {
            " 이상"
        };
        lost.push_str(&format!("\n외 {}개{more}", count - SHOWN_COMMITS));
    }
    (target, lost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::git_protection::{GitProtectedDestination, ProtectedBranchPolicy};

    #[test]
    fn a_force_push_prompt_shows_the_phrase_before_a_short_list_of_commits() {
        let plan = |commits: usize| GitLeasePreview {
            destination: GitProtectedDestination {
                remote: "origin".into(),
                url: "https://example.invalid/repo.git".into(),
                automatic: Vec::new(),
                policy: ProtectedBranchPolicy::default(),
            },
            branch: "feature/topic".into(),
            local_branch: "refs/heads/feature/topic".into(),
            local_sha: "a".repeat(40),
            remote_sha: "b".repeat(40),
            lost: format!("{}\n", "c".repeat(140)).repeat(commits),
        };
        let prompt = |commits| {
            let plan = plan(commits);
            let (target, lost) = force_push_text(&plan);
            approval::prompt(&target, &lost, &plan.branch)
        };

        let long = prompt(20);
        let phrase = long.find("입력하십시오: feature/topic\n").unwrap();
        assert!(phrase < long.find("ccc").unwrap(), "{long}");
        assert!(long.lines().count() <= 12, "{long}");
        assert_eq!(long.matches(&"c".repeat(80)).count(), 5, "{long}");
        assert!(!long.contains(&"c".repeat(81)), "{long}");
        assert!(long.ends_with("외 15개"), "{long}");
        assert!(prompt(100).ends_with("외 95개 이상"));
        assert!(!prompt(5).contains("외 "));
    }
}
