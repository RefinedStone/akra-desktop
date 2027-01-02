//! 이 시험은 library 를 일반 dependency 로 쓴다. 그래서 library 의 `cfg(test)` 가 꺼져 있다. 위치를 정하지 않은 프로세스는
//! 사용자의 Akra 홈과 Gateway 를 열지 않고 오류를 받아야 한다 (plan 50 §6.1).
use std::path::{Path, PathBuf};
use std::process::Command;

use akra_ade::adapter::inbound::gateway;
use akra_ade::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use akra_ade::application::port::outbound::planning_authority_port::PlanningAuthorityPort;

const NOT_SET: &str = "the runtime roots are not set for this process";
const WORKSPACE_ENV: &str = "AKRA_TEST_RUNTIME_ROOTS_WORKSPACE";

struct Sentinel(PathBuf);

impl Sentinel {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "akra-runtime-roots-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir(root.join("workspace")).unwrap();
        // macOS 의 임시 폴더는 symlink 이고 저장소는 symlink 를 거절한다. Windows 의 정규화는 `\\?\` 를 붙인다.
        #[cfg(unix)]
        let root = std::fs::canonicalize(root).unwrap();
        Self(root)
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    /// 사용자의 홈을 가짜 홈으로 바꾼 새 프로세스에서 시험 하나를 돌린다.
    fn run(&self, child: &str) {
        let home = self.home();
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", child, "--ignored"])
            .env(WORKSPACE_ENV, self.0.join("workspace"))
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("AKRA_HOME", home.join(".akra"))
            .env("CODEX_HOME", home.join(".codex"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

impl Drop for Sentinel {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn workspace() -> String {
    std::env::var(WORKSPACE_ENV).expect("only the parent test runs this child")
}

fn entries(path: &Path) -> usize {
    std::fs::read_dir(path).unwrap().count()
}

#[test]
fn a_process_without_the_roots_touches_no_home_and_no_gateway() {
    let sentinel = Sentinel::new("unset");
    sentinel.run("child_without_the_roots");
    assert_eq!(entries(&sentinel.home()), 0);
}

/// 대조군이다. 위치를 정하면 같은 호출이 가짜 홈에 저장소를 만든다. 그래서 위 시험의 빈 폴더는 증거가 된다.
#[test]
fn a_process_with_the_roots_uses_the_home_from_its_environment() {
    let sentinel = Sentinel::new("set");
    sentinel.run("child_with_the_roots");
    assert!(sentinel.home().join(".akra").join("projects").is_dir());
}

#[tokio::test]
#[ignore = "child process of a_process_without_the_roots_touches_no_home_and_no_gateway"]
async fn child_without_the_roots() {
    let workspace = workspace();
    let adapter = SqlitePlanningAuthorityAdapter::new();
    let location = adapter.resolve_authority_location(&workspace).unwrap_err();
    assert!(format!("{location:#}").contains(NOT_SET), "{location:#}");
    let write = adapter
        .reserve_next_official_refresh_order(&workspace)
        .unwrap_err();
    assert!(format!("{write:#}").contains(NOT_SET), "{write:#}");
    for args in [vec!["--print-endpoint"], vec!["web-runtime", "status"]] {
        let args = args.into_iter().map(String::from).collect();
        let gateway = gateway::run_with_args(args).await.unwrap_err();
        assert!(format!("{gateway:#}").contains(NOT_SET), "{gateway:#}");
    }
}

#[tokio::test]
#[ignore = "child process of a_process_with_the_roots_uses_the_home_from_its_environment"]
async fn child_with_the_roots() {
    akra_ade::install_runtime_roots().unwrap();
    assert!(akra_ade::install_runtime_roots().is_err());
    let adapter = SqlitePlanningAuthorityAdapter::new();
    adapter
        .reserve_next_official_refresh_order(&workspace())
        .unwrap();
    gateway::run_with_args(vec!["--print-endpoint".into()])
        .await
        .unwrap();
}

/// 데몬은 저장소를 여러 개 맡는다. 시작한 폴더가 아니라 물어본 저장소의 `.akra/config.toml` 이 전달 대상을 정한다.
#[test]
fn the_daemon_configuration_reads_the_project_file_of_each_repository() {
    let sentinel = Sentinel::new("daemon-config");
    sentinel.run("child_with_the_daemon_configuration");
}

#[test]
#[ignore = "child process of the_daemon_configuration_reads_the_project_file_of_each_repository"]
fn child_with_the_daemon_configuration() {
    let workspace = PathBuf::from(workspace());
    for (repository, branch) in [("one", "dev"), ("two", "release")] {
        let root = workspace.join(repository);
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir(root.join(".akra")).unwrap();
        let project = format!("[parallel]\nintegration_branch = \"{branch}\"\n");
        std::fs::write(root.join(".akra/config.toml"), project).unwrap();
    }
    akra_ade::install_runtime_roots().unwrap();
    akra_ade::configuration::install_daemon_config().unwrap();
    for (repository, branch) in [("one", "dev"), ("two", "release")] {
        let resolved = integration_branch(&workspace.join(repository));
        assert_eq!(resolved.as_deref(), Ok(branch));
    }
}

/// 읽지 못한 전역 설정은 전달을 멈춘다. 내장값 `prerelease` 로 보내지 않는다.
#[test]
fn an_unreadable_daemon_configuration_stops_the_delivery_target() {
    let sentinel = Sentinel::new("daemon-config-error");
    sentinel.run("child_with_an_unreadable_daemon_configuration");
}

#[test]
#[ignore = "child process of an_unreadable_daemon_configuration_stops_the_delivery_target"]
fn child_with_an_unreadable_daemon_configuration() {
    akra_ade::install_runtime_roots().unwrap();
    let home = akra_ade::configuration::akra_home_dir().unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.toml"), "[parallel\n").unwrap();
    assert!(akra_ade::configuration::install_daemon_config().is_err());
    let error = integration_branch(Path::new(&workspace())).unwrap_err();
    assert!(
        error.contains("could not read the Akra configuration"),
        "{error}"
    );
}

/// 데몬이 시작한 폴더를 떠나도, 그 저장소 안의 실행 파일은 계속 믿지 않는다.
#[test]
fn the_start_repository_stays_untrusted_after_the_daemon_leaves_it() {
    let sentinel = Sentinel::new("start-folder-trust");
    sentinel.run("child_that_leaves_its_start_folder");
}

#[test]
#[ignore = "child process of the_start_repository_stays_untrusted_after_the_daemon_leaves_it"]
fn child_that_leaves_its_start_folder() {
    let workspace = PathBuf::from(workspace());
    let start = workspace.join("repository/nested");
    std::fs::create_dir_all(&start).unwrap();
    std::fs::create_dir(workspace.join("repository/.git")).unwrap();
    let program = workspace.join("repository/bin/git");
    std::fs::create_dir(program.parent().unwrap()).unwrap();
    std::fs::write(&program, "").unwrap();
    let program = std::fs::canonicalize(program).unwrap();
    let run = workspace.join("run");
    std::fs::create_dir(&run).unwrap();
    std::env::set_current_dir(&start).unwrap();
    akra_native::trusted_executable::leave_start_folder(&run).unwrap();

    let current = std::env::current_dir().unwrap();
    assert!(akra_native::trusted_executable::path_is_repository_controlled(&program, &current));
    // 다른 저장소의 검사는 그 저장소의 경계를 쓴다.
    assert!(
        !akra_native::trusted_executable::path_is_repository_controlled(
            &program,
            &workspace.join("other")
        )
    );
}

/// 홈처럼 저장소가 아닌 폴더에서 시작한 데몬은 그 아래에 설치된 Git 을 믿을 수 있다.
#[test]
fn a_start_folder_outside_every_repository_is_no_boundary_after_the_daemon_leaves_it() {
    let sentinel = Sentinel::new("start-folder-home");
    sentinel.run("child_that_leaves_a_folder_without_a_repository");
}

#[test]
#[ignore = "child process of a_start_folder_outside_every_repository_is_no_boundary_after_the_daemon_leaves_it"]
fn child_that_leaves_a_folder_without_a_repository() {
    let workspace = PathBuf::from(workspace());
    let start = workspace.join("home");
    let program = start.join("bin/git");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(&program, "").unwrap();
    let program = std::fs::canonicalize(program).unwrap();
    let run = workspace.join("run");
    std::fs::create_dir(&run).unwrap();
    std::env::set_current_dir(&start).unwrap();
    akra_native::trusted_executable::leave_start_folder(&run).unwrap();

    let current = std::env::current_dir().unwrap();
    assert!(!akra_native::trusted_executable::path_is_repository_controlled(&program, &current));
}

fn integration_branch(repository: &Path) -> Result<String, String> {
    akra_ade::configuration::integration_branch::for_workspace(
        repository,
        |_| panic!("the snapshot decides"),
        |_| panic!("the snapshot decides"),
    )
}

/// 새 실행 파일이 설정을 잊으면 그 실행 파일의 첫 저장소 호출이 사용자 앞에서 실패한다. 그래서 여기서 먼저 막는다.
#[test]
fn every_executable_sets_the_roots_first() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut starts = vec![source.join("main.rs")];
    for entry in std::fs::read_dir(source.join("bin")).unwrap() {
        starts.push(entry.unwrap().path());
    }
    assert!(starts.len() >= 5, "missing executables: {starts:?}");
    for start in starts {
        let text = std::fs::read_to_string(&start).unwrap();
        let first = text.lines().find(|line| line.contains("akra_ade::"));
        assert!(
            first.is_some_and(|line| line.contains("akra_ade::run()")
                || line.contains("akra_ade::install_runtime_roots()")),
            "{} must set the runtime roots before it uses the library",
            start.display()
        );
    }
}
