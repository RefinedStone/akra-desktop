# R6: CLI 진입점과 전체 화면 터미널 제거 (#3553)

## 실행 계약

- 현재 소스의 `akra`와 `akra-ade`는 명령이 없으면 `--help`와 같은 안내를 출력하고 0으로 끝난다. 유효한 설정 인자만 있는 경우도 같다. `--json`은 명시적으로 요청한 도움말에 JSON 봉투를 씌운다.
- `akra tui`는 잘못된 하위 명령이다. 설정을 만들지 않고 1로 끝나며, 일반 호출은 stdout에 JSON 오류, `--human`은 stderr에 진단을 남긴다. 명령 결과는 계속 JSON이 기본이다.
- 대화형 작업은 [Desktop](../ko/reference/product-status.md)에서 한다. 도움말과 달리 `akra gateway start --json`은 실제로 데몬을 시작하거나 재사용한다. `akra-gateway`는 별도 데몬이다.
- 이 변경에는 모델 변경·실제 선택 턴 중단·신뢰된 CLI 게시(#3786~#3788) 구현이나 새 배포본 게시가 없다. [R0](../reference/tui-cli-migration-baseline.md)의 유지 항목과 변경된 인수 범위는 #3722와 #3723의 검증 기록을 참고한다.

## 경계와 대체 시험

- 전체 화면 어댑터와 입력·클립보드·화면 전용 세션 탐색 및 부팅 경로를 삭제했다. Gateway 값 구독·복구 시험용 클라이언트는 테스트에서만 컴파일한다. 실제 Gateway와 Desktop 브리지, 저장소 커널, 승인과 잠금, 내장 데몬, 기존 데이터 판독은 별개다. 남은 명령·중계 호출자 조사는 #3554에서 한다.
- `ratatui`, `crossterm`, `insta`, `vt100`은 의존성 그래프에서 빠졌다. `unicode-width`의 직접 참조는 제거했지만 `serde-saphyr → annotate-snippets → unicode-width`는 남는다. `unicode-segmentation`은 대화 보조 기능, `signal-hook`은 프로세스 종료 처리에서 사용한다.
- 렌더링 전용 레이어 검사와 전체 화면 캡처 스크립트를 제거했다. POSIX·Windows·네이티브 CI는 `cli_terminal_entry`와 `kernel_headless_boundaries`를 실행한다. 열린 파이프를 유지한 상태에서 입력 없이 종료하는지 확인하고, Unix PTY에서는 터미널 모드와 실제 출력도 비교한다. 커널·자동화·저장 관련 경계 검사는 `architecture_boundaries`에 유지한다.

```sh
cargo test --locked --test cli_terminal_entry --test kernel_headless_boundaries --test binary_entrypoints --test kernel_cli
cargo test --locked --all-features --test cli_terminal_entry --test kernel_headless_boundaries --test binary_entrypoints --test kernel_cli
cargo test --locked --test architecture_boundaries
cargo test --locked --lib -- composition::kernel_host::simulation:: composition::gateway_kernel_client_runtime:: adapter::outbound::gateway_kernel_client:: describe_only_client_follows_rejection_event_resend_and_operation_end command_only_execution_flushes_logs_replays_and_preserves_open_work command_and_legacy_tui_owners_both_block_direct_reset
cargo tree --locked --all-features --invert unicode-width
node scripts/third-party-notices.mjs --check
```

## 되돌리기

설정 및 작업 데이터의 형식은 바꾸지 않는다. 기존 `[tui]` 설정과 예전 소유자의 잠금 판정은 유지한다.
실행 중인 작업을 먼저 마치고 해당 버전의 클라이언트와 Gateway를 정상 종료한 뒤, 기존에 사용하던
바이너리 묶음이나 고정한 npm 버전으로 되돌린다. 소스에서는 전환 전 리비전을 별도 worktree에서
빌드한다. 프로필과 저장소는 그대로 사용하고 초기화·데이터 삭제·잠금 파일 강제 제거는 하지 않는다.
다른 버전이 만든 데이터를 바꾸기 전에는 `--help`와 읽기 전용 조회로 진입점을 확인한다.
