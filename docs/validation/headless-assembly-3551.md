# R3 #3551 — 헤드리스 커널 조립 경계

## 실행 경계

- RepositoryKernelRegistry가 저장소별 잠금을 먼저 획득하고 개입·바인딩·댓글 요청 복구를 수행한다.
- build_native_application_for_workspace는 공용 서비스만 준비하며 화면·터미널·클립보드 객체를 만들지 않는다.
- NativeApplicationAssembly::into_headless_runtime은 NativeClientRuntime::from_services에 서비스를 직접 연결한다.
- 검증 핸들은 병렬 제어와 저장소 소유자가 공유하고, 바인딩 일시정지·검증·저장 명령·증거 서비스를 기존 순서대로 연결한다.
- 저장소 이벤트 로그·관찰자·이슈 서비스 연결 후 KernelHost를 시작한다. 종료 시 작업 권한과 관찰자를 닫고 잠금을 해제한다.

## TUI 클립보드 경계

- 기존 TUI Gateway 클라이언트만 build_tui_gateway_client의 반환값에서 불투명한 clipboard trigger를 받는다.
- 클립보드 어댑터는 Gateway 접속 성공 후 TUI 클라이언트에서만 생성하며, 커널 소유권·복구·헤드리스 시작에는 개입하지 않는다.
- 과거 NativeTuiApplicationComposition/BoundNativeTuiApplication 래퍼는 cfg(test)로만 남겨 소유권 회귀 검사를 보존한다.

## 검증

- kernel_headless_boundaries는 헤드리스 진입점에서 TUI/클립보드 생성을 금지한다.
- architecture_boundaries는 TUI 클라이언트의 불투명 포트 계약과 새 직접 생성자의 composition 전용 가시성을 검증한다.
- failed_headless_assembly_releases_ownership_before_a_retry는 조립 실패 후 잠금 해제와 새 단일 커널 기동·조회·종료를 검증한다.
- 기존 커널 시뮬레이션·일시정지 복구·Gateway/TUI 경계·Desktop 검증은 제거하지 않는다.
