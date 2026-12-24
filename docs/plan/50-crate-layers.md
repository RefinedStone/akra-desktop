# 50. 루트 crate 를 계층 crate 로 나누기

상태: **완료**. C0 – C4 가 `dev` 에 있다. 조건부인 C5 는 시작하지 않았다 (§7). 사람이 Q-50-1 – Q-50-3 을 모두 권장안으로 골랐다 (2026-12-23, §9). 판정을 통과했다 (§7). `akra-domain` 으로 옮긴 시험 561 개, `akra-platform` 으로 옮긴 118 개, `akra-ports` 로 옮긴 102 개, `akra-outbound` 로 옮긴 1,912 개 (Windows. Linux 는 2,057 개), `akra-services` 로 옮긴 982 개 (macOS) 의 이름, 개수, ignored 상태가 이동 전과 같다. · 기준일: 2026-12-24 (Asia/Seoul) · 기준 커밋: `40d2628c5` (`origin/dev`) ·
관련: [crate 경계](../reference/ci-crate-boundaries.md), [Workspace 결정 기록](../reference/ci-workspace-decision.md), [CI 빌드 비용](../validation/ci-build-cost.md), [실행 소유권 A0](../validation/execution-ownership-a0.md), [아키텍처](../reference/architecture.md)

## 한 줄 요약

루트 `akra-ade` 의 71.7만 줄을 헥사고날 계층대로 `domain`, `platform`, `ports`, `outbound`, `services` crate 로 나눈다.
기능별로 나누지 않는다. 목적은 PR 의 Rust 빌드 시간을 줄이고, 의존 방향을 컴파일러가 강제하게 하는 것이다. 파일을 옮기기
전에 시험의 안전장치를 `cfg(test)` 에서 떼어 내고, 확인 증거 타입의 생성 제한을
지킬 방법을 정한다. 그러지 않으면 단위 시험이 사용자의 실제 자원을 쓰고 (§6.1), 생성 제한이 풀린다 (§6.2).

## 1. 지금까지의 결정

