use super::test_support::*;
use super::*;
use crate::application::port::inbound::work_context_port::{
    ContextResource, ContextScope, ContextSelectionRequest, WorkContextPort,
};
use crate::application::port::outbound::thread_transcript_port::ThreadTextPage;
use crate::domain::work_context::{ContextMetadataEdit, ContextPreference};
use anyhow::Result;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

#[test]
fn notion_fetch_versions_drive_changed_and_read_state_without_losing_failed_checks() {
    use crate::adapter::outbound::mcp_hub::NotionResourceVersionAdapter;
    use crate::application::port::outbound::mcp_hub_backend_port::McpHubBackendPort;
    use crate::domain::mcp_hub::{McpHubServerSpec, McpHubServerStatus, McpHubToolInfo};
    use serde_json::{Value, json};

    struct Hub(Mutex<(bool, Value)>);
    impl McpHubBackendPort for Hub {
        fn registered_servers(&self) -> Result<Vec<McpHubServerSpec>> {
            if !self.0.lock().unwrap().0 {
                return Ok(Vec::new());
            }
            Ok(vec![
                McpHubServerSpec::http("notion", "https://mcp.notion.com/mcp").unwrap(),
            ])
        }
        fn register_server(&self, _: &McpHubServerSpec) -> Result<()> {
            unreachable!()
        }
        fn unregister_server(&self, _: &str) -> Result<bool> {
            unreachable!()
        }
        fn login(&self, _: &str, _: &mut dyn FnMut(&str)) -> Result<()> {
            unreachable!()
        }
        fn server_statuses(&self, only: Option<&str>) -> Result<Vec<McpHubServerStatus>> {
            assert_eq!(only, Some("notion"));
            Ok(vec![McpHubServerStatus {
                name: "notion".into(),
                auth: "oAuth".into(),
                connection: "connected".into(),
                error: None,
                tools: vec![McpHubToolInfo {
                    name: "notion-fetch".into(),
                    description: String::new(),
                    input_schema: json!({}),
                }],
            }])
        }
        fn call_tool(&self, server: &str, tool: &str, arguments: Value) -> Result<Value> {
            assert_eq!((server, tool), ("notion", "notion-fetch"));
            assert_eq!(arguments, json!({"id":"0123456789abcdef0123456789abcdef"}));
            Ok(self.0.lock().unwrap().1.clone())
        }
    }
    let payload = |timestamp| json!({"structuredContent":{"page_last_edited_at":timestamp}});
    let hub = Arc::new(Hub(Mutex::new((false, payload("2026-11-17T00:00:00Z")))));
    let transcript = Arc::new(FakeTranscript::default());
    transcript.pages.lock().unwrap().push(ThreadTextPage {
        fragments: vec![fragment(
            "user",
            "https://notion.so/0123456789abcdef0123456789abcdef",
        )],
        newest_item_id: Some("item-1".into()),
    });
    let (clock, now) = test_clock("2026-11-17T01:00:00Z");
    let service = WorkContextService::new(transcript, Arc::new(FakeStore::default()))
        .with_version_providers(vec![Arc::new(NotionResourceVersionAdapter::new(
            hub.clone(),
        ))])
        .with_clock(clock);
    assert!(
        service.refresh_thread_resources("thread-1").unwrap()[0]
            .version_checked_at
            .is_none()
    );
    hub.0.lock().unwrap().0 = true;
    let first = service.refresh_thread_resources("thread-1").unwrap();
    assert!(!first[0].changed);
    assert!(first[0].version_checked_at.is_some());
    hub.0.lock().unwrap().1 = payload("2026-11-17T00:01:00Z");
    *now.lock().unwrap() += chrono::Duration::minutes(6);
    assert!(service.refresh_thread_resources("thread-1").unwrap()[0].changed);
    hub.0.lock().unwrap().1 = json!({"isError":true});
    *now.lock().unwrap() += chrono::Duration::minutes(6);
    assert!(service.refresh_thread_resources("thread-1").unwrap()[0].changed);
    assert!(
        !service
            .mark_thread_resource_read("thread-1", "notion", "0123456789abcdef0123456789abcdef")
            .unwrap()[0]
            .changed
    );
}

