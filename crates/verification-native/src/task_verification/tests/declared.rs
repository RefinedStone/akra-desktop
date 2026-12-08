use super::*;

fn prepare_grep(
    fixture: &Fixture,
    source: &TaskEvidenceTree,
) -> Result<PreparedVerification, Reason> {
    prepare(
        TaskVerificationPrepareRequest {
            recipe: TaskVerificationRecipe::RepoGitGrepV1,
            ..fixture.request(source)
        },
        &|| false,
    )
}

/// Manual smoke only: this invokes the real default-cancel local OS dialog.
/// The disposable repository has no remotes and contains only the fixture text.
#[test]
#[ignore = "requires an interactive native confirmation of the disposable fixture"]
fn native_dialog_can_approve_a_single_disposable_marker_check() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root.join(".akra")).unwrap();
    fs::write(fixture.root.join("marker.txt"), "qa-a01-marker\n").unwrap();
    fs::write(
        fixture.root.join(".akra/verify-grep.json"),
        br#"{"path":"marker.txt","literal":"qa-a01-marker"}"#,
    )
    .unwrap();
    fixture.commit();
    let prepared = prepare_grep(&fixture, &fixture.source()).unwrap();
    let (result, _, _) = executed(Box::new(prepared).run(&|| false));
    assert_eq!(
        result.outcome,
        TaskVerificationExecutionOutcome::Exited { exit_code: 0 }
    );
}

#[test]
fn approval_applies_to_the_exact_frozen_check_not_the_current_worktree() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root.join(".akra")).unwrap();
    let declaration = fixture.root.join(".akra/verify-grep.json");
    fs::write(
        &declaration,
        br#"{"path":"README.md","literal":"base text"}"#,
    )
    .unwrap();
    fixture.commit();
    let source = fixture.source();
    let prepared = prepare_grep(&fixture, &source).unwrap();
    let manifest = prepared.manifest.clone();
    fs::write(&declaration, br#"{"path":"README.md","literal":"absent"}"#).unwrap();
    fs::write(fixture.root.join("README.md"), "live file does not match").unwrap();

    let (result, _, _) = executed(prepared.run_with_consent(
        |command, confirmed, _, _| {
            assert_eq!(confirmed, &manifest);
            assert_ne!(command.get_current_dir().unwrap(), fixture.root);
            assert!(
                command
                    .get_current_dir()
                    .unwrap()
                    .read_dir()
                    .unwrap()
                    .next()
                    .is_none()
            );
            let args = command.get_args().collect::<Vec<_>>();
            assert!(
                args.ends_with(
                    &[
                        "grep",
                        "--quiet",
                        "--no-textconv",
                        "--fixed-strings",
                        "-e",
                        "base text",
                        &source.tree_sha,
                        "--",
                        "README.md",
                    ]
                    .map(std::ffi::OsStr::new)
                )
            );
            Ok(())
        },
        &|| false,
    ));
    assert_eq!(
        result.outcome,
        TaskVerificationExecutionOutcome::Exited { exit_code: 0 }
    );
    fixture.commit();
    let updated = prepare_grep(&fixture, &fixture.source()).unwrap();
    assert_ne!(manifest.command_sha256, updated.manifest.command_sha256);
    let (result, _, _) = executed(updated.run_with_consent(|_, _, _, _| Ok(()), &|| false));
    assert_eq!(
        result.outcome,
        TaskVerificationExecutionOutcome::Exited { exit_code: 1 }
    );
}

#[test]
fn declined_declaration_cannot_produce_an_execution_observation() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root.join(".akra")).unwrap();
    fs::write(
        fixture.root.join(".akra/verify-grep.json"),
        br#"{"path":"README.md","literal":"base"}"#,
    )
    .unwrap();
    fixture.commit();
    let prepared = prepare_grep(&fixture, &fixture.source()).unwrap();
    assert!(matches!(
        prepared.run_with_consent(|_, _, _, _| Err(Reason::Cancelled), &|| false),
        TaskVerificationRunOutcome::NotRun {
            reason: Reason::Cancelled
        }
    ));
}

#[test]
fn declaration_cannot_select_a_program_environment_or_outside_input() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root.join(".akra")).unwrap();
    for value in [
        r#"{"path":"README.md","literal":"base","program":"sh"}"#,
        r#"{"path":"README.md","literal":"base","env":{"LANG":"C"}}"#,
        r#"{"path":"../README.md","literal":"base"}"#,
        r#"{"path":"README.md","literal":" \n "}"#,
    ] {
        fs::write(fixture.root.join(".akra/verify-grep.json"), value).unwrap();
        fixture.commit();
        assert!(matches!(
            prepare_grep(&fixture, &fixture.source()),
            Err(Reason::InvalidInput)
        ));
    }
}

