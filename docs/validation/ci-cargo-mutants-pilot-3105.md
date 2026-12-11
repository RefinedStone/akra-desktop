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
