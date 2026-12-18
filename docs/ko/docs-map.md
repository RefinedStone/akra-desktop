# 문서 지도

[English](../README.md)

이 페이지는 하나의 진실 소스를 빠르게 고르기 위한 지도입니다. 현재 구현 참조는 compact한 영문
원본과 한국어 번역을 함께 관리합니다. 저장소 테스트가 marker나 inventory를 직접 읽는 검증 계약은
독립 문서로 유지합니다. 미래 계획은 상태를 명시하고 경쟁 앱 조사는 제품별 최신 원문 한 벌만
유지합니다.

## 현재 구현

| 필요한 정보 | 영문 원본 | 한국어 |
| --- | --- | --- |
| 구현·UI·검증·배포·남은 작업 | [product-status.md](../reference/product-status.md) | [reference/product-status.md](reference/product-status.md) |
| 제품 화면, 명령, planning, parallel 흐름, 제한 | [current-product.md](../reference/current-product.md) | [reference/current-product.md](reference/current-product.md) |
| 전역·프로젝트·환경변수·명령행 설정 | [configuration.md](../reference/configuration.md) | [reference/configuration.md](reference/configuration.md) |
| 계층·상태 권한·보안 경계 | [architecture.md](../reference/architecture.md) | [reference/architecture.md](reference/architecture.md) |
| 저장소 지도, 코딩 규칙, 테스트, worktree, GitHub 전달 | [development.md](../reference/development.md) | [reference/development.md](reference/development.md) |
| Admin 게임 프런트엔드 runtime·renderer | [admin-game-frontend.md](../reference/admin-game-frontend.md) | [reference/admin-game-frontend.md](reference/admin-game-frontend.md) |
| Post-merge validation 운영·evidence·rollback | [pr-validation-rollout.md](../reference/pr-validation-rollout.md) | [reference/pr-validation-rollout.md](reference/pr-validation-rollout.md) |
| 설치와 첫 실행 | [README.md](../../README.md) | [README.md](README.md) |
| 네이티브 패키징과 배포 | [영문 runbook](../plan/13-native-packaging-and-operator-runbook.md) | [reference/release.md](reference/release.md) |

## TUI와 검증 계약

- [TUI 계층/시각 계약 원문](../design/07-tui-layered-architecture-and-aesthetic-contract.md) · [한국어](reference/tui-contract.md)
- [플랫폼 검증 matrix 원문](../plan/12-platform-validation-matrix.md) · [한국어 통합 안내](reference/validation.md)
- [TUI 테스트 방법론 원문](../validation/terminal-ui-testing-methodology.md) · [한국어 통합 안내](reference/validation.md)
- [TUI coverage inventory 원문](../validation/tui-coverage-matrix.md) · [한국어 통합 안내](reference/validation.md)
- [검증 기록](../validation/README.md)

## 계획 및 외부 조사

다음 문서는 현재 구현 계약이 아닙니다.

