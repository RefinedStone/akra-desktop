# Linux Rust lib 시험별 시간과 subprocess 종료 대기 단축 — #2865

관련: [#2865](https://github.com/RefinedStone/akra-desktop/issues/2865),
[#2911](https://github.com/RefinedStone/akra-desktop/issues/2911),
이전 기록 [Linux architecture 시험](ci-linux-test-performance-2026-11-27.md),
[Windows 종료 대기](ci-native-process-wakeup-20261127.md).

기본 실행기(`cargo test --workspace --locked`), 시험 목록, ignored 상태, timeout, 격리는 바꾸지 않았다.
root lib와 architecture 시험은 나누지 않고 전체로 실행한다.

## 1. 기존 CI 로그로 만든 시험별 시간 목록

stable libtest는 시험별 시간을 출력하지 않는다. 대신 기존 Rust Tests 로그의 줄 시각을 사용한다.

- libtest는 시험을 이름 순서로 시작한다. 시험 하나가 끝나면 다음 시험을 시작한다.
- 따라서 k번째 시험(0부터)의 시작 시각은 k가 N보다 작으면 묶음 시작 시각이다.
  그 밖에는 (k − N + 1)번째 완료 시각이다. N은 libtest 스레드 수다.
- 끝 시각은 `test … ok` 줄의 GitHub 시각이다. 길이는 끝 시각 − 시작 시각이다.
- N=4에서 음수 길이가 0개였다. 합계 3,090.7초는 벽시계 774.35초의 약 4배다. N=2는 음수 328개였다.
  그래서 hosted runner의 스레드 수는 4로 판단한다.
- 이 값은 4개 시험이 함께 실행되는 부하 아래의 길이다. 단독 실행 시간이 아니다.

기준: [실행 47890488225의 Rust Tests](https://github.com/RefinedStone/akra-desktop/actions/runs/47890488225/job/146901626692),
`d10e8d4b9`, lib 6,722개(통과 6,693, ignored 29), 774.35초. architecture 152개, 62.14초.

| 순위 | 초 | 시험 |
| ---: | ---: | --- |
| 1 | 103.58 | `parallel_mode::tests::distributor::evidence_gate::integrated::a01_task_result_tracks_pre_push_holds_and_their_recovery` |
| 2 | 57.55 | `post_turn_evaluation::tests::automatic_verification::automatic_verification_post_turn_cancellation_after_third_failure_preserves_durable_question` |
| 3 | 42.36 | `parallel_mode::tests::distributor::evidence_gate::flow::enforce_requires_host_evidence_even_when_work_order_permission_is_legacy` |
| 4 | 37.57 | `parallel_mode::tests::issue_automation_flow::control_boundaries::issue_automation_flow_waiting_hold_stale_and_source_changes_fence_real_slot_admission` |
| 5 | 37.33 | `parallel_mode::tests::distributor::blocked::distributor_blocks_when_pull_request_readiness_drifts` |
| 6 | 33.77 | `parallel_mode::tests::pool::lease::task_verification::real_running_git_sqlite_host_capture_replay_and_currentness_without_a_model` |
| 7 | 33.64 | `parallel_mode::tests::distributor::evidence_gate::human_review::manual_review_binds_the_displayed_artifact_and_tree_before_enforce_releases_push` |
| 8 | 32.35 | `parallel_mode::tests::distributor::evidence_gate::auto_delivery::binding_pause::pause_at_each_final_delivery_gate_blocks_that_effect_and_preserves_prior_refs` |
| 9 | 29.59 | `post_turn_evaluation::tests::automatic_verification::automatic_verification_third_failed_fact_preserves_waiting_worker_without_refresh` |
| 10 | 28.13 | `parallel_mode::tests::distributor::work_permits::shared_integration::legacy_delivery_advances_shared_worktree_after_work_order_integration` |
| 11 | 27.23 | `parallel_mode::tests::distributor::process_distributor_queue_drains_three_commit_ready_results_to_origin_prerelease` |
| 12 | 25.50 | `post_turn_evaluation::tests::automatic_verification::automatic_verification_post_turn_cancellation_after_success_creates_no_capture` |
| 13 | 25.17 | `parallel_mode::tests::distributor::evidence_gate::auto_delivery::auto_without_process_opt_in_keeps_the_exact_human_review_path` |
| 14 | 24.66 | `parallel_mode::tests::distributor::evidence_gate::auto_delivery::binding_pause::pause_after_integration_preserves_the_pr_or_branch_before_a_new_cleanup_write` |
| 15 | 24.46 | `parallel_mode::tests::distributor::blocked::distributor_rechecks_close_review_and_checks_immediately_before_target_push` |
| 16 | 23.66 | `parallel_mode::tests::distributor::process_distributor_queue_recovers_patch_equivalent_closed_head_and_merges_two_results` |
| 17 | 22.82 | `parallel_mode::tests::distributor::evidence_gate::auto_delivery::auto_rechecks_required_checks_and_clean_state_before_the_exact_integration_push` |
| 18 | 22.26 | `parallel_mode::orchestrator_loop::tests::automatic_verification::automatic_verification_dispatch_cancellation_after_third_failure_preserves_durable_question` |
| 19 | 22.00 | `parallel_mode::tests::issue_automation_flow::propose_flow_collects_approves_creates_pr_and_returns_one_status_comment` |
| 20 | 21.17 | `parallel_mode::orchestrator_loop::tests::automatic_verification::automatic_verification_dispatch_third_failure_creates_a_preserved_question_session` |

모든 이름의 앞에는 `application::service::`가 붙는다.
[실행 47829782984](https://github.com/RefinedStone/akra-desktop/actions/runs/47829782984/job/146805450191)도 같은 방법으로 순위가 거의 같았다.
첫 시험은 99.91초, 상위 8개의 순서는 같았다.

| 범위 | 합계 초 | 비율 |
| --- | ---: | ---: |
| `parallel_mode::tests` 전체 | 1,905 | 61.6% |
| 그중 `parallel_mode::tests::distributor` | 1,274 | 41.2% |
| `parallel_mode::tests::pool` | 341 | 11.0% |
| `issue_coordinator::tests` | 235 | 7.6% |
| `post_turn_evaluation::tests` | 162 | 5.2% |
| 1초 이상 시험 557개 | | 87.0% |
| 10초 이상 시험 46개 | | 33.9% |

architecture의 상위 시험은 `shell_chrome_state_has_one_typed_reducer_writer` 32.81초,
`only_composition_imports_the_chatgpt_shim_host` 12.73초,
`issue_publish_goes_only_through_the_publish_intent_journal` 10.99초다. 이번 변경은 architecture를 바꾸지 않는다.

## 2. 원인

느린 시험은 실제 Git·SQLite·worktree를 쓴다. 제품 Git 명령은 `akra_native::subprocess`의
관리 subprocess로 실행된다. 각 명령 앞에는 실행 설정 감사용 Git 명령도 한 번 더 실행된다.

관리 subprocess는 출력을 비우고, 종료를 확인한 뒤, 다음 확인까지 최대 10ms를 쉰다.
Windows는 #2864의 이전 변경으로 process handle 신호에 바로 깨어난다.
Linux와 macOS는 자식이 1ms 안에 끝나도 10ms를 모두 쉰다. 짧은 Git 명령마다 약 10ms가 더해진다.

같은 PC의 WSL2에서 `true` 32회를 실행하는 기존 고정 시험이 0.34~0.35초였다. 명령 하나에 약 11ms다.

## 3. 변경

- Linux에서 아직 회수하지 않은 자식은 `pidfd_open`과 `poll`로 종료를 기다린다.
  자식이 끝나면 바로 다음 출력·취소·종료 확인으로 간다.
- 한 번의 대기는 기존 10ms와 남은 절대 deadline 중 작은 값을 넘지 않는다.
- 회수 전 PID는 재사용될 수 없다. 그래서 그때 연 pidfd는 다른 프로세스를 가리키지 않는다.
- pidfd를 열 수 없거나 `poll`이 실패하면 기존 sleep을 그대로 쓴다.
- 대기는 자식을 회수하지 않는다. exit status는 기존 capture loop가 읽는다.
- 이미 회수한 부모의 후손이 pipe를 잡고 있으면 기존 sleep을 쓴다. busy loop가 생기지 않는다.
- 출력 한도, 취소, timeout, 프로세스 그룹과 marker 정리, `/proc` 확인 순서는 바꾸지 않았다.
- macOS와 Windows 동작은 바꾸지 않았다.

새 시험 `subprocess::tests::linux_progress_wait_wakes_on_child_exit_without_reaping_it`는
대기가 상한(10초)이 아니라 자식 종료에서 끝나고, 대기 뒤에도 자식이 회수되지 않았는지 확인한다.

## 4. 로컬 전후 표본

환경: Ryzen 9 7900X3D(논리 CPU 24), Windows 11의 WSL2 Ubuntu, Rust 1.95.0, 기본 test profile.
소스와 target은 `/mnt/c`에 두고 `TMPDIR=/dev/shm`을 썼다. 기준은 `f6bdc0446`, 후보는 같은 트리에 이 변경만 더했다.
기준·후보 바이너리를 번갈아 실행했다. 빌드 시간은 포함하지 않았다.

| 작업 | 기준 | 후보 | 중앙값 |
| --- | --- | --- | --- |
| `akra-native` `normal_short_lived_commands_use_bounded_containment_fast_path` (`true` 32회), N=5 | 0.34, 0.34, 0.35, 0.35, 0.35 | 0.03, 0.03, 0.03, 0.04, 0.04 | 0.35 → 0.03초 |
| root lib `distributor_blocks_when_pull_request_readiness_drifts`, `--exact --test-threads=1`, N=3 | 58.33, 56.86, 57.35 | 31.67, 31.37, 30.52 | 57.35 → 31.37초 (−45.3%) |

- 모든 표본이 통과했다.
- 이 WSL은 root 파일 시스템이 가득 차 있다. 그래서 home에 쓰는 일부 시험이 기준·후보 모두 실패한다.
  예: `a01_task_result_tracks_pre_push_holds_and_their_recovery`는 두 변형 모두 host 검증이 `NotRun`이 되어 실패했다.
  이 표본은 표에서 뺐다. 전체 lib 실행 시간도 로컬에서 재지 않았다.
- 표본은 작은 로컬 표본이다. hosted runner의 중앙값으로 일반화하지 않는다.

## 5. hosted CI 전후

기준은 같은 Rust Tests job의 최근 성공 실행 5개다. lib 시간은 libtest가 보고한 값이다.

| 실행 | SHA | lib 초 | architecture 초 | job 시간 |
| --- | --- | ---: | ---: | ---: |
| [47890488225](https://github.com/RefinedStone/akra-desktop/actions/runs/47890488225/job/146901626692) | `d10e8d4b9` | 774.35 | 62.14 | 19:07 |
| [47829782984](https://github.com/RefinedStone/akra-desktop/actions/runs/47829782984/job/146805450191) | `df434d11d` | 796.14 | 72.68 | 20:12 |
| [47028736227](https://github.com/RefinedStone/akra-desktop/actions/runs/47028736227/job/144015372715) | `171af41cf` | 869.74 | 81.31 | 22:01 |
| [46872967464](https://github.com/RefinedStone/akra-desktop/actions/runs/46872967464/job/143946505915) | `167406428` | 896.09 | 103.13 | 23:48 |
| [46821651533](https://github.com/RefinedStone/akra-desktop/actions/runs/46821651533/job/143263451609) | `ee8025adc` | 748.45 | 56.13 | 18:22 |

기준 중앙값: lib 796.14초, job 20:12. 기준 SHA는 서로 다르고 시험 목록도 조금씩 다르다.

후보와 같은 시각의 대조 실행을 함께 본다. 두 실행 모두 수동 실행이고, 시작 차이는 3분이다.
대조 실행은 #2864 브랜치다. 그 변경은 Linux subprocess 대기를 바꾸지 않는다.

| 실행 | SHA | lib 초 | architecture 초 | job 시간 | 시험별 합계 초 |
| --- | --- | ---: | ---: | ---: | ---: |
| 후보 [48054594618](https://github.com/RefinedStone/akra-desktop/actions/runs/48054594618/job/147437121410) | `f5e8143c8` | 537.09 | 84.75 | 16:30 | 2,147.1 |
| 대조 [48055035037](https://github.com/RefinedStone/akra-desktop/actions/runs/48055035037/job/147438887314) | `f562f9346` | 851.54 | 80.35 | 21:09 | 3,399.4 |

두 실행 모두 lib 6,808개(통과 6,774, ignored 34)이고 같은 시험 목록이다. 시험별 시간은 1절 방법(N=4)으로 만들었다. 음수 길이는 0개다.

| 시험 | 대조 초 | 후보 초 |
| --- | ---: | ---: |
| `evidence_gate::integrated::a01_…` | 106.95 | 51.00 |
| `post_turn_cancellation_after_third_failure_…` | 60.54 | 19.63 |
| `distributor_blocks_when_pull_request_readiness_drifts` | 38.86 | 17.87 |
| 모듈 `parallel_mode::tests::distributor::blocked` (28개) | 241.7 | 118.2 |

- lib는 대조 대비 −36.9%, 기준 중앙값 대비 −32.5%다. job은 대조 대비 −4:39다.
- architecture는 이번 변경과 관계없고 기준 범위(56~103초) 안이다.
- 실행 한 번의 표본이다. runner 편차가 있으므로 최종 인수는 #2911의 반복 표본으로 한다.

### 5.1 병합 뒤 반복 관측

기존 로그에서 같은 GitHub Linux 이미지(`ubuntu-26.04` `20261129.15.1`), Rust 1.95.0,
`cargo test --workspace --locked --timings`로 실행한 Rust Tests 성공 작업 세 건을 더 확인했다.

| 적용 시점 | 원본 작업 | SHA | lib 시험 수 | lib 초 | architecture 초 | 작업 시간 |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| 적용 전 | [48056888883](https://github.com/RefinedStone/akra-desktop/actions/runs/48056888883/job/147826067848) | `5b06ec9f895e` | 6,808 | 854.42 | 85.92 | 22:15 |
| 적용 후 | [48183771524](https://github.com/RefinedStone/akra-desktop/actions/runs/48183771524/job/147922537473) | `b7f0df424146` | 6,816 | 448.38 | 85.38 | 15:28 |
| 적용 후 | [48277960076](https://github.com/RefinedStone/akra-desktop/actions/runs/48277960076/job/148213103903) | `bd998c869d02` | 6,816 | 508.69 | 80.84 | 11:10 |

위 세 건과 5절의 인접 비교 두 건을 합쳤다. lib와 architecture 실행 시간은 libtest 완료 줄에서 읽었다.
작업 시간은 GitHub의 작업 시작부터 완료까지다.

| 지표 | 적용 전 중앙값 (2회) | 적용 후 중앙값 (3회) |
| --- | ---: | ---: |
| root lib | 852.98초 | 508.69초 |
| architecture | 83.14초 | 84.75초 |
| 실행별 root lib + architecture 합 | 936.12초 | 589.53초 |
| Rust Tests 작업 시간 | 21:42 | 15:28 |

각 로그에서 시험 이름과 결과를 정렬해 SHA-256으로 비교했다. 5절의 인접 비교와 이번 적용 전 작업은
root lib 6,808건의 목록이 같다. 이후 병합본 두 작업에는 root lib 시험이 여덟 개 더 있다.
다섯 작업의 architecture 152개 목록과 결과는 일치했다.
동일 SHA의 반복 측정과 캐시 효과 검증은 [#2911](https://github.com/RefinedStone/akra-desktop/issues/2911)에서 추적한다.

## 6. 남은 일

- macOS도 같은 10ms sleep을 쓴다. kqueue `EVFILT_PROC`로 같은 개선을 할 수 있다(제안).
- Linux 관리 subprocess는 정리 때 `/proc`의 모든 프로세스 환경을 읽는다. 이 비용은 측정하지 않았고 바꾸지 않았다.
- 같은 SHA·runner의 반복 표본과 job 중앙값 인수는 #2911에서 다룬다.
