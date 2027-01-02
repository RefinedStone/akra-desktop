# 정확한 변이와 관측 진단

이 기록은 [감사 본문](../../cargo-split-boundary-audit-4379.md)과
[실제 종료 코드/복구 해시](results.json)의 입력을 고정한다.

## 격리 재현 방법

기준 커밋 `35ce9ad5e3462c3a0bd1c655736398e52110f41f`와 이 PR의 최종 커밋을
각각 별도 worktree에서 시험한다. 운영 checkout·캐시를 쓰지 않는다.
`CARGO_TARGET_DIR`도 해당 실험만의 디렉터리로 지정한다.

1. 변이를 넣기 **전에** `cargo test --locked --test architecture_boundaries`를 실행한다.
2. 해당 명령이 빌드한 `architecture_boundaries` test executable의 경로를 보관한다.
   아래 정책 검사는 이 바이너리를 `--exact <이름> --nocapture`로 실행한다.
   바이너리는 빌드 때의 `CARGO_MANIFEST_DIR`에서 실제 변경된 소스를 읽는다.
3. `crates/services/src/application/service/mod.rs`, `crates/services/Cargo.toml`,
   `Cargo.lock` 원본을 바이트 그대로 보관한다.
4. 아래 조각을 **한 번에 하나만** service `mod.rs` 끝에 덧붙인다.
   각 함수는 공개되지만 **호출하지 않는다**. `cargo check`만 한다.
5. 정상/무단 import/직접 I/O/무단 발급/별칭은
   `cargo check --locked -p akra-services --lib`를 사용한다.
   manifest edge 추가 사례만 아래에 명시한 `--offline` 명령을 쓴다.
6. 표의 정책 검사를 실행한다. 종료 코드뿐 아니라 아래 진단과 실제 1개 실패를 확인한다.
7. 매 사례의 finally에서 원본 3개 파일을 복구하고 SHA-256 일치를 확인한다.
   마지막에 ports doctest와 정상 체크를 다시 실행한다.

| 입력 | 정책 명령 |
| --- | --- |
| 정상 | 아래 세 정책 모두 |
| dependency edge 추가 | `node scripts/check_crate_boundaries.mjs` |
| I/O, leaf 별칭, 형제 스코프 대조군 | `<test-executable> --exact application_services_have_no_direct_infrastructure_io --nocapture` |
| 발급 주체 | `<test-executable> --exact gateway_surfaces::human_confirmation_evidence_is_issued_only_after_the_broker_reply --nocapture` |

## 1. 정상 순수 함수

```rust
pub fn a3_positive_control(value: &str) -> usize { value.len() }
```

컴파일 0, dependency policy 0, I/O policy 0, evidence policy 0. 전후 동일.

## 2. 선언하지 않은 crate와 금지 edge 추가의 차이

```rust
use akra_outbound as _;
```

manifest 수정 없이 실행한 실제 진단(전후 동일):

```text
error[E0432]: unresolved import `akra_outbound`
125 | use akra_outbound as _;
    |     ^^^^^^^^^^^^^^^^^^ no external crate `akra_outbound`
error: could not compile `akra-services` (lib) due to 1 previous error
```

별도 사례에서는 동일 소스에 더해 services manifest의 `[dependencies]` 바로 아래에 정확히 다음을 추가한다.

```toml
akra-outbound = { path = "../outbound" }
```

`cargo check --offline -p akra-services --lib`는 전후 모두 0이다.
이 명령이 격리 lockfile을 갱신하게 한 다음 정책을 실행하면 전후 모두 1과 다음 진단이다.

```text
Forbidden workspace edge: akra-services -> akra-outbound (normal).
```

manifest·lockfile도 원본으로 복구한다. `--locked`의 lock 갱신 거절을 아키텍처 탐지로 세지 않는다.

## 3. 서비스의 직접 I/O

```rust
pub fn a3_direct_io() -> std::io::Result<String> {
    std::fs::read_to_string("A3-NEVER-EXECUTED")
}
```

컴파일은 전후 0. 정책은 전후 101. 실제 진단에서 문자열은 분석기가 공백으로 가린다.

