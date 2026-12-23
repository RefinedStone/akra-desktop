# 이슈/Vault 장애 및 다중 창 통합 회귀 (#2705)

상위 #2414. 이미 구현된 프로세스/lease/key 초기화/재연결 경계를 재구현하지 않는다. 자동 회귀의 주장은 실제 실행한 범위에 한정한다.

| 시나리오 | 기존/추가 자동 검증 위치 | 남은 범위 |
| --- | --- | --- |
| 둘이 같은 편집 기준으로 서로 다른 공유본 게시 | 추가: issue_shared_copy_flow::independently_opened_editors_cannot_overwrite_a_newer_confirmed_copy (독립 Gateway, production journal, 합성 원격) | 실제 원격의 조건 없는 쓰기 race는 남음 |
| 두 편집기, 원격 응답 유실, 중복 클릭 및 재조립 | 추가: issue_shared_copy_flow::two_editors_with_an_uncertain_publish_share_one_durable_intent | 외부 API의 실제 장애는 시험하지 않음 |
| 같은 이슈의 두 전용 원문 창에서 한 창만 닫기 | 추가: desktop_restore_bridge::tests::closing_one_private_window_during_key_lookup_does_not_revive_it_or_cancel_another | 실제 OS 잠금과 Electron 창 이벤트는 #2704 |
| 최초 키 생성 경쟁/late key read | 기존 vault-key-initialization, desktop_restore_bridge::tests::eof_during_key_lookup_invalidates_grant_and_drops_late_plaintext | 실제 OS keyring은 #2704 |
| 게시 Sent/Confirmed commit 실패 | 기존 issue_shared_copy_flow/commit_failures.rs, 실제 SQLite busy rollback | disk full / flush 실패는 별도 검증 |
| Windows journal 저장 open 실패 | 추가: issue_shared_copy_flow/storage_failures.rs, production private SQLite 파일에 실제 공유 잠금으로 ERROR_SHARING_VIOLATION(32) 발생 | commit 도중 실패, 디스크 full, 전원 단절과 구별 |
| remote write 중 worker kill/응답 유실 | 기존 issue_shared_copy_flow/delayed_workers.rs | 전원 단절, 원격 exactly-once를 주장하지 않음 |
| binding CAS/중단 및 기존 데이터 보존 | 기존 vault-binding-transactions, reconnect/cancellation.rs; 추가: evidence_vault_store/binding/tests/storage_failures.rs의 실제 Windows pointer 교체 거절 | replace 이후 flush 실패 및 전원 단절은 이 시험 범위 밖 |
| A→B→A, OS lock, 화면 재로드/agent 시작 | Desktop vaultRestoreWindow 및 native restore bridge 기존 취소 테스트 | OS 실제 전환 검증 및 전체 통합 반복 |
| Windows 신규 생성 후 장애 | #2702 real Windows creation journal + 합성 원격 | 선행 PR 병합 후 통합 |
| 외부 수정 뒤 AI 인계 | #2701 scoped handoff | 선행 PR 병합 후 통합 |

추가 시험은 두 개 독립 Gateway/전용 pipe 세션을 열어 동시 요청 또는 늦은 응답을 검증한다. 원문 창 취소 회귀는 pipe 종료와 별개로 취소된 blocking restore 전체의 반환 신호를 기다린 뒤 원격 읽기 횟수를 검사한다. 실제 GitHub, OS 키, 원문, 모델을 사용하지 않는다. 안전한 fixture에서 기존 회귀를 반복하되, 디스크를 가득 채우거나 사용자 프로세스를 종료하지 않는다. physical power-loss / ENOSPC / real keyring을 실행하지 않았다면 완료로 표시하지 않는다.

검증 명령:

```sh
cargo test --locked --lib adapter::inbound::gateway::tests::issue_shared_copy_flow::
cargo test --locked --lib adapter::inbound::desktop_restore_bridge::tests::
```

