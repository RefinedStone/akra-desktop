# 실제 Cargo를 사용한 로컬 선택 실행 인수

#2906 · 2026-12-07 KST

## 범위

운영 planner와 Windows/POSIX wrapper를 그대로 복사한 독립 Git workspace에서 실제 Cargo metadata,
컴파일, 시험, Clippy를 실행한다. fixture는 외부 의존성이 없는 root·leaf·other package로 구성한다.
기본 feature와 all-features, lib·bin·integration·doctest, 계약별 실행과 나머지 시험을 구분한다.

이 인수는 로컬 선택 실행과 공통 CI adapter의 계획 일치 여부를 확인한다.
현재 제품의 tiered CI 정책을 선택 matrix로 바꾸거나 full CI 비용 감소를 입증하는 작업은 아니다.
제품의 네 workspace package에 root 소비자가 있는 경우에는 전체 검증 fallback을 그대로 유지한다.

PowerShell의 기본 base를 `origin/dev`로 고쳐 Node·POSIX 진입점과 맞춘다.
명시적인 `origin/prerelease` 인자는 계속 지원하며 fixture의 더 오래된 base에서는
leaf 외에 이미 dev에 들어간 other 변경도 선택하는지 실제 실행으로 확인한다.

## 재현 명령

```text
node scripts/agent-plan-cargo-acceptance.mjs --help
node scripts/agent-plan-cargo-acceptance.mjs
```

이 명령은 일반 빠른 Node 시험에 포함되지 않는다. 저장소가 고정한 Rust toolchain과
Node·Git·해당 플랫폼 shell이 설치되어 있어야 하며, 외부 의존성 없이 offline으로 실행한다.
실행별 fixture source·target은 별도 임시 디렉터리를 사용하고, 제품 target을 지우거나 공유하지 않는다.
기존 `ci-performance.mjs`의 명령 wall과 Cargo footer를 기록한다.

## 기준선과 해석