- [Akra Desktop 사용자 흐름: 경쟁 앱 7 개의 실제 순서(맡기기, 지켜보기, 답하기, 검토하기, 전달하기, 정리하기, 돌아오기)와 Akra 에서 끊기는 곳, 고칠 화면과 블루프린트 mock (제안)](../plan/33-akra-desktop-user-flows.md)
- [Akra 확장 통합 규약과 AI 양방향 조작: 모든 확장의 등록·호출 규약 하나, 블로그 버전 3 이전, 생성 payload 타입, 대화 모델의 확장 호출 정책(`allow`/`confirm`/`deny`)과 확장의 대화 넘김 grant (제안)](../plan/34-akra-extension-unified-protocol.md)
- [에이전트 양방향 화면 조작: 대화 모델이 Desktop 화면을 읽고, 열고, 입력 칸을 채우고, 폼으로 묻고, 카드를 그린다. 모델은 준비하고 사람이 실행한다. 조각 AU1 – AU11 (제안)](../plan/36-akra-agent-interactive-desktop.md)
- [위임 실행: 기능이 위임 작업을 내고, 경로 정책이 백엔드(Desktop 브라우저의 ChatGPT 채팅, 고립 Codex thread)를 우선순위로 고른다. 전달·진행·비정상 중단·결과의 공통 계약, 대체, PR 자동 리뷰. ChatGPT 백엔드는 akra-tunnel 에서 나눈 core 라이브러리를 쓴다. 조각 문서 `29-d1` ~ `29-d7`, codex-chatgpt-web 의 숨긴 브라우저 조사 `29-ref-codex-chatgpt-web` (제안)](../plan/29-akra-delegated-execution.md)
- [ChatGPT 대화를 Akra thread 로 보이기: ChatGPT 웹 대화와 tunnel 도구 호출을 Codex app-server 형식 thread 로 다시 만든다. Codex 없이 Gateway 뒤의 지울 수 있는 대역 host 가 답한다. 모델·effort·송신 조작은 codex-chatgpt-web 과 oracle 에서 배운다. 조각 A0 – D2, 견적, 게이트, 중단 기준 (제안, 임시 PoC)](../plan/37-chatgpt-thread-mirror-poc.md)
- [원격 tool host: ChatGPT PoC thread 가 tunnel 도구를 실행할 기계 (이 PC 또는 `tunnel-mac` 같은 다른 기계) 를 고른다. Desktop chat driver 와 shim 의 "tunnel 은 이 PC 에 있다" 가정을 걷어 내고, Desktop chat home 을 Tunnel launcher 와 나눈다 (제안, 설계 중)](../plan/38-remote-tool-host.md)
- [dot 위임 백엔드: dot 의 메시지 방에 작업 봉투를 보내고, 봉투는 정책의 모델과 effort 로 병렬 subagent 를 쓰고 봉투에 답장하라고 요청한다. Akra 는 답장만 본다. 완료는 dot 방 thread 의 live 끝난 턴으로 정한다. Akra 장부에서 동시 1건, dot 전용 하루 상한 없음 (공통 하루 제출 예산은 적용), 계정 사용량은 보여 주기만 한다. P1 – P3 구현과 실계정 확인 (2026-12-17), P4 는 조건부 제안 (부분 구현)](../plan/43-dot-delegation-backend.md)
- [기획에서 화면까지: 새 기획은 core 설계와 함께 기존 앱 위의 UI 시안을 낸다. 기존 앱은 실제 renderer, 바뀌는 부분은 slot 에 끼운 기획의 mock 컴포넌트, 값은 core 로직(시나리오의 가짜 답)이다. 사람과 시안 2 – 3 개를 비교해 고르고, 고른 시안이 core 범위를 정한다. core 설계, 고른 시안, core 범위 표가 있어야 승인한다. S1 – S4 구현, plan 43 다시 적용(S9), 블루프린트 삭제는 다시 정함 (부분 구현)](../plan/44-plan-screen-scenarios.md)
- [입력창에서 dot 에 보내기: 열린 Codex 대화의 입력창 글을 dot 에 보내고, 보낼 때마다 subagent 의 모델과 effort 를 사용자 정책의 목록에서 고른다 (`submit_delegation` 의 `dot_settings`, dot 결속 확인과 따로). 위임 값에 보낸 글, 고른 값, 보낸 쪽을 더한다. Akra 가 실행한 Codex 턴도 kernel skill 의 `akra` CLI 로 같은 명령을 보내고, `CODEX_THREAD_ID` 로 그 대화에 묶인다. dot 일은 Codex 대화에 끼우지 않고 옆 패널 "dot 일" 에 둔다 (제안, 사람이 시안 B 를 골랐다)](../plan/45-dot-composer-send.md)
- [에이전트 하네스 문서 구조: `AGENTS.md` 를 100 줄 이하의 지도로 줄이고, 여러 단계의 작업 절차를 저장소 스킬 (`.agents/skills/`, Claude Code 는 `.claude/skills/` 연결) 로 옮기고 판단이 필요 없는 단계는 스크립트가 한다. 규칙은 고치는 방법을 말하는 검사로 두고, `Dev Gate` 의 문서 검사기가 지도, 스킬, 기획 상태를 본다. 개인 메모리에만 있는 작업 절차를 저장소로 옮긴다. OpenAI 의 하네스 엔지니어링 글과 2026 년의 Codex, Claude Code, Agent Skills, 실측 자료를 근거로 한다 (구현 중: H1 문서 검사기, H2 지도 `AGENTS.md`, H3 `akra-deliver`, H4 `akra-boundaries`, H5 `akra-gateway-probe` 스킬 구현, 다섯 결정 모두 권장안)](../plan/46-agent-harness-docs.md)
- [이슈 자동화: 외부 이슈를 수집하고 정책으로 판정해 계획 큐와 병렬 전달로 실행한다. 자율 수준(관찰, 제안, 반자동, 자동), 사람 관문, 마감이 있는 결정 요청, 중재자 (제안)](../plan/28-akra-issue-automation.md)
- [Akra git 그래프: 커밋 그래프 화면과 git 작업 엔진(계획, 백업 ref, 되돌리기, hard reset, cherry-pick, sha 를 명시한 lease 의 강제 push, Akra 보호 브랜치 목록)과 Desktop 조작 설계 (제안)](../plan/27-akra-git-graph.md)
- [Akra Desktop 사용성: Codex 앱·Orca·OmO Desktop 과 비교한 차이(확대, 뒤로 가기, 오른쪽 클릭, 창 복원, 알림, 입력창, 스레드 목록)와 고칠 순서 (제안)](../plan/26-akra-desktop-usability.md)
- [주의 항목: kernel 이 "사람이 지금 해야 하는 것"을 한 번만 판정하고 client 는 그리기만 한다 (제안)](../plan/23-akra-attention-items.md)
- [Akra 관찰-제안 구조 (전체 그림): 일반 대화를 관찰하고 Akra 기능을 제안·실행, 기록은 Codex·관제와 주의는 Akra](../plan/20-akra-observe-and-offer.md)
- [Akra 커널 성질 목표: 재시작 복구, 경합 재현, 자기 설명, 정책으로서의 동시성, 엔진 중립](../plan/19-akra-kernel-quality-goals.md)
- [Akra 커널 아키텍처 수정안: 사람과 AI 에이전트가 같은 양방향 프로토콜을 쓰는 구조](../plan/18-akra-kernel-architecture.md)
- [K1 상세 설계: 결정 규칙과 타이머를 TUI 밖으로](../plan/18-k1-headless-decision-loop.md)
- [Akra Desktop 계획: Electron 앱 + 항상 실행되는 얇은 app-server Gateway](../plan/17-akra-desktop/README.md)
- [Codex for OSS 지원서 초안](../plan/14-codex-for-oss-application.md)
- [경쟁 앱 최신 compact 원문](../competitive/README.md) · [한국어 요약](competitive/README.md)

각 문서에 적힌 상태와 근거 시점을 기준으로 읽어야 하며, 이 자료의 내용이 곧 구현 완료를 뜻하지
않습니다.

## 유지 규칙

- 같은 계약을 여러 파일에 복사하지 말고 canonical current reference 하나를 수정합니다.
- 영문 원본과 `docs/ko/` 번역은 양방향 링크를 유지하고 같은 PR에서 갱신합니다.
- 경쟁 제품별 canonical 원문 한 벌과 compact 한국어 index만 유지하고 과거 snapshot은 Git 이력을
  사용합니다.
- 미래 계획이나 경쟁 앱 결론을 구현 완료 문구로 승격하지 않습니다.
- validation 상태 숫자는 손으로 고치지 않고 실제 기록에 summary helper를 실행해 확인합니다.
