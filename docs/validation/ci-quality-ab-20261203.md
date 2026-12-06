# CI 품질 도구 Linux A/B 증거 (Epic #3092, 이슈 #3094–#3107)

- 수집일: 2026-12-03 (UTC 07:20 경). 저장소 `RefinedStone/akra-desktop`. 읽기 전용 수집.
- 범위: PR 로 실행된 `quality-*.yml` 6개 workflow (도구 8개). 실행 기간 2026-12-02T09:36Z – 2026-12-03T07:16Z.
- 원자료: `gh api .../actions/workflows/<file>/runs`, `.../runs/<id>/jobs`, 각 run 의 artifact `runs.jsonl` (`akra.ci-quality.run/1`).
- A (기준선) = 같은 head SHA 의 `Dev PR Checks` 성공 run. 벽시계 = run 시작부터 `Dev Gate` job 완료까지. runner 분 = 모든 job 시간의 합 (청구 분이 아님).
- B (추가 비용) = 품질 workflow 성공 run 의 job 시간 합. "벽시계 초과" = 품질 workflow 벽시계가 Dev Gate 벽시계보다 긴 시간 (0 이면 Dev Gate 안에 끝남).
- 기준선 전체: `Dev PR Checks` 성공 67개 SHA. 벽시계 중앙값 2.30분, p90 6.23분. runner 중앙값 3.25분, p90 7.47분.
- 백분위 계산: p90 은 nearest-rank (`scripts/ci-performance.mjs` 의 `distribution` 과 같은 방식).

## 1. 도구별 A/B 표