[#2867 기준선](ci-local-build-baseline-2026-11-27.md)은 이전 제품 source의 root libtest 빌드 측정이다.
이번 tiny workspace의 실제 시험 시간과 직접 비교할 수 없다. 반복 횟수가 같은 조건의
전후 비교가 아니므로 개선율·중앙값·GitHub 비용 감소를 계산하지 않는다.
Cargo `Finished` footer는 해당 단계의 build duration이며 libtest·doctest의 `test result` footer는
각 시험 집합의 실행 결과다. 명령 wall에는 프로세스 시작·metadata·출력 처리 등의 비용도 들어간다.
이를 frontend·codegen·link의 독립 계측값으로 해석하지 않는다.

Linux는 같은 Windows 호스트의 WSL2 Ubuntu 24.04.2를 사용한다. 기존 ext4 볼륨에 여유 공간이
없어 읽기 가능한 설치 도구를 그대로 쓰고, 독립 source와 fixture·target을 기존 tmpfs에 둔다.
Windows의 디스크 target과 저장소 조건이 다르며 두 OS의 시간을 성능 우열로 비교하지 않는다.

## 실제 인수 결과

두 OS의 source 17파일 digest는 f9cf39829674f827c17af432d2f59cfd8979fdcfc11b0f9358d686172f005873로 같다.
fixture에 복사한 생산 파일 14개의 digest도 두 OS에서 서로 같다: 28d227763dcc4c2ab6a2d902a2674d51860d74f944a91a2e4427d24c2555517d.
clean/contract fixture의 Git tree도 OS 사이에 각각 일치한다.
Git 커밋 시각 때문에 fixture commit ID는 다르다. 제품 기준 HEAD는 b242f4a28f53d1ebce9138defbc2d871929db841이며,
실행한 미커밋 harness를 이 기준 커밋의 코드라고 주장하지 않는다.

[전체 정규화 receipt](ci-local-cargo-2906-receipt.json)에는 각 명령의 argv·종료 상태·시간·로그 SHA,
fixture HEAD/tree, 생산 파일 hash, 실제 plan hash, 모든 target/feature의 시험 결과와 Cargo footer가 들어 있다.

| OS | 시나리오 | 명령 | 성공 wrapper | native 그룹 | 성공 시험 관측 | 인수 실행 구간 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Windows | 13 | 91 | 5 | 46 | 59 | 45.902초 |
| Linux | 11 | 86 | 3 | 30 | 37 | 10.827초 |

관측 수는 wrapper와 feature별 반복을 합한 값이다. 서로 다른 고유 시험 수나 제품 시험 inventory로 해석하지 않는다.
두 OS 모두 의도한 비영 종료는 오래된 계획 3개와 실제 시험 실패 1개뿐이다. signal·abort·deadline 오류는 없다.

### 선택과 실패 경계

| 확인 항목 | 실제 결과 |
| --- | --- |
| clean 로컬/CI adapter | 호스트별 leaf의 lib·bin·integration·doc × default/all 8개 행 일치 |
| 기본/명시 base | origin/dev는 leaf, 더 오래된 origin/prerelease는 leaf+other 실제 실행 |
| plan-only | 추적 파일·lock·Git index·기존 target sentinel 불변, 새 빌드 없음 |
| dirty 입력 | 커밋 이후 변경·staged·unstaged·한글 untracked·삭제·rename 양쪽 경로 포함 |
| local contract | default/all 각각 filter와 remainder 실행, 같은 target/feature의 사례 중복 없음 |
| ignored / feature | ignored sentinel은 실행 성공 0건, extra 시험은 all에서만 실행 |
| stale plan | source·manifest·index 변경 각각 exit 1; validation 명령·측정·native event 0개 |
| 실제 실패 전파 | leaf의 실제 assertion 실패, native failed event, wrapper exit 1; 이후 Clippy와 성공 문구 없음 |
| 대상 보존 | 별도 fixture target의 sentinel과 incremental 파일 확인, 제품 target 삭제·공유 없음 |

stale 거절 전 입력을 다시 수집하는 Git/Cargo 프로세스까지 0개라는 뜻은 아니다.
별도의 warm Cargo JSON/libtest --list 관측은 wrapper 실행 뒤 보조 inventory로 기록했다.

Windows PowerShell과 Linux Bash의 사전 조회 hash는 해당 실행 hash와 같았다.
Windows Git Bash/portable에서는 환경 전처리 때문에 두 hash가 실제로 달랐다.
receipt는 inspectedPlanHash와 executionPlanHash를 분리하고, 실제 wrapper가 출력한 전체 hash와
모든 측정 label의 접두사를 대조한다. 해시 차이를 선택 범위 차이로 취급하지 않는다.

CI가 지원하지 않는 default-and-all contract는 full fallback 이유와 selected rows 0을 확인했다.
이는 full gate를 실행한 증거가 아니다. 기존 전체 모드·root-consumer fallback을 변경하지 않았으며,
제품 전체 필수 planner의 실행 결과는 PR 검증란에 별도로 기록한다.

### 실제 명령 시간

wrapper wall은 계획 재수집 등을 포함한 바깥 호출 시간이다. 시험 명령 wall은 기존
ci-performance가 측정한 native runner 명령의 합계이며, Clippy는 별도 열에 표시한다.
각 fixture는 새 target으로 시작하고 이후 시나리오는 그 fixture target을 재사용한다.

| OS | 실행 | package | 그룹 / 통과 관측 | wrapper wall(초) | 시험 명령 wall(초) | Clippy wall(초) |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Windows | clean-parity-powershell | leaf | 8 / 11 | 5.410 | 3.406 | 0.295 |
| Windows | clean-parity-powershell-explicit-base | leaf+other | 12 / 15 | 7.282 | 4.634 | 0.340 |
| Windows | clean-parity-bash | leaf | 8 / 11 | 4.900 | 2.543 | 0.135 |
| Windows | clean-parity-portable | leaf | 8 / 11 | 4.619 | 2.819 | 0.135 |
| Windows | local-contracts-powershell | leaf | 10 / 11 | 5.502 | 3.526 | 0.216 |
| Linux | clean-parity-bash | leaf | 8 / 11 | 2.117 | 1.482 | 0.113 |
| Linux | clean-parity-bash-explicit-base | leaf+other | 12 / 15 | 2.343 | 1.622 | 0.153 |
| Linux | local-contracts-bash | leaf | 10 / 11 | 1.926 | 1.298 | 0.108 |

첫 clean leaf 실행의 Cargo 표시 시간을 아래에 보존한다. 각 셀은 lib·bin·integration·doc 순서다.
0.00초는 Cargo가 출력한 정밀도의 값이며 시험을 실행하지 않았다는 뜻이 아니다.

| OS | feature | Finished build footer(초) | test result footer(초) |
| --- | --- | --- | --- |
| Windows | all | 0.43 / 0.31 / 0.25 / 0.14 | 0.00 / 0.00 / 0.00 / 0.01 |
| Windows | default | 0.41 / 0.31 / 0.30 / 0.11 | 0.00 / 0.00 / 0.00 / 0.01 |
| Linux | all | 0.28 / 0.14 / 0.11 / 0.05 | 0.00 / 0.00 / 0.00 / 0.00 |
| Linux | default | 0.11 / 0.14 / 0.11 / 0.04 | 0.00 / 0.00 / 0.00 / 0.00 |

### 검증 중 발견한 환경·관측 문제

Windows 초기 실행은 이 호스트의 Node 24.13.0에서 한글 parent 경로의 rmSync가
0xC0000409로 종료되는 현상 때문에 중단됐다. 별도 소유 파일에서 ASCII rmSync 성공,
한글 rmSync 실패와 파일 잔존, 한글 unlinkSync 성공과 파일 부재를 확인했다.
fixture가 만든 일반 파일 하나를 unlinkSync로 삭제하도록 바꿨으며 생산 삭제 경로는 변경하지 않았다.

다음 초기 실행은 --eval에 process.argv[1]이 없어 기존 모듈의 파일 진입 전제가 맞지 않았다.
관측 호출을 fixture의 ignored artifacts 안의 실제 .mjs 파일로 옮겼다.
앞선 실패와 원본 receipt hash는 JSON에 남겨 성공 표본으로 합산하지 않았다.

공개 출력은 소스·fixture·임시 경로와 실제로 같은 Node 실행 파일을 가리키는 경로 별칭을
역할 이름으로 바꾼다. 원문 로그와 실행 파일의 실제 설치 경로는 로컬 검증 artifact에만 남긴다.

## 재현 도구와 소스

| 항목 | Windows | Linux |
| --- | --- | --- |
| Node | v24.13.0 | v24.14.1 |
| Cargo | cargo 1.95.0 (f2d3ce0bd 2026-03-21) | cargo 1.95.0 (f2d3ce0bd 2026-03-21) |
| Rust target | x86_64-pc-windows-msvc | x86_64-unknown-linux-gnu |
| Git | git version 2.53.0.windows.1 | git version 2.43.0 |
| Bash | GNU bash, version 5.2.37(1)-release (x86_64-pc-msys) | GNU bash, version 5.2.21(1)-release (x86_64-pc-linux-gnu) |

구현은 [인수 실행기](../../scripts/agent-plan-cargo-acceptance.mjs)와
[실제 Cargo fixture](../../scripts/fixtures/ci-plan-real-cargo-fixture.mjs)에 있다.
빠른 agent-plan 회귀 14개와 이 명시적인 실제 도구 인수를 구분한다.
