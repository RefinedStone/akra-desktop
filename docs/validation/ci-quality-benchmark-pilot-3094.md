# CI 품질 측정 첫 실행 (#3094)

2026년 12월 10일 KST에 `prerelease`의 `Quality Benchmark`를 수동 실행했다. 기존 Dev Gate와 별도의 작업에서 정적 검사만 실행했다. Rust 컴파일과 개발 PR 재실행은 없었다.

## 동일성

- 측정 하네스 `bd998c869d0200224469e01901acf870408b0b66`
- 제품 소스 `13a99d0539d1c177e537b4e8321eacf6367b1e98`, 기준 `44c1d253110423b623942223d573468db33eaecc`, 트리 `d2b437963594c5600f8fdc8a5022a294194c9c10`
- `workflow` 변경, `cold` 캐시, Linux x64 `ubuntu26` 이미지 `20261129.15.1`, Node `22.23.5`

## A/B 관측

| 모드 | 선택 | 후보 준비 | 후보 검사 | 후보 전체 | GitHub job 전체 | 실행 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| A | 기준 | 0초 | 0초 | 0초 | 16초 | [48429430213](https://github.com/RefinedStone/akra-desktop/actions/runs/48429430213) |
| B | actionlint와 ShellCheck | 0.362초 | 0.834초 | 1.196초 | 16초 | [48429599002](https://github.com/RefinedStone/akra-desktop/actions/runs/48429599002) |

두 실행 모두 attempt 1에서 성공했다. `ci-quality-bench.mjs compare`는 소스, 기준, 정책, runner와 실행 문맥이 일치하는 한 쌍으로 인정했다. 후보 전체 시간은 단조 시계로 측정했고, job 전체 시간은 GitHub jobs API의 시작과 종료 시각의 차이다.

## A/C 관측

| 모드 | 선택 | 후보 준비 | 후보 검사 | 후보 전체 | GitHub job 전체 | 실행 |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| A | 기준 | 0초 | 0초 | 0초 | 18초 | [48429710411](https://github.com/RefinedStone/akra-desktop/actions/runs/48429710411) |
| C | `static-candidates-v1` | 12.745초 | 4.920초 | 17.665초 | 36초 | [48429856756](https://github.com/RefinedStone/akra-desktop/actions/runs/48429856756) |

정적 검사 조합에는 actionlint와 ShellCheck, Gitleaks, jscpd, zizmor가 들어 있다. 두 실행 모두 attempt 1에서 성공했다. 비교 도구는 한 쌍을 인정했다. 하네스 단위 시험은 Windows에서 52개 통과했고 3개를 건너뛰었다.

## 재현과 판정 범위

같은 하네스에서 `scenario=workflow`, `cache_cohort=cold`, `order=AB`와 `tool=actionlint`를 지정한다. 같은 pair ID와 두 소스 SHA를 전달하고 A 완료 뒤 B를 시작한다. 각 실행의 `observation.json`을 배열로 저장해 비교에 사용한다. [운영 절차](../reference/ci-quality.md#측정-workflow)

```sh
node scripts/ci-quality-bench.mjs compare observations.json comparison.json summary.md
node scripts/ci-quality-bench.mjs compare observations-ac.json comparison-ac.json summary-ac.md --modes A,C
```

A/C에서는 `order=AC`와 `candidate_set=static-candidates-v1`을 사용한다. 최초 A/B와 A/C의 표본은 각각 한 쌍이다. 추가 A/B 결과는 아래에 기록한다. warm 캐시, 대표 PR 관측과 최종 조합 판정은 #3092의 하위 이슈 및 #3107에 남아 있다.

## Actionlint와 ShellCheck cold 반복 측정 (#3098)

2026-12-10 KST에 위와 같은 소스·기준·하네스·정책·lockfile 및 runner 이미지에서 cold 4쌍을 추가했다. 첫 A/B를 재사용해 총 5쌍이다. `ci-quality-bench.mjs`는 AB 3쌍과 BA 2쌍을 모두 인정했다. Linux x64 `ubuntu26` 이미지 `20261129.15.1`과 Node `22.23.5`를 사용했다. 각 실행은 attempt 1이었다. 이 하네스는 정적 검사와 측정만 실행한다.

| 순서 | A 실행 | B 실행 | B 준비와 검사 | job 전체 A / B |
| --- | --- | --- | ---: | ---: |
| AB | [48429430213](https://github.com/RefinedStone/akra-desktop/actions/runs/48429430213) | [48429599002](https://github.com/RefinedStone/akra-desktop/actions/runs/48429599002) | 1.196초 | 16 / 16초 |
| AB | [48512287225](https://github.com/RefinedStone/akra-desktop/actions/runs/48512287225) | [48512400212](https://github.com/RefinedStone/akra-desktop/actions/runs/48512400212) | 1.247초 | 24 / 19초 |
| BA | [48512764611](https://github.com/RefinedStone/akra-desktop/actions/runs/48512764611) | [48512670416](https://github.com/RefinedStone/akra-desktop/actions/runs/48512670416) | 1.250초 | 21 / 20초 |
| AB | [48512871794](https://github.com/RefinedStone/akra-desktop/actions/runs/48512871794) | [48512976964](https://github.com/RefinedStone/akra-desktop/actions/runs/48512976964) | 1.007초 | 23 / 19초 |
| BA | [48513206293](https://github.com/RefinedStone/akra-desktop/actions/runs/48513206293) | [48513065959](https://github.com/RefinedStone/akra-desktop/actions/runs/48513065959) | 0.971초 | 23 / 33초 |

- 후보 준비와 검사의 중앙값은 1.196초, p90은 1.250초였다. 준비 p90은 0.466초, 검사 p90은 0.853초였다. B job 전체 p90은 33초이고 쌍별 job 증가량 p90은 10초였다. 대기시간 차이의 p90은 2초였다. 대기는 GitHub run 생성부터 job 시작까지로 계산했다. cold 예산 45초의 범위 안이다. 표본이 5쌍이므로 p90은 이 표본의 최대값과 같다.
- 추가로 실행한 BA 한 쌍은 각 job이 성공했다. runner 이미지는 [B의 `20261129.15.1`](https://github.com/RefinedStone/akra-desktop/actions/runs/48511781489)과 [A의 `20261207.23.1`](https://github.com/RefinedStone/akra-desktop/actions/runs/48512016002)로 달랐다. 비교 도구가 이 쌍을 거절했고 위 집계에서 제외했다. 이번 새 실행 10건에서 소비한 runner 시간은 제외한 두 실행을 포함해 총 224초였다.
- B의 다섯 검사에서 신규 보고는 0건이었다. 같은 소스의 [정적 검사 조합](https://github.com/RefinedStone/akra-desktop/actions/runs/48429856756)에서 zizmor는 경고를 보고했고 actionlint는 0건이었다. [기존 자체 시험](https://github.com/RefinedStone/akra-desktop/actions/runs/48445321559/job/148807303108)에서는 잘못된 needs·표현식·이벤트·출력과 ShellCheck 인용 오류를 검출했고 정상 대조군은 0건이었다. [문서 전용 PR #3373](https://github.com/RefinedStone/akra-desktop/pull/3373)은 Quality Fast를 건너뛰었다.

현재 하네스는 확인된 공유 캐시 복원이 없어 warm 비교를 거절한다. 생산 PR의 gate 증가량, warm 15초 예산, 통합 유지 판정은 [#3098](https://github.com/RefinedStone/akra-desktop/issues/3098)과 [#3107](https://github.com/RefinedStone/akra-desktop/issues/3107)에 남아 있다.

## 로컬에서 바이너리를 재사용한 반복 측정 (#3098)

2026-12-10 KST에 Ubuntu 24.04.2 x64 WSL2에서 위 소스 트리와 하네스 커밋을 다시 사용했다. Node `24.14.1`과 WSL2 커널 `6.18.58.1`에서 실행했다. `ci-quality-actionlint.mjs install`로 actionlint `1.7.12`와 ShellCheck `0.11.0`을 한 번 설치했다. 준비 실행 한 회를 제외한 뒤 같은 Node 프로세스에서 A는 검사를 건너뛰고 B는 `scan(policy, source, binaries)`를 실행했다. 각 호출의 전후 시각을 `performance.now()`로 측정했다.

| 순서 | A (ms) | B (ms) |
| --- | ---: | ---: |
| AB | 0.001 | 203.055 |
| BA | 0.000 | 169.138 |
| AB | 0.000 | 181.645 |
| BA | 0.001 | 183.091 |
| AB | 0.001 | 182.897 |

B 중앙값은 182.897ms, 이 표본의 p90은 203.055ms였다. 각 B 실행은 워크플로 20개를 읽고 ShellCheck 사용을 확인했다. 발견 사항은 0건이었다. 새 GitHub Actions 실행과 Rust 컴파일은 각각 0회였다.

정책 digest는 `sha256:ff387f0b0887278d9092c16a7b0182f7474f913771ded110c0b829bb894994c2`였다. 바이너리 SHA-256은 actionlint `c872d6db8c6bf83a8eaa704fc93999f027d55dffbc63b8a6abdccb47df5f4cd4`, ShellCheck `4da528ddb3a4d1b7b24a59d4e16eb2f5fd960f4bd9a3708a15baddbdf1d5a55b`였다.

측정 범위는 설치가 끝난 로컬 검사 호출이다. GitHub 공유 캐시의 복원 시간과 warm job 전체 시간은 별도 인수 항목이다. [#3098](https://github.com/RefinedStone/akra-desktop/issues/3098)

## GitHub 공유 캐시 복원 시험 (#3098)

2026년 12월 10일 KST에 공개 Desktop의 위 cold 소스·기준·트리와 하네스를 사용했다. Desktop 캐시 사용량이 10 GiB를 넘어서, 별도 Tunnel 저장소의 임시 브랜치에서 GitHub 표준 Linux x64 러너를 사용했다. 고정 actionlint `1.7.12`와 ShellCheck `0.11.0`은 사전 job 한 개에서 설치하고 검증한 후 5.76 MB짜리 캐시에 저장했다. [공유 캐시 시험](https://github.com/akra-devs/akra-tunnel/actions/runs/48563899934)

각 쌍은 동일 job에서 순서를 바꿔 실행했다. A는 검사 호출을 건너뛰었다. B는 빈 경로에 정확한 키를 복원하고, 두 바이너리의 SHA-256을 위 값과 대조한 뒤 원래 검사 래퍼를 실행했다. 모두 Node `22.23.5`를 사용했다. B는 다섯 번 모두 캐시를 복원했고 각 검사에서 워크플로 20개를 읽었다. 발견 사항은 0건이었다. 로그만 기록했으며 artifact 업로드와 Rust 빌드는 0회였다.

| 쌍 | 순서 | Ubuntu 26.04 이미지 | 복원 | SHA 확인 | 검사 | B 전체 | GitHub job 전체 |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| [1](https://github.com/akra-devs/akra-tunnel/actions/runs/48563899934/job/149213525837) | AB | `20261207.23.1` | 1.502초 | 0.024초 | 2.289초 | 3.815초 | 17초 |
| [2](https://github.com/akra-devs/akra-tunnel/actions/runs/48563899934/job/149213525749) | BA | `20261129.15.1` | 0.691초 | 0.019초 | 1.447초 | 2.158초 | 14초 |
| [3](https://github.com/akra-devs/akra-tunnel/actions/runs/48563899934/job/149213525783) | AB | `20261129.15.1` | 0.601초 | 0.023초 | 2.189초 | 2.814초 | 15초 |
| [4](https://github.com/akra-devs/akra-tunnel/actions/runs/48563899934/job/149213525776) | BA | `20261129.15.1` | 0.945초 | 0.020초 | 1.747초 | 2.713초 | 14초 |
| [5](https://github.com/akra-devs/akra-tunnel/actions/runs/48563899934/job/149213525814) | AB | `20261207.23.1` | 0.767초 | 0.018초 | 1.445초 | 2.230초 | 14초 |

- 혼합 이미지 5쌍에서 복원 p90은 1.502초, B 전체는 3.815초, job 전체는 17초였다. 기준 호출은 각 job에서 0.003ms 이하였다. job 시간에는 두 checkout과 Node 설정이 포함된다. seed까지 합친 러너 시간은 90초였고 전체 실행은 43초였다.
- cold와 같은 이미지에는 3쌍만 있었다. 그 3쌍의 job 최대는 15초였다. 새 이미지는 2쌍이었고 최대 17초였다. 이미지별 warm 표본과 독립 A job 측정은 인수 조건을 충족하지 못했다. 첫 시도의 다섯 job은 소스 트리 해시 오타로 복원 전에 중단되어 위 집계에서 제외했다. [첫 시도](https://github.com/akra-devs/akra-tunnel/actions/runs/48563647845)
- 판정은 `ADJUST`다. 공유 캐시를 복원한 경로의 15초 job 예산과 생산 적용 이점은 확인되지 않았다. 관측한 가장 짧은 복원도 0.601초로, 앞선 cold 설치 p90 0.466초보다 길었다. 현재 advisory의 고정 바이너리 다운로드를 계속 사용한다. 생산 유지 판정과 warm 인수는 [#3098](https://github.com/RefinedStone/akra-desktop/issues/3098)에 남긴다.

## jscpd 수정 재검증과 로컬 반복 측정 (#3106)

2026-12-10 KST에 #3372의 기존 복제 분류 수정을 이전 PR 두 건의 전체 소스 트리에서 재검증했다. 하네스는 `233651b24a613f2c7b83a598f677e1292f504c91`을 사용했다. Ubuntu 24.04.2 LTS x64 WSL2, 커널 `6.18.58.1`, Node `24.14.1`, jscpd `5.4.3`이다.

| 표본 | 기준 커밋 | PR head | 새 복제 | 기존 복제 | 새 복제로 잘못 분류된 보고를 제외한 수 |
| --- | --- | --- | ---: | ---: | ---: |
| Rust #3370 | `e595f56d2f1cf7aacf44ea4fda6d33e5daceb2fa` | `0bd3f3be8ab4f437683e1688124a4179a645b072` | 0 | 477 | 1 |
| Desktop #3367 | `b441919f874881415e66e03462a9a9271eb97495` | `afabffb65df0e542897f65f5f2947090544ee268` | 0 | 477 | 0 |

- Rust 표본의 [기존 GitHub 검사](https://github.com/RefinedStone/akra-desktop/actions/runs/48463121991)에서는 14줄 복제를 새 복제로 보고했다. 두 구간은 모두 기준 커밋에 있었다. 수정한 하네스는 5회 모두 이 보고를 기존 복제로 분류했다. Desktop 표본은 [기존 GitHub 검사](https://github.com/RefinedStone/akra-desktop/actions/runs/48458895369)와 같이 새 복제가 0건이었다.
- Sonar 실행 로그에서 같은 PR head와 복제 계산을 확인했다. Sonar는 두 PR에서 신규 코드 복제율을 0.0%로 표시했다. 같은 두 표본에서 복제에 대한 새 조치 항목은 양쪽 모두 0건이었다. 일치하는 양성 복제 쌍을 검증할 표본은 없었다. jscpd는 표본별 1,754개 파일을 읽었고, Sonar의 CPD 로그는 두 표본 모두 1,717개 파일에 대해 계산했다고 기록했다. [Rust Sonar 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48463122106/job/148868237633) · [Desktop Sonar 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48458895392/job/148853948493)

바이너리를 한 번 설치했다. `self-test`의 양성 복제, 기존 복제, 제거, 제외 대상, 새·기존 마커, 기준 누락, 빈 소스 시나리오 8건이 기대한 상태를 반환했다. PR별 준비 실행 한 회를 제외하고 같은 Node 프로세스에서 A는 검사 생략, B는 `scan(policy, source, binary, { base })` 호출로 측정했다. B는 검사와 보고서 처리를 포함한다. A는 모든 쌍에서 0.008ms 이하였다.

| 순서 | Rust B (초) | Desktop B (초) |
| --- | ---: | ---: |
| AB | 4.062 | 3.963 |
| BA | 4.039 | 4.335 |
| AB | 4.086 | 3.786 |
| BA | 4.029 | 4.161 |
| AB | 4.035 | 3.903 |
| 중앙값 | 4.039 | 3.963 |
| p90 | 4.086 | 4.335 |

정책 digest는 `sha256:e0e4f1ffdc7a4ea3057ddf0ad56112f7e7791187e40421fe9d6dae1ff92f08ac`이다. 실행 파일 SHA-256은 `8fb77187f871c40563389f69dc3c957c35756db69dcd5640ebe445b88d0f53be`이다. 각 PR head를 별도 작업 트리에 체크아웃하고 해당 기준 커밋을 로컬 Git에 둔다. 같은 하네스에서 아래 명령으로 결과를 재현한다.

```sh
node "$harness/scripts/ci-quality-jscpd.mjs" install "$bin"
node "$harness/scripts/ci-quality-jscpd.mjs" self-test "$bin"
node "$harness/scripts/ci-quality-jscpd.mjs" scan "$bin" "$source" "$base"
```

이 측정에서 새 GitHub Actions 실행과 Rust 빌드는 각각 0회였다. GitHub cold·warm job의 설치와 업로드 시간 및 최종 유지 여부는 #3106에서 추적한다.

### Sonar 양성 표본 대조

PR #3305의 head `d37988f7f274efd70cf6aea6ceac214aec9b149e`와 기준 `2619ec5c91fe02f2fd3b60e9c52dc82e0a7fc351`을 고정했다. Sonar 로그의 head와 merge base가 일치했다. 같은 로컬 하네스를 한 번 더 실행해 기존 GitHub jscpd 결과의 새 복제 4쌍을 다시 확인했다. Sonar가 보고한 복제 구간의 양쪽 위치를 각각 대조했다. [GitHub jscpd](https://github.com/RefinedStone/akra-desktop/actions/runs/48038777865/job/147382293582) · [Sonar 로그](https://github.com/RefinedStone/akra-desktop/actions/runs/48038778021/job/147382294786)

| jscpd 위치 | Sonar 관측 |
| --- | --- |
| `kernel_protocol/mod.rs` 1534–1552 ↔ 2159–2177 | 양쪽 구간이 겹쳤다. Sonar도 이 파일에서 신규 복제를 보고했다. |
| `sqlite_pr_creation_offers.rs` 142–152 ↔ 239–249 | 양쪽 구간이 겹쳤다. Sonar도 이 파일에서 신규 복제를 보고했다. |
| `simulation.rs` 3055–3066 ↔ `simulation/pr_creation_offer.rs` 452–463 | 두 파일의 Sonar 복제 조회에 이 쌍이 없었다. |
| `kernel_event.rs` 1042–1067 ↔ 1111–1136 | 양쪽 구간이 겹쳤다. 이 파일의 Sonar 신규 복제는 0건이었다. |

구간과 신규 코드 집계는 같은 PR의 Sonar 공개 API에서 읽었다. 이 표본에는 두 검사 모두 새 복제로 보고한 쌍이 2개 있었다. jscpd만 새 복제로 보고한 나머지 2개는 조치 필요성을 별도로 판단한다. [프로토콜 구간](https://sonarcloud.io/api/duplications/show?key=RefinedStone_codex-exec-loop%3Asrc%2Fadapter%2Finbound%2Fkernel_protocol%2Fmod.rs&pullRequest=3305) · [SQLite 구간](https://sonarcloud.io/api/duplications/show?key=RefinedStone_codex-exec-loop%3Asrc%2Fadapter%2Foutbound%2Fdb%2Fsqlite_pr_creation_offers.rs&pullRequest=3305) · [이벤트 구간](https://sonarcloud.io/api/duplications/show?key=RefinedStone_codex-exec-loop%3Asrc%2Fdomain%2Fkernel_event.rs&pullRequest=3305) · [Sonar PR 결과](https://sonarcloud.io/dashboard?id=RefinedStone_codex-exec-loop&pullRequest=3305)

## jscpd GitHub 러너 반복 측정 (#3106)

2026-12-11 KST에 GitHub Ubuntu 26.04 Linux x64 이미지 `20261129.15.1`과 Node `22.23.5`를 사용했다. 하네스·정책은 `9c0fcb3f39618444d06164fcc361c68a0756d7c1`로 고정했다. 각 쌍의 A와 B는 같은 러너에서 같은 전체 소스와 기준 트리를 사용했다. 아래 커밋의 전체 SHA, 트리 ID, lockfile 해시와 실행별 기록은 [실행 기록](https://github.com/RefinedStone/akra-desktop/actions/runs/48695770166/job/149682389557)에 있다.

| 변경 | 소스 / 기준 | 검사 파일 | Cold B p50 / p90 | Warm B p50 / p90 |
| --- | --- | ---: | ---: | ---: |
| Rust 루트와 Desktop #3501 | `4bbf51ed728f` / `243fe751bc64` | 1,788 | 4.061 / 4.121초 | 3.704 / 4.134초 |
| Rust 하위 크레이트 #3320 | `1a9d5d54c7e1` / `dfee61116466` | 1,744 | 3.779 / 4.339초 | 3.432 / 3.550초 |
| Desktop TypeScript #3456 | `db1b63aae00d` / `e9be6ede714c` | 1,761 | 3.927 / 4.114초 | 3.596 / 3.785초 |

- 변경별로 cold와 warm에서 AB 세 쌍, BA 두 쌍을 실행했다. A는 도구 호출을 생략했고 최대 38ms였다. Cold B는 빈 경로에 고정 바이너리를 내려받았다. Warm B는 같은 러너에 설치한 바이너리를 각 시험 경로에 복사했다. 두 조건에서 jscpd 5.4.3의 실행 파일 SHA-256을 확인했다.
- B 시간에는 도구 준비, 격리 자체 시험과 전체 검사 및 로컬 결과 기록이 들어 있다. 준비 단계 최대는 cold 421ms, warm 78ms였다. 30개 B가 모두 검사를 완료했고 신규 복제와 새로운 제외 주석은 각각 0건이었다. p90은 5개 표본의 최댓값이다.
- checkout과 결과 업로드는 B 시간 밖에서 공통으로 실행했다. 단일 GitHub 작업은 136초였고 30회 결과를 한 번에 업로드하는 단계는 1초였다. GitHub 공유 캐시는 사용하지 않았다. 문서 전용 [#3502](https://github.com/RefinedStone/akra-desktop/pull/3502/checks)에서는 jscpd가 실행되지 않았다. Rust 컴파일은 0회였다.
- 기존 운영 작업 p90 25초와 위 반복 측정으로 고정 다운로드 방식을 유지한다. 신규 exact 복제 결과와 제외 주석을 advisory로 계속 보고한다. [운영 판정](../reference/ci-quality.md#jscpd-3106-advisory)
