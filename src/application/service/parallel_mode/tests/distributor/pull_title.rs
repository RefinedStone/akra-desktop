use super::blocked::enqueue_single_commit_ready_result;
use super::*;
use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
use crate::application::port::outbound::project_context_store_port::ProjectContextStorePort;
use crate::domain::project_context::Project;

/// 사람이 적은 작업의 제목도 같다. GitHub 는 이 PC 의 밖이다 (#4740).
#[test]
fn the_title_of_an_ordinary_task_hides_a_locked_name_too() {
    let repo = TempGitRepo::new("distributor-title-lock");
    let github = FakeGithubAutomationPort::ready();
    let titles = github.pull_request_titles.clone();
    let home = Path::new(&repo.workspace_dir()).with_extension("locks");
    let locks = SqliteProjectContextStore::new(&home);
    let locked = Project {
        id: "project-one".into(),
        name: "one".into(),
        aliases: Vec::new(),
        places: Vec::new(),
        locked: true,
        generation: 1,
    };
    locks.add_projects(&[locked]).unwrap();
    let service = test_parallel_mode_service_with_github(Arc::new(github))
        .with_project_context(Some(Arc::new(locks)));
    enqueue_single_commit_ready_result(&service, &repo, "turn-title-lock");
    service
        .process_distributor_queue(&repo.workspace_dir())
        .unwrap();
    assert_eq!(
        *titles.lock().unwrap(),
        ["supersession: Task (잠긴 프로젝트)"]
    );
}
