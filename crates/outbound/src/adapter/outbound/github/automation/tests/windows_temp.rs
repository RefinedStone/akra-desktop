use super::super::{IsolatedGithubNetworkContext, validate_private_directory};
use super::{GitFixture, path_str};
use std::fs;
use std::path::PathBuf;
use std::sync::Barrier;

struct OwnedRoot(PathBuf);
impl Drop for OwnedRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn concurrent_git_only_contexts_keep_the_shared_temp_boundary_private() {
    let _environment = super::github_script_lock().lock().unwrap();
    let fixture = GitFixture::new("concurrent-private-contexts");
    let _cleanup = OwnedRoot(fixture.repo.parent().unwrap().to_path_buf());
    let barrier = Barrier::new(4);
    std::thread::scope(|scope| {
        let workers = (0..4)
            .map(|worker| {
                let fixture = &fixture;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for iteration in 0..4 {
                        let context = IsolatedGithubNetworkContext::for_git(
                            path_str(&fixture.repo),
                            path_str(&fixture.remote),
                        )
                        .unwrap_or_else(|error| {
                            panic!("worker={worker}, iteration={iteration}: {error:#}");
                        });
                        validate_private_directory(&context.root).unwrap();
                        let path = context.root.clone();
                        drop(context);
                        assert!(!path.exists(), "only the owned context should be cleaned");
                    }
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            worker
                .join()
                .expect("Git-only context worker should finish");
        }
    });
}

#[test]
fn isolated_github_commands_restore_only_the_os_system_root_for_windows_dns() {
    let fixture = GitFixture::new("windows-dns");
    let _cleanup = OwnedRoot(fixture.repo.parent().unwrap().to_path_buf());
    let tools =
        super::super::TrustedGithubExecutables::resolve_for_git(path_str(&fixture.repo)).unwrap();
    let mut command = std::process::Command::new(&tools.git);
    command.env_clear().env("SystemRoot", &fixture.repo);
    tools.configure_minimal_environment(&mut command);
    let vars: std::collections::HashMap<_, _> = command
        .get_envs()
        .filter_map(|(key, value)| value.map(|value| (key, value)))
        .collect();
    let root = PathBuf::from(vars[std::ffi::OsStr::new("SystemRoot")]);
    assert!(root.join("System32").join("kernel32.dll").is_file());
    assert_ne!(root, fixture.repo);
    assert!(!vars.contains_key(std::ffi::OsStr::new("GIT_CONFIG_GLOBAL")));
}

#[test]
fn dedicated_python_checks_the_path_and_native_format_before_use() {
    use super::super::windows_python::checked_path;
    let fixture = GitFixture::new("dedicated-python");
    let _cleanup = OwnedRoot(fixture.repo.parent().unwrap().to_path_buf());
    let path = fixture.repo.join("python.exe");
    assert_eq!(checked_path(&path, &fixture.repo).unwrap(), None);
    fs::write(&path, b"not an interpreter").unwrap();
    assert!(checked_path(&path, &fixture.repo).is_err());

    // Use an existing trusted native executable to exercise the successful path on
    // Windows CI without installing Python. No process is started.
    let tools =
        super::super::TrustedGithubExecutables::resolve_for_git(path_str(&fixture.repo)).unwrap();
    let native = PathBuf::from(
        crate::trusted_executable::windows_process_argument_path(&tools.git).unwrap(),
    );
    assert_eq!(checked_path(&native, &fixture.repo).unwrap(), Some(native));
}
