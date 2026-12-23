use super::*;
use crate::adapter::outbound::git::history::GitHistoryAdapter;
use crate::domain::git_graph::GitGraphLaneState;

struct Repository {
    directory: std::path::PathBuf,
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

impl Repository {
    fn new() -> Self {
        let directory = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-filter-budget-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let repo = Self { directory };
        repo.git(&["init", "--quiet", "--initial-branch", "main"]);
        repo.git(&["config", "user.name", "Akra Test"]);
        repo.git(&["config", "user.email", "akra-test@example.invalid"]);
        repo
    }

    fn cwd(&self) -> String {
        self.directory.as_path().to_string_lossy().into_owned()
    }

    fn git(&self, args: &[&str]) -> String {
        let output = crate::test_utils::git_command()
            .current_dir(self.directory.as_path())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "fixture git failed: {args:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit_file(&self, path: &str, text: &str) -> String {
        std::fs::write(self.directory.as_path().join(path), text).unwrap();
        self.git(&["add", "--", path]);
        self.git(&["commit", "--quiet", "-m", text]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn refs(&self) -> GitHistoryRefs {
        GitHistoryAdapter.read_refs(&self.cwd()).unwrap().unwrap()
    }

    fn rows(&self) -> Vec<GitGraphRow> {
        let mut lanes = GitGraphLaneState::default();
        GitHistoryAdapter
            .read_commits(&self.cwd(), true, 0, 100)
            .unwrap()
            .into_iter()
            .map(|commit| lanes.place(commit))
            .collect()
    }
}

fn selected_filter() -> GraphFilter {
    GraphFilter {
        branch: BranchScope::Thread,
        path: "[a].txt".into(),
        ..Default::default()
    }
}

fn read(
    repo: &Repository,
    filter: &GraphFilter,
    refs: &GitHistoryRefs,
    rows: &[GitGraphRow],
    cache: &Mutex<MatchCache>,
) -> HashSet<String> {
    matches_with_cache(
        &repo.cwd(),
        filter,
        refs,
        &rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        cache,
        100,
        Duration::from_secs(30),
    )
    .unwrap()
}

#[test]
fn completed_walk_is_reused_across_pages_without_changing_path_merge_membership() {
    let repo = Repository::new();
    repo.commit_file("[a].txt", "root selected");
    repo.git(&["switch", "--quiet", "-c", "side"]);
    let side = repo.commit_file("[a].txt", "side selected");
    repo.git(&["switch", "--quiet", "main"]);
    repo.commit_file("[a].txt", "main selected");
    repo.git(&[
        "merge",
        "--quiet",
        "--no-ff",
        "-s",
        "ours",
        "side",
        "-m",
        "discard side",
    ]);
    repo.commit_file("unrelated.txt", "outside path");
    let refs = repo.refs();
    let rows = repo.rows();
    let cache = Mutex::new(MatchCache::default());
    let filters = [
        GraphFilter {
            branch: BranchScope::All,
            ..selected_filter()
        },
        GraphFilter {
            branch: BranchScope::Local,
            ..selected_filter()
        },
        selected_filter(),
        GraphFilter {
            branch: BranchScope::Branch {
                name: "refs/heads/main".into(),
            },
            ..selected_filter()
        },
        GraphFilter {
            path: String::new(),
            author: "akra test".into(),
            message: "selected".into(),
            ..selected_filter()
        },
    ];
    for (index, filter) in filters.iter().enumerate() {
        let expected = super::super::page(&repo.cwd(), filter, &refs, 0..100)
            .unwrap()
            .into_iter()
            .map(|commit| commit.id)
            .collect::<HashSet<_>>();
        let uncached = read(&repo, filter, &refs, &rows, &cache);
        assert_eq!(uncached, expected);
        assert!(
            !uncached.contains(&rows[0].id),
            "a nonmatching page row must remain outside"
        );
        if !filter.path.is_empty()
            && (filter.branch == BranchScope::Thread
                || matches!(filter.branch, BranchScope::Branch { .. }))
        {
            assert!(
                !uncached.contains(&side),
                "the discarded merge side must remain outside this scope"
            );
        }
        let pages = rows
            .chunks(2)
            .flat_map(|page| read(&repo, filter, &refs, page, &cache))
            .collect::<HashSet<_>>();
        assert_eq!(
            pages, expected,
            "cache hits and the hide stream must have identical membership"
        );
        assert_eq!(
            cache.lock().unwrap().walks,
            index + 1,
            "paging must not restart the full walk"
        );
    }
}

#[test]
fn moved_refs_and_changed_filters_or_settings_do_not_reuse_stale_membership() {
    let repo = Repository::new();
    let first = repo.commit_file("[a].txt", "first selected");
    let refs = repo.refs();
    let cache = Mutex::new(MatchCache::default());
    let filter = selected_filter();
    assert_eq!(
        read(&repo, &filter, &refs, &repo.rows(), &cache),
        HashSet::from([first.clone()])
    );
    let second = repo.commit_file("[a].txt", "second selected");
    let new_refs = repo.refs();
    let rows = repo.rows();
    assert_eq!(
        read(&repo, &filter, &refs, &rows, &cache),
        HashSet::from([first.clone()])
    );
    assert_eq!(
        read(&repo, &filter, &new_refs, &rows, &cache),
        HashSet::from([first.clone(), second.clone()])
    );
    assert_eq!(cache.lock().unwrap().walks, 2);
    let fresh_cache = Mutex::new(MatchCache::default());
    assert_eq!(
        read(&repo, &filter, &refs, &rows, &fresh_cache),
        HashSet::from([first.clone()]),
        "a cache miss must use captured OIDs rather than the now-moving branch names"
    );
    let other_filter = GraphFilter {
        message: "second".into(),
        ..filter.clone()
    };
    assert_eq!(
        read(&repo, &other_filter, &new_refs, &rows, &cache),
        HashSet::from([second])
    );
    repo.git(&["config", "akra.testFilterCacheSetting", "changed"]);
    assert_eq!(read(&repo, &filter, &new_refs, &rows, &cache).len(), 2);
    assert_eq!(
        cache.lock().unwrap().walks,
        4,
        "settings are part of the cache identity"
    );
}

#[test]
fn shallow_and_grafted_histories_are_read_without_caching() {
    for shallow in [true, false] {
        let repo = Repository::new();
        let root = repo.commit_file("[a].txt", "root selected");
        repo.commit_file("[a].txt", "second selected");
        if shallow {
            std::fs::write(
                repo.directory.as_path().join(".git/shallow"),
                format!("{root}\n"),
            )
            .unwrap();
        } else {
            std::fs::write(repo.directory.as_path().join(".git/info/grafts"), "").unwrap();
        }
        let refs = repo.refs();
        let rows = repo.rows();
        let cache = Mutex::new(MatchCache::default());
        let first = read(&repo, &selected_filter(), &refs, &rows, &cache);
        assert_eq!(read(&repo, &selected_filter(), &refs, &rows, &cache), first);
        assert_eq!(cache.lock().unwrap().walks, 2);
        assert!(cache.lock().unwrap().entries.is_empty());
    }
}

#[test]
fn budget_and_result_limits_fail_without_returning_or_caching_partial_matches() {
    let repo = Repository::new();
    repo.commit_file("[a].txt", "first selected");
    repo.commit_file("[a].txt", "second selected");
    let refs = repo.refs();
    let rows = repo.rows();
    let cache = Mutex::new(MatchCache::default());
    let filter = selected_filter();
    let ids = rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
    let query = |limit, timeout| {
        matches_with_cache(&repo.cwd(), &filter, &refs, &ids, &cache, limit, timeout)
    };
    assert!(
        query(1, Duration::from_secs(30))
            .unwrap_err()
            .to_string()
            .contains("exceeds 1 matching commits")
    );
    assert!(
        cache.lock().unwrap().entries.is_empty(),
        "an incomplete walk is not a cache entry"
    );
    assert!(
        query(100, Duration::ZERO)
            .unwrap_err()
            .to_string()
            .contains("deadline")
    );
    assert!(cache.lock().unwrap().entries.is_empty());
    assert_eq!(query(100, Duration::from_secs(30)).unwrap().len(), 2);
    assert!(
        query(1, Duration::from_secs(30)).is_err(),
        "a cached result must still honor its result budget"
    );
    assert!(
        query(100, Duration::ZERO).is_err(),
        "a cache hit cannot hide an exhausted request deadline"
    );
}

#[test]
fn mutable_mailmaps_bypass_cache_and_keep_git_author_semantics() {
    let repo = Repository::new();
    let id = repo.commit_file("[a].txt", "selected");
    let refs = repo.refs();
    let rows = repo.rows();
    let cache = Mutex::new(MatchCache::default());
    let filter = GraphFilter {
        author: "Mapped Person".into(),
        ..selected_filter()
    };
    assert!(read(&repo, &filter, &refs, &rows, &cache).is_empty());
    let mailmap = repo.directory.join(".mailmap");
    std::fs::write(
        &mailmap,
        "Mapped Person <mapped@example.invalid> Akra Test <akra-test@example.invalid>\n",
    )
    .unwrap();
    assert_eq!(
        read(&repo, &filter, &refs, &rows, &cache),
        HashSet::from([id])
    );
    std::fs::write(
        &mailmap,
        "Different Person <different@example.invalid> Akra Test <akra-test@example.invalid>\n",
    )
    .unwrap();
    assert!(read(&repo, &filter, &refs, &rows, &cache).is_empty());
    assert_eq!(cache.lock().unwrap().walks, 3);
}
