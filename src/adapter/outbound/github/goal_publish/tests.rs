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
                json!({"node_id":"Repo_1","full_name":"demo/sample","has_issues":true,"archived":false,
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
        Ok(self.issues.borrow()[num - 1].clone())
    }
}

fn plan() -> Plan {
    Plan::new(
        "goal-private-id",
        3,
        "demo/sample",
        "검색 개선\n대화 비공개 원문",
        &[
            ("A".into(), "분석".into(), vec![]),
            ("B".into(), "구현".into(), vec!["A".into()]),
        ],
    )
    .unwrap()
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
    api.no_permission.set(true);
    assert!(p.sync(&db, &api, true).is_err());
    assert!(api.issues.borrow().is_empty());
    assert_eq!(api.posts.get(), 0);
}

#[test]
fn reconciles_lost_child_and_relationship_responses_without_replaying() {
    let db = Connection::open_in_memory().unwrap();
    let api = Fake::default();
    api.lost_create.set(2);
    let p = plan();
    p.sync(&db, &api, false).unwrap();
    assert!(p.sync(&db, &api, true).is_err());
    assert_eq!(api.issues.borrow().len(), 2);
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
        assert!(Plan::new("id", 1, repo, "title", &tasks).is_err());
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
