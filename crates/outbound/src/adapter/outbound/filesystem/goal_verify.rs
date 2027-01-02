//! Only explicitly approved, workspace-relative predicates. Never run a model-supplied command.
use crate::adapter::outbound::git::parallel_worker_commit::changed_tree_paths;
use crate::application::port::outbound::github_pr_validation_port::{
    GithubPrValidationError, GithubPrValidationObservationRequest, GithubPrValidationSnapshot,
};
use crate::application::port::outbound::goal_port::{GoalVerifierPort, VerifyGoalAttempt};
use crate::application::port::task_evidence_projection::TaskEvidencePlanningSnapshot;
use crate::domain::goal::{
    CriterionSource, CriterionVerification, Evidence, FilePredicate, GoalCriterion,
    GoalVerificationSource, Room, Task, VerificationEvidence,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

mod linked;
use linked::{GithubChecks, HostReader, RECHECK_MS};

const MAX_ARTIFACT_BYTES: usize = 1_048_576;

pub struct WorkspaceVerifier {
    read_host: Arc<HostReader>,
    github: GithubChecks,
}

impl WorkspaceVerifier {
    pub fn new(
        read_host: impl Fn(&str, &str) -> anyhow::Result<TaskEvidencePlanningSnapshot>
        + Send
        + Sync
        + 'static,
        read_ci: impl Fn(
            &Path,
            &GithubPrValidationObservationRequest,
        ) -> Result<GithubPrValidationSnapshot, GithubPrValidationError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            read_host: Arc::new(read_host),
            github: GithubChecks::new(Arc::new(read_ci)),
        }
    }
}

impl GoalVerifierPort for WorkspaceVerifier {
    fn verify(
        &self,
        room: &Room,
        task: &Task,
        attempt: VerifyGoalAttempt<'_>,
        _report: &str,
    ) -> VerificationEvidence {
        let root = local_root(room);
        let with_github = task
            .criteria()
            .any(|c| matches!(c, GoalCriterion::CiCheck(Some(_))));
        let git = std::cell::OnceCell::new();
        let source_matches = |source: &GoalVerificationSource| {
            attempt.expected_source.is_none_or(|expected| {
                linked::matches_source(&expected.tree, &source.tree)
                    && expected
                        .github_repository
                        .as_ref()
                        .is_none_or(|previous| source.github_repository.as_ref() == Some(previous))
            })
        };
        let host_snapshot = std::cell::OnceCell::new();
        let mut failures = Vec::new();
        let mut pending = false;
        let mut review = task.acceptance_criteria.is_empty();
        let mut criteria: Vec<_> = task
            .acceptance_criteria
            .iter()
            .enumerate()
            .map(|(index, criterion)| {
                let parsed = GoalCriterion::parse(criterion);
                let source = parsed.policy().source;
                let result = match parsed {
                    GoalCriterion::ChangesOnly(Some(_)) => attempt.changes.clone(),
                    GoalCriterion::File(Some(file)) => root.map_or(Evidence::NeedsReview, |root| {
                        check_file(root, criterion, file)
                    }),
                    GoalCriterion::HostCheck(Some((task_id, criterion_id))) => {
                        match (root, attempt.send_started_at) {
                            (Some(_), Some(started_at)) => {
                                match git
                                    .get_or_init(|| linked::current_source(&room.cwd, with_github))
                                {
                                    Ok(source) if source_matches(source) => match host_snapshot
                                        .get_or_init(|| {
                                            (self.read_host)(&room.cwd, &room.thread_id)
                                        }) {
                                        Ok(snapshot) => linked::host_check(
                                            snapshot,
                                            &source.tree,
                                            task_id,
                                            criterion_id,
                                            started_at,
                                            criterion,
                                        ),
                                        Err(_) => Evidence::Pending,
                                    },
                                    Ok(_) => Evidence::NeedsReview,
                                    Err(unreadable) => unreadable.clone(),
                                }
                            }
                            _ => Evidence::NeedsReview,
                        }
                    }
                    GoalCriterion::CiCheck(Some((number, name))) if root.is_some() => {
                        match git.get_or_init(|| linked::current_source(&room.cwd, with_github)) {
                            Ok(source) if source_matches(source) => self
                                .github
                                .check(room, source, &attempt, number, name, criterion),
                            Ok(_) => Evidence::NeedsReview,
                            Err(unreadable) => unreadable.clone(),
                        }
                    }
                    GoalCriterion::UserReview if attempt.accept_user_review => Evidence::Pass,
                    GoalCriterion::File(None)
                    | GoalCriterion::ChangesOnly(None)
                    | GoalCriterion::HostCheck(None)
                    | GoalCriterion::CiCheck(_)
                    | GoalCriterion::PrMerge(_)
                    | GoalCriterion::PrReview(_)
                    | GoalCriterion::UserReview => Evidence::NeedsReview,
                };
                let status = (&result).into();
                match result {
                    Evidence::Pass => (),
                    Evidence::Fail(criterion) => failures.push(criterion),
                    Evidence::Pending => pending = true,
                    Evidence::NeedsReview => review = true,
                }
                CriterionVerification {
                    index,
                    source,
                    status,
                }
            })
            .collect();
        let mut source = git.into_inner().and_then(Result::ok);
        let changed = source
            .as_ref()
            .is_some_and(|source| !source_matches(source));
        if !changed
            && !pending
            && source.as_ref().is_some_and(|bound| {
                linked::current_source(&room.cwd, with_github).as_ref() != Ok(bound)
            })
        {
            for criterion in &mut criteria {
                if matches!(
                    criterion.source,
                    CriterionSource::HostVerification | CriterionSource::GithubCheck
                ) {
                    criterion.status = crate::domain::goal::CriterionStatus::Pending;
                }
            }
            pending = true;
            source = None;
        }
        let result = if changed {
            source = None;
            Evidence::NeedsReview
        } else if pending {
            Evidence::Pending
        } else if !failures.is_empty() {
            Evidence::Fail(failures.join("\n"))
        } else if review {
            Evidence::NeedsReview
        } else {
            Evidence::Pass
        };
        VerificationEvidence {
            result,
            criteria,
            source: source.or_else(|| attempt.expected_source.cloned()),
            next_check_at: (pending && !changed).then(|| attempt.now.saturating_add(RECHECK_MS)),
        }
    }