| 도구 (이슈) | 표본 수 | job 중앙값 / p90 (분) | Dev Gate 대비 추가 시간 | 탐지 (실제 finding) | 오탐 / 소음 | 표본 한계 |
|---|---|---|---|---|---|---|
| actionlint (#3098, Quality Fast) | 42 run (Dev 일치 39) | 0.25 / 0.35 | runner +0.25분. Quality Fast 3개 job 합계 중앙값 0.96분 = Dev runner 의 21% (p90 39%). 벽시계 초과 0 | 매 run 5개, 모두 shellcheck. 기존 부채: `release-native-assets.yml` SC2129 (style) 1, `sonar-quality.yml` SC2016 (info) 4. PR 이 새로 만든 finding 은 0 | 5개 모두 style/info. 위험 없음. 변경과 관계없이 매 PR 반복되어 소음이다 | 전체 트리 검사라서 PR 별 신규 탐지 표본 0. 실제 오류 주입 증거는 self-test 뿐 |
| zizmor (#3097, Quality Fast) | 39 run | 0.25 / 0.42 | runner +0.25분 (위 Fast 합계에 포함). 벽시계 초과 0 | 매 run 12개 동일: `cache-poisoning` 6 (High/Low conf), `dangerous-triggers` 2 (High/Medium), `template-injection` 3 (Info), `self-repository` 1 (Low). 기존 부채 | 미판정. `cache-poisoning` 6개는 `prerelease-cache-warm.yml` 등 confidence Low. 계약서는 "각 finding 의 실제 위험은 별도 검토" 로 둔다. 변경 무관 반복 = 소음 | PR 별 신규 finding 없음. base 비교가 없어서 신규와 기존을 구분하지 못한다 |
| cargo-deny (#3096, Quality Fast) | 26 run (artifact 23) | 0.52 / 0.77 | runner +0.52분 (Fast 합계에 포함). 벽시계 초과 0 | **실제 탐지 있음.** 처음 15 run: 19개 (vulnerability 9, unsound 3, unmaintained 6, yanked 1). #3139 (`fix/deps-rustsec-advisories`) 후 8개, #3148 (rusqlite 0.41) 후 7개. 남은 것: RUSTSEC-2026-0459 `libsqlite3-sys` (vuln, #3148 에서 해결), `lru` unsound 1, unmaintained 6 (`unsafe-libyaml`, `zvariant`, `zbus_names`, `zvariant_derive`, `basic-toml`, `chrono`) | unmaintained 6개는 정보성. 즉시 조치 대상이 아니라 소음에 가깝다 | registry/advisory DB cache 가 매번 cold (`registryCached:false`, `databaseCached:false`). Cargo 경로 변경 PR 에만 실행 |
| jscpd (#3106) | 30 run (Dev 일치 29) | 0.41 / 0.48 | runner +0.41분 = Dev runner 의 11% (p90 21%). 벽시계 초과 0 | 28 artifact 중 11개 `present`. 신규 복제 1–4개, 모두 `scripts/ci-quality-*.mjs` harness 사이 (예: `ci-quality-cargo-deny.mjs:365-375` ↔ `ci-quality-jscpd.mjs:276-286`, 11줄; `ci-quality-codeql.mjs:95-106` ↔ `ci-quality-dependency-review.mjs:112-123`, 12줄). 실제 복제이고 #3138 (`refactor/quality-wrapper-cli`) 공용 CLI 정리의 근거가 되었다 | 0. 다만 의도된 harness 복제라서 "조치 필요" 는 아님. 기존 복제 471–475개는 finding 에서 제외되어 정상 | 신규 복제 표본이 harness 파일에만 몰려 있다. 제품 코드 (`src/`, `desktop/src/`) 의 신규 복제 표본 없음 |
| Dependency Review (#3100) | 31 run (Dev 일치 29) | 0.22 / 0.33 | runner +0.22분 = Dev runner 의 6% (p90 9%). 벽시계 초과 0 | 28 artifact: 취약점 0, 금지 라이선스 0, deny 0. `present` 2개 = `unlicensed` 1건 (`akra-tunnel-core` 0.2.1, 0.2.2) | **2/2 오탐 성격.** `akra-tunnel-core` 는 자기 조직 git 의존성 (`git+https://github.com/RefinedStone/akra-tunnel-core.git#...`) 이고 라이선스 메타데이터가 graph 에 없다 | 의존성 추가 PR 이 적다 (added>0 인 run 16개, 대부분 Actions/npm 소수). 실제 취약 의존성 추가 표본 없음 |
| SBOM / Syft (#3103) | 16 run (Dev 일치 15) | 0.36 / 0.48 | runner +0.36분 = Dev runner 의 9% (p90 16%). 벽시계 초과 0 | finding 개념 없음 (inventory). 3개 scope 모두 `missing 0`, `extra 0`, `duplicates 0`: rust-workspace 496/496 (#3148 후 498), desktop 281/280, repo-tooling 7/6 | 해당 없음. 품질 문제: rust-workspace 는 **라이선스 미확인 496/496** (Syft 가 Cargo.lock 에서 라이선스를 읽지 못함). desktop/repo-tooling 은 components 가 expected 보다 1 많음 (root 패키지로 추정) | artifact 14개만 남음 (2개 다운로드 실패). lockfile 해시 3종뿐 |
| CodeQL (#3095) | 성공 13 run 중 유효 11 (2개는 정책 off 상태 0.1분 skip). 실패 8, 취소 5 | run 합계 14.77 / 16.42. job: rust 11.77 / 13.73, js-ts 1.90 / 2.15, actions 0.88 / 0.98. workflow 벽시계 11.92 / 13.80 | **가장 비싸다.** runner +14.8분 = Dev runner 의 354% (p90 517%). 11/11 run 이 Dev Gate 보다 늦게 끝남: 벽시계 초과 중앙값 7.0분, p90 10.8분 | 매 run 동일: rust 8 (`rust/hard-coded-cryptographic-value` 8), js-ts 7 (`js/incomplete-url-substring-sanitization` 5, `js/biased-cryptographic-random` 1, `js/identity-replacement` 1), actions 0. PR 이 새로 만든 alert 0 | 미판정. code-scanning alert API 는 이 토큰에서 403 (security_events 권한 없음) 이라서 위치를 보지 못했다. 저장소 grep 으로 보면 `includes("raw.githubusercontent.com")` 같은 시험 코드 패턴이 있어 url-substring 5개는 시험 코드 오탐일 가능성이 높다 (추정) | Rust 분석이 cache 없이 9–14분. 같은 alert 집합이 반복되어 PR 별 신규 탐지 표본 0 |
| Gitleaks (#3099) | 성공 16 run (Dev 일치 15). 실패 18 | 0.33 / 0.43 | runner +0.33분 = Dev runner 의 7% (p90 18%). 벽시계 초과 0 | 완료 13 artifact: finding 0, excepted 0 (PR 범위 1–5 commit). 계약서의 로컬 기준선: 전체 history 3963 commit 에서 12개 (`generic-api-key` 8, `curl-auth-user` 4) | PR 범위에서 0. 전체 history 12개의 진위는 미판정 (artifact 가 rule 별 개수만 남기는 설계) | PR 범위가 작아서 탐지 기회가 거의 없다. 주간 전체 history 실행 표본은 아직 없음 |

### 공통 표본 한계

- 기준선 `Dev PR Checks` 는 plan 에 따라 Rust/Node job 이 짧거나 거의 비어 있다 (runner 중앙값 3.3분). 그래서 비율 (%) 이 크게 보인다. 절대 분으로 함께 읽어야 한다.
- Dev 일치 표본은 같은 head SHA 에서 처음 성공한 Dev run 1개를 쓴다. 재시도 (attempt>1) 와 cancel 된 push 는 품질 쪽 표본에서 제외했다.
- 모든 표본이 약 22시간 동안의 품질 도구 도입 PR (`ci/quality-*`, `fix/*`) 위주이다. 일반 제품 PR 은 소수 (`codex/desktop-flow-ux-1203`, `codex/delegated-tunnel-core-dec03`, `codex/review-tunnel-readiness`).
- 경로 필터 때문에 도구마다 표본 PR 이 다르다 (Fast 42, SBOM 16).
- PR 실행은 harness 를 base SHA 에서 읽는다. 그래서 같은 PR 이라도 base 가 바뀌면 다른 harness 버전으로 측정된다.
- actionlint, zizmor, cargo-deny, CodeQL 은 전체 트리 결과를 매 PR 에 반복한다. 신규 finding 과 기존 부채를 나누는 base 비교가 없다 (jscpd, Gitleaks 만 변경 범위 기준).
- PR 로 실행되지 않은 도구는 증거 없음: bench (#3094), Scorecard (#3104), cargo-mutants (#3105), Dependabot (#3101), attestation (#3102). `quality-benchmark.yml`, `quality-mutation.yml`, `quality-scorecard.yml` 은 dev 에 있지만 기본 branch 에 등록되지 않아 run 이 0개이다.

## 2. 실패 분류 (Quality Secrets, Quality CodeQL)

#3142 (`fix/quality-live-run-failures`) merge: 2026-12-03T06:34:29Z, merge commit `1204da9b5`.

| 그룹 | run 수 | 기간 | 실패 step | 판정 |
|---|---|---|---|---|
| Gitleaks self-test git identity | 18 (모든 Secrets 실패) | 05:01:14Z – 06:31:46Z | `Self-test against isolated fixture repositories` | **#3142 전. 해결됨.** 06:35Z 이후 Secrets 13/13 성공 |
| CodeQL Actions 추출 0개 | 8 (모든 CodeQL 실패) | 05:32:38Z – 06:18:43Z | job `codeql actions (advisory)`, step `Record the result` (analyze 결과 기록 단계에서 실패 처리) | **#3142 전. 해결됨.** 06:35Z 이후 CodeQL 성공 10, 취소 3, 실패 0. 성공 run 은 actions job 도 성공 |
| CodeQL 취소 | 5 | 06:31Z – 07:04Z | 없음 | 실패 아님. concurrency `cancel-in-progress` 로 새 push 가 이전 run 을 취소 |

### Gitleaks 로그 발췌 (run 47050725364, 18개 모두 같은 문자열)

```
Error: Command failed: git -C /tmp/akra-gitleaks-fixture-VNKTHo/merge-only merge -q --no-commit --no-ff side
*** Please tell me who you are.
fatal: empty ident name (for <runner@runnervm5g69j...>) not allowed
##[error]Process completed with exit code 1.
```

원인: fixture 저장소의 commit 은 `-c user.name=...` 를 주었지만 `merge` 명령에는 identity 가 없었다. hosted runner 에는 전역 git identity 가 없다. #3142 가 fixture 저장소에 `git config user.name/user.email/commit.gpgsign` 을 설정해서 고쳤다.

참고: #3142 자기 PR 의 Secrets run (47050525256) 도 실패했다. PR 실행은 harness 를 base SHA (수정 전) 에서 읽기 때문이다. 설계대로이다.

### CodeQL 로그 발췌 (run 47049062665, 8개 모두 같은 문자열)

```
git call failed. ... Error: The checkout path provided to the action does not appear to be a git repository.
ERROR: CodeQL could not process any code written in GitHub Actions.
##[error]Encountered a fatal error while running ".../codeql database finalize ..." Exit code was 32
- error: analyze step outcome: failure
```

원인: 소스를 `source/` 에 checkout 하고 `source-root`/`checkout_path` 로 지정했지만, Actions extractor 는 workspace root 에서 workflow 경로를 읽는다. 그래서 추출된 파일이 0개였다. Rust, JS/TS job 은 같은 run 에서 성공했다. #3142 가 소스를 workspace root 에 checkout 하고 harness 를 `.quality-harness` 로 옮겨 고쳤다.

### 열린 버그

- #3142 이후 Secrets/CodeQL 실패는 0개이다. 열린 CI 실패 버그는 찾지 못했다.
- 품질 문제 (실패는 아님, 후속 검토 제안):
  1. SBOM: rust-workspace 라이선스 미확인 496/496.
  2. Dependency Review: 조직 내부 git 의존성 `akra-tunnel-core` 를 `unlicensed` 로 보고 (오탐).
  3. CodeQL Rust: PR 마다 9–14분, Dev Gate 보다 중앙값 7분 늦게 끝남.
  4. cargo-deny: registry/advisory DB cache 가 항상 cold.
  5. actionlint, zizmor, cargo-deny, CodeQL: 기존 부채를 매 PR 에 반복 보고 (base 비교 없음).