Windows 지정 portable inventory와 check_native_pr Rust gate는 두 suite를 이미 포함한다. PR에 실제 실행 결과와 나머지 한계를 기록한다.

## Windows 파일 공유 실패의 실제 저장소 경계

추가 회귀는 전용 임시 fixture 파일을 열린 handle로 고정한다. 운영 파일의 권한을 바꾸거나 디스크를 채우지 않으며, 저장소 어댑터가 반환할 오류를 가짜로 만드는 방식도 사용하지 않는다.

- `windows_write_open_failure_before_sent_keeps_recorded_and_sends_nothing`: 실제 journal DB의 쓰기 공유를 거절한다. production private SQLite의 save가 Windows 오류 32로 실패하며 마지막 durable 상태는 Recorded, 원격 쓰기는 0회다. 새 Gateway의 open/recheck도 원격을 쓰지 않는다.
- `windows_write_open_failure_after_remote_apply_recovers_without_resending`: 합성 원격 적용 후 Confirmed 저장 open을 같은 방식으로 거절한다. 디스크에는 Sent가 남는다. 새 Gateway는 원격 재조회로 같은 intent를 Confirmed로 복구하고, 이전 편집 기준의 승인 요청은 conflict로 끝나며 원격 쓰기는 총 1회다.
- `windows_denied_pointer_replace_keeps_original_and_allows_exact_retry`: 실제 암호화된 CurrentVersion 파일은 읽을 수 있지만 delete/replace를 허용하지 않는 handle을 유지한다. Windows delete-open probe는 오류 32, production native rename은 알려진 Storage 오류를 반환한다. 기존 pointer와 모든 기존 암호문은 byte 단위로 그대로이고 기존 원문을 읽을 수 있다. handle 해제 후 새 store가 동일 immutable operation을 명시적으로 재시도하면 새 판이 확정되며, 그 뒤 같은 재시도는 AlreadyCommitted다. 이전 판의 원문도 남는다.

Gateway 회귀의 원격/키/Vault API는 기존 합성 fixture이며, journal만 production Windows 저장소다. pointer 회귀는 별도로 실제 Windows Vault 어댑터와 합성 키·원문을 사용한다. 이 둘을 실제 OS keyring이나 Electron 전환까지 포함한 단일 종단 간 검증으로 표현하지 않는다.

Windows에서 세 추가 회귀만 재현하려면:

```powershell
cargo test --locked --all-features --lib --target x86_64-pc-windows-msvc storage_failures:: -- --nocapture
```

Windows native gate의 기존 `gateway::tests::issue_shared_copy_flow::`와 `filesystem::evidence_vault_store::` inventory가 이 시험을 포함한다. 다른 OS에서는 Windows 공유 잠금 fixture가 컴파일되지 않는다. 실제 실행 결과는 PR에 기록한다. 이번 증거는 저장 open과 pointer rename의 공유 거절이며 ENOSPC, fsync/flush, payload commit 중단 또는 물리적 전원 차단의 증거가 아니다.

### Windows 저장 실패 및 프로세스 중단 재검증 (#2705)

2026-11-27 UTC, Windows x64 `10.0.26200.9974`, Rust `1.95.0`.
검증 소스는 선행 #3023 head `6fbf1554a8d791b218b483730aa4f03835e72bf9`이며,
이 변경은 검증 기록만 추가한다.

```powershell
# Set TEMP and TMP to the same new, empty disposable directory first.
cargo test --locked --all-features --lib --target x86_64-pc-windows-msvc storage_failures:: -- --nocapture
cargo test --locked --all-features --lib --target x86_64-pc-windows-msvc delayed_workers:: -- --nocapture
# After both commands finish, Get-ChildItem -Force $env:TEMP must show no entries.
```

위 두 필터를 원래 빌드의 Windows lib test 실행 파일에 적용했다.
저장 실패 3개와 worker 중단 1개가 통과했고 실패·제외는 없었다.

