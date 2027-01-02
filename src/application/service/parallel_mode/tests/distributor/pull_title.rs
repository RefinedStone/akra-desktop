use super::blocked::enqueue_single_commit_ready_result;
use super::*;
use crate::adapter::outbound::db::sqlite_project_context_store::SqliteProjectContextStore;
use crate::adapter::outbound::project_places::ProjectPlacesAdapter;
use crate::application::port::outbound::project_context_store_port::ProjectContextStorePort;
use crate::application::port::outbound::project_places_port::ProjectPlacesPort;
use crate::domain::project_context::{Project, ProjectPlace};

fn locked(name: &str, aliases: &[&str], places: Vec<ProjectPlace>) -> Project {
    Project {
        id: format!("project-{name}"),
        name: name.into(),
        aliases: aliases.iter().map(|alias| alias.to_string()).collect(),
        places,
        locked: true,
        generation: 1,
    }
}

/// 사람이 적은 작업의 제목도 같다. GitHub 는 이 PC 의 밖이다 (#4740). 이 저장소의 자리는 장부에 적는 모양 그대로이다:
/// Windows 에서는 저장소의 본래 폴더와 앞부분 (`\\?\`) 이 다르다.
#[test]
fn an_ordinary_task_hides_a_locked_name_but_not_the_name_of_its_own_repository() {
    let repo = TempGitRepo::new("distributor-title-lock");
    let github = FakeGithubAutomationPort::ready();
    let titles = github.pull_request_titles.clone();
    let bodies = github.pull_request_bodies.clone();
    let own = ProjectPlacesAdapter.identify(&repo.workspace_dir());
    let home = Path::new(&repo.workspace_dir()).with_extension("locks");
    let locks = SqliteProjectContextStore::new(&home);
    locks
        .add_projects(&[
            locked("one", &["cargo", "approved"], Vec::new()),
            locked("task", &[], vec![own.unwrap()]),
        ])
        .unwrap();
    let service = test_parallel_mode_service_with_github(Arc::new(github))
        .with_project_context(Some(Arc::new(locks)));
    let lease = enqueue_single_commit_ready_result(&service, &repo, "turn-title-lock");
    service
        .process_distributor_queue(&repo.workspace_dir())
        .unwrap();
    let title = "supersession: Task (잠긴 프로젝트)";
    assert_eq!(*titles.lock().unwrap(), [title]);
    let body = bodies.lock().unwrap().remove(0);
    assert!(
        body.contains("- Validation: (잠긴 프로젝트) test passed"),
        "{body}"
    );
    assert!(body.ends_with("delivery (잠긴 프로젝트)"), "{body}");
    assert!(
        body.contains(&format!("- Branch: `{}`", lease.branch_name)),
        "{body}"
    );
}
