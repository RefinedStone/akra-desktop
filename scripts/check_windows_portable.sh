#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${repo_root}"

target="x86_64-pc-windows-msvc"
shard=""
shard_args=()

case "${1:-}" in
  --changed)
    shift
    exec node scripts/agent-plan.mjs --run --target "${target}" "$@"
    ;;
  --full)
    shift
    if [[ "$#" -ne 0 ]]; then
      printf 'The full portable gate does not accept selective-plan arguments.\n' >&2
      exit 2
    fi
    ;;
  --shard)
    case "${2:-}:$#" in
      full:2) ;;
      remaining:2|verification:2) shard="$2"; shard_args=(--portable-shard "${shard}") ;;
      *) printf 'Expected one Windows portable shard: full, remaining, or verification.\n' >&2; exit 2 ;;
    esac
    ;;
  "") ;;
  *)
    printf 'Usage: check_windows_portable.sh [--full | --shard <full|remaining|verification> | --changed <agent-plan arguments>]\n' >&2
    exit 2
    ;;
esac

# Keep this CI path under Git Bash: clean-host ACL fixtures depend on the launcher.
# Check validates production targets; the runner builds the lib test artifact only once.
if [[ "${shard}" != verification ]]; then
  cargo check --workspace --locked --all-features --lib --bins --target "${target}"
fi

