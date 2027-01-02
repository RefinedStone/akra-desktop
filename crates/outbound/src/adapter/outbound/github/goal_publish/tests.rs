use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

#[derive(Default)]
struct Fake {
    issues: RefCell<Vec<Value>>,
    edges: RefCell<HashMap<String, Vec<Value>>>,
    posts: Cell<usize>,
    lost_create: Cell<usize>,
    lost_link: Cell<bool>,
    actor: Cell<u64>,
    repo_replaced: Cell<bool>,
    no_permission: Cell<bool>,
}

impl Remote for Fake {
    fn create(&self, request: IssueCreateRequest) -> Result<(u64, String)> {
        request.ensure_authorized()?;
        assert_eq!(request.repository.repository_id, "Repo_1");
        let mut issues = self.issues.borrow_mut();
        let num = issues.len() + 1;
        let node = format!("I_{num}");
        issues.push(json!({
            "id":(100+num), "number":num, "node_id":node,
            "title":request.shared_copy.title, "body":request.shared_copy.body,
            "state":"open", "user":{"id":self.actor.get()+1},
            "html_url":format!("https://github.com/demo/sample/issues/{num}")
        }));
        ensure!(self.lost_create.get() != num, "simulated lost create");
        Ok((num as u64, node))
    }

    fn api(&self, path: &str, post: Option<(&str, u64)>) -> Result<Value> {
        if path == "user" {
            return Ok(json!({"id":self.actor.get()+1,"login":"operator"}));
        }
        if path == "repos/demo/sample" {
            return Ok(
                json!({"node_id":if self.repo_replaced.get() {"Repo_2"} else {"Repo_1"},"full_name":"demo/sample","has_issues":true,"archived":false,
            "permissions":{"triage":!self.no_permission.get()},"visibility":"private"}),
            );
        }
        if let Some((field, id)) = post {
            assert_eq!(
                field,
                if path.ends_with("sub_issues") {
                    "sub_issue_id"
                } else {
                    "issue_id"
                }
            );
            self.posts.set(self.posts.get() + 1);
            self.edges
                .borrow_mut()
                .entry(path.into())
                .or_default()
                .push(json!({"id":id,"number":id-100}));
            ensure!(!self.lost_link.replace(false), "simulated lost link");
            return Ok(json!({}));
        }
        if path.starts_with("repos/demo/sample/issues?state=all") {
            return Ok(json!(*self.issues.borrow()));
        }
        if let Some(key) = path.strip_suffix("?per_page=100") {
            return Ok(json!(
                self.edges.borrow().get(key).cloned().unwrap_or_default()
            ));
        }
        let num: usize = path
            .strip_prefix("repos/demo/sample/issues/")
            .unwrap()
            .parse()?;
        self.issues
            .borrow()
            .get(num - 1)
            .cloned()
            .context("issue disappeared")
    }
}

fn plan() -> Plan {
    plan_with_selection(None).unwrap()
}

fn plan_with_selection(selection: Option<&PublicationSelection>) -> Result<Plan> {
    Plan::new(
        "goal-private-id",
        3,
        "demo/sample",
        "검색 개선\n대화 비공개 원문",
        &[
            ("A".into(), "분석".into(), vec![]),
            ("B".into(), "구현".into(), vec!["A".into()]),
        ],
        selection,
    )
}

/// 이미 게시를 시작한 목표에는 이 글의 해시가 저장되어 있다. 글이 바뀌면 그 목표의 게시를 이어갈 수 없다.
#[test]
fn the_text_of_the_stored_hash_does_not_change() {
    let target = Target {
        repo_id: "1".into(),
        actor_id: 1,
        actor: "octo".into(),
        visibility: "public".into(),
    };
    let plan = plan();
    let text = plan.preview(
        &target,
        &plan.titles.iter().map(|_| None).collect::<Vec<_>>(),
    );
    assert!(text.starts_with(&format!(
        "octo · {} · public\n이슈와 상하위·선행 관계를 등록합니다. 본문에 중복 방지용 임의 식별자가 포함됩니다.\n\n",
        plan.repo
    )));
}