| 실제 주입 지점 | 재조립 후 상태 및 정리 근거 |
| --- | --- |
| Sent 저장 open에서 Windows 공유 오류 32 | production SQLite에 Recorded가 남았다. 새 Gateway의 open/recheck는 쓰기를 보내지 않았고 합성 provider 쓰기는 총 0회였다. |
| 합성 provider 적용 후 Confirmed 저장 open에서 오류 32 | SQLite에 Sent가 남았다. 새 Gateway는 같은 intent를 Confirmed로 재조정했고 이전 승인의 재요청은 conflict였다. 총 쓰기는 1회였다. |
| Vault CurrentVersion 교체에서 오류 32 | 기존 pointer 및 ciphertext가 보존됐고 `.vault-` 임시 레코드가 남지 않았다. 새 store에서 동일 요청을 커밋한 뒤 재요청은 AlreadyCommitted였다. 이전 판도 읽을 수 있었다. |
| 요청을 받은 뒤 합성 응답이 돌아오기 전 publisher worker 강제 종료 | 실제 자식의 종료를 기다렸다. 첫 대체 worker는 NeedsConfirmation, 합성 provider 적용 후 두 번째 대체 worker는 Confirmed를 관측했다. 총 쓰기는 1회였다. |

실행 종료 후 전용 임시 디렉터리 안에 항목이 0개였다. 이 기록은 실제 Windows
공유 거절과 disposable worker 재시작의 증거다. 물리적 전원 차단, ENOSPC,
fsync 실패, 실제 사용자 데이터·승인·키 저장소와 OS 잠금/절전은 검증하지 않았다.

### Windows pointer flush 경계 오류 주입과 프로세스 재시작

`pointer_flush_failure_is_unknown_across_process_restart`는 합성 키와 임시 NTFS
저장소에서 실제 Vault binding commit을 실행한다. 실제 pointer 교체 직후,
`sync_all` 호출 직전에 기존 test-only hook으로 오류를 반환한다. 첫 자식은
`WriteOutcomeUnknown`을 확인하고 종료한다. 두 번째 자식은 현재 판과 이전
확정판을 읽되 레코드를 변경하지 않는다. 세 번째 자식에서만 원래의 binding
토큰으로 동일한 요청을 재시도한다. 결과는 `AlreadyCommitted`이고 암호문은
그대로 남는다.

```powershell
cargo test --locked --all-features --lib --target x86_64-pc-windows-msvc storage_failures:: -- --nocapture
cargo test --locked --all-features --lib --target x86_64-pc-windows-msvc delayed_workers:: -- --nocapture
```

provider 무중복 전송은 별도 Gateway `delayed_workers` 합성 회귀의 근거다.
해당 회귀는 요청을 받은 publisher가 강제 종료된 뒤 최초 재확인에서
`NeedsConfirmation`, 지연된 적용 이후 `Confirmed`, 전체 provider 쓰기 1회를
검사한다. Vault flush fixture 자체는 provider를 호출하지 않는다.
오류를 주입한 경계는 Windows `FlushFileBuffers` 자체의 실패, ENOSPC 또는
물리적 전원 차단을 재현하지 않는다.

## 이슈 삭제의 중단과 동시 게시 (#2862, #2705)

| 폐기용 시나리오 | 확인하는 결과 |
| --- | --- |
| 재연결 원본과 현재 판을 추적하는 Vault에서 자식 프로세스가 첫 암호문 삭제를 확인한 직후 종료 | 새 인스턴스가 삭제 표시를 읽는다. 재시도하면 남은 대상만 지운다. 추적한 원본의 암호문은 남지 않고, 처리 결과를 모르는 게시 준비 파일은 같은 바이트로 보존된다. |
| Windows Gateway가 합성 provider의 응답을 기다리는 동안 같은 이슈의 삭제를 확인하고 게시 프로세스를 종료 | 실제 게시 일지가 미확정 상태이므로 삭제가 거절된다. 이전 판의 토큰과 원문이 보존된다. 후속 Gateway의 재조회가 지연된 쓰기를 확인하며 provider 쓰기는 총 1회다. |

