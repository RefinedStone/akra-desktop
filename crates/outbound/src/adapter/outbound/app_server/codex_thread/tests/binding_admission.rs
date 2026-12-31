use super::*;

#[test]
fn aliased_temporary_parent_preserves_the_exact_isolated_protocol_cwd() {
    let fixture = Fixture::new("completed");
    let physical_parent = fixture.0.root.join("physical-temp");
    let alias = fixture.0.root.join("aliased-temp");
    fs::create_dir(&physical_parent).unwrap();
    std::os::unix::fs::symlink(&physical_parent, &alias).unwrap();
    let directory = IsolatedDirectory::create_beneath(&alias).unwrap();
    assert_eq!(directory.root, fs::canonicalize(&directory.root).unwrap());
    assert!(directory.root.starts_with(&physical_parent));
    assert_eq!(directory.cwd.parent(), directory.home.parent());

    let (mut connection, _, home) = fixture.backend().connect_authenticated(&directory).unwrap();
    let (thread, _) = prepare_thread(
        &mut connection,
        &directory.cwd,
        &home,
        Some("fixture-model"),
        false,
        None,
        ISSUE_DRAFT_REVIEW_SKILL_TEXT,
    )
    .unwrap();
    assert_eq!(thread, "thread");
    assert!(fixture.calls().contains("thread/start"));
    assert!(!fixture.calls().contains("turn/start"));
}