    fn same_verification_source(&self, room: &Room, source: &GoalVerificationSource) -> bool {
        local_root(room).is_some()
            && linked::current_source(&room.cwd, source.github_repository.is_some()).as_ref()
                == Ok(source)
    }

    fn workspace_tree(&self, room: &Room) -> Result<String, Evidence> {
        local_root(room).ok_or(Evidence::NeedsReview)?;
        Ok(linked::workspace_source(&room.cwd)?.tree_sha)
    }

    fn changed_paths(&self, room: &Room, from: &str, to: &str) -> Result<Vec<String>, Evidence> {
        local_root(room).ok_or(Evidence::NeedsReview)?;
        linked::evidence(changed_tree_paths(&room.cwd, from, to))
    }

    fn artifact_digest(&self, room: &Room, task: &Task) -> Option<String> {
        artifact_digest(local_root(room)?, &task.acceptance_criteria)
    }

    fn artifact_criteria_pass(&self, room: &Room, task: &Task) -> bool {
        local_root(room).is_some_and(|root| file_criteria_pass(root, &task.acceptance_criteria))
    }
}

fn local_root(room: &Room) -> Option<&Path> {
    let root = Path::new(&room.cwd);
    (!room.remote && root.is_absolute() && root.join(".git").exists()).then_some(root)
}

fn artifact_digest(root: &Path, criteria: &[String]) -> Option<String> {
    let mut paths = BTreeSet::new();
    for text in criteria {
        if let GoalCriterion::File(file) = GoalCriterion::parse(text) {
            paths.insert(file?.path);
        }
    }
    if paths.is_empty() {
        return None;
    }
    let mut digest = Sha256::new();
    for path in paths {
        digest.update((path.len() as u64).to_le_bytes());
        digest.update(path.as_bytes());
        match artifact_path(root, path).ok()? {
            Some(file) => {
                let file = fs::File::open(file).ok()?;
                let mut bytes = Vec::new();
                file.take((MAX_ARTIFACT_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)
                    .ok()?;
                if bytes.len() > MAX_ARTIFACT_BYTES {
                    return None;
                }
                digest.update([1]);
                digest.update(Sha256::digest(bytes));
            }
            None => digest.update([0]),
        }
    }
    Some(format!("{:x}", digest.finalize()))
}

fn file_criteria_pass(root: &Path, criteria: &[String]) -> bool {
    criteria
        .iter()
        .all(|text| match GoalCriterion::parse(text) {
            GoalCriterion::File(Some(file)) => check_file(root, text, file) == Evidence::Pass,
            GoalCriterion::File(None) => false,
            _ => true,
        })
}

fn artifact_path(root: &Path, rel: &str) -> Result<Option<PathBuf>, Evidence> {
    if rel.is_empty() || rel.contains(['\\', ':']) {
        return Err(Evidence::NeedsReview);
    }
    let mut target = root.to_path_buf();
    // Validate the complete relative path before allowing a missing prefix.
    for component in Path::new(rel).components() {
        let Component::Normal(name) = component else {
            return Err(Evidence::NeedsReview);
        };
        if name.to_string_lossy().starts_with('.') {
            return Err(Evidence::NeedsReview);
        }
    }
    for component in Path::new(rel).components() {
        target.push(component.as_os_str());
        match target.symlink_metadata() {
            Ok(m) if m.file_type().is_symlink() => return Err(Evidence::NeedsReview),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Evidence::Pending),
            _ => (),
        }
    }
    Ok(target.is_file().then_some(target))
}

