use super::super::fetch_commit_oid_isolated;
use super::*;

#[test]
fn exact_start_commit_fetch_imports_object_without_changing_any_ref() {
    let fixture = GitFixture::new("exact-start-fetch");
    git(&fixture.repo, &["push", "origin", "main"]);
    let root = fixture.repo.parent().unwrap();
    let publisher = root.join("publisher");
    git_in(
        root,
        &["clone", path_str(&fixture.remote), path_str(&publisher)],
    );
    git(&publisher, &["checkout", "-b", "dot/source", "origin/main"]);
    git(&publisher, &["config", "user.name", "RefinedStone"]);
    git(
        &publisher,
        &["config", "user.email", "chem.en.9273@gmail.com"],
    );
    fs::write(publisher.join("partial.txt"), "partial\n").unwrap();
    git(&publisher, &["add", "partial.txt"]);
    git(&publisher, &["commit", "-m", "Partial work"]);
    git(&publisher, &["push", "origin", "dot/source"]);
    let sha = git_stdout(&publisher, &["rev-parse", "HEAD"]);
    let local_refs = git_stdout(&fixture.repo, &["show-ref"]);
    let remote_refs = git_stdout(&fixture.remote, &["show-ref"]);
    assert!(
        !crate::test_utils::git_command()
            .current_dir(&fixture.repo)
            .args(["cat-file", "-e", &sha])
            .status()
            .unwrap()
            .success()
    );

    let fetched =
        fetch_commit_oid_isolated(path_str(&fixture.repo), path_str(&fixture.remote), &sha)
            .expect("isolated exact fetch should import the unseen source commit");
    assert_eq!(fetched, sha);
    assert_eq!(git_stdout(&fixture.repo, &["show-ref"]), local_refs);
    assert_eq!(git_stdout(&fixture.remote, &["show-ref"]), remote_refs);
    git(
        &fixture.repo,
        &["cat-file", "-e", &format!("{sha}^{{commit}}")],
    );
}

#[test]
fn exact_start_commit_fetch_rejects_invalid_unavailable_and_noncommit_objects() {
    let fixture = GitFixture::new("exact-start-errors");
    git(&fixture.repo, &["push", "origin", "main"]);
    let tree = git_stdout(&fixture.repo, &["rev-parse", "HEAD^{tree}"]);
    git(
        &fixture.repo,
        &["commit", "--allow-empty", "-m", "Local only"],
    );
    let local_only = git_stdout(&fixture.repo, &["rev-parse", "HEAD"]);
    let refs = git_stdout(&fixture.repo, &["show-ref"]);
    for sha in [
        String::new(),
        "HEAD".into(),
        "--upload-pack=bad".into(),
        "f".repeat(40),
        tree,
        local_only,
    ] {
        assert!(
            fetch_commit_oid_isolated(path_str(&fixture.repo), path_str(&fixture.remote), &sha)
                .is_err(),
            "{sha}"
        );
        assert_eq!(git_stdout(&fixture.repo, &["show-ref"]), refs);
    }
}
