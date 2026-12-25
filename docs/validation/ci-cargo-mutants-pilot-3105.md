# cargo-mutants 소형 샤드 실측 (#3105)

2026년 12월 11일 KST에 Linux x64 WSL2에서 일반 테스트와 cargo-mutants의 실행 시간을 비교했다. `akra-issue-core`와 `akra-verification`의 `0/128` 샤드에서 각각 컴파일 가능한 변이 두 개를 여섯 번 모두 검출했다. 표본에서 crate마다 컴파일 불가 변이 한 개도 매번 확인했다.

## 기존 호스팅 실행

[실행 48706534510](https://github.com/RefinedStone/akra-desktop/actions/runs/48706534510)은 `prerelease@bd998c869d0200224469e01901acf870408b0b66`에서 51초에 끝났다. 같은 두 crate의 `0/128` 샤드를 실행했다. `akra-issue-core`에서 저장소 경계를 바꾸는 변이 한 개가 살아남았다. [#3509](https://github.com/RefinedStone/akra-desktop/pull/3509)에서 중첩 경로와 저장소 루트의 경계를 확인하는 회귀를 추가했다. 같은 변이가 회귀에 잡히는 것을 확인했다.

호스팅 실행에서 테스트가 강한 경우와 약한 경우, timeout, 실패하는 baseline을 별도 fixture로 확인했다. 실행 결과의 집계, 취소 및 예산 소진의 부분 결과 처리는 [하네스 테스트](../../scripts/ci-quality-cargo-mutants.test.mjs)에 있다.

## 같은 소스의 반복 측정

- 소스 `8861e4c39c9f9ad81417877e55ac81f1129809c5`, Git tree `41ee0a9b76249260cb8404cb5c443aeaabb669b4`
- Cargo.lock SHA-256 `eff4f6b1a86a76a9c6305b012c7382660280e84286b62a360a26fb345a6bc5d8`
- Linux 커널 `6.18.58.1-microsoft-standard-WSL2`, Rust `1.95.0`, cargo-mutants `27.1.0`
- Git archive로 만든 임시 소스, 복사한 registry index와 패키지 캐시, 오프라인 Cargo. Cargo 작업은 최대 4개였다. debug info와 incremental 빌드는 껐다.
- 처음 실행은 mode마다 비어 있는 별도 `CARGO_TARGET_DIR`을 사용했다. 두 번째 실행은 같은 mode의 target을 재사용했다. OS 파일 캐시를 비우지 않았다. 매번 변이 실행 뒤 시험 crate의 Rust 소스와 lockfile 해시가 원본과 같은지 확인했다.

아래 시간은 두 crate에 사용한 명령의 경과 시간을 합한 값이다. 기준군 A는 일반 테스트다. B는 같은 패키지의 baseline과 고정된 변이 샤드를 실행했다.

| 쌍 순서 | A 처음 | B 처음 | 증가 | A 재사용 | B 재사용 | 증가 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| AB | 12.168초 | 17.264초 | 5.096초 | 0.861초 | 11.116초 | 10.255초 |
| BA | 11.091초 | 22.289초 | 11.198초 | 0.980초 | 11.330초 | 10.350초 |
| AB | 10.418초 | 16.297초 | 5.879초 | 0.796초 | 11.045초 | 10.249초 |
| 중앙값 | 11.091초 | 17.264초 | 5.879초 | 0.861초 | 11.116초 | 10.255초 |

각 실행이 끝났을 때 두 mode의 target 사용량은 각각 175 MiB였다. 표에 도구 설치, 소스 및 registry 준비, 삭제 시간은 포함하지 않았다. B는 임시 소스에서 순차 `--in-place` 모드로 실행했다. 이 구성은 warm target을 명시적으로 재사용한다. GitHub 운영 workflow는 도구가 만든 소스 사본을 사용한다. 위 시간을 호스팅 비용이나 전체 workspace의 변이 점수로 환산하지 않는다.

같은 Linux 환경에서 정확한 커밋을 아카이브한 임시 디렉터리로 이동한다. `CARGO_HOME`은 같은 registry index와 패키지를 복사한 전용 디렉터리로 설정한다. A와 B에 다른 `CARGO_TARGET_DIR`을 지정하고 각 mode에 아래 명령을 두 번 실행한다. A와 B의 순서는 AB, BA, AB로 바꾼다. 각 쌍의 첫 실행 전에는 새 target 디렉터리를 사용한다.

```bash
export RUSTUP_TOOLCHAIN=1.95.0 CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=4
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0

# A
for package in akra-issue-core akra-verification; do
  cargo test --locked --package "$package"
done

# B. 두 번째 실행에서는 output 경로를 새 빈 디렉터리로 바꾼다.
for package in akra-issue-core akra-verification; do
  cargo mutants --no-config --no-shuffle --colors never --baseline run \
    --timeout 20 --build-timeout 40 --in-place --cargo-arg=--locked \
    --package "$package" --shard 0/128 --sharding round-robin \
    --output "$result_dir/$package"
done
```

## 운영 범위

병합된 #3509, #3512, #3513, #3515, #3516, #3517, #3518의 GitHub 체크를 조회했다. 일곱 PR에서 Dev Gate가 통과했고 Quality Mutation 실행은 없었다. 워크플로는 수동 실행과 독립 주간 일정에서 실행된다.

소형 수동 샤드는 유지할 근거가 있다. 실제 회귀 공백을 하나 찾았고 같은 변이로 보강 결과를 검증했다. `1/4` 단위로 회전하는 주간 설정은 이 측정 범위보다 변이가 많다. 주간 러너 점유 시간과 상위 품질 도구 합산 비용은 별도로 측정한다. 이번 결과로 주간 운영 전체를 인수하지 않는다.

## 주간 샤드 개수와 실행 상한

소스 `2deaa38a199c72dd8c0a3bb38fa7b6799962ca6f`에서 cargo-mutants 27.1.0의 `--list --json --no-config --no-shuffle`로 두 crate의 후보를 열거했다. 각 주간 샤드는 `--sharding round-robin`으로 선택했다. 각 crate에서 네 샤드를 합친 후보가 전체 후보와 일치했다.

| 패키지 | 전체 | 0/4 | 1/4 | 2/4 | 3/4 | 0/128 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| akra-issue-core | 350 | 88 | 88 | 87 | 87 | 3 |
| akra-verification | 267 | 67 | 67 | 67 | 66 | 3 |

기존 주간 분할을 유지한다. 호스팅 작업 전체를 최대 30분으로 제한하고, 작업 시작 단계에서 27분 기한을 정한다. 하네스는 그 안에서 결과를 정리할 2분을 빼고 설치 및 자체 검증에 이미 쓴 시간을 반영한다. 기한에 걸린 샤드의 유효한 부분 보고서가 있으면 실행한 개수와 남은 개수를 기록한다.

이 표는 빌드 없이 확인한 후보 수다. 30분은 최대 작업 시간이며, 실제 주간 샤드의 러너 점유 시간과 비용 측정은 남아 있다.

## 2026-12-24~25: 호스팅 샤드 4개의 비용과 살아남은 변이

**판정: KEEP.** 주간 `1/4` 샤드 네 개의 실제 runner 점유는 합계 1,365초다. 네 주에 약 23분이다. 살아남은
변이에서 비밀값 가리기와 증거 검증의 시험 공백을 찾았고 시험을 보강했다. 자문 실행이며 어떤 게이트에도 들어가지 않는다.

| 실행 | 샤드 | job 초 | issue-core 검출/생존/timeout/컴파일 불가 | verification 검출/생존/timeout/컴파일 불가 |
| --- | --- | ---: | --- | --- |
| [51659039115](https://github.com/RefinedStone/akra-desktop/actions/runs/51659039115) | 0/4 | 307 | 61 / 18 / 5 / 20 | 37 / 29 / 0 / 1 |
| [51668580787](https://github.com/RefinedStone/akra-desktop/actions/runs/51668580787) | 1/4 | 401 | 55 / 15 / 9 / 24 | 38 / 28 / 0 / 1 |
| [51668589344](https://github.com/RefinedStone/akra-desktop/actions/runs/51668589344) | 2/4 | 272 | 61 / 15 / 5 / 21 | 34 / 30 / 0 / 3 |
| [51664207066](https://github.com/RefinedStone/akra-desktop/actions/runs/51664207066) | 3/4 | 385 | 64 / 12 / 8 / 18 | 35 / 27 / 0 / 4 |

- 네 실행은 모두 수동 실행이며 30분 상한 안에서 끝났다. 예약 실행 두 번은 상한에 걸려 취소되었다
  ([49685814055](https://github.com/RefinedStone/akra-desktop/actions/runs/49685814055),
  [51051980590](https://github.com/RefinedStone/akra-desktop/actions/runs/51051980590)). 원인을 고친 #4014는 `dev`에 있다.
  예약 실행은 기본 브랜치 `prerelease`의 파일을 쓰므로 승격 뒤에 적용된다.
- 0/4는 `ed4584fe5`, 나머지는 `ea0ce3ba9`에서 실행했다. 두 커밋의 `akra-verification`은 같다. `akra-issue-core`는 파일
  두 개가 다르다. 그래서 `akra-issue-core`의 네 행을 한 점수로 합치지 않는다.
- 이 도구는 해당 패키지의 시험만 실행한다. 다른 crate의 시험이 잡는 변이도 생존으로 나온다.

### 시험 보강 뒤의 재검사

생존이 많고 판단 규칙이 있는 파일 7개를 골랐다. Windows 로컬에서 cargo-mutants 27.1.0(배포 zip의 SHA-256 확인)과
Rust 1.95.0으로 파일 전체의 변이를 다시 실행했다. 앞의 열은 호스팅 샤드 네 개가 보고한 생존 건수다.

두 열은 같은 조건의 전후 비교가 아니다. 앞의 열은 커밋 두 개의 보고를 더한 관측치다. 합계 152건에는 같은 위치의
변이 2건이 두 번 들어 있어 고유 변이는 150종이다. 중복은 `issue_work.rs`, `issue_creation.rs` 행에 있다(11건, 9종).
뒤의 열은 이 PR의 소스를 로컬에서 한 번 실행한 결과이며 원본 보고서는 저장소에 두지 않았다.

| 파일 | 샤드가 보고한 생존 | 보강 뒤 변이 | 검출 | 생존 | timeout | 컴파일 불가 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| verification의 증거·전달 파일 4개 | 105 | 178 | 170 | 6 | 0 | 2 |
| `issue_work.rs`, `issue_creation.rs` | 11 | 34 | 33 | 0 | 0 | 1 |
| `issue_secret_spans.rs` | 36 | 170 | 118 | 1 | 6 | 45 |

남은 생존 7개는 시험을 더하지 않았다.

- 6개는 크기 상한 상수의 곱셈 4개와 오류 문구 2개다. 시험이 상수와 문구를 그대로 베끼게 된다.
- 1개는 `issue_secret_spans.rs`의 `164:74`(`offset + 1`을 `offset * 1`로)다. 줄의 시작이 줄바꿈 글자를 포함할 뿐이며 결과가 같다.
- timeout 6개는 변이가 무한 반복을 만든 경우다. 도구는 이를 검출과 따로 센다.
