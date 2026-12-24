use std::fs;

use super::{
    assert_no_forbidden_references_in_paths, relative_path, repo_root,
    rust_code_without_comments_and_literals, rust_files_under,
};

#[test]
fn vault_restore_contract_stays_out_of_general_kernel_and_gateway_surfaces() {
    // 복원 평문과 키의 타입은 일반 Kernel 이벤트, 프로토콜, Gateway, Issue Core 일반 계약에 나올 수 없다 (#2415).
    assert_no_forbidden_references_in_paths(
        "general Kernel events, Gateway responses, and Issue Core contracts must not reach the Vault restore contract",
        &[
            "crates/domain/src/domain/kernel_event.rs",
            "crates/domain/src/domain/kernel_spec.rs",
            "crates/issue-core/src/issue_work.rs",
            "crates/ports/src/application/port/outbound/issue_core_port.rs",
            "crates/ports/src/application/port/outbound/kernel_event_log_port.rs",
            "crates/ports/src/application/port/outbound/kernel_gateway_port.rs",
            "crates/ports/src/application/port/inbound/kernel_command_port.rs",
            "src/composition/kernel_event_recorder.rs",
            "src/adapter/inbound/kernel_protocol",
            "src/adapter/inbound/gateway",
            "crates/outbound/src/adapter/outbound/gateway_kernel_client.rs",
            "crates/outbound/src/adapter/outbound/gateway_kernel_client",
        ],
        &[
            "crate::application::port::outbound::evidence_vault_port",
            "evidence_vault_port",
            "VaultPlaintext",
            "VaultKey",
            "VaultRestore",
            "VaultUserConfirmation",
            "vault_unlock_grant",
            "VaultGrantLedger",
            "VaultViewingSession",
            "evidence_vault_unlock",
            "VaultUnlock",
            "evidence_vault_restore",
            "VaultReconnect",
            "VaultRestorable",
            "evidence_vault_backup",
            "VaultBackup",
            "VaultRecoveryKey",
        ],
    );
}

#[test]
fn raw_issue_snapshot_stays_out_of_general_kernel_and_gateway_surfaces() {
    // 원격 게시본의 원시 값은 신뢰된 처리 경로만 쓴다. 일반 표면은 공유본만 가진다 (#2420).
    assert_no_forbidden_references_in_paths(
        "general Kernel events, Gateway responses, and Issue Core contracts must not reach the raw issue snapshot contract",
        &[
            "crates/domain/src/domain/kernel_event.rs",
            "crates/domain/src/domain/kernel_spec.rs",
            "crates/issue-core/src/issue_work.rs",
            "crates/ports/src/application/port/outbound/issue_core_port.rs",
            "crates/ports/src/application/port/outbound/kernel_event_log_port.rs",
            "crates/ports/src/application/port/outbound/kernel_gateway_port.rs",
            "crates/ports/src/application/port/inbound/kernel_command_port.rs",
            "src/composition/kernel_event_recorder.rs",
            "src/adapter/inbound/kernel_protocol",
            "src/adapter/inbound/gateway",
            "crates/outbound/src/adapter/outbound/gateway_kernel_client.rs",
            "crates/outbound/src/adapter/outbound/gateway_kernel_client",
        ],
        &["issue_snapshot_port", "IssueRawFields", "IssueSnapshot"],
    );
}

/// 이름이 코드(주석과 문자열 제외)에 나오는 파일과 횟수이다. 시험 코드도 센다.
fn code_mentions(identifier: &str) -> Vec<(String, usize)> {
    let repo_root = repo_root();
    ["src", "crates"]
        .iter()
        .flat_map(|root| rust_files_under(&repo_root.join(root)))
        .filter_map(|path| {
            let source = fs::read_to_string(&path).expect("rust source should load");
            if !source.contains(identifier) {
                return None;
            }
            let count = rust_code_without_comments_and_literals(&source)
                .split(|character: char| !character.is_alphanumeric() && character != '_')
                .filter(|word| *word == identifier)
                .count();
            (count > 0).then(|| (relative_path(&repo_root, &path), count))
        })
        .collect()
}

#[test]
fn human_confirmation_evidence_is_issued_only_after_the_broker_reply() {
    // `from_verified` 는 `BrokerVerifiedAction` 값을 요구한다. crate 를 나누면 다른 crate 도 그 trait 을 볼 수 있으므로,
    // 구현과 발급이 broker 응답을 읽는 한 파일에만 있음을 이름으로 고정한다 (plan 50 §6.2).
    let issuer = "src/adapter/inbound/gateway/confirmation.rs";
    let contract =
        "crates/ports/src/application/port/inbound/stored_command_port/issue_confirmation/mod.rs";
    assert_eq!(
        code_mentions("BrokerVerifiedAction"),
        [(issuer.to_string(), 2), (contract.to_string(), 2)],
        "only the broker client may import and implement the proof trait"
    );
    assert_eq!(
        code_mentions("from_verified"),
        [(issuer.to_string(), 1), (contract.to_string(), 1)],
        "only the broker client may issue the evidence; tests use `verified_in_test`"
    );
    // 증거 값은 선언, 두 impl, 요청 한 번에만 나온다. 다른 곳에서 만들거나 밖으로 내보내지 않는다.
    assert_eq!(code_mentions("ConsumedAction"), [(issuer.to_string(), 4)]);
    let source = fs::read_to_string(repo_root().join(issuer)).expect("issuer should load");
    assert!(source.contains("\nstruct ConsumedAction {"));
}

#[test]
fn vault_confirmation_evidence_comes_only_from_the_unlock_service_ledger() {
    // 장부를 새로 만들면 자기 권한을 스스로 줄 수 있다. 장부는 잠금 해제 서비스 하나만 가진다 (plan 50 §6.2).
    let owners = code_mentions("VaultGrantLedger")
        .into_iter()
        .map(|(path, _)| path)
        .collect::<Vec<_>>();
    assert_eq!(
        owners,
        [
            "crates/ports/src/application/port/vault_unlock_grant.rs",
            "crates/services/src/application/service/evidence_vault_unlock.rs",
        ]
    );
}

#[test]
fn vault_key_and_work_order_acceptance_reach_only_their_known_callers() {
    // composition 이 다른 crate 이므로 이 셋은 `pub` 이다. 제품에서 쓰는 곳은 crate 를 나누기 전과 같다 (plan 50 §6.2).
    for (item, expected) in [
        (
            "existing_key",
            [
                "crates/services/src/application/service/evidence_vault_backup.rs",
                "crates/services/src/application/service/evidence_vault_unlock.rs",
                "src/composition/desktop_restore.rs",
            ]
            .as_slice(),
        ),
        (
            "LocalVaultMaintenance",
            &[
                "crates/services/src/application/service/evidence_vault_lifecycle.rs",
                "src/composition/desktop_restore.rs",
            ],
        ),
        (
            "from_verified_receipt",
            &[
                "crates/services/src/application/service/planning/task_mutation/work_order/acceptance.rs",
                "src/composition/issue_work_execution/criteria.rs",
            ],
        ),
    ] {
        let mut owners = code_mentions(item)
            .into_iter()
            .map(|(path, _)| path)
            .filter(|path| !super::is_test_only_path(std::path::Path::new(path)))
            .collect::<Vec<_>>();
        owners.sort();
        assert_eq!(owners, expected, "{item}");
    }
}
