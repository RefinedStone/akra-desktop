//! Only explicitly approved, workspace-relative predicates. Never run a model-supplied command.
use crate::application::port::outbound::goal_port::GoalVerifierPort;
use crate::domain::goal::{Evidence, Room, Task};
use std::{
    fs,
    io::Read,
    path::{Component, Path},
};

pub(crate) struct WorkspaceVerifier;
impl GoalVerifierPort for WorkspaceVerifier {
    fn verify(&self, room: &Room, task: &Task, _report: &str) -> Evidence {
        if room.remote || task.acceptance_criteria.is_empty() {
            return Evidence::NeedsReview;
        }
        let root = Path::new(&room.cwd);
        if !root.is_absolute() || !root.join(".git").exists() {
            return Evidence::NeedsReview;
        }
        let mut review = false;
        for criterion in &task.acceptance_criteria {
            match check(root, criterion) {
                Evidence::Pass => (),
                Evidence::NeedsReview => review = true,
                other => return other,
            }
        }
        if review {
            Evidence::NeedsReview
        } else {
            Evidence::Pass
        }
    }
}
fn check(root: &Path, criterion: &str) -> Evidence {
    let (rel, needle) = if let Some(path) = criterion.strip_prefix("file:") {
        (path, None)
    } else if let Some((path, needle)) = criterion
        .strip_prefix("contains:")
        .and_then(|s| s.split_once(':'))
        .filter(|(_, v)| !v.trim().is_empty())
    {
        (path, Some(needle))
    } else {
        return Evidence::NeedsReview;
    };
    let mut target = root.to_path_buf();
    if rel.is_empty() || rel.contains(['\\', ':']) {
        return Evidence::NeedsReview;
    }
    for component in Path::new(rel).components() {
        let Component::Normal(name) = component else {
            return Evidence::NeedsReview;
        };
        if name.to_string_lossy().starts_with('.') {
            return Evidence::NeedsReview;
        }
        target.push(name);
        match target.symlink_metadata() {
            Ok(m) if m.file_type().is_symlink() => return Evidence::NeedsReview,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Evidence::Fail(criterion.to_owned());
            }
            Err(_) => return Evidence::Pending,
            _ => (),
        }
    }
    if !target.is_file() {
        return Evidence::Fail(criterion.to_owned());
    }
    if let Some(needle) = needle {
        let Ok(file) = fs::File::open(&target) else {
            return Evidence::Pending;
        };
        let mut text = String::new();
        if file.take(1_048_577).read_to_string(&mut text).is_err() || text.len() > 1_048_576 {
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
    fs::remove_dir_all(p).unwrap();
}
