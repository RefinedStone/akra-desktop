use std::ffi::OsString;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/*
 * 시험의 git 명령이다. 시험을 돌린 셸의 `GIT_*` 를 물려받지 않는다. git hook 이나 일부 에이전트 환경은 `GIT_DIR`
 * 같은 값을 내보낸다. 그 값이 남으면 `git -C <시험 폴더>` 도 시험 폴더가 아니라 그 저장소를 가리켜서, 시험의
 * `init`, `config user.*`, `commit`, `reset` 이 실제 작업 저장소에 실행된다. 이 저장소의 커밋 123 개가 시험 신원
 * (`Akra Test <akra@example.invalid>`)으로 나간 원인이다. production 은 `git_subprocess` 가 같은 규칙으로 막는다.
 *
 * 파일 감시(`core.fsmonitor`)도 끈다. 개발자의 전역 git 설정에 그 값이 켜져 있으면 시험이 만드는 임시 저장소마다
 * `git fsmonitor--daemon` 이 뜨고, 임시 폴더를 지운 뒤에도 남는다. 한 개발 기기에 데몬이 약 970개 쌓여 git 명령이
 * 멈췄다. production 의 git 도 같은 값을 끈다 (`git_subprocess`).
 */
pub fn git_command() -> Command {
    git_command_with_inherited(std::env::vars_os())
}

fn git_command_with_inherited(
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
) -> Command {
    // 시험 저장소는 planning 저장소를 여는 시험이 쓴다.
    install_test_runtime_roots();
    let mut command = Command::new("git");
    for (name, _) in inherited {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(name);
        }
    }
    for (name, value) in TEST_GIT_CONFIG_ENVIRONMENT {
        command.env(name, value);
    }
    command
}

/// 시험의 git 에 주는 설정이다. 저장소의 설정 파일을 바꾸지 않고 이 명령에만 적용된다.
const TEST_GIT_CONFIG_ENVIRONMENT: [(&str, &str); 3] = [
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
    ("GIT_CONFIG_VALUE_0", "false"),
];

pub fn platform_safe_temp_dir() -> PathBuf {
    install_test_runtime_roots();
    let temp_dir = std::env::temp_dir();
    #[cfg(target_os = "macos")]
    {
        // macOS exposes /var as a symlink to /private/var; NOFOLLOW fixtures need
        // the physical path. Other platforms must retain their native spelling:
        // Windows canonicalization adds a \\?\ prefix that Git for Windows rejects.
        std::fs::canonicalize(&temp_dir).unwrap_or(temp_dir)
    }
    #[cfg(not(target_os = "macos"))]
    temp_dir
}

/// 시험이 실행할 스크립트를 만든다. 이 프로세스가 직접 쓰면, 그 사이 다른 시험 스레드가 fork 한 자식이 쓰기 fd 를 잠깐
/// 물려받아 스크립트의 실행이 ETXTBSY 로 실패한다. 그래서 파일은 자식 프로세스가 쓴다.
#[cfg(unix)]
pub fn write_executable_script(folder: &Path, name: &str, body: &str) -> PathBuf {
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt;

    let path = folder.join(name);
    let mut writer = Command::new("/bin/sh")
        .args(["-c", "exec /bin/cat > \"$1\"", "sh"])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("the script writer should start");
    writer
        .stdin
        .take()
        .expect("the script writer should have an input")
        .write_all(body.as_bytes())
        .expect("the script should be sent");
    assert!(
        writer
            .wait()
            .expect("the script writer should end")
            .success()
    );
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .expect("the script should be executable");
    path
}

/// 단위 시험의 사용자 자원 위치이다. 실제 Akra 홈, Codex 홈, Gateway 대신 임시 값을 정한다 (plan 50 §6.1).
/// 저장소나 Gateway 클라이언트를 지나는 시험과 fixture 가 부른다. 값은 프로세스에 하나이고 여러 번 불러도 같다.
pub fn install_test_runtime_roots() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        // 위치보다 먼저 적는다. 위치를 본 다른 thread 는 단위 시험이라는 것도 본다.
        IS_UNIT_TEST.store(true, Ordering::SeqCst);
        crate::runtime_roots::install(crate::runtime_roots::RuntimeRoots {
            akra_home: || Ok(test_akra_home()),
            codex_home: || Ok(test_akra_home().join("codex-home")),
            // 아무도 듣지 않는 pipe 이름이 된다.
            #[cfg(windows)]
            gateway_profile_id: || Ok("0".repeat(64)),
        })
        .expect("only this helper sets the runtime roots of the unit tests");
    });
}

static IS_UNIT_TEST: AtomicBool = AtomicBool::new(false);

/// 단위 시험이 사용자의 Akra 홈 대신 쓰는 홈이다. 위치를 정하지 않은 프로세스는 오류를 받는다. `cargo test` 가 함께 만든
/// 실행 파일은 실제 위치를 정하므로 `None` 이다. 설정은 폴더의 권한을 검사하므로 저장소들이 함께 쓰는
/// `test_akra_home` 과 나눈다.
pub fn unit_test_user_home() -> anyhow::Result<Option<PathBuf>> {
    crate::runtime_roots::ensure_installed()?;
    // macOS 의 임시 폴더는 길어서 그 아래의 Unix socket 이 길이 제한을 넘는다.
    let base = if cfg!(target_os = "macos") {
        PathBuf::from("/private/tmp")
    } else {
        std::env::temp_dir()
    };
    Ok(IS_UNIT_TEST
        .load(Ordering::SeqCst)
        .then(|| base.join(".akra").join("user")))
}

