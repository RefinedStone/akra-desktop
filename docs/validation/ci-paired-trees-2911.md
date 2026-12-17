# 같은 Git 트리에서 대조한 단계별 Rust 검증 (#2911)

2026-12-17 KST, 분석 기준 `dev@36fa9bdd8412ad86300e8dee227fb76c2f0b5df1`.
기존 공개 실행 네 건만 읽었다. 별도 CI·컴파일·캐시 저장이나 정책 변경은 없었다.

**판정: 한 쌍에서는 선택 시험 620개가 모두 full 로그에 있었고, 다른 쌍에서는 PR 시험
37개가 모두 after에 있었다. 같은 수정에 대한 성능 개선 여부는 아직 미확인이다.**
두 쌍은 서로 다른 제품 소스다. 한 쌍 안에서도 정책과 실행 범위가 다르다.

## 1. 같은 트리의 after와 full

Git 트리 `6ae945a7f02c53628ae78067374d2a84601cb9b7`. 양쪽 checkout의 파일은 같고
커밋과 base는 다르다. 모두 첫 시도에 성공했다.

| 항목 | Dev After-Merge (push) | Native PR Checks (dispatch) |
| --- | --- | --- |
| 실행 | [48172985255](https://github.com/RefinedStone/akra-desktop/actions/runs/48172985255/attempts/1) | [48277960076](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/attempts/1) |
| source | `57f81a8c1b90d086b837a4a9e397eed8c994bf69` | `bd998c869d0200224469e01901acf870408b0b66` |
| 기준 | `7f502f04010d`부터 누적 36개 파일, globalChange | `57f81a8c1b90`부터, forceFull |
| 계획 | incremental, Node·Linux·macOS·Windows | full, selected matrix 0행 |
| run 생성 → 마지막 job 종료 | 759초 | 3,011초 |
| 성공 job 수 / 시간 합 | 6개 / 604초 | 12개 / 8,617초 (별도 skip 3개) |
| Linux Rust job | [232초](https://github.com/RefinedStone/akra-desktop/actions/runs/48172985255/job/147855990941) | [670초](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/job/148213103903) |

[after 증거](https://github.com/RefinedStone/akra-desktop/actions/runs/48172985255/artifacts/16223344659)의
Linux Rust 명령 47개에서 실제 `--exact`로 전달한 (실행 파일명, 시험 이름)을 추출했다.
[full 계획](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/artifacts/16270622860)의
Linux workspace 실행 로그에서 해당 실행 파일 하위에 동일한 이름의 `ok`가 찍혔는지 대조했다.

| Linux 대상 | 선택 | full 로그에서 일치 |
| --- | ---: | ---: |
| akra-ade lib | 231 | 231 |
| akra-issue-core / akra-native | 53 / 55 | 53 / 55 |
| akra-verification / akra-verification-native | 28 / 29 | 28 / 29 |
| architecture_boundaries | 152 | 152 |
| binary_entrypoints / kernel_cli / native_validation_scripts | 9 / 5 / 58 | 9 / 5 / 58 |
| 합계 | 620 | 620 |

선택과 full의 ignored 교집합은 0개였다. **역방향 포함 관계는 성립하지 않는다.**
full의 root lib 본 실행은 6,782개 통과·34개 ignored였고, 별도 통합 시험과 doctest
(issue-core 2개, native 1개), native confirmation helper도 실행했다.
중첩 자식 실행의 footer와 별도 helper를 합쳐 전체 고유 시험 수로 세지 않았다.
after에서 macOS 74/74, Windows 79/79를 실행했지만 이 둘은 full과 이름별로 대조하지 않았다.

두 Linux job의 registry 복원 키는 같았고 target은 각각 `dev-rust`와 `rust-tests`로
달랐다. full에는 Desktop 두 shard, Node/Admin, 플랫폼별 계약과 별도 validator도 있다.
after의 macOS job은 계획 종료 후 605초 뒤에 시작했다. 따라서 wall 차이는 시험 실행만의
차이가 아니며, 이 쌍은 작은 수정 전후를 통제한 A/B가 아니다.

## 2. 같은 base와 변경 목록의 PR과 after

[#3830](https://github.com/RefinedStone/akra-desktop/pull/3830)의 두 증거에서 base는
`98a6efb4944ac96f82fe39185e34102efa3121b0`, 트리는
`949592295c26a58c21dc66054c3cb76cda7a351a`였다. 변경 목록은 Rust 4개·문서 1개로 같았다.
API의 PR head `d784ac6509b8`와 검증한 merge checkout의 SHA를 구별한다.

| 항목 | [PR 49875356094](https://github.com/RefinedStone/akra-desktop/actions/runs/49875356094/attempts/1) | [after 49877168380](https://github.com/RefinedStone/akra-desktop/actions/runs/49877168380/attempts/1) |
| --- | --- | --- |
| 검증 source | `41c33da7b2dacc7118cf1bc1debe443b62b41ff1` | `36fa9bdd8412ad86300e8dee227fb76c2f0b5df1` |
| 적용 정책 SHA | `98a6efb4944a` | `bd998c869d02` |
| 실행한 Rust 명령 / 선택·실행 시험 | [7개 / 37·37](https://github.com/RefinedStone/akra-desktop/actions/runs/49875356094/artifacts/17037700075) | [30개 / 295·295](https://github.com/RefinedStone/akra-desktop/actions/runs/49877168380/artifacts/17038580168) |
| run 생성 → 마지막 job 종료 / 성공 job 시간 합 | 370초 / 358초 | 557초 / 544초 |
| Linux Rust job | [319초](https://github.com/RefinedStone/akra-desktop/actions/runs/49875356094/job/153696761801) | [479초](https://github.com/RefinedStone/akra-desktop/actions/runs/49877168380/job/153703359786) |
| Cargo check / root lib 시험 바이너리 빌드 | 93초 / 179초 | 88초 / 167초 |
| 선택 시험의 libtest footer 시간 합 | 0.37초 | 52.31초 |

두 계획 모두 Rust만 요구했다. PR의 37개가 after의 295개에 모두 들어 있었다.
after에는 lib 77개와 통합 시험 181개(106·9·9·57)가 추가됐다.
둘 다 같은 registry와 target 키를 복원했지만 PR에서도 root 검사와 시험 바이너리 빌드에
272초가 걸렸다. 이 표본에서는 시험 자체보다 그 전의 컴파일·링크 구간이 길다.
after에는 통합 대상별 `--no-run` 네 번이 남아 있었다. 이 실행은 기본 브랜치의 정책을
썼으므로 [#3611](https://github.com/RefinedStone/akra-desktop/pull/3611)의 일괄 빌드 효과를 측정하지 않는다.

## 재확인과 한계

- 각 run의 REST `actions/runs/{run}/attempts/1/jobs`에서 성공 job의
  `completed_at - started_at`을 합산했다. 이는 병렬 중복을 포함한 점유 시간의 근사치이며
  과금 시간이 아니다. wall은 run의 `created_at`부터 마지막 job 종료까지다.
- 위 artifact ZIP 네 개는 내려받은 바이트의 SHA-256과 GitHub의 `digest`가 일치했다.
  Dev `evidence.json`과 각 lane 보고서의 source SHA, tree SHA, policy digest, plan hash 및
  명령 성공을 대조했다. full의 `matrix.json`은 `forceFull: true`이고 `plan.json`과
  같은 plan hash를 사용한다. 과거 artifact·로그는 만료될 수 있다.
- Dev Rust의 `reports[].commands`에서 `args[0] == "--exact"`인 경우 실행 파일의
  basename과 `args[2:]`의 시험 이름을 쌍으로 만든다. full은 ANSI 코드를 제거하고
  workspace의 각 `Running .../target/debug/deps/<파일>` 이후 `test <이름> ... ok`만
  대조한다. doctest와 별도 helper 단계는 이 집합에서 제외한다.
- [로컬 인수](ci-local-cargo-2906-receipt.md)는 fixture의 선택 계약을 확인했다.
  현 제품의 동일 편집·동일 runner/도구·cold/warm 반복 전후 비교, OS별 전체 inventory,
  별도 링크 시간·피크 메모리, 최신 SHA의 full 검증은 남아 있다. 각 쌍은 1회 관측으로
  개선율·p90을 산출하지 않는다. [전환 기록](ci-rollout-acceptance-20261127.md)의
  미완료 판정은 바꾸지 않는다.