#[cfg(test)]
fn check(root: &Path, criterion: &str) -> Evidence {
    match GoalCriterion::parse(criterion) {
        GoalCriterion::File(Some(file)) => check_file(root, criterion, file),
        _ => Evidence::NeedsReview,
    }
}

fn check_file(root: &Path, criterion: &str, file: FilePredicate<'_>) -> Evidence {
    let FilePredicate { path: rel, needle } = file;
    let target = match artifact_path(root, rel) {
        Ok(Some(path)) => path,
        Ok(None) => return Evidence::Fail(criterion.to_owned()),
        Err(error) => return error,
    };
    if let Some(needle) = needle {
        let Ok(file) = fs::File::open(target) else {
            return Evidence::Pending;
        };
        let mut text = String::new();
        if file
            .take((MAX_ARTIFACT_BYTES + 1) as u64)
            .read_to_string(&mut text)
            .is_err()
            || text.len() > MAX_ARTIFACT_BYTES
        {
            return Evidence::NeedsReview;
        }
        if !text.contains(needle) {
            return Evidence::Fail(criterion.to_owned());
        }
    }
    Evidence::Pass
}

#[test]
fn a_worktree_that_git_state_blocks_asks_the_user_instead_of_waiting() {
    let repository = crate::test_utils::platform_safe_temp_dir()
        .join(format!("goal-head-{:x}", rand::random::<u128>()));
    fs::create_dir(&repository).unwrap();
    let git = |args: &[&str]| {
        let output = crate::test_utils::git_command()
            .arg("-C")
            .arg(&repository)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["commit", "-q", "--allow-empty", "-m", "base"]);
    let workspace = repository.to_str().unwrap();
    let source = || linked::current_source(workspace, false).map(|_| ());
    assert_eq!(source(), Ok(()));
    fs::write(repository.join("tracked"), "value").unwrap();
    git(&["add", "tracked"]);
    git(&["commit", "-q", "-m", "tracked"]);
    git(&["update-index", "--skip-worktree", "tracked"]);
    assert_eq!(source(), Err(Evidence::NeedsReview));
    git(&["update-index", "--no-skip-worktree", "tracked"]);
    assert_eq!(source(), Ok(()));
    git(&["config", "merge.custom.driver", "true"]);
    assert_eq!(source(), Err(Evidence::NeedsReview));
    git(&["config", "--unset", "merge.custom.driver"]);
    git(&["update-index", "--split-index"]);
    assert_eq!(source(), Err(Evidence::NeedsReview));
    git(&["update-index", "--no-split-index"]);
    assert_eq!(source(), Ok(()));
    git(&["switch", "-q", "--detach"]);
    assert_eq!(source(), Err(Evidence::NeedsReview));
    fs::remove_file(repository.join(".git/HEAD")).unwrap();
    assert_eq!(source(), Err(Evidence::Pending));
    let _ = fs::remove_dir_all(&repository);
}