/*
 * macOS는 temp_dir를 /private/var 같은 물리 경로의 symlink로 제공한다.
 * authority store는 SQLITE_OPEN_NOFOLLOW로 경로 전체의 symlink 구성요소를
 * 거부하므로, 테스트 루트도 물리 경로로 정규화해야 연결이 가능하다.
 */
fn test_akra_home() -> PathBuf {
    platform_safe_temp_dir().join(".akra").join("tests")
}

pub fn process_environment_mutex() -> &'static Mutex<()> {
    static PROCESS_ENVIRONMENT_MUTEX: Mutex<()> = Mutex::new(());
    &PROCESS_ENVIRONMENT_MUTEX
}

/// Opt-in native fixture phase timings; no command arguments, paths, or environment values are logged.
/// Spans can be nested or run on separate threads, so their totals are not additive wall time.
pub struct NativeTestTimer {
    label: &'static str,
    started: Option<std::time::Instant>,
}

impl NativeTestTimer {
    pub fn new(label: &'static str) -> Self {
        Self {
            label,
            started: std::env::var_os("AKRA_NATIVE_TEST_TIMINGS")
                .map(|_| std::time::Instant::now()),
        }
    }
}

impl Drop for NativeTestTimer {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            eprintln!(
                "[native-profile] {} {}",
                self.label,
                started.elapsed().as_micros()
            );
        }
    }
}

pub fn json_payload_contains(value: &serde_json::Value, needle: &str) -> bool {
    match value {
        serde_json::Value::String(value) => value.contains(needle),
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| json_payload_contains(value, needle)),
        serde_json::Value::Object(values) => values
            .values()
            .any(|value| json_payload_contains(value, needle)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 위치는 프로세스에 하나이고 환경은 모든 시험이 함께 쓴다. 그래서 자식 프로세스에서 보고, 사용자의 홈도 가짜로 준다.
    #[test]
    fn a_unit_test_never_selects_the_home_of_the_user() {
        const USER: &str = "AKRA_TEST_USER_HOME";
        let Some(user) = std::env::var_os(USER).map(PathBuf::from) else {
            let user = platform_safe_temp_dir().join("akra-test-user");
            std::fs::create_dir_all(user.join(".akra")).unwrap();
            let alias = if cfg!(windows) { ".AKRA" } else { "link" };
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(".akra", user.join(alias));
            for akra_home in [None, Some(".akra"), Some(alias), Some("own")] {
                let mut child = Command::new(std::env::current_exe().unwrap());
                child
                    .args([
                        "--exact",
                        "test_utils::tests::a_unit_test_never_selects_the_home_of_the_user",
                    ])
                    .env(USER, &user)
                    .env("HOME", &user)
                    .env("USERPROFILE", &user)
                    .env_remove("AKRA_HOME");
                if let Some(folder) = akra_home {
                    child.env("AKRA_HOME", user.join(folder));
                }
                let output = child.output().unwrap();
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success() && stdout.contains("1 passed"),
                    "{akra_home:?}: {stdout}"
                );
            }
            return;
        };
        let select = crate::configuration::akra_home_dir;
        let own = user.join("own");
        let is_own = std::env::var_os("AKRA_HOME").is_some_and(|home| own == PathBuf::from(home));
        assert_eq!(select().ok(), is_own.then(|| own.clone()));
        install_test_runtime_roots();
        let test_home = unit_test_user_home().unwrap().unwrap();
        assert!(!test_home.starts_with(&user));
        assert_eq!(select().unwrap(), if is_own { own } else { test_home });
    }

    #[test]
    fn test_git_commands_drop_inherited_repository_routing() {
        let inherited = [
            ("GIT_DIR", "/real/work/repository/.git"),
            ("Git_Work_Tree", "/real/work/repository"),
            ("GIT_INDEX_FILE", "/real/work/repository/.git/index"),
            ("GIT_CONFIG_GLOBAL", "/real/home/.gitconfig"),
            ("HOME", "/home/operator"),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));

        let command = git_command_with_inherited(inherited);
        let removed = command
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        for routing in [
            "GIT_DIR",
            "Git_Work_Tree",
            "GIT_INDEX_FILE",
            "GIT_CONFIG_GLOBAL",
        ] {
            assert!(
                removed.contains(&routing.to_string()),
                "{routing} must not reach test git"
            );
        }
        assert!(
            !removed.contains(&"HOME".to_string()),
            "test git keeps the user's home"
        );
    }

    #[test]
    fn test_git_turns_the_file_monitor_off_even_when_the_shell_configures_git() {
        // A developer's global `core.fsmonitor=true` starts one daemon per fixture repository. The test
        // git sets the value for its own process, also when the shell passes its own GIT_CONFIG_* values.
        let inherited = [
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
            ("GIT_CONFIG_VALUE_0", "true"),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));

        let command = git_command_with_inherited(inherited);
        let set = command
            .get_envs()
            .filter_map(|(name, value)| {
                Some((
                    name.to_string_lossy().into_owned(),
                    value?.to_string_lossy().into_owned(),
                ))
            })
            .collect::<Vec<_>>();

        assert_eq!(
            set,
            [
                ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
                ("GIT_CONFIG_KEY_0".to_string(), "core.fsmonitor".to_string()),
                ("GIT_CONFIG_VALUE_0".to_string(), "false".to_string()),
            ]
        );
    }
}