#[test]
fn requires_unchanged_review_and_actor_before_writing() {
    let db = Connection::open_in_memory().unwrap();
    let api = Fake::default();
    let mut p = plan();
    assert!(p.sync(&db, &api, true).is_err());
    let view = p.sync(&db, &api, false).unwrap();
    let preview = view["preview"].as_str().unwrap();
    assert!(!preview.contains("goal-private-id") && !preview.contains("비공개 원문"));
    assert!(preview.contains("작업 2") && preview.contains("선행 작업 순번 · 1"));
    p.revision += 1;
    assert!(p.sync(&db, &api, true).is_err());
    p.revision -= 1;
    api.actor.set(99);
    assert!(p.sync(&db, &api, true).is_err());
    api.actor.set(0);
    api.repo_replaced.set(true);
    assert!(p.sync(&db, &api, true).is_err());
    api.repo_replaced.set(false);
    api.no_permission.set(true);
    assert!(p.sync(&db, &api, true).is_err());
    assert!(api.issues.borrow().is_empty());
    assert_eq!(api.posts.get(), 0);
}

#[test]
fn reconciles_lost_child_and_relationship_responses_without_replaying() {
    let path = std::env::temp_dir().join(format!(
        "akra-goal-publication-{:032x}.db",
        rand::random::<u128>()
    ));
    let db = Connection::open(&path).unwrap();
    let api = Fake::default();
    api.lost_create.set(2);
    let p = plan();
    p.sync(&db, &api, false).unwrap();
    assert!(p.sync(&db, &api, true).is_err());
    assert_eq!(api.issues.borrow().len(), 2);
    drop(db);
    let db = Connection::open(&path).unwrap();
    let p = plan();
    api.lost_link.set(true);
    assert!(p.sync(&db, &api, true).is_err());
    let result = p.sync(&db, &api, true).unwrap();
    assert_eq!(result["urls"].as_array().unwrap().len(), 3);
    assert_eq!(p.sync(&db, &api, true).unwrap(), result);
    assert_eq!(api.issues.borrow().len(), 3);
    assert_eq!(api.posts.get(), 3);
    let edges = api.edges.borrow();
    assert_eq!(edges["repos/demo/sample/issues/1/sub_issues"].len(), 2);
    assert_eq!(
        edges["repos/demo/sample/issues/3/dependencies/blocked_by"][0]["number"],
        2
    );
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn edited_remote_issue_or_missing_relationship_remains_untouched() {
    let db = Connection::open_in_memory().unwrap();
    let api = Fake::default();
    let p = plan();
    p.sync(&db, &api, false).unwrap();
    p.sync(&db, &api, true).unwrap();
    api.edges.borrow_mut().clear();
    assert!(p.sync(&db, &api, true).is_err());
    api.issues.borrow_mut()[0]["title"] = json!("사람이 수정한 제목");
    assert!(p.sync(&db, &api, true).is_err());
    assert_eq!(api.issues.borrow()[0]["title"], "사람이 수정한 제목");
    assert_eq!((api.issues.borrow().len(), api.posts.get()), (3, 3));
}

#[test]
fn lost_reply_and_no_exact_marker_never_authorize_another_create() {
    let db = Connection::open_in_memory().unwrap();
    let api = Fake::default();
    api.lost_create.set(1);
    let p = plan();
    p.sync(&db, &api, false).unwrap();
    assert!(p.sync(&db, &api, true).is_err());
    api.issues.borrow_mut()[0]["body"] = json!("edited");
    assert!(p.sync(&db, &api, true).is_err());
    assert_eq!(api.issues.borrow().len(), 1);
    api.issues.borrow_mut().clear();
    assert!(p.sync(&db, &api, true).is_err());
    assert!(api.issues.borrow().is_empty());
}

#[test]
fn a_shortened_title_does_not_end_with_a_space() {
    let long = format!("{} tail", "a".repeat(119));
    assert_eq!(title(&long).unwrap(), "a".repeat(119));
}

#[test]
fn rejects_sensitive_public_fields_and_untrusted_repository_names() {
    for value in [
        "key ghp_abcdefghijklmnop",
        "C:\\user\\home",
        "/var/tmp/test",
        "@person",
        "[akra-chat:example]",
    ] {
        assert!(title(value).is_err());
    }
    let tasks = [("T".into(), "단계".into(), vec![])];
    for repo in ["a/b/extra", "a/../b", "a/b#1", "x/y?state=all"] {
        assert!(Plan::new("id", 1, repo, "title", &tasks, None).is_err());
    }
}

#[test]
fn ids_are_private_and_bound_to_the_approved_plan() {
    let db = Connection::open_in_memory().unwrap();
    let api = Fake::default();
    let mut p = plan();
    p.sync(&db, &api, false).unwrap();
    p.issue_keys.swap(1, 2);
    assert!(p.sync(&db, &api, true).is_err());
    assert!(api.issues.borrow().is_empty());
    p.issue_keys.swap(1, 2);
    p.sync(&db, &api, true).unwrap();
    let number: u64 = db
        .query_row(
            "SELECT number FROM intents WHERE goal=? AND op=?",
            params![p.key, format!("task-{}", hash("B"))],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(number, 3);
}

#[test]
fn plan40_publish_only_selected_tasks_with_an_existing_epic_and_version_binding() {
    use crate::domain::goal::PublicationTask;

    let db = Connection::open_in_memory().unwrap();
    let api = Fake::default();
    api.issues.borrow_mut().push(json!({
        "id":101,"number":1,"node_id":"I_1","state":"open",
        "user":{"id":42},"title":"기존 Epic","body":"사람이 작성한 내용",
        "html_url":"https://github.com/demo/sample/issues/1"
    }));
    let mut selected = PublicationSelection {
        epic_issue: Some(1),
        tasks: vec![PublicationTask {
            task_id: "B".into(),
            issue_number: None,
        }],
    };
    assert!(plan_with_selection(Some(&selected)).is_err());
    selected.tasks[0].task_id = "A".into();
    selected.tasks[0].issue_number = Some(1);
    assert!(plan_with_selection(Some(&selected)).is_err());
    selected.tasks[0].issue_number = None;
    let mut plan = plan_with_selection(Some(&selected)).unwrap();
    plan.plan_version = Some(3);
    let read = plan.sync(&db, &api, false).unwrap();
    let preview = read["preview"].as_str().unwrap();
    assert!(
        preview.contains("Existing #1")
            && !preview.contains("사람이 작성한 내용")
            && !preview.contains("구현")
    );
    let sent = &read["previewText"]["issues"];
    assert!(sent[1]["kept"].is_null() && sent[1]["body"].is_string());
    assert_eq!(sent[0]["kept"]["number"], 1);
    assert!(sent[0]["body"].is_null());
    assert_eq!(api.issues.borrow().len(), 1);
    assert_eq!(api.posts.get(), 0);
    plan.plan_version = Some(4);
    assert!(plan.sync(&db, &api, true).is_err());
    plan.plan_version = Some(3);
    api.issues.borrow_mut()[0]["body"] = json!("사람이 수정한 내용");
    assert!(plan.sync(&db, &api, true).is_err());
    assert_eq!(api.issues.borrow().len(), 1);
    assert_eq!(api.posts.get(), 0);

    plan.sync(&db, &api, false).unwrap();
    let published = plan.sync(&db, &api, true).unwrap();
    assert_eq!((api.issues.borrow().len(), api.posts.get()), (2, 1));
    assert_eq!(api.issues.borrow()[0]["body"], "사람이 수정한 내용");
    assert_eq!(published["links"][0]["number"], 1);
    assert_eq!(published["repository"], "demo/sample");
    assert_eq!(published["planVersion"], 3);
    assert_eq!(published["links"][1]["taskId"], "A");
    assert_eq!(published["links"][1]["number"], 2);
    assert_eq!(
        plan.sync(&db, &api, false).unwrap()["links"],
        published["links"]
    );
    assert_eq!(plan.sync(&db, &api, true).unwrap(), published);
    assert_eq!((api.issues.borrow().len(), api.posts.get()), (2, 1));
}

#[test]
fn plan40_publish_keeps_an_unfinished_legacy_publication_recoverable_in_the_new_ui() {
    use crate::domain::goal::PublicationTask;

    let db = Connection::open_in_memory().unwrap();
    let api = Fake::default();
    let original = plan();
    api.lost_create.set(2);
    original.sync(&db, &api, false).unwrap();
    assert!(original.sync(&db, &api, true).is_err());
    assert_eq!(api.issues.borrow().len(), 2);

    let mut selection = PublicationSelection {
        epic_issue: None,
        tasks: vec![PublicationTask {
            task_id: "A".into(),
            issue_number: None,
        }],
    };
    let mut narrowed = plan_with_selection(Some(&selection)).unwrap();
    narrowed.plan_version = Some(3);
    assert!(narrowed.sync(&db, &api, false).is_err());

    selection.tasks.push(PublicationTask {
        task_id: "B".into(),
        issue_number: None,
    });
    let mut upgraded = plan_with_selection(Some(&selection)).unwrap();
    upgraded.plan_version = Some(3);
    assert!(upgraded.sync(&db, &api, true).is_err());
    upgraded.sync(&db, &api, false).unwrap();
    let published = upgraded.sync(&db, &api, true).unwrap();
    assert_eq!(published["links"].as_array().unwrap().len(), 3);
    assert_eq!((api.issues.borrow().len(), api.posts.get()), (3, 3));
    assert_eq!(upgraded.sync(&db, &api, true).unwrap(), published);
}