node scripts/run_native_rust_contracts.mjs --include-members --all-features --target "${target}" --timings "${shard_args[@]}" -- \
  'process_liveness::tests::' \
  'trusted_executable::tests::native_' \
  'sqlite_planning_authority_adapter::tests::authority_store_' \
  'windows_plain_workspace_uses_private_authority_for_active_and_draft_flows' \
  'windows_plain_workspace_production_flow_initializes_edits_and_resets_private_authority' \
  'telegram_bot::tests::telegram_config_windows_' \
  'telegram_global_runner_lease::tests::' \
  'private_sqlite::tests::' \
  'private_fs::shared_directory_tests::' \
  'adapter::outbound::issue_code_validator::windows::' \
  'filesystem::issue_publish_intent_journal::' \
  'filesystem::issue_creation_journal::' \
  'application::service::parallel_mode::tests::issue_automation_flow::' \
  'sqlite_issue_automation_restart_registry::tests::' \
  'adapter::outbound::text_embedder::' \
  'application::service::issue_coordinator::tests::autonomy::' \
  'composition::issue_collection::restart_registry_tests::' \
  'composition::repository_kernel::restart_tests::' \
  'adapter::inbound::gateway::restart::tests::' \
  'filesystem::issue_template::' \
  'issue_draft::tests::filesystem_template::' \
  'gateway::tests::issue_shared_copy_flow::' \
  'stable_user_data_root::tests::' \
  'sqlite_issue_automation_store::private_store::tests::' \
  'adapter::outbound::vault_key_store::' \
  'application::service::evidence_vault_unlock::' \
  'filesystem::vault_fs::' \
  'filesystem::evidence_vault_store::' \
  'filesystem::evidence_vault_backup::' \
  'filesystem::vault_restore_workspace::' \
  'adapter::outbound::native_vault_confirmation::' \
  'application::port::outbound::vault_native_confirmation_port::' \
  'adapter::inbound::desktop_restore_bridge::' \
  'application::service::evidence_vault_restore::' \
  'application::service::desktop_vault_restore::' \
  'composition::desktop_restore::' \
  'task_evidence_artifact::tests::' \
  'sqlite_planning_authority_adapter::tests::task_evidence::' \
  'parallel_worker_commit::tree_snapshot::tests::' \
  'parallel_mode::tests::pool::lease::task_evidence::' \
  'worker_evidence::' \
  'domain::planning::verification::' \
  'domain::kernel_event::task_verification::' \
  'kernel_protocol::task_verification::' \
  'kernel_events::tests::task_evidence_receipts_survive_ack_loss_retention_and_reject_changed_payload' \
  'task_evidence_outbox::tests::host_verification_' \
  'application::service::task_verification::tests::' \
  'application::service::task_evidence::tests::verification::' \
  'kernel::native_client_runtime::task_verification_tests::' \
  'composition::kernel_command_execution::tests::task_verification::' \
  'trusted_executable::fingerprint::tests::' \
  'subprocess::controlled::tests::' \
  'adapter::outbound::git::task_verification::tests::' \
  'adapter::outbound::git::workspace::tests::' \
  'adapter::outbound::storage_analysis::volume_tests::storage_analysis_scan_of_a_drive_path_skips_its_own_index' \
  'parallel_mode::tests::pool::lease::task_verification::' \
  'trace_event_log::tests::exact_trace_file_rejects_windows_' \
  'trace_event_log::tests::windows_trace_file_and_rolling_directory_receive_private_owner_acl' \
  'actual_windows_environment_filter_accepts_mixed_case_allowlisted_keys' \
  'admin_api::security::tests::' \
  'admin_router_rejects_non_local_host_on_read_only_routes' \
  'admin_router_requires_capability_and_exact_loopback_authority' \
  'admin_login_exchanges_capability_for_strict_http_only_session_cookie' \
  'admin_json_mutations_require_header_csrf_and_share_reset_guard' \
  'application::service::parallel_mode::pool::paths::tests::' \
  'reconcile_provisions_missing_slots_into_idle_baselines' \
  'reconcile_archives_a_running_slot_when_its_owner_and_children_are_gone' \
  'host_owned_worker_commit_' \
  'configuration::tests::evidence::' \
  'adapter::inbound::cli::tests::config_evidence_mode_' \
  'composition::production::delivery_evidence::tests::' \
  'domain::planning::delivery_evidence::' \
  'application::service::task_delivery_evidence::tests::' \
  'sqlite_planning_authority_adapter::work_orders::tests::permits::delivery_evidence::' \
  'application::service::parallel_mode::tests::distributor::evidence_gate::' \
  'application::service::parallel_mode::tests::distributor::work_permits::evidence_conditions::' \
  'adapter::outbound::github::automation::tests::frozen_integration::' \
  'adapter::outbound::github::automation::tests::windows_temp::' \
  'application::service::parallel_mode::orchestrator_loop::tests::automatic_verification::' \
  'application::service::post_turn_evaluation::tests::automatic_verification::' \
  'application::service::parallel_mode::tests::automatic_verification::' \
  'kernel::kernel_host::simulation::issue_decision::human_confirmation::autonomy::' \
  'sqlite_issue_automation_store::autonomy::tests::' \
  'application::service::issue_coordinator::tests::auto_delivery::' \
  'kernel_protocol::issue_autonomy::' \
  'sqlite_planning_authority_adapter::work_orders::tests::permits::delivery_review::auto_delivery::' \
  'domain::issue_automation::arbiter::tests::arbiter_input_fingerprints_reject_missing_or_unbounded_provenance' \
  'domain::issue_automation::arbiter::tests::arbiter_legacy_input_json_keeps_its_bytes_until_a_binding_generation_exists' \
  'application::service::issue_binding_admission::tests::' \
  'sqlite_issue_automation_store::binding_pause::tests::' \
  'sqlite_issue_automation_store::admission::tests::binding_pause::' \
  'sqlite_issue_automation_store::admission::tests::arbiter::binding_pause::' \
  'sqlite_issue_automation_store::feedback::tests::binding_pause::' \
  'application::service::issue_feedback::tests::binding_pause::' \
  'application::service::issue_coordinator::tests::binding_pause::' \
  'application::service::issue_intervention::tests::issue_intervention_reserves_internal_autonomy_and_binding_pause_command_ids' \
  'sqlite_planning_authority_adapter::work_orders::tests::permits::action::' \
  'adapter::outbound::issue_assessment_model::tests::denied_actual_dispatch_never_falls_back_to_an_unguarded_backend' \
  'kernel_protocol::issue_binding_pause::' \
  'kernel::native_client_runtime::tests::binding_pause::' \
  'kernel::kernel_host::simulation::issue_decision::human_confirmation::binding_pause::' \
  'kernel_events::tests::binding_pause_receipt_deduplicates_after_retention_and_rejects_changed_payload' \
  'provider_credentials' \
  'provider_work' \
  'provider_http' \
  'adapter::outbound::jira::issue_source::tests::' \
  'adapter::outbound::jira::issue_feedback::tests::' \
  'domain::issue_automation::source::tests::jira::' \
  'domain::issue_automation::triage::tests::jira::' \
  'application::service::issue_automation_policy::tests::jira' \
  'application::service::issue_collection::tests::jira::' \
  'sqlite_issue_source_claims::tests::' \
  'application::service::issue_coordinator::tests::jira::' \
  'application::service::issue_feedback::tests::jira::' \
  'sqlite_issue_automation_store::feedback::tests::jira::' \
  'kernel_protocol::issue_automation::triage::tests::' \
  'application::port::outbound::planning_work_order_repository_port::tests::jira_' \
  'application::service::parallel_mode::tests::pool::lease::malformed_jira_branch_keys_' \
  'application::service::parallel_mode::distributor::delivery::github::tests::jira_pr_metadata_' \
  'adapter::outbound::linear::' \
  'application::service::issue_collection::tests::linear::' \
  'application::service::issue_automation_policy::tests::linear::' \
  'provider_key_store' \
  'native_credential_prompt' \
  'provider_credential_prompt' \
  'provider_credential_migration' \
  'private_ipc::credential' \
  'private_ipc::owner' \
  'application::service::parallel_mode::tests::pool::lease::jira_branch_' \
  'application::service::parallel_mode::tests::distributor::work_permits::link_reference::jira_work_link_'