```text
architecture boundary violations:
crates/services/src/application/service/mod.rs:125: pub fn a3_direct_io() -> std::io::Result<String> { std::fs::read_to_string(                   ) } matched `std::fs` in rule `application services must express filesystem, process, environment, and Git effects through outbound ports`
Fix: add or use an outbound port under crates/ports/src/application/port/outbound for the effect and implement it in crates/outbound/src/adapter/outbound
test result: FAILED. 0 passed; 1 failed; 0 ignored
```

## 4. 서비스의 무단 증거 발급 경로

```rust
use crate::application::port::inbound::stored_command_port::issue_confirmation::{
    BrokerVerifiedAction, IssueConfirmationTarget, VerifiedHumanConfirmation, IssueConfirmationError
};
pub struct A3ForgedAction(pub IssueConfirmationTarget);
impl BrokerVerifiedAction for A3ForgedAction {
    fn into_verified_parts(self) -> (IssueConfirmationTarget, String) {
        (self.0, "a3-fixture".to_owned())
    }
}
pub fn a3_unauthorized_confirmation(
    target: IssueConfirmationTarget
) -> Result<VerifiedHumanConfirmation, IssueConfirmationError> {
    VerifiedHumanConfirmation::from_verified(A3ForgedAction(target))
}
```

컴파일은 전후 0. 정책은 전후 101. **이 함수를 호출하거나 실제 broker 증거를 만들지 않는다.**
private field를 건드리지 않고도 외부 구현/호출이 컴파일된다는 검증이다.

```text
assertion `left == right` failed: only the broker client may import and implement the proof trait
  left: [("src/adapter/inbound/gateway/confirmation.rs", 2), ("crates/ports/src/application/port/inbound/stored_command_port/issue_confirmation/mod.rs", 2), ("crates/services/src/application/service/mod.rs", 2)]
 right: [("src/adapter/inbound/gateway/confirmation.rs", 2), ("crates/ports/src/application/port/inbound/stored_command_port/issue_confirmation/mod.rs", 2)]
```

## 5. 그룹 import의 leaf 별칭

```rust
use std::{fs as a3_disk};
pub fn a3_aliased_io() -> std::io::Result<String> {
    a3_disk::read_to_string("A3-NEVER-EXECUTED")
}
```

컴파일은 전후 0. 기준 정책은 잘못 통과(0), 최종 정책은 거절(101).
최종 검사는 import 자체를 정규화하여 다음 실제 진단을 낸다.

```text
application services must use outbound ports, including through aliased infrastructure paths:
crates/services/src/application/service/mod.rs: std::fs
```

## 6. 리뷰에서 추가한 형제 스코프 정상 대조군

```rust
pub mod a3_scope_a {
    use std as platform;
    pub fn span() -> platform::time::Duration { platform::time::Duration::ZERO }
}
pub mod a3_scope_b {
    pub mod platform { pub mod fs { pub fn count() -> usize { 1 } } }
    pub fn count() -> usize { platform::fs::count() }
}
```

첫 구현 `11b0d4d53`에서 컴파일 0, 정책 101로 오탐을 재현했다.

```text
application services must use outbound ports, including through aliased infrastructure paths:
crates/services/src/application/service/mod.rs: std::fs::count
```

`fs::count`는 로컬 모듈의 순수 함수다. 새 보완 검사에서 파일 전체 alias 확장을 제외한
최종 구현은 컴파일 0, 정책 0이다. 이 조각은 원래 117건의 검사에는 추가 제약이 없던 정상 코드다.
새 보완 검사에만 이 한계를 적용했으며 기존 semantic 검사들의 동작은 바꾸지 않았다.

## 기록의 정밀도

위 조각은 실행한 함수·import·manifest 변경을 그대로 담는다. 가독성을 위해 Rust 줄바꿈만 풀어 썼다.
진단에서 절대 workspace 경로·프로세스 ID·가변 시간은 제외하고 판단 원문을 보존했다.
`test result` 요약은 통과/실패/ignored까지만 발췌했다.
원본 전체 로그는 구현과 독립 리뷰 때 대조했고, 저장된 JSON에는 복구 해시와 각 명령의 실제 종료 코드를 둔다.
