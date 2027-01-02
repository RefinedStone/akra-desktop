# Cargo 분리 후 경계 검사 감사 (#4379)

검증일: 2026-12-29. 기준: `35ce9ad5e3462c3a0bd1c655736398e52110f41f` (`dev`).
범위: [Plan 50](../plan/50-crate-layers.md)의 Cargo 분리 이후 보장 수단과 중복 여부.
이 문서는 해당 커밋의 감사 기록이다. 실행 책임은 #3926, 시험 선택은 #3799의 기존 계약을 따른다.

## 결론

**기존 검사 117건을 전부 유지한다. 옮기거나 삭제하거나 컴파일 검사로 대체하지 않는다.**
컴파일 실패와 정책 위반은 같지 않다. 특히 manifest를 수정해서 의존성을 추가하거나,
서비스에서 표준 라이브러리를 호출하거나, 공개된 증거 발급 trait을 구현하는 일은 컴파일할 수 있다.
현재 그래프에서 실패한다는 이유만으로 소스 검사를 없앨 동등성 근거는 없다.

감사 중 서비스 I/O 검사에서 `use std::{fs as disk}`를 놓치는 것을 실제 변이로 확인했다.
기존 문자/AST 검사는 그대로 두고, 기존 AST 방문기의 use-tree 정규화로 그룹 import와 leaf 별칭도 검사한다.
추가 대조군 시험 1건은 정상 포트/값 타입, 시험 모듈, 주석/문자열을 함께 구분한다.
서비스·커널·Gateway의 제품 동작, Cargo manifest/lockfile, CI 정책은 변경하지 않는다.

## 규칙별 결정표

`AB`는 `tests/architecture_boundaries.rs`, `GS`는 그 하위 `gateway_surfaces.rs`이다.
아래 “보장”은 명시한 형태만 뜻한다. 소스 분석은 Rust 타입 검사나 모든 매크로 확장의 대체가 아니다.