#[test]
fn changed_paths_cover_every_way_a_step_can_change_a_file() {
    let repository = crate::test_utils::platform_safe_temp_dir()
        .join(format!("goal-changes-{:x}", rand::random::<u128>()));
    fs::create_dir_all(repository.join("src")).unwrap();
    let git = |args: &[&str]| {
        let output = crate::test_utils::git_command()
            .arg("-C")
            .arg(&repository)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    };
    let write = |path: &str, text: &str| fs::write(repository.join(path), text).unwrap();
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    write(".gitignore", "ignored\n");
    for path in ["src/kept", "src/deleted", "src/renamed", "draft"] {
        write(path, path);
    }
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    write("draft", "the user's own work");
    write("untracked draft", "the user's own work");

    let verifier = WorkspaceVerifier::new(|_, _| unreachable!(), |_, _| unreachable!());
    let mut room = Room {
        target: None,
        thread_id: "task-test".into(),
        host: "local".into(),
        cwd: repository.to_string_lossy().into_owned(),
        remote: false,
        last: None,
        busy: false,
        backend: "fake".into(),
    };
    let start = verifier.workspace_tree(&room).unwrap();
    assert_eq!(verifier.changed_paths(&room, &start, &start), Ok(vec![]));

    write("src/committed", "new");
    git(&["add", "src/committed"]);
    git(&["commit", "-q", "-m", "step"]);
    write("src/new 한글", "new");
    write("ignored", "not compared");
    fs::remove_file(repository.join("src/deleted")).unwrap();
    fs::rename(
        repository.join("src/renamed"),
        repository.join("src/target"),
    )
    .unwrap();
    let end = verifier.workspace_tree(&room).unwrap();
    assert_eq!(
        verifier.changed_paths(&room, &start, &end).unwrap(),
        [
            "src/committed",
            "src/deleted",
            "src/new 한글",
            "src/renamed",
            "src/target"
        ]
    );
    let missing = "0123456789".repeat(4);
    assert_eq!(
        verifier.changed_paths(&room, &missing, &end),
        Err(Evidence::NeedsReview)
    );
    room.remote = true;
    assert_eq!(verifier.workspace_tree(&room), Err(Evidence::NeedsReview));
    let _ = fs::remove_dir_all(&repository);
}