// #2828: deterministic metadata-only baseline, not a model quality or token benchmark.
#[test]
fn context_selection_fixed_cases_measure_four_independent_metrics() {
    use crate::adapter::outbound::db::sqlite_work_context_store::SqliteWorkContextStore;
    use crate::domain::work_context::turn_delivery::turn_context_items;
    let directory = crate::test_utils::platform_safe_temp_dir()
        .join(format!("akra-context-search-eval-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let versions = Arc::new(FakeVersions::default());
    let (clock, _) = test_clock("2026-11-11T00:00:00Z");
    let service = WorkContextService::new(
        Arc::new(FakeTranscript::default()),
        Arc::new(SqliteWorkContextStore::at(directory.join("ledger.sqlite"))),
    )
    .with_repository_identity(Arc::new(FakeRepositories))
    .with_version_providers(vec![versions.clone()])
    .with_clock(clock);
    for n in 1..=10 {
        versions.set(&format!("a/b#{n}"), "v1");
    }
    let attach_at = |scope_kind, n| {
        service
            .attach_scope_resource(&attach(
                scope("/one/wt", scope_kind),
                &format!("https://github.com/a/b/pull/{n}"),
            ))
            .unwrap();
    };
    for n in 1..=6 {
        attach_at(ContextScope::Repository, n);
    }
    attach_at(path("src/server"), 3);
    attach_at(path("src/ui"), 4);
    attach_at(
        ContextScope::Task {
            task_id: "T-1".into(),
        },
        7,
    );
    service
        .set_repository_preference(
            "/one/main",
            "https://github.com/a/b/pull/5",
            ContextPreference::Pin,
        )
        .unwrap();
    let rename = |request, n, title: &str| {
        service
            .edit_scope_metadata(
                &request,
                &format!("https://github.com/a/b/pull/{n}"),
                ContextMetadataEdit::Rename {
                    title: title.into(),
                },
            )
            .unwrap();
    };
    for (n, title) in [
        (3, "장애 대응 지침"),
        (4, "화면 검토 기준"),
        (6, "장애 대응 초안"),
    ] {
        rename(scope("/one/wt", ContextScope::Repository), n, title);
    }
    let server_task = ContextScope::Task {
        task_id: "T-1".into(),
    };
    rename(scope("/one/wt", server_task), 7, "장애 대응 기록");
    attach_at(path("src/server"), 6);
    service
        .attach_scope_resource(&attach(
            scope("/two/wt", path("src/server")),
            "https://github.com/a/b/pull/10",
        ))
        .unwrap();
    rename(
        scope("/two/wt", path("src/server")),
        10,
        "장애 대응 외부 자료",
    );
    service
        .set_repository_preference(
            "/one/main",
            "https://github.com/a/b/pull/6",
            ContextPreference::Exclude,
        )
        .unwrap();
    // Source oracle advances two documents after the cached ledger was observed.
    // Neither arm fetches again; selection cannot make an unobserved version fresh.
    versions.set("a/b#2", "v2");
    versions.set("a/b#3", "v2");
    let baseline = service
        .scope_resources(&scope("/one/wt", ContextScope::Repository))
        .unwrap();
    fn metrics(resources: &[ContextResource], required: &[&str]) -> (usize, usize, usize, usize) {
        let keys: BTreeSet<_> = resources.iter().map(|r| r.key.as_str()).collect();
        let missing = required.iter().filter(|key| !keys.contains(**key)).count();
        let irrelevant = keys.iter().filter(|key| !required.contains(key)).count();
        let stale = resources
            .iter()
            .filter(|r| {
                let current = if matches!(r.key.as_str(), "a/b#2" | "a/b#3") {
                    "v2"
                } else {
                    "v1"
                };
                r.current_version.as_deref() != Some(current)
            })
            .count();
        let input = resources.iter().map(|r| serde_json::json!({"kind":r.kind,"key":r.key,"url":r.url,"version":r.current_version})).collect::<Vec<_>>();
        (
            missing,
            irrelevant,
            stale,
            serde_json::to_vec(&input).unwrap().len(),
        )
    }
    for (name, task, target, required, expected_before, expected_after) in [
        (
            "server",
            Some("T-1"),
            "src/server/api.rs",
            vec!["a/b#3", "a/b#5", "a/b#7"],
            (1, 4, 2),
            (0, 0, 1),
        ),
        (
            "ui",
            None,
            "src/ui/main.ts",
            vec!["a/b#4", "a/b#5"],
            (0, 4, 2),
            (0, 0, 0),
        ),
    ] {
        let request = ContextSelectionRequest {
            cwd: "/one/main".into(),
            task_id: task.map(str::to_owned),
            paths: vec![target.into()],
        };
        let select = || {
            service
                .select_resources(&request)
                .unwrap()
                .into_iter()
                .filter(|entry| entry.selected)
                .map(|entry| entry.resource)
                .collect::<Vec<_>>()
        };
        let selected = select();
        assert_eq!(
            selected,
            select(),
            "fixed case must replay deterministically"
        );
        let before = metrics(&baseline, &required);
        let after = metrics(&selected, &required);
        assert_eq!((before.0, before.1, before.2), expected_before);
        assert_eq!((after.0, after.1, after.2), expected_after);
        assert!(after.3 < before.3);
        println!(
            "context-eval-v1 {name}: missing/irrelevant/stale/input_bytes baseline={before:?} selected={after:?}"
        );

        std::thread::scope(|scope| {
            let guard = service.version_check.lock().unwrap();
            let (sender, result) = std::sync::mpsc::channel();
            let (service, request) = (&service, &request);
            scope.spawn(move || {
                sender
                    .send(service.capture_turn_manifest(request, None))
                    .unwrap()
            });
            let completed = result.recv_timeout(std::time::Duration::from_secs(1));
            drop(guard);
            assert!(completed.unwrap().is_err());
        });
        let manifest = service
            .capture_turn_manifest(&request, None)
            .unwrap()
            .manifest;
        let approved = turn_context_items(&manifest);
        let approved_keys = approved
            .iter()
            .map(|item| item.key)
            .collect::<BTreeSet<_>>();
        assert_eq!(approved_keys, required.iter().copied().collect());
        assert!(approved.iter().all(|item| selected.iter().any(|resource| {
            resource.key == item.key
                && resource.current_version.as_deref() == Some(item.observed_version)
        })));
        let approved_bytes = serde_json::to_vec(&approved).unwrap().len();
        assert!(approved_bytes < after.3);
        println!(
            "context-turn {name}: selected documents={} approved bytes={approved_bytes}",
            approved.len()
        );

        let (query, distractor) = if name == "server" {
            ("장애 대응", 8)
        } else {
            ("화면 검토", 9)
        };
        attach_at(path(target), distractor);
        rename(scope("/one/wt", path(target)), distractor, "배포 일정");
        let scoped = metrics(&select(), &required);
        let hits = service.search_resources(&request, query).unwrap();
        assert!(hits.iter().all(|hit| hit.selected));
        assert_eq!(hits[0].reason, "user_pin");
        assert!(hits.iter().all(|hit| hit.resource.source == "agent"));
        let search = metrics(
            &hits.into_iter().map(|hit| hit.resource).collect::<Vec<_>>(),
            &required,
        );
        assert_eq!((scoped.0, scoped.1, scoped.2), (0, 1, after.2));
        assert_eq!(search, after);
        println!(
            "context-search {name}: missing/irrelevant/stale/input_bytes scoped={scoped:?} searched={search:?}"
        );
    }
    drop(service);
    std::fs::remove_dir_all(directory).unwrap();
}
