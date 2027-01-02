//! 잠긴 프로젝트의 이름은 PR 의 제목과 본문으로도 나가지 않는다 (#4740). 잠금은 실제 장부이다.
use super::*;
use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
use crate::composition::task_result;
use crate::domain::project_context::{Project, ProjectPlace};
use std::fs;

const PLAIN: &str = "supersession: Add the export button";

fn project(name: &str, folder: &str, locked: bool) -> Project {
    let path = folder.into();
    Project {
        id: format!("project-{name}"),
        name: name.into(),
        aliases: Vec::new(),
        places: vec![ProjectPlace::Folder { path }],
        locked,
        generation: 1,
    }
}

/// Codex 는 끝났고 PR 은 아직 없다. 장부의 폴더도 아직 없다.
fn built(prefix: &str) -> (Kernel, String, PathBuf) {
    let mut kernel = Kernel::new(prefix);
    let home = Path::new(&kernel.workspace).with_extension("locks");
    kernel.locks = Some(Arc::new(SqliteProjectContextStore::new(&home)));
    let task_id = kernel.hand_over(ATTEMPT, None).unwrap();
    let (_launched, events) =
        kernel.dispatch(Arc::new(CompletingParallelAgentWorkerPort::default()));
    finished(&events);
    (kernel, task_id, home)
}

/// PR 을 열려고 한 번 해 본다. 열었으면 제목이다.
fn deliver(kernel: &Kernel) -> Option<String> {
    let service = kernel.service();
    service
        .process_distributor_queue(&kernel.workspace)
        .unwrap();
    kernel.github.pull_request_titles.lock().unwrap().pop()
}

/// 아무것도 가리지 않은 본문이다.
fn assert_plain_body(kernel: &Kernel) {
    let record = kernel.runtime().distributor_queue_records.remove(0);
    let body = format!(
        "Automated distributor delivery for a supersession result.\n\n- Agent: {}\n- Task ID: {}\n- Branch: `{}`\n- Commit: `{}`\n- Validation: {}\n- Official refresh: {}",
        record.agent_id,
        record.task_id,
        record.branch_name,
        record.source_commit_sha,
        record.validation_summary,
        record.authority_refresh_outcome
    );
    let bodies = kernel.github.pull_request_bodies.lock().unwrap();
    assert_eq!(*bodies, [body]);
}

/// 맥락을 꺼도 잠금은 남는다. 이름은 낱말째로만 가리고 (`export` 안의 `port`), 이 저장소의 이름은 그대로이다.
#[test]
fn a_name_that_was_locked_during_the_work_is_not_in_the_pull_request() {
    let (kernel, ..) = built("handed-title-lock");
    let locked = [
        project("Export", "/shops/export", true),
        project("port", "/shops/port", true),
        project("button", &kernel.workspace, true),
    ];
    let locks = kernel.locks.as_ref().unwrap();
    locks.add_projects(&locked).unwrap();
    assert!(!locks.status().unwrap().enabled);
    let title = "supersession: Add the (잠긴 프로젝트) button";
    assert_eq!(deliver(&kernel).as_deref(), Some(title));
    assert_plain_body(&kernel);
}

/// 장부가 없는 것은 읽지 못한 것이 아니다.
#[test]
fn without_a_lock_the_pull_request_is_the_same_and_does_not_wait() {
    let (kernel, _, home) = built("handed-title-unused");
    assert_eq!(deliver(&kernel).as_deref(), Some(PLAIN));
    assert_plain_body(&kernel);
    assert!(!home.exists());

    let (kernel, ..) = built("handed-title-open");
    let open = [project("export", "/shops/export", false)];
    kernel.locks.as_ref().unwrap().add_projects(&open).unwrap();
    assert_eq!(deliver(&kernel).as_deref(), Some(PLAIN));
    assert_plain_body(&kernel);
}

#[test]
fn a_pull_request_waits_until_the_locks_can_be_read() {
    let (kernel, task_id, home) = built("handed-title-unread");
    let folder = home.join("context");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("context.sqlite"), "not a database").unwrap();
    assert_eq!(deliver(&kernel), None);
    // 작업의 결과 화면이 까닭을 보이고, 맡긴 쪽은 실패로 보지 않는다.
    let shown = task_result::query(&kernel.workspace, &task_id).unwrap();
    let note = shown.deliveries[0].note.clone().unwrap();
    assert!(note.contains("the project locks are unavailable"), "{note}");
    assert_eq!(kernel.look(), HandedWorkState::Running);

    fs::remove_dir_all(&home).unwrap();
    assert_eq!(deliver(&kernel).as_deref(), Some(PLAIN));
}