```powershell
cargo test --locked --all-features --lib --target x86_64-pc-windows-msvc evidence_vault_store::inventory::tests::
cargo test --locked --all-features --lib --target x86_64-pc-windows-msvc delayed_workers::
```

첫 시험은 프로세스 종료 시점을 테스트 바이너리에서 제어한다. 두 번째 시험은
Windows 게시 일지와 파일 Vault에 합성 키와 원문을 사용한다. 실제 사용자 확인,
OS 키 저장소, 화면 잠금 인수는 #2704와 #2724에서 추적한다.

## OS 전원 이벤트와 복원 창의 재열람 경계 (#2705)

화면 잠금 및 절전은 각각 독립적인 보류 상태로 기록한다. 이벤트 수신 시 모든 전용 창의 현재 열람 및 native channel을 폐기하고, 보류 상태가 유지되는 동안 뒤늦은 unlock IPC와 새 창의 ready도 helper를 시작하지 않는다. unlock-screen은 화면 잠금만, resume은 절전만 해제한다. 해제 자체는 열람을 시작하지 않는다. 일반적인 실행 프로필 검사 뒤 실제 OS idle state가 locked인지도 확인한다.

Windows x64, prerelease 1d538c2fe 기반:
- vaultRestoreWindow/vaultRestore/vaultRestoreSource 단위시험 114/114, Desktop typecheck 및 production build 통과.
- 실제 Electron + fake Gateway 화면 시험 통과. 폐기 프로필에서 합성 powerMonitor 이벤트와 synthetic restored state를 사용해 재가림, 보류 중 재열람, 겹친 화면 잠금과 절전, resume 후 자동 복원 금지를 확인했다.
- 다중 창 단위시험에서는 지연된 native prepare/restore 대역의 응답을 두 창에서 동시에 무효화하고 새 창도 보류하는 것을 검사했다.
- 실제 OS 잠금 이벤트, 대화형 OS 확인, 실제 Credential Manager/Vault, 외부 API는 이 시험에서 사용하지 않았다. 해당 native 인수는 #2704/#2724에 남긴다.


### 화면 잠금 감지 지원 범위 (PR #2963 리뷰 대응)

Electron의 화면 잠금/해제 이벤트는 Windows/macOS 지원 범위입니다. Desktop 전용 복원 창은 이 두 환경에서만 OS 잠금 상태가 `active` 또는 `idle`로 확인될 때 기존 프로필·전용 helper 확인을 이어갑니다. `locked`는 잠금으로, `unknown`, 알 수 없는 값, 조회 예외는 상태 확인 불가로 열람을 보류합니다. 상태는 helper 준비 전과 비동기 응답 이후 기존 profileHold 경계에서 다시 검사합니다. 상태가 다시 확인되더라도 자동 복원하지 않습니다.

Linux를 포함하여 화면 잠금 이벤트를 지원하지 않는 환경에서는 전용 창의 원문 열람을 보류하고 공유본만 제공합니다. Linux native 확인/키 저장소/복원 helper 자체의 기존 구현은 변경하지 않습니다. 실제 화면 잠금 감지 및 재가림 계약을 별도로 확보하기 전까지 해당 Desktop 열람을 지원한다고 표시하지 않습니다. 실제 OS 잠금 이벤트와 실제 키 저장소 검증은 #2704/#2724의 잔여 범위입니다.

리뷰 대응 로컬 검증 (Windows, prerelease 7b1d29b0b 기반): 관련 4개 Vitest 파일 136/136, 격리 설치 후 전체 Desktop Vitest 1486 통과 / 기존 8개 제외, Desktop 타입 검사·빌드, 실제 Electron + fake Gateway 전용 복원 화면의 32개 검증 항목 통과. 전체 planner gate는 최초 공유 node_modules의 Windows 파일 잠금으로 실패했고, 격리 재실행에서 Node 검증 완료 후 Rust 컴파일 중 180초 제한으로 종료되었습니다. CI 상태는 조회하지 않았고 실제 Linux/macOS/Windows 잠금·키 저장소의 통합 인수는 별도로 유지합니다.