#[test]
fn snapshot_compares_frozen_blobs_with_fixed_arguments_and_a_fresh_approval() {
    let f = Fixture::new();
    fs::create_dir(f.root.join(".akra")).unwrap();
    fs::write(
        f.root.join(".akra/verify-snapshot.json"),
        br#"{"actual":"result.txt","expected":"golden.txt"}"#,
    )
    .unwrap();
    fs::write(f.root.join("result.txt"), "same output").unwrap();
    fs::write(f.root.join("golden.txt"), "same output").unwrap();
    f.commit();
    let snapshot = || {
        prepare(
            TaskVerificationPrepareRequest {
                recipe: TaskVerificationRecipe::RepoSnapshotTestV1,
                ..f.request(&f.source())
            },
            &|| false,
        )
    };
    let prepared = snapshot().unwrap();
    let original = prepared.manifest.clone();
    fs::write(f.root.join("result.txt"), "changed output").unwrap();
    let (result, _, _) = executed(prepared.run_with_consent(
        |cmd, manifest, _, _| {
            assert_eq!(manifest, &original);
            let argv = cmd
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect::<Vec<_>>();
            let tree = &manifest.source.tree_sha;
            assert!(argv.ends_with(&[
                "diff",
                "--quiet",
                "--no-ext-diff",
                "--no-textconv",
                &format!("{tree}:golden.txt"),
                &format!("{tree}:result.txt"),
                "--"
            ]));
            Ok(())
        },
        &|| false,
    ));
    assert_eq!(
        result.outcome,
        TaskVerificationExecutionOutcome::Exited { exit_code: 0 }
    );
    f.commit();
    let updated = snapshot().unwrap();
    assert_ne!(original.command_sha256, updated.manifest.command_sha256);
    let (result, _, _) = executed(updated.run_with_consent(|_, _, _, _| Ok(()), &|| false));
    assert_eq!(
        result.outcome,
        TaskVerificationExecutionOutcome::Exited { exit_code: 1 }
    );
    fs::write(
        f.root.join(".akra/verify-snapshot.json"),
        br#"{"actual":"result.txt","expected":"result.txt"}"#,
    )
    .unwrap();
    f.commit();
    assert!(matches!(snapshot(), Err(Reason::InvalidInput)));
}

fn prepare_program(f: &Fixture) -> Result<PreparedVerification, Reason> {
    prepare(
        TaskVerificationPrepareRequest {
            recipe: TaskVerificationRecipe::RepoDeclaredCommandV1,
            ..f.request(&f.source())
        },
        &|| false,
    )
}

fn declare_program(f: &Fixture, declaration: &str) {
    fs::create_dir_all(f.root.join(".akra")).unwrap();
    fs::write(f.root.join(".akra/verify-command.json"), declaration).unwrap();
    f.commit();
}

#[test]
fn declared_program_runs_once_on_a_private_copy_of_the_frozen_source() {
    let f = Fixture::new();
    fs::write(f.root.join("golden.txt"), "same output\n").unwrap();
    fs::write(f.root.join("result.txt"), "same output\n").unwrap();
    declare_program(
        &f,
        r#"{"program":"git","args":["diff","--no-index","--quiet","--","golden.txt","result.txt"]}"#,
    );
    let prepared = prepare_program(&f).unwrap();
    let original = prepared.manifest.clone();
    assert_eq!(
        original.program_sha256.as_deref(),
        Some(environment::resolve_binary(&f.root).unwrap().sha256())
    );
    original.validate().unwrap();
    assert_eq!(original.program_name.as_deref(), Some("git"));
    // A query re-resolves the program; a different or missing program is not current.
    let runner = GitTaskVerificationRunnerAdapter::new();
    assert_eq!(
        runner.environment_fingerprint(&original).unwrap(),
        original.environment_sha256
    );
    let mut missing = original.clone();
    missing.program_name = Some("akra-no-such-program-2810".into());
    assert!(matches!(
        runner.environment_fingerprint(&missing),
        Err(Reason::Unavailable)
    ));
    // The live worktree changes after preparation; the approved copy does not.
    fs::write(f.root.join("result.txt"), "changed output\n").unwrap();
    let (result, _, _) = executed(prepared.run_with_consent(
        |command, manifest, _, _| {
            assert_eq!(manifest, &original);
            let cwd = command.get_current_dir().unwrap();
            assert_ne!(cwd, f.root);
            assert_eq!(fs::read(cwd.join("result.txt")).unwrap(), b"same output\n");
            assert!(Path::new(command.get_program()).is_absolute());
            let path = command
                .get_envs()
                .find(|(name, _)| *name == "PATH")
                .and_then(|(_, value)| value)
                .unwrap();
            let program = Path::new(command.get_program()).parent().unwrap();
            assert_eq!(path, environment::git_path(program).unwrap());
            Ok(())
        },
        &|| false,
    ));
    assert_eq!(
        result.outcome,
        TaskVerificationExecutionOutcome::Exited { exit_code: 0 }
    );
    f.commit();
    let changed = prepare_program(&f).unwrap();
    assert_ne!(original.source, changed.manifest.source);
    let (result, _, _) = executed(changed.run_with_consent(|_, _, _, _| Ok(()), &|| false));
    assert_eq!(
        result.outcome,
        TaskVerificationExecutionOutcome::Exited { exit_code: 1 }
    );
    let declined = prepare_program(&f).unwrap();
    assert!(matches!(
        declined.run_with_consent(|_, _, _, _| Err(Reason::Cancelled), &|| false),
        TaskVerificationRunOutcome::NotRun {
            reason: Reason::Cancelled
        }
    ));
}

