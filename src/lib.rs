/*
 * library crate가 실제 product wiring의 중심이다. bin wrappers는 거의 모두 여기로 진입하므로,
 * dead_code를 허용하면 "컴파일은 되지만 어떤 실행 경로에서도 연결되지 않은" adapter/service 조립이
 * 남을 수 있다. 이 crate root에서 끊어진 경계를 일찍 드러낸다.
 */
#![deny(dead_code)]

use anyhow::Context;
use std::io;

/*
 * adapter는 외부 입출력과 framework 의존성을 담는 가장자리다. CLI/admin API/Telegram은
 * 이쪽에서 request를 application service 호출로 바꾸고, outbound adapter는 app-server, DB,
 * filesystem 같은 실제 boundary를 port 뒤에 둔다.
 */
pub mod adapter;
// application은 use-case service와 port 계약을 둬 adapter가 domain을 직접 흔들지 않게 하는 중심층이다.
pub mod application;
// composition은 production process wiring root다. concrete outbound adapter는 여기서만 application port에 연결된다.
pub(crate) mod composition;
/*
 * core는 business hexagon 바깥의 inbound client 경계에 있는 UI 없는 runtime/coordinator다.
 * Inbound adapter는 command/event/snapshot 계약으로 core와 대화하고, composition이 core
 * effect를 application service로 해석한다. 따라서 core는 application service 구현을
 * import하거나 domain/outbound adapter를 대체하지 않는다.
 */
pub mod core;
// configuration owns the small, explicitly allow-listed operator settings surface.  Keeping it
// outside individual adapters prevents each entrypoint from inventing a different precedence
// rule for the same setting.
pub mod configuration;
// diagnostics는 CLI/app-server stdout을 오염시키지 않는 선택적 tracing JSONL 관측 hook이다.
pub mod diagnostics;
// domain은 planning/parallel-mode의 상태 전이와 값 객체를 framework 없이 표현하는 가장 안쪽 계층이다.
pub(crate) use akra_domain::domain;
// Gateway 의 로컬 IPC 이름은 listener 와 Rust 클라이언트가 같이 쓴다.
pub(crate) mod gateway_endpoint;
// Windows file identity와 owner-only DACL 처리는 trace/planning 같은 private stores가 공유한다.
#[cfg(windows)]
pub(crate) mod private_fs;
// private_directory는 gateway 실행 디렉터리처럼 현재 사용자 전용이어야 하는 디렉터리를 만든다.
pub(crate) mod private_directory;
// SQLite 파일과 sidecar의 소유권·identity 경계를 공유한다.
pub(crate) mod private_sqlite;
// 저장소와 환경변수에 독립적인 OS 사용자 데이터 경로를 고른다.
pub(crate) mod private_ipc;
pub(crate) mod stable_user_data_root;
// 사용자 자원(Akra 홈, Codex 홈, Gateway profile)의 위치는 실행 파일의 시작점이 한 번 정한다.
pub(crate) mod runtime_roots;
// process liveness is shared by durable local leases that must not reclaim a live owner.
pub(crate) mod process_liveness;
pub(crate) mod shutdown;
// secure_fs는 설정과 파일 저장소가 함께 쓰는 고정된 경로의 원자적 읽기·쓰기다.
pub(crate) mod secure_fs;
// workspace_layout_migration 은 커널 잠금 아래에서 `.codex-exec-loop/`를 `.akra/`로 옮긴다 (#2588).
pub(crate) mod workspace_layout_migration;
// git_subprocess는 host-owned Git 명령의 repository/config/environment 격리를 강제한다.
pub(crate) mod git_execution_guard;
pub(crate) mod git_subprocess;
// panic_observation은 민감 작업 worker의 panic payload만 가리고 일반 panic은 기존 hook으로 위임한다.
pub(crate) mod panic_observation;
// subprocess는 외부 CLI 경계의 non-interactive timeout 실행을 모은 crate-private helper다.
pub(crate) mod subprocess;
// trusted executable resolution pins host-owned tools before any repository-controlled PATH entry can run.
#[cfg(test)]
pub(crate) mod test_utils;
pub(crate) mod trusted_executable;

/// Every executable calls this once, first in its start point. `run` calls it for the `akra` binaries.
/// A process that skips it cannot open the user's planning authority store, Codex home, or Gateway.
pub fn install_runtime_roots() -> anyhow::Result<()> {
    runtime_roots::install(runtime_roots::RuntimeRoots {
        akra_home: configuration::akra_home_dir,
        codex_home: || {
            adapter::outbound::app_server::cloud_upstream::codex_auth_path()?
                .parent()
                .map(std::path::Path::to_path_buf)
                .context("Codex home is unknown")
        },
        #[cfg(windows)]
        gateway_profile_id: || Ok(composition::provider_credentials::profile()?.id),
    })
}