## OS별 인수 대조 (2026-12-10)

Windows 11 Pro x64 빌드 26300에서 `dev@fa1cf913112500a0317c98f55cd731601cfb857d`의 Electron 복원 창을 실행했다. 해당 화면 시험의 40개 검증 항목과 관련 단위 시험 101건이 통과했다. Electron 시험은 가짜 Gateway와 합성 전원 이벤트·복원 상태를 사용했다. 새 Rust 빌드와 테스트는 실행하지 않고 기존 CI의 같은 시험 소스와 개별 결과를 대조했다.

| OS | 기존 근거와 이번에 대조한 결과 | 남은 경계 |
| --- | --- | --- |
| Windows | 기존 CI에서 두 편집기의 게시 경합, worker 종료, journal 공유 오류, pointer 교체 거절·flush 직전 오류, 두 전용 pipe의 닫기·지연 응답 시험이 통과했다. 이번 Electron 시험에서 프로젝트 전환, 화면 잠금·절전 이벤트, 창 재로드 뒤 합성 원문 재가림을 재확인했다. | 실제 화면 잠금과 OS 키 저장소를 포함한 다중 창 연결은 #2724와 함께 확인한다. [Windows CI 결과](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/job/148213103971) |
| macOS | 기존 CI에서 하나의 전용 pipe만 닫은 경우와 종료 뒤 늦은 평문 폐기 시험이 통과했다. 별도 실제 Keychain 실행에서 승인·취소·복원·재연결을 확인했다. | 실제 OS 잠금과 열린 Electron 창의 경합은 미검증이다. [macOS CI 결과](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/job/148213104053) · [Keychain 검증](vault-real-os-manual.md#macos-실행-기록-2026-12-10) |
| Linux | 기존 CI에서 두 전용 pipe 분리, 응답을 잃은 뒤 재시작, 결과 미확정 상태의 두 편집기 시험이 통과했다. | 현재 Linux Desktop은 화면 잠금 감지 계약이 없어 전용 원문 열람을 보류한다. [Linux CI 결과](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/job/148213103903) |

Windows Desktop 검증을 재현하려면 `desktop/`에서 실행한다.

```powershell
npm ci
npm run build
npm run test -- test/vaultRestoreWindow.test.ts test/vaultRestorePower.test.ts test/vaultRestoreSource.test.ts
node --experimental-strip-types --disable-warning=ExperimentalWarning --disable-warning=MODULE_TYPELESS_PACKAGE_JSON test/e2e/vault-restore.mjs
```

종료·저장 실패 fixture에서도 기존 확정판이 남았고, 결과 미확정 게시의 재조회와 동일 binding의 명시적 재시도가 작동했다. 원격 쓰기는 각 실패 경계에서 0회 또는 1회였다. 일반 Gateway 응답과 일반 창에서 합성 원문이 발견되지 않았고 새 binding은 확인한 게시 또는 동일 토큰에만 확정됐다. [게시 응답 유실 회귀](../../src/adapter/inbound/gateway/tests/issue_flow.rs) · [binding 저장 실패 회귀](../../crates/outbound/src/adapter/outbound/filesystem/evidence_vault_store/binding/tests/storage_failures.rs)

[#2414](https://github.com/RefinedStone/akra-desktop/issues/2414)에 반영할 수정 근거는 [잠금·절전 중 복원 차단 #2963](https://github.com/RefinedStone/akra-desktop/pull/2963), [이전 화면 세대의 재연결 차단 #2976](https://github.com/RefinedStone/akra-desktop/pull/2976), [이슈 삭제 후 재연결 원문 정리 #3155](https://github.com/RefinedStone/akra-desktop/pull/3155)다. 실제 Windows 승인과 키 저장소는 #2724에 남아 있다. 실제 OS 잠금·권한 만료와 지연된 native 응답을 같은 Desktop 실행에서 확인하는 범위는 #2705에 남긴다.