| 규칙·근거 | 컴파일러/Cargo의 보장 | 별도 정책 검사 | 중복 판정과 결정 |
| --- | --- | --- | --- |
| 패키지는 허용된 아래 계층만 의존, services ↔ outbound 금지 (Plan 50 §3) | 선언하지 않은 외부 crate 경로는 해석 실패. 일반 dependency 순환은 Cargo가 거절한다. **새로운 비순환 의존성의 업무상 방향은 모른다.** | `scripts/ci-crate-ownership.json`의 허용 그래프 + `check_crate_boundaries.mjs`. metadata의 normal/dev/build, optional, rename된 의존성도 원래 package 이름으로 판단 | **유지.** 현재 import 실패와 manifest에 edge를 추가한 뒤의 정책 거절은 서로 다른 보장이다. 외부 라이브러리 전체의 순수성을 검사하는 도구는 아니다. |
| domain/ports/services의 소스 계층 방향 (Plan 50 §3, §6.4) | 현 manifest 아래의 일부 역참조는 컴파일 실패 | AB `domain_layer_has_no_application_core_or_adapter_dependencies`, `application_layer_has_no_concrete_adapter_dependencies`, `application_ports_do_not_depend_on_service_implementations_or_outer_layers`, `layer_crate_sources_with_their_tests_do_not_look_outward` | **유지.** manifest·reexport가 함께 바뀌는 경우와 root 안의 경계까지 컴파일러가 동일하게 막는다는 증거가 없다. 시험 포함 범위도 서로 다르다. |
| 도메인 순수성, 서비스 직접 파일/프로세스/환경 I/O 금지 | `std::fs`, `std::process`, `std::env`는 Cargo edge를 추가하지 않아도 사용 가능. 하위 platform의 공개 함수도 호출 가능 | AB `domain_layer_has_no_runtime_ui_or_io_dependencies`, `application_services_have_no_direct_infrastructure_io`, Goal의 text + semantic 검사 | **유지·보완.** 메서드/매크로 토큰용 기존 검사를 남기고 서비스 import/path 정규화 검사를 추가한다. Goal은 시간/런타임까지 제한하므로 일반 서비스 규칙과 합치지 않는다. |
| 경계 분석에 쓰이는 경로, root facade와 이동 후 소유권 | reexport, 같은 crate의 모듈 및 추가 공개 함수는 유효한 Rust | AB `root_names_the_layer_crates_only_through_its_reexports`, `layer_crates_name_each_other_only_through_their_reexports`, `root_*_modules_hold_only_tests` | **유지.** 다른 규칙이 관찰하는 경로 밖으로 제품 코드가 빠지는 것을 막는다. 단순히 Cargo 분리와 겹치는 검사가 아니다. |
| 확인 증거의 외부 직접 생성·역직렬화 (Plan 50 §6.2) | private field와 없는 `Deserialize` 구현이 각각 직접 생성과 serde 역직렬화를 차단 | `crates/ports/src/lib.rs`: `VaultUserConfirmation`, `VerifiedHumanConfirmation` 각각 직접 생성/역직렬화 compile-fail과 정상 대조군 | **유지.** 4개 거절 예제와 4개 정상 예제는 compiler/API 계약이다. 승인 절차가 실제 수행됐다는 보장은 아니다. |
| 확인 증거의 발급 주체·수명 | 공개 `BrokerVerifiedAction` 구현, `VerifiedHumanConfirmation::from_verified`, `VaultGrantLedger` 생성 자체는 허용 | GS `human_confirmation_evidence_is_issued_only_after_the_broker_reply`, `vault_confirmation_evidence_comes_only_from_the_unlock_service_ledger` | **유지.** private field 검사와 독립적이다. 이름/파일/횟수 검사는 리팩터링에 민감하지만 AST 대체의 동등성이 입증되지 않았으므로 완화하지 않는다. |
| Vault 키 접근, work-order 승인, pool cleanup 권한 | crate 분리 때문에 일부 API가 `pub`. 호출 주체의 업무 권한은 Rust 가시성과 다름 | GS `vault_key_and_work_order_acceptance_reach_only_their_known_callers`, AB `only_the_parallel_service_uses_the_slot_pool` | **유지.** 컴파일러로 대체 불가. 실제 grant·lease·receipt 검증은 별도 동작 시험의 책임이다. |
| composition은 조립, kernel/host는 실행, adapter는 유스케이스를 주도하지 않음 (#3926) | root 안의 모듈은 대부분 같은 crate. 공개 port를 통해 역할을 뒤집는 구현도 컴파일될 수 있음 | AB `services_implement_no_new_outbound_port`, `kernel_execution_knows_neither_its_assembly_nor_an_adapter`, `composition_reaches_inbound_adapters_only_to_assemble_the_gateway`, `only_composition_imports_the_chatgpt_shim_host`, `inbound_adapters_do_not_drive_the_runtime_host_or_its_internal_decisions` | **유지.** 현 허용 목록과 simulation 예외를 확대하지 않는다. Cargo DAG와 상태/실행 소유권은 별개다. |
| 테스트 전용 기능과 예외 (Plan 50 §6.1) | `cfg(test)`는 해당 crate의 test build에만 적용. Cargo feature는 단순 기능 선택이고, 통합 때문에 일반 dependency에도 켜질 수 있음 | AB `test_support_modules_stay_out_of_product_builds`, root test-only 검사, 시험을 포함하는 outward 검사. runtime-root 격리/명시적 guard는 해당 동작 시험 | **유지.** test-support 활성화가 제품 정책을 약화해도 된다는 뜻이 아니다. 일반 I/O 검사의 시험 모듈 제외와 package 간 역참조 검사의 시험 포함을 합치지 않는다. |
| core의 sealed state, typed reducer/effect, transport·UI와 runtime 경계 | 같은 root crate 안의 공개/제한 가시성만으로 모든 writer와 실행 순서를 제한하지 못함 | AB의 state authority, reducer, totality, ingress, headless 계열 및 각 parser fixture | **유지.** 이번 대표 실험으로 모든 규칙의 동등성을 증명하지 않았다. 시험 수 감축 대상에서 제외한다. |

## 실제 변이와 정상 대조군

Windows x86_64 MSVC, Rust 1.95.0, Node 24.13.0. 전용 worktree와 전용 Cargo target만 사용했다.
각 변이는 `crates/services/src/application/service/mod.rs`에 공개된 미호출 함수를 추가했다.
금지 의존성 변이만 services manifest도 수정했다. 제품 실행, 파일 읽기, 프로세스 실행,
broker 호출, 실제 확인 증거 발급은 하지 않았다. **컴파일과 소스 정책 거절을 시험했다.**

- 매 변이 뒤 원본 바이트를 복구했다. source/manifest/`Cargo.lock`의 전후 SHA-256을 대조했다.
- 정상 대조군은 `pub fn a3_positive_control(value: &str) -> usize { value.len() }`.
- 의존성 변이는 `[dependencies]`에 `akra-outbound = { path = "../outbound" }`와
  `use akra_outbound as _;`를 추가한다. 이 경우에만 `cargo check --offline -p akra-services --lib`로
  격리 lockfile을 갱신한다. 다른 경우는 `cargo check --locked -p akra-services --lib`이다.
- 직접 I/O 변이는 미호출 함수의 `std::fs::read_to_string("A3-NEVER-EXECUTED")`.
- 무단 발급 변이는 서비스가 `BrokerVerifiedAction`을 직접 구현하고, 받은 target과 임의 참조를 돌려준 뒤
  `VerifiedHumanConfirmation::from_verified`에 전달하는 미호출 함수이다.
- 별칭 I/O 변이는 `use std::{fs as a3_disk};`와 `a3_disk::read_to_string(...)`.

[기계 판독 결과와 복구 해시](artifacts/architecture-boundary-audit-4379/results.json),
[정확한 변이 소스와 관측 진단](artifacts/architecture-boundary-audit-4379/mutations.md).
정책 열의 실패는 의도한 위반 검출이다. 실행 오류를 검출 성공으로 세지 않고,
종료 코드와 해당 진단(금지 edge 또는 정확히 1개 실패)을 함께 확인했다.

| 실제 입력 | 변경 전 컴파일 | 변경 전 정책 | 변경 후 컴파일 | 변경 후 정책 |
| --- | --- | --- | --- | --- |
| 정상 공개 순수 함수 | 통과 0 | graph·I/O·발급 주체 모두 통과 0 | 통과 0 | 모두 통과 0 |
| manifest 변경 없이 outbound import | 실패 101, unresolved import | 별도 실행 안 함 | 실패 101, unresolved import | 별도 실행 안 함 |
| manifest에 services → outbound 추가 + import | 통과 0 | graph 거절 1 | 통과 0 | graph 거절 1 |
| 직접 `std::fs` 호출 | 통과 0 | I/O 거절 101 | 통과 0 | I/O 거절 101 |
| 서비스의 무단 증거 발급 trait 구현/생성 경로 | 통과 0 | 발급 주체 거절 101 | 통과 0 | 발급 주체 거절 101 |
| 그룹 import 별칭을 통한 `fs` 호출 | 통과 0 | **잘못 통과 0** | 통과 0 | **거절 101** |

실행한 기존 진입점:

| 명령 | 변경 전 | 변경 후 |
| --- | --- | --- |
| `cargo test --locked --test architecture_boundaries` | 117 통과 / 0 실패 / 0 ignored | 118 통과 / 0 실패 / 0 ignored |
| `cargo test --locked -p akra-ports --doc` | 정상 4 + compile-fail 4 통과 | 정상 4 + compile-fail 4 통과 |

통과 로그의 실제 시험 이름 집합을 비교했다. 제거 0건, 추가는
`service_io_guard_distinguishes_aliases_from_safe_and_test_only_paths` 1건이다.
두 단계 모두 원본 source/manifest/lockfile의 복구 해시가 일치한다.
증거의 발급 절차가 정상 동작한다는 실행 시험으로 해석하면 안 된다.

## CI 경로와 실행 범위

시험을 옮기지 않았다. Cargo package/target은 계속 `akra-ade / test / architecture_boundaries`이고,
증거 doctest는 계속 `akra-ports / doc`이다. 테스트 이름/ignored 상태/feature/required target을 제거하지 않았다.

- `ci-dev-collect.mjs` → `ci-dev-plan.mjs`/`ci-dev-targets.mjs` → `ci-dev-run.mjs`가 head의 실제
  package/target/source 경로를 사용한다. AB 변경은 root integration target으로 남는다.
  runner는 `--list`의 이름을 선택하고 실제 실행 수와 대조하므로 추가 시험도 실행 대상이다.
- `ci-dev-policy.json`의 `rootAfterIntegrationTargets`에도 AB가 그대로 있다.
  `check_crate_boundaries.mjs`와 manifest 변경 시 선택 경로를 바꾸지 않았다.
- ports doctest는 수동 명령으로 실제 실행했다. 전체 CI의 `ci-workflow-plan.mjs`는
  `doctest: true`인 lib를 별도 doc 행으로 확장한다.
  **증분 Dev Gate의 lib/integration 실행을 전체 workspace doctest 실행으로 표현하지 않는다.**
- 실제 Cargo metadata를 넣은 pre/after planner fixture 모두 AB의 package·target·srcPath를 그대로 선택했다.
  CI/소유권/실행기/전체 doctest 계획 계약 시험 108건도 통과했다. 이는 로컬 fixture 결과이며 GitHub CI 결과와 구분한다.
- 원래 #3799의 이동·누락·0건 실패 계약, #3926의 host/adapter 경계와 예외는 그대로다.
- UI/CLI 제품 동작이 아닌 검사 자체의 변경이다. 사용자가 실행하는 Cargo test 진입점으로 검증한다.
  Electron E2E, Linux/macOS 로컬 실행, 전체 제품 회귀 시험은 이 로컬 결과에 포함하지 않는다.

## 독립 리뷰의 P3 대응

첫 구현 `11b0d4d53`의 파일 전체 alias 확장은 실제 오탐을 만들었다. 한 모듈의 `use std as platform`을
형제 모듈의 로컬 `platform::fs::count()`에도 적용했다. 미호출 함수를 넣은 실제 compile은 통과했지만
새 정책 검사가 `std::fs::count`로 잘못 거절한 것을 재현했다.

새 서비스 보완 검사만 전역 alias 확장을 쓰지 않고 정규화된 use-tree와 직접 경로를 읽도록 좁혔다.
`std::{fs as disk}`는 import 자체가 `std::fs`이므로 계속 거절한다. 형제 모듈 정상 대조군을 추가하고,
다른 기존 semantic 검사들의 동작은 바꾸지 않았다. 스코프를 갖춘 전체 Rust resolver를 만들지 않는다.

## 한계

대표 위반의 전후 탐지와 대조군 통과는 확인할 수 있지만, 모든 Rust 표현의 완전한 탐지는 증명하지 않는다.
문자 검사는 모든 import 정규화를 하지 못하고, semantic-path 분석은 타입 해석·임의 매크로 확장을 하지 않는다.
새 보완 검사는 `use std as platform; platform::fs::read(...)`처럼 crate 전체를 별칭으로 만든 뒤
호출하는 경우와 `self::`/`super::`를 통한 별칭 해석을 새로 보장하지 않는다. 이 한계는
원래 117개 검사보다 탐지력을 줄인 것이 아니며, 첫 구현의 불완전한 전역 추론을 보장으로 주장하지 않는다.
따라서 두 검사 중 어느 것도 이번 감사에서 제거하지 않는다. 미래 대체는 같은 실제 위반과 정상 대조군을
기존 검사와 후보 검사 양쪽에 실행하고, 예외·시험 범위와 CI 선택까지 맞춘 뒤 판단해야 한다.