#[test]
fn declared_program_output_over_the_stream_limit_is_not_a_complete_exit() {
    let f = Fixture::new();
    fs::write(f.root.join("empty.txt"), "").unwrap();
    fs::write(f.root.join("big.txt"), "x\n".repeat(700 * 1024)).unwrap();
    declare_program(
        &f,
        r#"{"program":"git","args":["diff","--no-index","--no-color","--","empty.txt","big.txt"]}"#,
    );
    let prepared = prepare_program(&f).unwrap();
    let (result, _, _) = executed(prepared.run_with_consent(|_, _, _, _| Ok(()), &|| false));
    assert_eq!(
        result.outcome,
        TaskVerificationExecutionOutcome::OutputLimit {}
    );
    assert!(!result.stdout.complete);
}

#[test]
fn declared_program_cannot_select_a_path_shell_text_environment_or_unsafe_tree() {
    let f = Fixture::new();
    for declaration in [
        r#"{"program":"/usr/bin/git","args":[]}"#,
        r#"{"program":"..\git","args":[]}"#,
        r#"{"program":".git","args":[]}"#,
        r#"{"program":"git","args":["--version"],"env":{"PATH":"/tmp"}}"#,
        r#"{"program":"git","args":["--version"],"cwd":"/"}"#,
        r#"{"program":"git","args":["line\nbreak"]}"#,
        r#"{"program":"git","args":[""]}"#,
        r#"{"program":"git"}"#,
    ] {
        declare_program(&f, declaration);
        assert!(
            matches!(prepare_program(&f), Err(Reason::InvalidInput)),
            "{declaration}"
        );
    }
    declare_program(&f, r#"{"program":"akra-no-such-program-2810","args":[]}"#);
    assert!(matches!(prepare_program(&f), Err(Reason::Unavailable)));

    declare_program(&f, r#"{"program":"git","args":["--version"]}"#);
    let blob = git(&f.root, &["hash-object", "-w", "README.md"]);
    let head = git(&f.root, &["rev-parse", "HEAD"]);
    for entry in [
        format!("120000,{blob},link"),
        format!("160000,{head},module"),
    ] {
        git(&f.root, &["update-index", "--add", "--cacheinfo", &entry]);
        git(&f.root, &["commit", "-qm", "unsafe entry"]);
        assert!(matches!(prepare_program(&f), Err(Reason::InvalidInput)));
        // With the entry already in the base, only the source copy check sees it.
        let (source, base) = (f.source(), git(&f.root, &["rev-parse", "HEAD"]));
        let request = TaskVerificationPrepareRequest {
            recipe: TaskVerificationRecipe::RepoDeclaredCommandV1,
            base_commit_sha: &base,
            ..f.request(&source)
        };
        assert!(matches!(
            prepare(request, &|| false),
            Err(Reason::InvalidInput)
        ));
        let path = entry.rsplit(',').next().unwrap();
        git(&f.root, &["rm", "-q", "--cached", path]);
        git(&f.root, &["commit", "-qm", "remove unsafe entry"]);
    }
    assert!(prepare_program(&f).is_ok());
}