| 결정 | 상태 | 이 계획에서 |
| --- | --- | --- |
| `akra-issue-core`, `akra-native`, `akra-verification`, `akra-verification-native` (#2903, #2908 – #2910) | 완료. 약 1.9만 줄 | 그대로 둔다 |
| 로컬 crate 분리는 "나중에 한다" ([CI 빌드 비용](../validation/ci-build-cost.md), 2026-11-26) | 근거: 시험 실행이 병목이다 | 전제가 바뀌었다 (§2) |
| Goal crate 를 만들지 않는다 (#3802) | 근거: 빌드 개선의 증거가 없다 | 그대로 둔다 |
| Issue Automation 떼어내기 (#2569, [plan 28](28-akra-issue-automation.md) IA9) | 열림. 두 번째 실행기가 필요할 때 시작한다 | 별개이다. 조건을 바꾸지 않는다 |
| `akra-computer-use` ([plan 42](42-akra-computer-use.md)) | 제안 | 별개이다. 새 코드이다 |

## 2. 문제

2026-12-18 – 12-23 의 성공한 `Dev PR Checks` 40 건에서 `Dev Rust` 는 22 건이다. 그중 14 건이 루트를 다시 빌드했다.

| `Dev Rust` 14 건 | 중앙값 | 범위 |
| --- | ---: | ---: |
| 로그의 전체 시간 | 338초 | 253 – 451초 |
| Cargo 빌드 | 271초 | 199 – 404초 |
| 시험 실행 | - | 1 – 21초 |

- 빌드가 약 80% 이다. 11월의 판단("시험 실행이 병목")은 PR 검사에 더는 맞지 않는다.
- 루트의 시험 library 는 컴파일 단위 하나이다. 한 줄을 바꿔도 71.7만 줄 (제품 36.7만, 시험 35.0만) 을 다시 빌드한다.
- CI 계획기는 바뀐 crate 만 시험하고, 소비자는 compile check 만 한다
  ([branch 와 CI](../reference/ci-branch-strategy.md)). 코드가 루트에 모여 있어서 이 규칙이 효과를 내지 못한다.

실행 번호: 50552110056, 50553729560, 50612131606, 50619009505, 50619016505, 50971752238, 50975085146, 50987906833,
50994236652, 51019552684, 51250088567, 51253483308, 51258750412, 51262434706.

## 3. 목표 구조

```text
            akra-ade  (입구 + 커널 실행 + 조립)
             │                    │
             ▼                    ▼
       akra-services         akra-outbound
             │                    │
             └────────┬───────────┘
                      ▼
                 akra-ports
                      ▼
                akra-platform
                      ▼
                 akra-domain
```

| crate | 책임 | 지금 위치 | 제품 + 시험 줄 수 |
| --- | --- | --- | ---: |
| `akra-domain` | 순수 규칙과 상태 | `src/domain/` | 3.5만 + 1.9만 |
| `akra-platform` | 설정, 진단, private 파일, subprocess | `src/configuration.rs`, `src/diagnostics.rs`, `src/private_*` 등 | 0.7만 + 0.4만 |
| `akra-ports` | service 와 adapter 의 약속 (trait, 요청, 응답) | `src/application/port/` | 2.1만 + 0.3만 |
| `akra-outbound` | 바깥 시스템 연동 | `src/adapter/outbound/` | 12.2만 + 11.7만 |
| `akra-services` | 유스케이스와 순서 | `src/application/service/` | 9.8만 + 12.2만 |
| `akra-ade` | inbound, composition, core, 실행 파일 | `src/` 의 나머지 | 8.0만 + 8.1만 |

규칙:

1. 의존은 아래로만 간다. 어기면 컴파일되지 않는다.
2. `akra-services` 와 `akra-outbound` 는 서로 모른다. dev-dependency 로도 서로 넣지 않는다.
3. 구현을 port 에 연결하는 곳은 `akra-ade` 의 composition 하나이다.

기존 네 crate 는 지금 자리에서 아래쪽 의존으로 남는다.

### 폴더

```text
src/                                    akra-ade
  bin/  adapter/inbound/  composition/  core/
crates/
  domain/src/domain/
  platform/src/
  ports/src/application/port/
  outbound/src/adapter/outbound/
  services/src/application/service/
  issue-core/  native/  verification/  verification-native/     기존
```

`domain/src/domain/` 의 겹친 이름은 의도한 것이다. 모듈 경로가 같으므로 `crate::domain::...` import 와 libtest 이름이
바뀌지 않는다. 루트는 `pub(crate) use akra_domain::domain;` 한 줄로 기존 경로를 유지한다.

`crates/test-support/` 는 만들지 않는다. 임시 폴더와 git 명령 도우미는 `runtime_roots` 에 임시 값을 정한다. 그 값은
프로세스에 하나이므로 도우미도 같은 crate 에 있어야 한다. 그래서 `akra-platform` 의 `test-support` feature 가 연다
(C2b, 2026-12-24).

### 기능별로 나누지 않는 이유

- 기능 (`goals`, `planning`, `issue_*`) 은 커널 이벤트와 저장소를 공유한다. 계층 사이에는 끊을 순환이 거의 없다 (§4).
- 독립성이 확인된 기능은 지금처럼 따로 뺀다. `akra-issue-core` 와 `akra-verification` 이 그 예이다.

## 4. 실현 가능성 (2026-12-23 실험)

저장소 밖 복사본에서 다섯 계층과 core 를 crate 로 나누었다. library 와 실행 파일이 macOS 에서 `cargo check` 를 통과했다.

- 옮긴 `domain` 의 단위 시험 561 개가 통과했다. 시험 이름은 그대로이다.
- `domain` 은 바깥 계층을 참조하지 않는다. outbound 의 제품 코드는 service 와 composition 을 참조하지 않는다.
- 고친 것:

| 문제 | 곳 | 고치는 방법 |
| --- | ---: | --- |
| 다른 crate 의 타입에 `impl` 을 붙임 (orphan rule) | 8 | 타입이 있는 crate 로 `impl` 을 옮긴다. 안 되면 trait 이나 함수로 바꾼다 |
| 설정이 `filesystem::secure_fs` 를 씀 | 1 | `secure_fs` 를 `akra-platform` 으로 옮긴다 |
| inbound 와 outbound 가 함께 쓰는 wire 규약 (`goal_protocol`, `web_conversation_protocol`) | 2 | 두 계층이 볼 수 있는 crate 로 옮긴다 |
| crate 밖으로 내보내는 매크로 (`spec_names`) | 1 | `#[macro_export]` |
| `CARGO_MANIFEST_DIR` 기준 경로. `scripts/gh-akra.sh` 는 컴파일 오류가 난다. `untrusted_executable_roots` (보안 검사) 와 `planning_worker_skill` 은 **오류 없이** 값이 바뀐다 | 3 | 저장소 루트를 가리키게 고치고 시험을 둔다 (C3) |

실험의 한계: `pub(crate)` 와 `pub(in ...)` 를 한꺼번에 `pub` 으로 바꾸었다 (`pub(crate)` 만 1,652 곳). 그래서 생성 제한이
풀리는 문제 (§6.2) 를 드러내지 못했다. Windows 의 `gateway_endpoint` 는 임시 코드로 막았다.
`domain` 밖의 시험은 컴파일하지 않았다. Windows 와 Linux 는 확인하지 않았다.

## 5. 기대 효과

### 5.1 로컬 실측

M 계열 Mac, Rust 1.95.0, `CARGO_BUILD_JOBS=4`, 다른 부하가 있는 상태이다. 조건마다 1 – 2 번 쟀다. 방향만 믿는다.

| 편집 위치 | 지금 | 나눈 뒤 |
| --- | ---: | ---: |
| outbound, `cargo check --lib` 의 CPU 시간 | 13.0초 | 5.3초 |
| service, 위와 같음 | 16.0초 | 7.9초 |
| gateway (루트), 위와 같음 | 11.6초 | 5.2초 |
| domain, 위와 같음 | 11.4초 | 9.7초 |
| 시험 library 빌드, `CARGO_INCREMENTAL=0`, 벽시계 | 루트 208초 | `akra-domain` 만 22초 |

### 5.2 커밋 이력으로 계산한 값

2026-11-27 부터의 커밋 390 개 (`src` 의 Rust 를 바꾼 것) 에 각 단계의 의존 그래프를 적용했다.

| 단계 | 바뀐 crate 의 시험 빌드 (중앙값) | 다시 컴파일하는 제품 코드 (중앙값) | 루트를 바꾸지 않는 커밋 |
| --- | ---: | ---: | ---: |
| 지금 | 717k 줄 | 367k 줄 | 0% |
| C1 | 662k | 332k | 0% |
| C2 | 624k | 302k | 1% |
| C3 | 409k | 302k | 25% |
| C4 | 276k | 203k | 45% |
| C5 | 237k | 179k | 45% |

- 줄 수는 시간이 아니다. 실제 시간은 C3 뒤에 잰다.
- 실제 감소는 표보다 작다. 다른 계층이 필요한 시험은 루트에 남기 때문이다. 시험 단위로 도우미까지 따라가면 outbound 는
  2,309 개 중 175 – 199 개 (8 – 9%), service 는 1,999 개 중 695 – 999 개 (35 – 50%) 이다 (2026-12-24, 이름으로 센 값).
- **C0 – C2 만으로는 이득이 거의 없다.** 시작하면 C3 까지 간다.

### 5.3 구조의 이득

- 의존 방향을 컴파일러가 막는다. 지금은 `tests/architecture_boundaries.rs` (10,271 줄) 가 글을 읽어서 막는다.
- outbound 만 쓰는 의존성은 domain 과 service 의 빌드에서 빠진다.

## 6. 위험

### 6.1 시험이 사용자의 실제 자원을 쓴다 (먼저 막는다)

`cfg(test)` 는 시험하는 crate 에만 켜진다. 의존 crate 에서는 꺼진다. 그래서 코드를 다른 crate 로 옮기면 루트의 단위 시험이
**컴파일 오류 없이** 제품 동작을 쓴다. 옮길 코드에 `cfg(not(test))` 와 `cfg!(test)` 가 30 곳 있다. 그중 세 곳이 사용자
자원을 보호한다.

| 위치 | 지금 시험의 동작 | 그냥 옮기면 |
| --- | --- | --- |
| `client_endpoint()` (`crates/platform/src/gateway_endpoint.rs`) | 아무도 듣지 않는 주소 | 개발자의 실제 Gateway 에 붙는다 |
| `akra_home_root()` (`sqlite_planning_authority_adapter/workspace_paths.rs`) | 임시 홈 | 실제 Akra 홈의 DB 를 연다 |
| `codex_home()` (`app_server/codex_thread.rs`) | 임시 폴더 | 실제 Codex 홈을 쓴다 |

대책 (C2a):

- 이 세 값은 실행 파일의 시작점이 한 번 설정한다. **설정하지 않으면 오류를 낸다.** 시험은 임시 값을 직접 설정한다.
  그러면 설정을 잊은 시험은 실제 자원을 쓰지 않고 실패한다.
- Cargo feature 로 동작을 바꾸지 않는다. dev-dependency 의 feature 는 `cargo test` 가 만드는 실행 파일에도 켜질 수 있다
  (#2911 의 실험). 그러면 통합 시험이 배포본과 다른 실행 파일을 시험한다.
- 나머지 27 곳은 조각마다 읽고 분류한다: 시험 hook, 준비되지 않은 의존의 대체값, 보안 검사.
- 30 곳에는 제품 함수 안에 `#[cfg(test)]` 만 있는 문장이 빠져 있다. outbound 54, service 16, platform 3 곳이다. 이 문장도
  의존 crate 에서 사라지므로 같이 분류한다.
- `domain` 에는 동작을 바꾸는 곳이 없다 (`parallel_mode.rs` 의 `cfg_attr` 은 lint 설정이다). C1 은 C2a 를 기다리지 않는다.

C2a 의 구현 (2026-12-24): `runtime_roots` (C2b 부터 `crates/platform/src/runtime_roots.rs`) 가 세 값을 받고, 모든 실행 파일이 첫 문장에서 `install_runtime_roots` 를 부른다.
남은 것은 두 가지이다.

- composition 에도 같은 목적의 `cfg(test)` 가 있다. composition 은 루트에 남으므로 crate 를 나눠도 루트의 단위 시험에서 켜져 있다.
- `configuration::akra_home_dir()` 를 직접 부르는 곳은 전과 같이 단위 시험에서도 실제 홈의 경로를 읽는다. 코드를 옮기는
  조각(C2b, C3)이 그 호출을 `runtime_roots` 로 바꿀지 정한다. C2b 가 옮긴 코드에는 그 호출이 없다. C3 에서 정한다.

C2b 에서 옮긴 코드의 `cfg(test)` (2026-12-24):

- 제품과 다른 규칙 (Git 실행 파일) 은 루트의 `src/git_subprocess.rs` 가 자기 `cfg(test)` 로 고른다. platform 안의
  Git 감사와 `pinned_codex_command` 는 루트의 단위 시험에서도 제품 규칙을 쓴다. 전보다 엄격하다.
- 제품 함수 안의 hook (subprocess timeout, 원자적 교체) 은 `test-support` 에서 켜지고, 시험이 자기 thread 에 값을 넣을
  때만 일한다.
- enum 의 variant 에는 `cfg(test)` 를 두지 않는다. 다른 crate 의 `match` 가 다른 목록을 보게 된다.
- feature 로 여는 trait method 에는 기본 구현이 있어야 한다. `cargo test` 는 feature 만 켜진 루트 library 도 만든다.

C3 에서 옮긴 코드의 `cfg(test)` (2026-12-24):

- 상대 경로 실행 파일 (`app_server/connection.rs`) 과 리뷰 조회의 실행 파일 (`github/review_poller.rs`) 의 보안 검사는
  outbound 자신의 단위 시험에서만 느슨하다. 루트의 단위 시험은 제품 규칙을 쓴다.
- 로컬 저장소로의 push (`github/automation.rs`) 도 같다. 필요한 루트 시험 두 개만 `LocalPushTestGuard` 로 자기 thread 에서
  허용한다. guard 가 없으면 `test-support` 가 켜져 있어도 제품 규칙이다.
- `configuration::akra_home_dir()` 를 직접 부르던 곳을 `runtime_roots::akra_home()` 으로 바꾸었다. 제품의 값은 같다. 단위
  시험은 실제 홈 대신 시험용 임시 홈을 읽는다. 정책 파일을 읽기만 하는 두 곳 (`filesystem/issue_policy.rs`,
  `filesystem/issue_automation_policy.rs`) 은 그대로 둔다. 시험이 `AKRA_HOME` 으로 격리하고, 함께 쓰는 임시 홈은 정책 파일의
  폴더 권한 검사를 통과하지 못한다.
- 저장소 루트가 기준인 경로는 `akra-outbound` 의 `source_checkout()` 한 곳에서 얻는다. 실행 파일을 거부하는 폴더 목록이 전과 같은지
  시험이 확인한다.
- service 나 composition 이 필요한 시험은 루트의 `src/adapter/outbound/` 에 남는다 (Windows 121 개, Linux 122 개). 시험의 이름은 같다.

C4 에서 옮긴 코드의 `cfg(test)` (2026-12-24):

- 제품 함수 안의 hook 은 `test-support` 에서 켜진다. 값은 thread 마다 있거나 (`parallel_mode` 의 전달, 완료, PR 검사), 시험이 준
  경로에만 듣거나 (`normalization_recovery`), service 의 필드이다. 시험이 값을 넣지 않으면 제품과 같다.
- 원자적이지 않은 계획 저장 (`planning/authoring/init.rs`, `planning/repair/reset.rs`) 은 fake 가
  `allows_non_atomic_planning_authority_rewrite_for_tests()` 로 직접 허용할 때만 한다. 허용하지 않으면 제품과 같은 오류이다.
- 병렬 작업자의 기본 profile (`orchestrator_loop.rs`) 은 `cfg(test)` 로 남긴다. 열면 제품의 오류가 기본값으로 바뀐다. 루트의 단위
  시험은 제품 규칙을 쓴다. 그래서 dispatch 를 시험하는 곳은 제품과 같은 profile 저장소를 넣는다.
- outbound adapter 나 composition 이 필요한 시험은 루트의 `src/application/service/` 에 남는다 (macOS 1,019 개). 시험의 이름은 같다.
  두 package 의 시험이 함께 쓰는 fixture 는 `akra-services` 의 `test_support` 모듈에 있다.

### 6.2 확인 증거의 생성 제한이 풀린다

`pub(in crate::...)` 와 `pub(crate)` 는 crate 를 넘지 못한다. port 만 옮기면 생성자를 `pub` 으로 열어야 하고, 그러면 어느
crate 나 "사용자가 확인했다" 는 증거를 만들 수 있다. [crate 경계](../reference/ci-crate-boundaries.md) 는 이 생성 제한을
보존하라고 정한다.

| 타입 | 지금의 제한 | C2b 의 방법 |
| --- | --- | --- |
| `VaultUserConfirmation` (`evidence_vault_port.rs`) | `application` 만 만든다. `EvidenceVaultUnlockService` 가 살아 있는 grant 를 검사한 뒤 만든다 | grant 장부 (`sessions`, `VaultUnlockGrant`) 와 증거 발급을 타입과 같은 crate 에 둔다. 생성자는 private 이다. 키 저장소와 순서는 service 에 남는다 |
| `VerifiedHumanConfirmation` (`stored_command_port/issue_confirmation`) | 루트 crate 만 만든다. broker 검증 뒤에만 부른다는 규칙은 주석이다 | 제품 코드의 발급은 `gateway/confirmation.rs` 한 곳이다. 검증 성공을 증명하는 값 없이는 만들 수 없게 하고, 발급하는 곳을 경계 시험이 하나로 고정한다 |

- 두 타입의 생성과 역직렬화가 crate 밖에서 거절되는지 compile-fail 시험으로 확인한다. `akra-issue-core` 의
  `IssueValidationPassed` 가 같은 방법을 쓴다.
- 시험용 생성자 (`for_issue_in_test`) 는 `test-support` 에서만 연다.
- C2b 를 시작할 때 옮길 타입의 제한된 생성자를 모두 다시 찾는다. 위 두 개는 이름으로 찾은 것이다.
- C2b 의 결과: 두 타입의 필드는 private 이고 `Deserialize` 가 없다. 장부 `VaultGrantLedger` 와 trait
  `BrokerVerifiedAction` 은 `pub` 이다. 장부를 새로 만들거나 trait 을 구현하는 일은 컴파일러가 막지 못하므로 경계 시험이
  한 곳으로 고정한다.

- C4 의 결과: composition 이 부르던 `VerifiedWorkOrderAcceptance::from_verified_receipt` 는 `pub` 이다. `akra-services` 를 소비하는
  package 는 루트뿐이므로 부를 수 있는 범위는 전과 같다. 필드는 private 이다. Vault 키를 읽는
  `EvidenceVaultUnlockService::existing_key` 와 키를 담는 `LocalVaultMaintenance` 도 composition 이 쓰므로 `pub` 이다. 이 셋을 쓰는
  제품 파일은 경계 시험이 고정한다. 병렬 pool 의 `FreshPoolIntegrationTargetProof` 는
  필드를 열지 않고, 시험용 생성자만 `test-support` 에서 연다.
- 병렬 pool 의 slot 정리와 lease 기록 함수 (`PoolSlotCleanupLeaseAuthority`, `write_slot_lease` 등) 는 루트에 남은 시험이 쓰므로
  `pub` 이다. 실행 중의 확인 (변경 lock, worktree 동일성) 은 그대로이다. 루트의 제품 코드가 pool 을 직접 부르지 못하게 경계 시험
  `only_the_parallel_service_uses_the_slot_pool` 이 막는다.

### 6.3 C1 의 PR 이 자기 `Dev Gate` 를 통과하지 못한다

- `scripts/ci-dev-policy.json` 은 `domain::kernel_event::task_verification::tests::` 를 루트 libtest 의 필수 필터로 둔다.
  C1 뒤에는 이 시험이 루트에 없다. `ci-dev-run.mjs` 는 0 건을 실패로 처리한다.
- `Dev PR Checks` 는 PR 의 base 에 있는 정책을 쓴다. 병합 후 검사는 기본 브랜치 `prerelease` 의 정책을 쓴다. 그래서 C1 의
  PR 에서 정책을 같이 고쳐도 늦다.
- C1 뒤의 PR 도 막힌다. 루트만 바꾼 PR 도 같은 필수 필터를 쓰기 때문이다. 작은 Cargo workspace 에서 두 경우를 재현했다.
- 대책 (C0): 정책의 `contractPackages` 가 시험 모듈의 접두사마다 옮겨 갈 package 를 정한다. 그 package 가 workspace 에
  있으면 거기서, 없으면 루트에서 찾는다. 정한 곳에서 0 건이면 지금처럼 실패한다. 계약을 지우거나 0 건을 허용하지 않는다.
  `rootAfterFilters`, `rootDeferredFilters`, `rootFileContracts` 도 같다
  ([CI 운영 계약](../reference/ci-branch-strategy.md)).
- 승격을 조각마다 기다리지 않도록 C1 – C4 의 네 package 를 C0 에서 한 번에 등록한다.
- C0 이 `dev` 와 `prerelease` 에 모두 들어간 뒤에 C1 을 연다.

### 6.4 그 밖의 위험

| 위험 | 대책 |
| --- | --- |
| outbound 가 `CARGO_PKG_VERSION` 을 `clientInfo` 와 User-Agent 로 보낸다. crate 버전이 다르면 값이 바뀐다 | 새 crate 는 `version.workspace = true` 를 쓴다. 배포 스크립트의 버전 읽기도 같은 PR 에서 확인한다. 새 crate 의 버전은 `THIRD_PARTY_NOTICES` 에도 들어가므로 버전을 올릴 때 다시 만든다 |
| 기본 trace filter 가 `akra_ade=debug,warn` 이다. 새 crate 의 debug 기록이 빠진다. `with_current_crate_target` 도 `CARGO_CRATE_NAME` 을 쓴다 | C2b 에서 filter 가 workspace 의 모든 crate 이름을 포함하게 하고 시험을 둔다 |
| 시험 도우미 (`Noop*Port`, `sample_*` 등) 가 `cfg(test)` 뒤에 있어서 다른 crate 의 시험이 못 쓴다. 이름 기준으로 최대 약 50 개 | `test-support` feature 로 연다. 이 feature 는 항목을 더하기만 하고 동작을 바꾸지 않는다. `akra-domain` 은 C1 부터 쓴다 |
| crate 밖으로 공개한 항목은 `deny(dead_code)` 가 잡지 못한다 | 컴파일러가 요구하는 항목만 `pub` 으로 바꾼다. 일괄 치환하지 않는다. Unix 에서만 쓰는 항목은 Windows 빌드가 알려 주지 않으므로 Linux 에서도 `cargo check` 를 한다 |
| Windows `gateway_endpoint` 가 composition 의 profile 을 읽는다 | C2a 의 설정 값에 profile 을 넣는다 |
| services 와 outbound 의 시험이 서로를 쓴다 | 두 계층이 필요한 시험은 루트에 둔다 |
| 경계 시험이 `src/...` 경로 약 320 개를 읽는다 | 옮긴 경로를 같은 PR 에서 고친다. 검사를 지우거나 제외하지 않는다. 검사할 폴더가 없으면 조용히 통과하던 규칙 함수 2 개는 C1 에서 실패하게 고쳤다 |
| 옮기는 동안 다른 브랜치와 충돌한다. outbound 는 Rust 커밋의 59% 가 바꾼다 | 이동만 한 커밋을 따로 두고, 열린 Rust PR 이 적을 때 빨리 머지한다 |

## 7. 조각

조각 하나가 PR 하나이다. 첫 커밋은 파일 이동만 하고, 다음 커밋이 코드를 고친다.

| 조각 | 내용 | 완료 기준 |
| --- | --- | --- |
| C0 | CI 정책의 시험 필터가 package 를 구분한다. 코드는 옮기지 않는다 (§6.3) | 옛 위치와 새 위치의 fixture 에서 같은 시험을 고른다. 정한 위치에서 0 건이면 실패한다. `prerelease` 까지 들어갔다 |
| C1 | `akra-domain`. `check_native_pr.ps1` 의 `domain::` 필터 7 개가 새 package 를 찾는지도 확인한다 | 이동 전후의 시험 이름과 개수가 같다. 루트의 import 를 바꾸지 않는다 |
| C2a | 시험 안전장치를 명시적 설정으로 바꾼다. crate 는 만들지 않는다 | 세 값을 설정하지 않은 시험이 실패한다. 이 코드를 일반 dependency 로 쓰는 시험 crate 에서도 실제 홈과 Gateway 를 열지 않는다 |
| C2b | `akra-platform`, `akra-ports`, `test-support` | 확인 증거 두 타입의 compile-fail 시험이 통과한다 (§6.2). trace filter 시험이 통과한다. `clientInfo` 의 버전이 그대로이다 |
| C3 | `akra-outbound`. 모듈 단위 선별을 먼저 넣는다 (아래) | outbound 만 바꾼 PR 이 루트의 시험 library 를 빌드하지 않는다. `cargo check --all-targets` 는 루트를 계속 검사한다 (지금 중앙값 85초) |
| 판정 | C3 앞뒤의 `Dev Rust` 를 각각 10 건 이상 잰다. 같은 편집 유형, runner 와 OS, feature, 검사 범위끼리만 비교한다. cache 는 fallback 끼리만 비교한다. PR 에는 exact 가 없고, 새 member 는 한동안 miss 를 만든다. PR 마다 한 건만 쓴다 | 빌드 중앙값이 줄지 않으면 C4 로 가지 않는다. 늘어난 시험 시간을 보도록 job 전체 시간도 비교한다 |
| C4 | `akra-services` | 두 계층이 필요한 시험만 루트에 남는다 |
| C5 (조건부) | `akra-outbound` 를 저장소, 에이전트, 외부 제공자로 나눈다 | C4 뒤에도 outbound 시험 빌드가 병목일 때만 한다 |

C3 전의 시험 선별 (2026-12-24 측정):

- Linux 의 전체 루트 시험 (6,391 개, 334초, 병렬) 에서 outbound 결과가 나온 구간은 약 52초이다 (실행 50614194412). 다른 시험과
  함께 돈 값이므로 독립 crate 의 실행 시간이 아니다. `Dev Rust` 는 48 개씩 나누어 실행하므로 60 – 65초로 추정한다. C3 뒤에 job
  전체 시간으로 다시 잰다.
- outbound 만 바꾼 PR 의 시험 실행은 지금 약 1초이다 (26 건, 빌드 중앙값 247초, job 307초). 선별이 없으면 C3 의 이득 약
  105초 중 절반을 시험이 쓴다 (줄 수로 추정).
- 전역 변경은 모든 member 의 시험을 실행한다. 성공한 `Dev Rust` 331 건 중 149 건이 전역 변경이었다.
- 그래서 `boundedPackages` 로 계약과 바뀐 모듈만 실행한다 ([CI 운영 계약](../reference/ci-branch-strategy.md)). 위 26 건의 변경
  목록을 C3 뒤의 경로로 바꾸어 계산하면 시험 155 개 (중앙값, 최대 268 개) 이다. Windows 에서 잰 시험별 시간으로 전체의
  0.1% (최대 2.8%) 이다. 실제 job 으로는 아직 재지 않았다.

C3 에서 정한 native 시험의 범위 (2026-12-24):

- `run_native_rust_contracts.mjs --include-members` 는 새 member 의 나머지 시험을 Windows 와 macOS 에서 모두 실행한다. outbound 에는
  맞지 않다. 제외 목록이 Windows 명령줄 한계 (32,767 자) 를 넘고, 옮기기 전에는 두 OS 가 계약 필터만 실행했다.
- 그래서 소유 표에 `"nativeTests": "contracts"` 를 적은 package 는 루트처럼 계약 필터만 실행한다. 필터 126 개 (Windows) 가 고르는
  시험은 옮기기 전과 같은 1,121 개이다. 나머지는 전과 같이 Linux 의 workspace 전체 검사가 실행한다. C4 의 `akra-services` 도 같은
  표시가 필요하다.

판정의 결과 (2026-12-24): **통과. C4 로 간다.**

같은 편집 12 건을 C3 앞과 뒤의 `dev` 에 각각 적용한 PR (#3916, #3917) 의 `Dev Rust` 이다. 24 건 모두 cache 는 fallback 이다.

| `Dev Rust` 12 건의 중앙값 | C3 앞 | C3 뒤 |
| --- | ---: | ---: |
| Cargo 빌드 | 183.5초 (168 – 235) | 140초 (92 – 161) |
| 그중 시험 빌드 | 121.5초 | 79.5초 |
| job 전체 | 258초 (236 – 300) | 198.5초 (153 – 240) |
| 시험 실행 | 0.36초 (16.5 개) | 0.43초 (143.5 개, 최대 21.8초) |

- 위 표의 "PR 마다 한 건" 기준과 다르게 쟀다. C3 뒤의 일반 PR 이 10 건 모이기를 기다리지 않고, 같은 편집 12 건을 두 측정 PR 에
  차례로 올렸다. 앞뒤의 편집이 같으므로 편집 차이는 섞이지 않는다. 그 대신 서로 다른 일반 PR 12 건을 대표하지는 않는다.
- 빌드는 24%, job 은 23% 줄었다. C3 뒤에는 어느 실행도 루트의 시험 library 를 빌드하지 않았다.
- 실행 번호 (앞): 51449628297, 51449648451, 51450646529, 51450773015, 51451646880, 51451782622, 51452574624, 51452777829,
  51453645012, 51453869841, 51454558802, 51454732588.
- 실행 번호 (뒤): 51475550766, 51475567869, 51476239858, 51476250152, 51476863147, 51476930354, 51477604461, 51477616770,
  51478156794, 51478361430, 51478846347, 51479218222.

C5 는 시작하지 않는다 (2026-12-24). C3 뒤의 측정에서 outbound 만 바꾼 PR 의 시험 빌드는 중앙값 79.5초이다. C4 뒤의 시간은 재지 않았다.
일반 PR 에서 outbound 시험 빌드가 다시 병목으로 보일 때 이 표의 조건으로 정한다.

모든 조각의 공통 조건:

- `scripts/ci-crate-ownership.json` 에 package 와 옮긴 시험을 등록한다.
- [`akra-boundaries`](../../.agents/skills/akra-boundaries/SKILL.md) 의 검사와 커널 시뮬레이션 시험이 통과한다.
- 저장 형식, 공개 DTO, CLI 종료 코드를 바꾸지 않는다.
- Windows 와 macOS 의 계약 필터가 이동 전과 같은 시험을 고른다.

## 8. 하지 않는 것

- `src/core/` 는 나누지 않는다. Rust 커밋의 2% 만 바꾼다.
- 실행 파일만 따로 crate 로 만들지 않는다. 중심 library 가 작아지지 않는다.
- Goal 과 Issue Automation 은 이 계획에서 crate 로 만들지 않는다 (§1).
- 커널 실행부를 `akra-kernel` 로 나누지 않는다. inbound 와 composition 이 서로 79 번씩 참조한다. 이 순환을 끊는 일은
  이동이 아니라 설계 변경이다. C4 뒤에 별도 계획으로 정한다. 루트에는 그때까지 입구와 커널 실행부가 함께 남는다.

## 9. 결정

| 번호 | 질문 | 권장 | 고른 것 |
| --- | --- | --- | --- |
| Q-50-1 | `akra-ports` 를 허용하는가? [crate 경계](../reference/ci-crate-boundaries.md) 는 "큰 공용 core/ports crate로 순환 참조를 숨기지 않는다" 고 정한다 | 예. port 의 제품 코드는 바깥 계층을 참조하지 않는다. 숨기는 순환이 없다. C2b 에서 그 문장을 이 근거로 고친다 | 권장안 (2026-12-23) |
| Q-50-2 | 범위를 어디까지로 하는가? | C4 까지. 단, C3 뒤의 판정을 통과할 때만 C4 로 간다 | 권장안 (2026-12-23) |
| Q-50-3 | C2a 의 세 값을 설정하지 않았을 때 어떻게 하는가? | 오류를 낸다. 임시 폴더로 대신하면 제품의 설정 누락을 숨긴다 | 권장안 (2026-12-23) |

## 사용자 화면

화면 없음: 코드의 위치와 빌드 단위만 바꾼다. 제품의 동작과 화면은 바뀌지 않는다.
