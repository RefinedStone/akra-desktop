# Windows portable 계약 시험의 Git 실행 비용 단축 — #2864

관련: [#2864](https://github.com/RefinedStone/akra-desktop/issues/2864),
[#2911](https://github.com/RefinedStone/akra-desktop/issues/2911),
이전 기록 [Windows 종료 대기](ci-native-process-wakeup-20261127.md).

시험 선택, 시험 목록, ignored 상태, timeout, 격리, `RUST_TEST_THREADS` 정책은 바꾸지 않았다.

## 1. 현재 병목

기준: [실행 47890488225](https://github.com/RefinedStone/akra-desktop/actions/runs/47890488225), `d10e8d4b9`.
Windows portable은 두 shard로 나뉜다.

| shard | job | 시험 실행 합 |
| --- | ---: | ---: |
| [verification](https://github.com/RefinedStone/akra-desktop/actions/runs/47890488225/job/146901626820) | 46:38 | 2,387.7초 |
| [remaining](https://github.com/RefinedStone/akra-desktop/actions/runs/47890488225/job/146901626769) | 35:58 | 1,543.9초 |

verification shard가 CI Gate의 마지막 job이다. 이 shard에는 계약 필터 두 개만 있다.

| 필터 | 시험 수 | 초 |
| --- | ---: | ---: |
| `parallel_mode::tests::distributor::evidence_gate::` | 25 | 2,055.83 |
| `post_turn_evaluation::tests::automatic_verification::` | 5 | 331.87 |

remaining shard의 상위 필터는 `orchestrator_loop::tests::automatic_verification::` 297.59초,
`issue_automation_flow::` 240.65초, `pool::lease::task_verification::` 184.54초,
`sqlite_planning_authority_adapter::tests::task_evidence::` 148.62초, `pool::lease::task_evidence::` 118.61초다.

`evidence_gate` 필터는 Windows에서 `RUST_TEST_THREADS=1`로 순서대로 실행된다
(`scripts/run_native_rust_contracts.mjs`). 그래서 완료 시각의 차이가 곧 시험별 시간이다.

| 초 | `evidence_gate::` 시험 |
| ---: | --- |
| 445.49 | `integrated::a01_task_result_tracks_pre_push_holds_and_their_recovery` |
| 187.53 | `flow::enforce_requires_host_evidence_even_when_work_order_permission_is_legacy` |
| 165.00 | `human_review::manual_review_binds_the_displayed_artifact_and_tree_before_enforce_releases_push` |
| 136.34 | `auto_delivery::binding_pause::pause_at_each_final_delivery_gate_blocks_that_effect_and_preserves_prior_refs` |
| 106.56 | `auto_delivery::auto_without_process_opt_in_keeps_the_exact_human_review_path` |
| 105.50 | `auto_delivery::binding_pause::pause_after_integration_preserves_the_pr_or_branch_before_a_new_cleanup_write` |
| 98.29 | `auto_delivery::auto_rechecks_required_checks_and_clean_state_before_the_exact_integration_push` |
| 85.60 | `auto_delivery::auto_never_falls_back_to_direct_integration_when_prs_are_disabled_or_unavailable` |
| 78.99 | `auto_delivery::auto_cannot_use_public_opt_in_or_a_different_private_push_repository` |
| 72.45 | `flow::failed_or_stale_real_host_results_never_publish_source_or_create_a_pull_request` |

나머지 15개는 10~58초다. 같은 시험의 Linux 시간(4 스레드 부하)은 a01이 103.58초다. Windows가 약 4배 느리다.

## 2. 편차 원인

최근 성공 5개 실행의 `evidence_gate` 합은 1,444.32 / 2,055.83 / 2,134.29 / 2,181.22 / 2,540.25초다.
모두 `RUST_TEST_THREADS=1`이고 시험은 25개다. 각 실행을 47890488225와 시험별로 비교했다.

- [47028736227](https://github.com/RefinedStone/akra-desktop/actions/runs/47028736227/job/144015372674): 25개 중 24개가 1.16~1.29배 느렸다(1개 1.43배).
- [47829782984](https://github.com/RefinedStone/akra-desktop/actions/runs/47829782984/job/146805451752): 25개 모두 0.66~0.73배로 빨랐다.

특정 시험이 멈추거나 재시도한 흔적은 없다. 모든 시험이 같은 비율로 움직인다.
편차는 runner 전체 속도의 차이로 판단한다(같은 시험 집합에서 최대 1.76배).
아래 3절대로 시간 대부분이 프로세스 실행이므로, runner의 프로세스 생성 속도가 편차를 키운다.

## 3. 원인 분해

같은 PC(Ryzen 9 7900X3D, Windows 11, Git for Windows)에서 a01을 계측했다.
기존 `AKRA_NATIVE_TEST_TIMINGS` 계측과 임시 단계 표지(커밋하지 않음)를 썼다.

- a01 한 번에 Git 명령 준비 11,241회, 관리 subprocess `command_output` 3,633회가 있었다.
- Git 명령 하나는 이 PC에서 약 30~50ms다. 시험 시간 대부분이 Git 프로세스 생성이다.
- Git 명령 준비 중 PATH 정제(`sanitized_path`)가 한 번에 평균 10.6ms였다.
- 첫 fixture의 `record_worker` 단계는 관리 spawn 760회 중 340회가 `config --get core.autocrlf`였다.
  `query` 단계는 421회 중 170회였다.

두 Windows 전용 반복을 줄였다.

1. **`core.autocrlf` 반복 조회.** host-owned worker commit과 tree snapshot은 Windows에서 Git 명령마다
   `git config --includes --get core.autocrlf`를 먼저 실행했다. 실제 Git 명령 수가 두 배가 됐다.
2. **PATH 정제의 같은 조상 검사.** PATH 항목마다 상위 폴더 전체의 ACL을 다시 검사했다.
   이 PC의 PATH 41개 항목은 조상 234개를 검사했다. 서로 다른 조상은 88개다.

## 4. 변경

### `core.autocrlf` 한 작업당 한 번

- `prepare_parallel_worker_commit`, `snapshot_parallel_worker_tree`, `read_commit_tree`가 작업 범위를 연다.
- 범위 안에서는 worktree별 첫 조회 값을 재사용한다. 범위가 끝나면 값을 버린다.
- 중첩된 진입점은 바깥 범위를 그대로 쓴다. 범위 밖 호출은 이전처럼 매번 조회한다.
- 값을 고르는 규칙(`true`/`false`/`input`, 미설정 시 `input`)과 실행 설정 감사는 바꾸지 않았다.
- 한 작업 안의 모든 Git 명령이 같은 줄바꿈 정책을 쓴다. 작업 중 설정을 바꿔도 다음 작업부터 적용된다.
- 새 Windows 시험 `one_host_operation_reads_the_worktree_autocrlf_policy_once`가 범위 안 재사용,
  중첩 범위, 범위 밖 재조회를 확인한다.

### PATH 정제 한 번 안의 조상 결과 재사용

- `sanitized_path` 한 번의 호출 안에서만 조상 폴더의 검사 결과를 기억한다. 호출 사이에는 기억하지 않는다.
- 각 폴더의 판정 함수와 순서, 신뢰할 수 없는 경로 제외, 중복 제거, 출력 순서는 같다.
- Unix 시험 `sanitized_path_reuses_shared_ancestor_decisions_without_trusting_writable_children`가
  쓰기 가능한 조상 아래 항목이 계속 빠지는지 확인한다.

## 5. 로컬 전후 표본

기준은 `f6bdc0446`, 후보는 같은 트리에 이 변경만 더했다. 같은 PC에서 기준·후보 바이너리를 번갈아 실행했다.
`--test-threads=1`, `--all-features`, `x86_64-pc-windows-msvc`, 기본 test profile이다. 빌드 시간은 빼고 libtest 보고 값을 쓴다.

| 작업 | 기준 | 후보 | 변화 |
| --- | --- | --- | --- |
| `pool::lease::task_evidence::` 2개, N=2 | 113.90, 110.59 | 68.08, 70.22 | 중앙값 112.25 → 69.15초 (−38.4%) |
| `evidence_gate::flow::successful_evidence_mirroring_…`, N=3 | 19.29, 19.32, 19.12 | 17.99, 18.15, 17.42 | 중앙값 19.29 → 17.99초 (−6.7%) |
| `evidence_gate::integrated::a01_…`, N=2 | 343.74, 357.67 | 239.33, 262.75 | 중앙값 350.71 → 251.04초 (−28.4%) |
| PATH 정제 평균(같은 시험, 계측 켬) | 9.97~14.20ms | 7.31~10.61ms | 약 −25% |

- tree snapshot을 많이 쓰는 시험일수록 줄어드는 폭이 크다.
- 모든 표본이 통과했다. 후보 목록은 새 시험 1개만 늘었다.
- 작은 로컬 표본이다. hosted 중앙값으로 일반화하지 않는다.

## 6. hosted CI 전후

기준(verification shard 최근 성공 4개):

| 실행 | SHA | `evidence_gate` 초 | `post_turn` 초 | job |
| --- | --- | ---: | ---: | ---: |
| [47890488225](https://github.com/RefinedStone/akra-desktop/actions/runs/47890488225/job/146901626820) | `d10e8d4b9` | 2,055.83 | 331.87 | 46:38 |
| [47028736227](https://github.com/RefinedStone/akra-desktop/actions/runs/47028736227/job/144015372674) | `171af41cf` | 2,540.25 | 418.33 | 56:31 |
| [46872967464](https://github.com/RefinedStone/akra-desktop/actions/runs/46872967464/job/143946506119) | `167406428` | 2,181.22 | 340.52 | 48:37 |
| [46821651533](https://github.com/RefinedStone/akra-desktop/actions/runs/46821651533/job/143263451748) | `ee8025adc` | 2,134.29 | 337.69 | 43:04 |
| [47829782984](https://github.com/RefinedStone/akra-desktop/actions/runs/47829782984/job/146805451752) (수동, shard 없음) | `df434d11d` | 1,444.32 | 218.18 | 49:25 |

5개 `evidence_gate` 중앙값은 2,134.29초다. shard가 있는 4개 job의 중앙값은 47:38이다.
기준 SHA는 서로 다르다. runner 편차가 크므로(2절) 실행 한 번의 전후 차이로 개선율을 정하지 않는다.

후보와 같은 시각의 대조 실행을 함께 본다. 두 실행 모두 수동 실행(shard 없음)이고, 시작 차이는 3분이다.
대조 실행은 #2865 브랜치다. 그 변경은 Linux에서만 동작하고 Windows 코드를 바꾸지 않는다.

| 실행 | SHA | `evidence_gate` 초 | `post_turn` 초 | job |
| --- | --- | ---: | ---: | ---: |
| 후보 [48055035037](https://github.com/RefinedStone/akra-desktop/actions/runs/48055035037/job/147438887753) | `f562f9346` | 1,950.09 | 255.93 | 68:18 (성공) |
| 대조 [48054594618](https://github.com/RefinedStone/akra-desktop/actions/runs/48054594618/job/147437121420) | `f5e8143c8` | 2,667.98 | 432.60 | 90:03 (job timeout 90분으로 취소) |

- `evidence_gate` 25개의 시험별 후보/대조 비율은 0.63~0.90, 중앙값 0.76이다.
- 비율이 가장 낮은 시험은 tree snapshot을 많이 쓰는 시험이다.
  a01 607.86 → 396.69초(0.65), `human_review::manual_review_…` 216.17 → 136.49초(0.63),
  `flow::enforce_requires_host_evidence_…` 249.51 → 172.16초(0.69).
- 같은 후보를 promote 실행 47890488225와 비교하면 0.83~1.13이고, 수동 기준 47829782984와 비교하면 1.16~1.61이다.
  runner 편차가 이 변경의 효과보다 크다. 같은 시각 대조가 가장 가까운 비교다.
- 실행 한 쌍의 표본이다. 최종 인수는 #2911의 같은 SHA·runner 반복 표본으로 한다.

### 6.1 두 task_evidence 시험의 hosted 반복 관측

보관 로그 다섯 건에서 `parallel_mode::tests::pool::lease::task_evidence::`의 완료 영수증을 대조했다.
모두 `windows-2025-vs2026` 이미지 `20261129.326.1`에서 같은 `akra-ade` lib 대상,
`x86_64-pc-windows-msvc`, test 프로필, all features로 실행됐다.
다섯 로그에 같은 시험 이름 두 개가 있고 모두 통과했다.

| 적용 시점 | 원본 작업 | 영수증 소스 SHA | 두 시험 실행 초 |
| --- | --- | --- | ---: |
| 적용 전 | [48054594618](https://github.com/RefinedStone/akra-desktop/actions/runs/48054594618/job/147437121420) | `f5e8143c850d` | 125.295 |
| 적용 전 | [48056888883](https://github.com/RefinedStone/akra-desktop/actions/runs/48056888883/job/147826067837) | `ded55f28bd0e` | 130.038 |
| 적용 후 | [48055035037](https://github.com/RefinedStone/akra-desktop/actions/runs/48055035037/job/147438887753) | `f562f93461e4` | 67.773 |
| 적용 후 | [48183771524](https://github.com/RefinedStone/akra-desktop/actions/runs/48183771524/job/147922537590) | `84462492ca87` | 46.900 |
| 적용 후 | [48277960076](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/job/148213103971) | `bd998c869d02` | 53.499 |

두 시험의 합산 실행 시간 중앙값은 127.67초(2회)에서 53.50초(3회)로 줄었다.
첫 대조 작업은 두 시험을 완료한 뒤 다른 구간에서 취소됐다. 각 값은 해당 필터의 완료 영수증에서 읽었다.
전체 portable 작업의 동일 계획 반복 측정은 [#2911](https://github.com/RefinedStone/akra-desktop/issues/2911)에서 추적한다.

## 7. 남은 일

- Git 프로세스 수 자체가 Windows 시간의 대부분이다. 실행 설정 감사(`config --get-regexp`)도 제품 Git 명령마다 한 번씩 더 실행된다.
  이 감사는 보안 경계라서 이번에 줄이지 않았다.
- 시험 빌드의 `git_subprocess` test 지원 코드는 Git 위치를 명령마다 다시 찾는다(약 3ms). 제품은 한 번만 찾는다. 바꾸지 않았다.
- macOS 편차와 같은 runner 반복 표본의 최종 인수는 #2911에서 다룬다.
