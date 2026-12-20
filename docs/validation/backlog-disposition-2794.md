# 미등록 잔여 작업 조사 마감 기록

2026-12-11에 [조사 #2794](https://github.com/RefinedStone/akra-desktop/issues/2794)의 조건부 항목을 `dev@86c1d1777`과 GitHub 이력에 대조했다.
이 검토에는 새 빌드, 모델 턴, 제품 공급자 쓰기 호출이 없었다.

기존 하위 87건 중 86건이 `completed`이고 실계정 검증 #2860이 열려 있었다. 완료된 86건은 병합 PR이 종료 기록에 연결된 35건과 수동 종료 51건이다. 수동 종료 항목은 본문·댓글을 대조했다. 마지막 댓글이 리뷰인 경우에는 본문의 종료 근거, 변경 이력 또는 현재 계약까지 확인했다. Ubuntu 사용자 검증기의 미지원 결정(#2861)과 Fast Gate 제안을 대체한 정책(#2868)도 해당 범위의 결과로 기록했다.

조건이 충족된 다섯 조각을 추가한 뒤 하위는 92건이다. #2860은 권한이 있는 샌드박스와 제품 연결이 필요해 실계정 인수를 보류한다. G7·G8은 Git 작업의 복구와 결과 일치를 검증할 구현 단위로 남긴다. A03의 새 조각은 경로 선정, 색인, 턴 인계의 데이터 경계가 달라 각각 검증한다. 열린 여섯 이슈의 인수 기준은 각 이슈가 계속 추적한다. [실계정 검증 #2860](https://github.com/RefinedStone/akra-desktop/issues/2860)

## 조건부 항목의 판정

| 조사 항목 | 현재 근거와 추적 범위 |
| --- | --- |
| A09 설치·버전·업데이트·복구 | Windows와 macOS 개발용 설치 경로를 확인했다. 실제 Tunnel 복구와 정식 설치·업그레이드는 #3196과 #2589에서 추적한다. [R8 설치 기록](../plan/17-akra-desktop/roadmap/R8-packaging-and-operations.md) |
| A12-3 두 번째 실행기·R7 Claude | 대상 엔진과 실제 인증·대표 작업 계약이 아직 없다. 이슈 자동화의 두 번째 실행기는 #2569, 대화 제목의 다른 실행기 연결은 #3403의 기존 범위를 따른다. [R7 계획](../plan/17-akra-desktop/roadmap/R7-claude-backend.md) |
| R01-2·3 한도·예약·정산, R02 외부 권한 | #2771은 작업별 관측 토큰을 기록한다. #2859는 계정 한도를 넘거나 알 수 없으면 자동 시작을 보류한다. #3449는 로컬 외부 CLI 권한을 완료했다. 추가 예산 집행·정산과 다른 신뢰 수준의 클라이언트는 실제 사용 범위를 정할 때까지 보류한다. [현재 제품](../reference/product-status.md) · [Plan 39](../plan/39-desktop-external-agent.md#6-로컬-세션-인수-기록) |
| K4-9b·9c admin 병렬 제어·PR 검증 이전 | K6 전환과 K4-9d는 반영됐다. admin 단독 실행, 스케줄러 수명, 재시작 뒤 병렬 설정 복원, `parallel-tick`의 Q-9b 결정은 남아 있다. 해당 결정을 묶어 전환 범위를 정한다. [K6](../plan/18-k6-q5-single-entrance.md) · [K4-9b](../plan/18-k4-9b-parallel-control.md#5-사용자가-정할-것) |
| K4-10 MCP·SDK, Q5-4·5·6과 동시 턴 공개 | K6 이후에도 TUI 클라이언트는 `run_host_cycle`을 호출한다. 생성 SDK를 요구하는 소비자와 실제 엔진의 동시 턴 검증 근거가 확인되면 각 변경을 분리한다. [K4 스펙](../plan/18-k4-command-spec.md) · [Q5 남은 정리](../plan/18-k6-q5-single-entrance.md#36-남은-정리-q5-4--q5-6) |
| Plan 24 E5·E6·E7 | 저장소 선언 명령 recipe와 사람이 확인하는 data·http·screen 판정은 #2810과 #2811에서 검증했다. 두 번째 자동 recipe, 리뷰 슬롯 계약, 일반 대화 게이트의 선행은 남아 있다. [증거 계약](../reference/task-evidence.md) · [Plan 24](../plan/24-akra-evidence-harness.md#6-순서-proposed) |
| Plan 20 관찰자·카탈로그, Plan 22 자동 연결·검색·전달 | #2819의 PR 관찰 제안과 #3412의 작업 슬롯 manifest는 구현됐다. #2828의 비교는 문서 선택을 다뤘다. 범용 관찰자와 기능 카탈로그는 실제 사례와 소비자를 정할 때까지 보류한다. 문서 경로 연결, FTS5, 사용자 턴의 짧은 전달은 #3486, #3487, #3488에 등록했다. [관찰 계획](../plan/20-akra-observe-and-offer.md) · [컨텍스트 계획](../plan/22-akra-work-context.md) |
| A06 영속 예약, A08-3 요약 계보, A10-3 진단의 이슈 연결 | 다음 턴 예약의 현재 계약은 세션 내 실행이다. 요약 계보와 진단에서 이슈 초안을 여는 범위는 실제 사용 사례 확인 뒤에 나눈다. [다음 턴 예약](../reference/desktop-next-turn-queue.md) · [요약 계획](../plan/17-akra-desktop/roadmap/R6-context-compaction.md) |
| R2·R3·R4·R9, Dots D3·D4, U6·P2 및 Linux | 터미널 복원, Chrome 쿠키 가져오기, Slack 업무 패널은 각 계획의 미결 범위다. R9의 브라우저·화면 근거는 Plan 35와 겹치는 범위를 재사용한다. Dots 관리·클라우드 컴퓨터 조작과 U6·P2는 구현 근거가 확인된 범위만 별도로 추적한다. Linux 배포·OS 인수는 제품 지원 결정 뒤에 진행한다. [R2](../plan/17-akra-desktop/roadmap/R2-terminal.md) · [R3](../plan/17-akra-desktop/roadmap/R3-browser-panel.md) · [R4](../plan/17-akra-desktop/roadmap/R4-work-panels.md) · [R9](../plan/17-akra-desktop/roadmap/R9-agent-browser-and-screenshots.md) · [Plan 35](../plan/35-akra-desktop-visual-evidence-loop.md) · [Dots](../plan/17-akra-desktop/reference/dots-integration.md) · [Plan 26](../plan/26-akra-desktop-usability.md) |
| Plan 27 G7·G8 | #2847–#2849의 G4–G6이 완료됐다. 기존 파일·hunk stage는 재사용한다. 그래프의 merge·대화형 rebase·stash는 #3484, 메모리 경로와 기존 Git 경로의 의미·성능 비교는 #3485에 등록했다. [Plan 27](../plan/27-akra-git-graph.md#9-조각) |
| 이슈 자동화 확대 | #2860의 Jira·Linear 샌드박스 쓰기와 제품 실계정 검증이 남았다. 외부 제공자 gated/auto, 모델 판정 확대, OAuth와 Telegram 확장은 이 근거를 기다린다. [Plan 28](../plan/28-akra-issue-automation.md) |
| 저장 공간 분석 확장 | #2596, #2620, #2630의 Windows 읽기·공동 탐색 범위를 유지한다. 삭제·정리, macOS/Linux, HDD 실측, scanner 격리는 별도의 적용·측정 범위다. [Plan 30](../plan/30-kernel-extensions-and-storage-analysis.md) |
| CI nextest·샤딩·Workspace·E2E 가중치 | crate 분리와 선택 검증은 #2690과 #2911에서 추적한다. 기존 `cargo test`를 유지하고 nextest는 목록 및 시간 비교 뒤 재판정한다. Desktop E2E에는 시간 입력을 받을 수 있는 분할 실행기가 있다. 실제 가중치 적용은 동일 조건의 실행 기록이 필요하다. [Rust 시험 계약](../reference/ci-rust-tests.md) · [Desktop 분할](../reference/desktop-e2e-shards.md) |
| TUI fullscreen 실제 터미널 행 | K6-2의 가짜 wire와 TestBackend 화면 근거를 보존한다. 새 실제 모델 턴과 정확한 터미널 행의 실측은 이 조사에서 실행하지 않았다. [K6-2 검증 범위](../plan/18-k6-q5-single-entrance.md#k6-2a-2026-11-27-2799-의-첫-조각) |
| Akra ADE 첫 정식 릴리스 | #2585, #2586, #2587, #2590이 닫혔다. 설정 호환 #2588, 설치·업그레이드 #2589, URL 전환 #2591이 남아 있다. [리브랜딩 Epic #2584](https://github.com/RefinedStone/akra-desktop/issues/2584) |
| 블로그 B5·B6·B8 및 외부 발행 | 그래프에서 원고 만들기, 새 작업 표시, 대화 명령은 별도 사용 요청이 확인될 때 시작한다. 외부 발행은 원고 검토와 발행 대상 결정을 전제로 한다. [Plan 31](../plan/31-akra-auto-blog.md) |