// Embedded Gateway/relay bytes never pass through the operator CLI formatter.
pub fn run() -> anyhow::Result<i32> {
    install_runtime_roots()?;
    // Gateway 내부 명령은 운영자 설정과 CLI 출력 형식을 거치지 않는다.
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref()
        == Some(std::ffi::OsStr::new(
            adapter::inbound::gateway::EMBEDDED_GATEWAY_COMMAND,
        ))
        && args.next().is_none()
    {
        configuration::reject_removed_environment_variables()?;
        let _diagnostics_guards = diagnostics::init_from_env();
        tokio::runtime::Runtime::new()?
            .block_on(adapter::inbound::gateway::run_with_args(Vec::new()))?;
        return Ok(0);
    }
    if first.as_deref()
        == Some(std::ffi::OsStr::new(
            adapter::outbound::app_server::gateway_relay::GATEWAY_RELAY_COMMAND,
        ))
    {
        let endpoint = args
            .next()
            .context("the Gateway relay needs an endpoint")?
            .into_string()
            .map_err(|_| anyhow::anyhow!("the Gateway relay endpoint is not UTF-8"))?;
        return adapter::outbound::app_server::gateway_relay::run_relay(&endpoint);
    }
    // Claude Code runs this hook from the executable that holds the Gateway.
    if first.as_deref()
        == Some(std::ffi::OsStr::new(
            composition::claude_host::PERMISSION_COMMAND,
        ))
    {
        let directory = args
            .next()
            .context("the permission request needs a directory")?;
        composition::claude_host::run_permission_request(std::path::Path::new(&directory))?;
        return Ok(0);
    }
    let mut format =
        adapter::inbound::cli::output::Format::for_startup(std::env::args_os().skip(1));
    let result = (|| {
        configuration::reject_removed_environment_variables()?;
        let mut invocation = configuration::ParsedInvocation::parse(std::env::args_os().skip(1))?;
        format = adapter::inbound::cli::output::Format::parse(&mut invocation.command_args)?;
        run_operator(invocation, format)
    })();
    match result {
        Ok(code) => Ok(code),
        Err(error) => format.error(error, &mut io::stdout()),
    }
}

fn run_operator(
    invocation: configuration::ParsedInvocation,
    format: adapter::inbound::cli::output::Format,
) -> anyhow::Result<i32> {
    /*
     * Configuration inspection is explicitly non-mutating.  Dispatch it before
     * startup resolution so `--help` and `akra config path/list/get/doctor`
     * cannot create `${AKRA_HOME}/config.toml` as a side effect. `akra mcp` uses only the
     * user-level MCP hub, so an agent can run it outside any repository.
     */
    if invocation.is_help_only()
        || invocation.is_configuration_command()
        || invocation.is_mcp_hub_command()
        || invocation
            .command_args
            .first()
            .is_some_and(|command| adapter::inbound::cli::is_planning_recovery_command(command))
        || invocation.command_args.first().is_some_and(|command| {
            // Reject the retired command without initializing a workspace or a Gateway.
            command == std::ffi::OsStr::new("tui")
                || command == std::ffi::OsStr::new("describe")
                || command == std::ffi::OsStr::new("kernel")
                || command == std::ffi::OsStr::new("evidence")
                || command == std::ffi::OsStr::new("web")
                || command == std::ffi::OsStr::new("gateway")
        })
    {
        return format.dispatch(invocation, &mut io::stdout());
    }

    let cwd = std::env::current_dir().context("failed to resolve working directory")?;
    let resolved_config =
        configuration::ConfigurationService::resolve_for_startup(&cwd, &invocation.overrides)?;
    configuration::install_process_config(resolved_config)?;
    let _diagnostics_guards = diagnostics::init_from_env();
    tracing::info!(
        cwd = ?std::env::current_dir().ok(),
        debug_assertions = cfg!(debug_assertions),
        arg_count = std::env::args_os().count(),
        "akra_process_started"
    );
    diagnostics::event_log::emit_lazy("akra_process_started", || {
        serde_json::json!({
            "cwd": std::env::current_dir()
                .ok()
                .map(|path| path.to_string_lossy().into_owned()),
            "debug_assertions": cfg!(debug_assertions),
            "arg_count": std::env::args_os().count(),
        })
    });
    format.dispatch(invocation, &mut io::stdout())
}
