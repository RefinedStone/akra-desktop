# 2026-12-07 CI 정책과 실제 실행 증거

관련 이슈: #2907, #2906, #2911.

## 결정과 범위

[PR #3081](https://github.com/RefinedStone/akra-desktop/pull/3081)은 2026-12-01 04:50:50 UTC에
`c3aa7f04fa36c43ae2eb4e18b5c0c5502f0d727e`로 병합됐다.
[승인 기록](ci-branch-rollout-20261201.md)과 [현재 운영 계약](../reference/ci-branch-strategy.md)에
따라 작은 dev PR, 누적 after 검증, exact SHA의 main 확인, 고정 prerelease 후보의 전체
검증을 분리한다. #2907의 selected matrix 및 실패 행만 재실행하는 이전 운영 요구는
이 승인된 대안으로 대체한다. 이전 selected matrix의 원래 인수 조건을 모두 통과했다는
결론을 내리거나, 이전 날짜의 시험 기록을 새 성공 기록으로 고치지 않는다.

아래 자료는 2026-12-07의 읽기 전용 조사 결과다. 기준 소스는
`b242f4a28f53d1ebce9138defbc2d871929db841`이며 이 조사에서 빌드·시험·dispatch를 새로
실행하지 않았다. [정규화한 증거 JSON](ci-tiered-acceptance-20261207.json)은 실제 run과
job ID, source/tree, harness blob, 계획 hash 및 내려받은 artifact의 SHA-256을 보존한다.
원본 로그·환경 값·로컬 사용자 경로는 포함하지 않는다.

## 1. 고정 후보의 전체 Native CI

[run 47028736227 / attempt 2](https://github.com/RefinedStone/akra-desktop/actions/runs/47028736227/attempts/2)는
`Native PR Checks`의 `pull_request` 실행이며 성공했다.

| 결속 항목 | 값 |
| --- | --- |
| API의 PR head / 고정 후보 | `171af41cfd8aadbd9146c750571902b6a212d852` |
| 실제 merge checkout / 실행 harness | `b4cb72d51c8a10ad2bee449160a85752cce96349` |
| 두 커밋의 동일한 tree | `8d2f97d8258845ceb9d45b7e2addd5ae7ae0bbc6` |
| workflow ID | `266083977` |
| 계획 모드 | `forceFull: true`, matrix `mode: full`, selected rows 0 |
| 최종 Gate | [CI Gate 144038567665](https://github.com/RefinedStone/akra-desktop/actions/runs/47028736227/job/144038567665), success |

Linux Rust, Windows ordinary/verification, macOS ARM64, Linux native validator, Node/Admin,
Desktop 두 shard 및 Rust lint/architecture의 필수 job이 모두 성공했다.
`Selected Rust`, `Selected Rust Results`, `Rust Smoke Check`는 full 계획에서 생략됐다.
API의 PR head를 실제 merge checkout이라고 바꿔 적지 않았으며, 두 tree의 동일성과
checkout의 workflow/planner blob을 별도로 확인했다.

이 결과는 **해당 고정 checkout의 기존 전체 workflow 성공**을 증명한다. 현재 dev HEAD의
전체 성공, 세 OS × default/all features의 시험 이름 전수 동일성, 옛 selected matrix의
실제 실행, 성능 개선을 증명하지 않는다.

## 2. Dev 누적 선택 검증

[run 47716400985 / attempt 1](https://github.com/RefinedStone/akra-desktop/actions/runs/47716400985/attempts/1)은
`Dev After-Merge`의 `push` 실행이며 성공했다.

| 결속 항목 | 값 |
| --- | --- |
| 실제 source / 봉인 시 dev HEAD | `fe936b44b0905c702f0a04beef415126ff43dd96` |
| source tree | `25cc33e01de6e809d9b12b9d348699f2416abcb2` |
| 호환 성공 baseline source | `76055039ca173f41b84a2af57d9ae10fcb6bca4f` |
| baseline run / attempt | `47711151589` / `1` |
| 실행 policy / harness | `6341817a264d22a8ae9f65a098f2dedea29a921e` |
| workflow ID | `436536701` |
| 계획 | after / incremental, required lanes `rust` |
| 실행 보고 | 31개 명령 모두 성공, 선택 337개 / 실행 337개 test cases |
| 최종 Gate | [Post-Merge Gate 146297315223](https://github.com/RefinedStone/akra-desktop/actions/runs/47716400985/job/146297315223), success |

input, plan, evidence 및 Rust 보고서의 source/tree, policy digest, plan hash, run/attempt가
서로 일치한다. 제품 source와 정책 harness는 별도 커밋이다. 계획은 root 모듈과 빠른
통합 계약을 선택하며 Node/Windows/macOS는 생략한다. 느린 root 계약 및 전체 플랫폼·
Desktop 범위는 prerelease 단계에 남는다.

`337/337`은 이 lane이 보고한 시험 case 수다. 전체 프로젝트의 고유 시험 이름 inventory나
전체 제품 검증 수가 아니다. 이 실행은 Dev의 선택·실행·동일 attempt 집계가 실제로 동작한
증거이며, 위 Native 실행과 source가 달라 같은 소스의 full/selected 비교 쌍으로 사용할 수 없다.
현재 Dev 계획은 lane 구조이므로 옛 selected matrix의 `matrixHash`도 만들어 붙이지 않는다.

## 3. Artifact 출처와 보존 한계

2026-12-07 04:31:35 UTC의 GitHub metadata readback에서 다음 세 artifact는 만료되지 않았고
저장소 ID `1201646585`, 원본 run과 source head가 일치했다. 내려받은 ZIP의 SHA-256은
GitHub가 반환한 digest와 같았다. 개별 JSON bytes의 SHA-256도 별도로 확인했다.

| Artifact ID | 이름 | 만료 시각(UTC) |
| --- | --- | --- |
| `15686307344` | `ci-validation-plan-47028736227-2` | 2026-12-17 04:40:01 |
| `16016110408` | `ci-dev-plan-47716400985-1` | 2027-01-05 23:28:58 |
| `16015719404` | `dev-after-evidence-47716400985-1` | 2027-01-05 23:40:14 |

정규화 JSON에는 artifact ID, ZIP hash 및 내부 파일 hash가 있다. ZIP/JSON **바이트 hash**와
계획·matrix·결과·증거의 **논리적 hash**는 서로 다른 값이므로 섞어 비교하지 않는다.
이 기록은 조회 당시의 역사적 증거다. artifact의 보관 기간이 남았다는 사실이나 이 문서의
존재가 이후 정책에서 요구하는 최신성·실행 자격을 대신하지 않는다.

## 4. 이슈별 판정

| 이슈 | 이번 판정 | 계속 필요한 확인 |
| --- | --- | --- |
| #2907 | 승인된 단계별 정책으로 대체하고 현재 운영·실제 연결 증거를 문서화 | 원래 selected matrix의 모든 인수 조건을 통과했다고 주장하지 않음 |
| #2906 | 로컬 planner의 현재 기본 base를 `origin/dev`로 바로잡음 | 실제 Windows/POSIX dirty worktree의 선택 Cargo argv·package/target·입력 변경·실패 전파·target/incremental 보존 |
| #2911 | 정책 전환과 실제 전체/선택 실행의 존재 확인 | 동일 조건의 범위 비교와 정량 성능 인수; `acceptance.complete`를 true로 바꾸지 않음 |

[기존 조건별 측정](ci-matched-2864-2865-20261128.md)과
[cache 관측 기록](ci-warm-cache-2866-receipt.md)은 각자 적힌 조건과 한계를 유지한다.
서로 다른 source·OS·runner·cache 상태의 결과를 합쳐 새로운 matched 성능 수치로 계산하지
않는다. 로컬과 CI, pre/after/full 사이의 정책 차이를 같은 계획 hash로 숨기지 않는다.

## 5. 재확인 방법

위 run URL에서 attempt를 고정하고 job 결론을 확인한다. 해당 run의 artifact를
정규화 JSON의 ID·SHA-256과 대조한 다음, source/tree·harness blob·policy/plan·결과의
결속을 확인한다. 일부 job의 과거 성공을 다른 attempt의 누락 결과 대신 사용하지 않는다.
새 검증이 필요하면 [운영 계약](../reference/ci-branch-strategy.md)에 따라 전체 attempt를
다시 실행하거나 새 dispatch를 사용한다. 이 문서 PR 자체는 검증 실행이나 외부 설정을 변경하지 않는다.
