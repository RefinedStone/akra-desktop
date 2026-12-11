//! Only explicitly approved, workspace-relative predicates. Never run a model-supplied command.
use crate::application::port::outbound::goal_port::GoalVerifierPort;
use crate::domain::goal::{Evidence, Room, Task};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

const MAX_ARTIFACT_BYTES: usize = 1_048_576;

pub(crate) struct WorkspaceVerifier;
impl GoalVerifierPort for WorkspaceVerifier {
    fn verify(&self, room: &Room, task: &Task, _report: &str) -> Evidence {
        let Some(root) = local_root(room) else {
            return Evidence::NeedsReview;
        };
        if task.acceptance_criteria.is_empty() {
            return Evidence::NeedsReview;
        }
        let mut failures = Vec::new();
        let mut pending = false;
        let mut review = false;
        for criterion in &task.acceptance_criteria {
            match check(root, criterion) {
                Evidence::Pass => (),
                Evidence::Fail(criterion) => failures.push(criterion),
                Evidence::Pending => pending = true,
                Evidence::NeedsReview => review = true,
            }
        }
        if pending {
            Evidence::Pending
        } else if !failures.is_empty() {
            Evidence::Fail(failures.join("\n"))
        } else if review {
            Evidence::NeedsReview
        } else {
            Evidence::Pass
        }
    }

    fn artifact_digest(&self, room: &Room, task: &Task) -> Option<String> {
        artifact_digest(local_root(room)?, &task.acceptance_criteria)
    }
}

fn local_root(room: &Room) -> Option<&Path> {
    let root = Path::new(&room.cwd);
    (!room.remote && root.is_absolute() && root.join(".git").exists()).then_some(root)
}

fn artifact_digest(root: &Path, criteria: &[String]) -> Option<String> {
    let paths: BTreeSet<&str> = criteria
        .iter()
        .filter_map(|criterion| file_predicate(criterion).map(|(path, _)| path))
        .collect();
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

fn file_predicate(criterion: &str) -> Option<(&str, Option<&str>)> {
    if let Some(path) = criterion.strip_prefix("file:") {
        Some((path, None))
    } else {
        let (path, needle) = criterion.strip_prefix("contains:")?.split_once(':')?;
        (!needle.trim().is_empty()).then_some((path, Some(needle)))
    }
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

fn check(root: &Path, criterion: &str) -> Evidence {
    let Some((rel, needle)) = file_predicate(criterion) else {
        return Evidence::NeedsReview;
    };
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
    fs::write(p.join("artifact"), "hello").unwrap();
    let created = artifact_digest(&p, &criteria).unwrap();
    assert_ne!(created, missing);
    fs::write(p.join("unrelated"), "changed").unwrap();
    assert_eq!(
        artifact_digest(&p, &criteria).as_deref(),
        Some(created.as_str())
    );
    fs::write(p.join("artifact"), "world").unwrap();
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
    };
    let verifier = WorkspaceVerifier;
    assert_eq!(
        verifier.verify(&room, &task, "all checks passed"),
        Evidence::Fail("file:missing\ncontains:artifact:new output".into())
    );
    task.acceptance_criteria.truncate(2);
    assert_eq!(
        verifier.verify(&room, &task, "all checks passed"),
        Evidence::NeedsReview
    );
    fs::remove_dir_all(root).unwrap();
}
