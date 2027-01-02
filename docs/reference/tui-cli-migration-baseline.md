# TUI 전환 전 동작 기준

[#3546](https://github.com/RefinedStone/akra-desktop/issues/3546)의 기준 소스는
`78b25b30484ed7db674abaa58a7626d1b1d45c67`이다. 아래는 해당 소스의 기본 진입점과
실행 권한이다. 전환이 끝나면 [현재 제품 동작](current-product.md)에도 결과를 반영한다.

현재 소스의 R6 진입·롤백 계약은 [R6 검증](../validation/tui-r6-removal.md)에 있다.
아래 TUI 명령과 연결 시험은 전환 전의 이력이다.

## 실행 경로와 이관 범위

| 동작 | 현재 진입점 | 상태와 쓰기 권한 | CLI 경로 또는 이관 |
| --- | --- | --- | --- |
| 무인자 실행과 도움말 | `akra`는 TUI를 시작한다. `akra --help`는 사용법을 출력한다. `akra describe --json`은 정적 명세를 출력한다. | 무인자 경로는 설정을 초기화하고 로컬 Gateway에 붙는다. 두 명세 조회는 설정을 만들지 않는다. | 도움말과 명세 조회 유지. [R6](https://github.com/RefinedStone/akra-desktop/issues/3553)에서 무인자 실행을 CLI 도움말로 바꾼다. |
| Gateway 기동 | Gateway가 없으면 TUI가 로컬 데몬을 시작한다. 별도 `akra-gateway` 바이너리도 실행할 수 있다. | 사용자 프로필의 Gateway 잠금은 데몬이 가진다. 저장소 쓰기 잠금은 Gateway의 커널이 가진다. TUI를 닫아도 데몬은 유지된다. 기동 실패 시 TUI에 오류가 표시된다. | [R2a](https://github.com/RefinedStone/akra-desktop/issues/3548)의 공개 진입점은 `akra gateway start --json`이다. 응답은 준비된 로컬 엔드포인트와 기존 데몬 재사용 여부를 알려 준다. |
| 세션 목록 | `Ctrl+O`로 목록을 연다. 목록을 열거나 요청할 때 커널에 세션을 준비하도록 요청한다. | 커널의 세션 목록은 인스턴스별 상태다. 실제 대화는 공급자가 저장한다. 재접속 후 목록을 다시 동기화한다. | `akra kernel session load_sessions --json`, `akra kernel query sessions --json` 유지. |
| 저장된 대화 열기 | 세션 목록에서 항목을 고른다. | Gateway relay로 공급자 대화를 읽는다. 새 선택이나 연결 해제는 이전 조회가 화면을 덮는 것을 막는다. | CLI 세션 목록은 조회할 수 있다. Codex 대화를 여는 일반 CLI 경로는 [R2b](https://github.com/RefinedStone/akra-desktop/issues/3549)에서 이관한다. |
| 빈 대화 생성 | `:new`와 `Ctrl+T`로 새 대화를 시작한다. | Gateway relay로 빈 스레드를 만들고 첫 메시지는 별도 턴으로 보낸다. 생성 응답이 유실되면 사용자가 세션 목록에서 확인한다. | [R2b](https://github.com/RefinedStone/akra-desktop/issues/3549)에서 `akra kernel thread create_thread --workspace <directory> --json`으로 추가한다. 생성 응답은 저장소와 스레드 ID를 돌려준다. |
| 프롬프트 전송 | TUI 입력창으로 보낸다. | 저장소 커널이 요청을 접수한다. 공급자가 턴을 실행한다. 접수와 최종 결과는 별도 기록이다. | `akra kernel thread submit_prompt --thread-id <id> --prompt <text> --json` 유지. |
| 조향 | 실행 중 대화의 입력창으로 보낸다. | 커널은 현재 턴 ID를 대조한다. 턴이 바뀌면 오래된 조향을 거절한다. | `akra kernel thread steer_turn --thread-id <id> --expected-turn-id <turn> --prompt <text> --json` 유지. |
| 승인 | TUI의 대기 승인에 응답한다. | Gateway 커널이 승인과 서버 요청 ID의 일치를 확인한다. | `akra kernel approval decide_approval --approval-id <id> --server-request-id <id> --decision <choice> --json` 유지. 선택값은 명세에서 읽는다. |
| 대화 이름 변경 | 세션에서 이름을 편집한다. | Gateway 커널이 세션 변경을 실행한다. | `akra kernel session rename_session --thread-id <id> --name <name> --json` 유지. |
| 중단 | 실행 중에 중단 입력을 한다. | 중단 응답이 유실되면 결과 불명으로 표시한다. 재접속 때 중단 요청을 자동 반복하지 않는다. | `akra kernel thread stop_all --json`의 현재 범위 유지. CLI와 Desktop의 중단 결과 대조는 [R2b](https://github.com/RefinedStone/akra-desktop/issues/3549)에서 확인한다. |
| 자동 후속 | TUI가 현재 설정을 읽고 한도 변경과 일시 정지를 요청한다. | 저장소 커널이 설정을 기록한다. 다음 커널은 마지막 값을 복원한다. | `akra kernel query auto_follow --json`, `akra kernel auto_follow set_auto_follow_max_turns --value <n> --json`, `akra kernel auto_follow pause_auto_follow --json` 유지. |
| 작업 조회와 수동 tick | 계획과 병렬 작업의 TUI 화면은 잠겨 있다. | 저장 작업은 저장소 잠금을 잡은 커널이 처리한다. 수동 tick은 기존 distributor control plane을 호출한다. | `akra kernel query planning --json`, `akra kernel query task_result --task-id <id> --json`, `akra parallel-tick [workspace]` 유지. tick의 기존 출력은 텍스트다. |

ChatGPT 웹 대화는 이미 `akra web`으로 조회하고 제어한다. Codex 대화의 빈 스레드와
상세 조회는 이 표의 별도 이관 범위에 있다. [웹 실행기 명세](web-runtime-ownership.md)

## 화면 전용 범위

키 조합, 터미널 레이아웃, 색상, 스크롤, 모달, 로컬 초안 표시를 TUI와 함께 제거한다.
대화 목록, 메시지, 첨부, 대기 승인과 실행 상태는 Desktop 또는 해당 CLI 경로에서 확인한다.
키 조합보다 빈 대화, 조회, 중단, 승인처럼 사용자가 실행한 동작을 인수 기준으로 삼는다.

`:work`, `:parallel`, `:peek`, `:reviews`, `:queue`, `:directions`, `:doctor`,
`:planning`, `:reset`의 잠긴 화면은 TUI에서 실행 가능한 기능 목록에서 제외한다.
작업과 방향은 Desktop과 관리 웹에서 조회한다. CLI의 별도 `doctor`, `reset`,
계획과 병렬 상태 명령은 기존 계약으로 검증한다. `:peek`의 터미널 전용 배치는 제거 범위다.

## CLI 응답 기준

- CLI의 기계 명령은 JSON 한 줄과 종료 코드를 반환한다. 접수는 0, 커널 거절은 2, 잘못된 입력·연결 실패·실행 실패는 1이다. 접수 이후 `operation`과 `history`에서 완료를 읽는다.
- 저장 명령은 Gateway가 없을 때에도 저장소 잠금을 가진 command-only 커널에서 실행한다. 런타임 명령이 같은 방식으로 부팅되면 안 된다. 다른 소유자가 잠금을 잡으면 직접 쓰기를 거절한다.
- 재시도에는 같은 `--idempotency-key`를 쓴다. 같은 명령의 접수 응답을 잃었어도 한 번만 적용한다. 공급자는 접수한 빈 대화의 목록 반영을 늦출 수 있다. 확인할 스레드가 여러 개라면 사용자가 고른다.
- 재접속 뒤 읽기 준비 상태와 대상 저장소를 다시 확인한다. 오래된 결과를 현재 화면이나 작업에 연결하지 않는다.

## 회귀 시험

아래 기존 시험은 격리 저장소, 가짜 Gateway 또는 가짜 공급자를 사용한다. 실제 모델과 외부 게시를 호출하지 않는다.

```sh
cargo test --locked --test kernel_cli
cargo test --locked --test binary_entrypoints default_binary_and_akra_wrapper_share_help_and_error_contracts -- --exact
cargo test --locked --lib describe_only_client_follows_rejection_event_resend_and_operation_end
cargo test --locked --lib command_only_execution_flushes_logs_replays_and_preserves_open_work
cargo test --locked --lib command_and_legacy_tui_owners_both_block_direct_reset
cargo test --locked --lib a_lost_gateway_mutation_reply_is_not_replayed_on_reconnect
cargo test --locked --lib a_lost_stop_reply_is_not_replayed_and_does_not_consume_the_ordinary_reply
cargo test --locked --lib startup_waits_for_sync_and_lost_connection_is_not_ready
```

Unix에서는 `cargo test --locked --test tui_terminal_disconnect`로 가짜 Gateway 정상 연결과
Gateway 기동 실패를 별도 확인한다. `kernel_cli`의 Gateway 없는 저장 명령 및 오래된
리비전 거절 인수도 Unix에서 실행한다.

[R6](https://github.com/RefinedStone/akra-desktop/issues/3553)는 R2a와 R2b가 명시적
Gateway 기동, 기존 대화 조회, 빈 대화 생성, 중단을 보존한 뒤 진행한다. [R5](https://github.com/RefinedStone/akra-desktop/issues/3550)는
위 시험의 현재 동작을 CLI·커널 경계에서 계속 검증할 대체 시험에 연결한다. [R8](https://github.com/RefinedStone/akra-desktop/issues/3555)은
설치본의 CLI·Desktop 전환과 클라이언트 없이 진행하는 정상·재접속 경로를 검증한다.