#[test]
fn plan40_evidence_is_scoped_and_does_not_run_commands() {
    let p = std::env::temp_dir().join(format!("goal-test-{:x}", rand::random::<u128>()));
    fs::create_dir(&p).unwrap();
    fs::write(p.join("result"), "hello").unwrap();
    assert_eq!(check(&p, "contains:result:hello"), Evidence::Pass);
    assert!(matches!(
        check(&p, "contains:result:world"),
        Evidence::Fail(_)
    ));
    assert!(matches!(check(&p, "file:missing"), Evidence::Fail(_)));
    for test in [
        "file:../outside",
        "file:/etc/passwd",
        "file:.git/config",
        "npm test",
    ] {
        assert_eq!(check(&p, test), Evidence::NeedsReview);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(p.join("result"), p.join("link")).unwrap();
        assert_eq!(check(&p, "file:link"), Evidence::NeedsReview);
    }
    let criteria = ["file:artifact".into(), "contains:artifact:hello".into()];
    let missing = artifact_digest(&p, &criteria).unwrap();
    assert!(!file_criteria_pass(&p, &criteria));
    fs::write(p.join("artifact"), "hello").unwrap();
    let created = artifact_digest(&p, &criteria).unwrap();
    assert_ne!(created, missing);
    assert!(file_criteria_pass(&p, &criteria));
    fs::write(p.join("unrelated"), "changed").unwrap();
    assert_eq!(
        artifact_digest(&p, &criteria).as_deref(),
        Some(created.as_str())
    );
    fs::write(p.join("artifact"), "world").unwrap();
    assert!(!file_criteria_pass(&p, &criteria));
    assert_ne!(
        artifact_digest(&p, &criteria).as_deref(),
        Some(created.as_str())
    );
    assert!(artifact_digest(&p, &["file:missing/../outside".into()]).is_none());
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn plan40_workspace_verification_reports_only_failed_criteria_for_repair() {
    let root = std::env::temp_dir().join(format!("goal-checks-{:x}", rand::random::<u128>()));
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join("artifact"), "old output").unwrap();
    let room = Room {
        target: None,
        thread_id: "task-test".into(),
        host: "local".into(),
        cwd: root.to_string_lossy().into_owned(),
        remote: false,
        last: None,
        busy: false,
        backend: "fake".into(),
    };
    let mut task = Task {
        id: "T1".into(),
        title: "Artifact and functional verification".into(),
        depends_on: vec![],
        acceptance_criteria: vec![
            "file:artifact".into(),
            "functional test passes".into(),
            "file:missing".into(),
            "contains:artifact:new output".into(),
        ],
        ..Task::default()
    };
    let verifier = WorkspaceVerifier::new(
        |_, _| unreachable!("file verification does not query Task Evidence"),
        |_, _| unreachable!("file verification does not query GitHub"),
    );
    let attempt = || VerifyGoalAttempt {
        request_id: "goal-test-1",
        plan_version: 1,
        send_started_at: Some(1),
        expected_source: None,
        now: 2,
        accept_user_review: false,
        changes: Evidence::NeedsReview,
    };
    assert_eq!(
        verifier
            .verify(&room, &task, attempt(), "all checks passed")
            .result,
        Evidence::Fail("file:missing\ncontains:artifact:new output".into())
    );
    task.acceptance_criteria.truncate(2);
    assert_eq!(
        verifier
            .verify(&room, &task, attempt(), "all checks passed")
            .result,
        Evidence::NeedsReview
    );
    // Full automation passes the criterion only a person can check. File criteria still apply.
    let auto = VerifyGoalAttempt {
        accept_user_review: true,
        ..attempt()
    };
    assert_eq!(
        verifier
            .verify(&room, &task, auto, "all checks passed")
            .result,
        Evidence::Pass
    );
    // The kernel compared the files. Full automation does not turn its answer into a pass.
    task.acceptance_criteria = vec!["file:artifact".into(), "changes-only:src".into()];
    for changes in [Evidence::NeedsReview, Evidence::Fail("outside".into())] {
        let facts = verifier.verify(
            &room,
            &task,
            VerifyGoalAttempt {
                accept_user_review: true,
                changes: changes.clone(),
                ..attempt()
            },
            "all checks passed",
        );
        assert_eq!(facts.result, changes);
        assert_eq!(facts.criteria[1].source, CriterionSource::WorkspaceFile);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn remote_and_non_git_file_checks_are_unavailable_not_passed_or_failed() {
    let root = std::env::temp_dir().join(format!("goal-unavailable-{:x}", rand::random::<u128>()));
    fs::create_dir_all(&root).unwrap();
    let mut room = Room {
        target: None,
        thread_id: "synthetic".into(),
        host: "test".into(),
        cwd: root.to_string_lossy().into_owned(),
        remote: false,
        last: None,
        busy: false,
        backend: "fake".into(),
    };
    let task = Task {
        id: "T1".into(),
        acceptance_criteria: vec!["file:result.txt".into(), "contains:result.txt:done".into()],
        ..Task::default()
    };
    let verifier = WorkspaceVerifier::new(|_, _| unreachable!(), |_, _| unreachable!());
    let check_files = |room: &Room| {
        verifier.verify(
            room,
            &task,
            VerifyGoalAttempt {
                request_id: "test",
                plan_version: 1,
                send_started_at: None,
                expected_source: None,
                now: 2,
                accept_user_review: false,
                changes: Evidence::NeedsReview,
            },
            "done",
        )
    };
    assert_eq!(check_files(&room).result, Evidence::NeedsReview);
    fs::create_dir(root.join(".git")).unwrap();
    room.remote = true;
    assert_eq!(check_files(&room).result, Evidence::NeedsReview);
    room.remote = false;
    assert!(
        matches!(check_files(&room).result, Evidence::Fail(_)),
        "now readable: missing file is failed"
    );
    fs::write(root.join("result.txt"), "done").unwrap();
    assert_eq!(check_files(&room).result, Evidence::Pass);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn automation_without_machine_evidence_only_accepts_qualitative_criteria() {
    let room = Room {
        target: None,
        thread_id: "synthetic".into(),
        host: "remote".into(),
        cwd: String::new(),
        remote: true,
        last: None,
        busy: false,
        backend: "fake".into(),
    };
    let verifier = WorkspaceVerifier::new(|_, _| unreachable!(), |_, _| unreachable!());
    let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/goal_criteria.json"
    ))
    .unwrap();
    for case in cases {
        let text = case["text"].as_str().unwrap();
        let task = Task {
            acceptance_criteria: vec![text.into()],
            ..Task::default()
        };
        let facts = verifier.verify(
            &room,
            &task,
            VerifyGoalAttempt {
                request_id: "goal-test",
                plan_version: 1,
                send_started_at: None,
                expected_source: None,
                now: 2,
                accept_user_review: true,
                changes: Evidence::NeedsReview,
            },
            "done",
        );
        assert_eq!(facts.result == Evidence::Pass, case["auto"], "{text}");
        assert_eq!(
            serde_json::json!(facts.criteria[0].source),
            case["source"],
            "{text}"
        );
    }
}
