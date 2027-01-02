use crate::adapter::outbound::git::history::*;
use crate::application::port::inbound::git_graph_port::{GitGraphPageRequest, GitGraphPort};
use crate::application::service::git_graph::GitGraphService;
use crate::domain::git_graph::filter::{BranchScope, GraphFilter};
use crate::test_utils::git_command;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

fn git(directory: &Path, args: &[&str]) {
    let status = git_command()
        .args(args)
        .current_dir(directory)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("git should run");
    assert!(status.success(), "git {args:?} failed");
}

fn commit(directory: &Path, subject: &str) {
    git(
        directory,
        &["commit", "--quiet", "--allow-empty", "-m", subject],
    );
}

fn temp_repository(label: &str) -> PathBuf {
    let directory = crate::test_utils::platform_safe_temp_dir()
        .join(format!("akra-git-history-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn initialize(directory: &Path) {
    git(directory, &["init", "--quiet", "--initial-branch", "main"]);
    git(directory, &["config", "user.name", "Akra Test"]);
    git(
        directory,
        &["config", "user.email", "akra-test@example.com"],
    );
}

fn head_sha(directory: &Path) -> String {
    let output = git_command()
        .args(["rev-parse", "HEAD"])
        .current_dir(directory)
        .output()
        .expect("git should run");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn literal_path_author_scope_and_cursor_share_one_filtered_walk() {
    let directory = temp_repository("paged-filter");
    initialize(&directory);
    let cwd = directory.display().to_string();
    let selected = "[a].txt";
    let mut matches = Vec::new();
    for (name, text) in [
        (selected, "one"),
        ("a.txt", "wrong literal"),
        (selected, "two"),
    ] {
        std::fs::write(directory.join(name), text).unwrap();
        git(&directory, &["add", name]);
        commit(&directory, text);
        if name == selected {
            matches.push(head_sha(&directory));
        }
    }
    git(&directory, &["switch", "-c", "other"]);
    std::fs::write(directory.join(selected), "third").unwrap();
    git(&directory, &["add", selected]);
    commit(&directory, "off branch");
    git(&directory, &["switch", "main"]);
    let service = GitGraphService::new(Arc::new(GitHistoryAdapter));
    let filter = GraphFilter {
        branch: BranchScope::Thread,
        path: selected.into(),
        author: "Akra Test".into(),
        hide: true,
        ..Default::default()
    };
    let page = |limit, cursor, filter| {
        service
            .graph_page(GitGraphPageRequest {
                repository_dir: cwd.clone(),
                limit: Some(limit),
                cursor,
                filter,
            })
            .unwrap()
    };
    let first = page(1, None, filter.clone());
    assert_eq!(first.rows[0].id, matches[1]);
    assert_eq!(first.rows[0].lane, 0);
    assert!(first.rows[0].lanes_out.is_empty());
    let second = page(1, first.next.clone(), filter.clone());
    assert_eq!(second.rows[0].id, matches[0]);
    assert_eq!(second.rows[0].lane, 0);
    assert!(second.next.is_none());
    let highlight = GraphFilter {
        hide: false,
        ..filter
    };
    assert!(page(1, first.next, highlight.clone()).stale);
    let full = page(10, None, highlight);
    assert_eq!(full.rows.len(), 4);
    for row in full.rows {
        assert_eq!(!row.outside_filter, matches.contains(&row.id));
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn metadata_highlights_match_the_hide_stream_on_each_visible_page() {
    let directory = temp_repository("metadata-filter");
    initialize(&directory);
    let cwd = directory.display().to_string();
    commit(&directory, "match beyond first page");
    let older_match = head_sha(&directory);
    git(
        &directory,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "--author=Different Person <different@example.invalid>",
            "-m",
            "match from different author",
        ],
    );
    let wrong_author = head_sha(&directory);
    commit(&directory, "unrelated message");
    let nonmatch = head_sha(&directory);
    commit(&directory, "MATCH in subject");
    let newer_match = head_sha(&directory);
    let service = GitGraphService::new(Arc::new(GitHistoryAdapter));
    let filter = GraphFilter {
        author: "akra test".into(),
        message: "match".into(),
        ..Default::default()
    };
    let page = |cursor, hide| {
        service
            .graph_page(GitGraphPageRequest {
                repository_dir: cwd.clone(),
                limit: Some(2),
                cursor,
                filter: GraphFilter {
                    hide,
                    ..filter.clone()
                },
            })
            .unwrap()
    };
    let first = page(None, false);
    let second = page(first.next, false);
    let highlights = first
        .rows
        .into_iter()
        .chain(second.rows)
        .map(|row| (row.id, row.outside_filter))
        .collect::<Vec<_>>();
    assert_eq!(
        highlights,
        [
            (newer_match.clone(), false),
            (nonmatch, true),
            (wrong_author, true),
            (older_match.clone(), false),
        ]
    );
    assert_eq!(
        page(None, true)
            .rows
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [newer_match, older_match]
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn hidden_parents_do_not_accumulate_lanes_in_metadata_filtered_pages() {
    let directory = temp_repository("hidden-parent-lanes");
    initialize(&directory);
    let cwd = directory.display().to_string();
    let mut expected = Vec::new();
    let mut parent = None;
    for index in 0..40 {
        let subject = format!("{} {index}", if index % 2 == 0 { "keep" } else { "skip" });
        if index % 2 == 0 {
            commit(&directory, &subject);
        } else {
            git(
                &directory,
                &[
                    "commit",
                    "--quiet",
                    "--allow-empty",
                    "--author=Different Person <different@example.invalid>",
                    "-m",
                    &subject,
                ],
            );
        }
        let id = head_sha(&directory);
        if index % 2 == 0 {
            expected.push((id.clone(), parent.iter().cloned().collect::<Vec<String>>()));
        }
        parent = Some(id);
    }
    expected.reverse();
    let service = GitGraphService::new(Arc::new(GitHistoryAdapter));
    for filter in [
        GraphFilter {
            author: "Akra Test".into(),
            hide: true,
            ..Default::default()
        },
        GraphFilter {
            message: "keep".into(),
            hide: true,
            ..Default::default()
        },
    ] {
        let mut cursor = None;
        let mut seen = Vec::new();
        loop {
            let page = service
                .graph_page(GitGraphPageRequest {
                    repository_dir: cwd.clone(),
                    limit: Some(5),
                    cursor,
                    filter: filter.clone(),
                })
                .unwrap();
            assert!(!page.stale);
            for row in page.rows {
                assert_eq!(row.lane, 0, "hidden parents must not reserve a lane");
                assert!(row.lanes_in.is_empty());
                assert!(row.lanes_out.is_empty());
                assert!(row.lanes_through.is_empty());
                seen.push((row.id, row.parents));
            }
            cursor = page.next;
            match &cursor {
                Some(next) => assert_eq!(next.lanes.lane_count(), 0),
                None => break,
            }
        }
        assert_eq!(seen, expected, "rows retain the actual hidden parent IDs");
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn hide_layout_preserves_visible_merge_parents_beyond_the_page_sentinel() {
    let directory = temp_repository("filtered-merge-lanes");
    initialize(&directory);
    let output = |args: &[&str]| {
        let result = git_command()
            .args(args)
            .current_dir(&directory)
            .output()
            .unwrap();
        assert!(result.status.success(), "git {args:?} failed");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    let tree = output(&["write-tree"]);
    let create = |subject: &str, parents: &[&str]| {
        let mut args = vec!["commit-tree", tree.as_str(), "-m", subject];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        output(&args)
    };
    let root = create("keep root", &[]);
    let left = create("keep left", &[&root]);
    let hidden = create("skip hidden", &[&root]);
    let right = create("keep right", &[&root]);
    let merge = create("keep merge", &[&left, &hidden, &right]);
    git(&directory, &["update-ref", "HEAD", &merge]);
    let service = GitGraphService::new(Arc::new(GitHistoryAdapter));
    let page = |limit, cursor| {
        service
            .graph_page(GitGraphPageRequest {
                repository_dir: directory.display().to_string(),
                limit: Some(limit),
                cursor,
                filter: GraphFilter {
                    message: "keep".into(),
                    hide: true,
                    ..Default::default()
                },
            })
            .unwrap()
    };
    let first = page(1, None);
    assert_eq!(first.rows[0].id, merge);
    assert_eq!(
        first.rows[0].parents,
        [left.clone(), hidden.clone(), right.clone()]
    );
    assert_eq!(
        first.rows[0].lanes_out.len(),
        2,
        "only the hidden parent is omitted"
    );
    assert_eq!(first.next.as_ref().unwrap().lanes.lane_count(), 2);
    let mut rows = first.rows;
    let mut cursor = first.next;
    while cursor.is_some() {
        let next = page(1, cursor);
        assert!(!next.stale);
        rows.extend(next.rows);
        cursor = next.next;
    }
    assert_eq!(
        rows,
        page(20, None).rows,
        "page size must not change the graph"
    );
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|row| row.id != hidden));
    for id in [left, right] {
        assert!(
            !rows
                .iter()
                .find(|row| row.id == id)
                .unwrap()
                .lanes_in
                .is_empty()
        );
    }
    assert_eq!(rows.last().unwrap().id, root);
    std::fs::remove_dir_all(directory).unwrap();
}
