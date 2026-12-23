/*
 * admin API는 axum 서버를 띄우는 별도 inbound process라 Tokio runtime이 entrypoint에서
 * 필요하다. CLI의 `akra admin` 경로와 달리 이 bin은 곧바로 admin_api adapter로 들어가
 * 현재 workspace 기준의 planning admin surface를 연다.
 */
#[tokio::main]
async fn main() -> std::process::ExitCode {
    if let Err(error) = akra_ade::install_runtime_roots()
        .and_then(|()| akra_ade::configuration::reject_removed_environment_variables())
    {
        eprintln!("{error:#}");
        return std::process::ExitCode::FAILURE;
    }
    let _diagnostics_guards = akra_ade::diagnostics::init_from_env();
    tracing::info!(
        cwd = ?std::env::current_dir().ok(),
        debug_assertions = cfg!(debug_assertions),
        arg_count = std::env::args_os().count(),
        "akra_admin_process_started"
    );
    /*
     * run_from_env() 아래에서 args/env, workspace canonicalization, facade wiring, HTTP bind가
     * 모두 수행된다. bin wrapper는 그 결과를 process contract로만 변환해 systemd나 shell script가
     * startup 실패를 일반 code 1로 감지하게 한다.
     */
    let exit_code = match akra_ade::adapter::inbound::admin_api::run_from_env().await {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error:#}");
            1
        }
    };

    // Return an exit status instead of process::exit so the trace WorkerGuard flushes.
    std::process::ExitCode::from(exit_code as u8)
}
