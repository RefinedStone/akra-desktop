# CodeQL 실행·추출·업로드 실측 (#3095)

2026-12-17 KST. **세 실행에서 세 언어의 분석은 모두 성공했지만 Rust 추출은 모두 부분 성공이다.**
주간 실행과 일반 PR에서는 GitHub 업로드를 확인했다. Dependabot PR의 업로드 생략은 정책대로다.
이것은 [증거 계약](../reference/ci-quality-codeql-evidence.md)의 실제 동작 확인이며 최종 채택 판정은 아니다.

## 무엇을 분석했나

전부 attempt 1, GitHub-hosted Ubuntu, CodeQL CLI 2.27.7이다. 작업마다
`quality-codeql-<language>-<run>-1` 증거 ZIP의 SHA-256과 GitHub artifact digest를 대조했다.
9개 기록 모두 source·harness·action SHA가 각 기대값과 일치했다. PR에서는 실행 목록의
head가 아니라 합성 merge를 분석하며 기록기는 base에서 읽는다. 아래는 SHA 앞 12자리다.

| 실행 | PR head | 검사한 source | 기록기 | CodeQL Action | SARIF 게시 |
| --- | --- | --- | --- | --- | --- |
| [prerelease 주간](https://github.com/RefinedStone/akra-desktop/actions/runs/49686290009) | 해당 없음 | `bd998c869d02` | `bd998c869d02` | 4.39.3 | 3건 성공 |
| [일반 PR #3830](https://github.com/RefinedStone/akra-desktop/actions/runs/49875356000) | `d784ac6509b8` | `41c33da7b2da` | `98a6efb4944a` | 4.39.5 | 3건 성공 |
| [Dependabot #3832](https://github.com/RefinedStone/akra-desktop/actions/runs/49938851479) | `35dc4ca021c8` | `8da6cf24fa50` | `36fa9bdd8412` | 4.39.5 | 3건 미시도 |

업로드를 요청한 6건은 `publish: succeeded`와 `sarifId`를 GitHub code scanning 분석 목록의
`sarif_id`, `commit_sha`, `category`와 대조했다. #3832는
[`upload: never` 조건](https://github.com/RefinedStone/akra-desktop/blob/36fa9bdd8412ad86300e8dee227fb76c2f0b5df1/.github/workflows/quality-codeql.yml#L55-L58)에 해당하며
`uploadRequested: false`, `publish: not-attempted`, `sarifId: null`이다.
분석 성공을 업로드 성공으로 대신하지 않는다.

## 추출 지표와 결과 수

순서는 Rust / JavaScript·TypeScript / Actions다. `alertCount`는 각 러너가 읽은 SARIF의
수치이고 `results_count`는 GitHub 분석 목록의 수치다. 어느 쪽도 검증된 고유 결함 수가 아니다.

| 실행 | artifact ID | GitHub 분석 ID | alertCount | results_count |
| --- | --- | --- | --- | --- |
| 주간 | 16948474039 / 16947458348 / 16949321171 | 2410620081 / 2410564985 / 2410557903 | 31 / 10 / 0 | 31 / 10 / 0 |
| #3830 | 17037526217 / 17035599284 / 17035773791 | 2418494646 / 2418382919 / 2418376500 | 8 / 7 / 0 | 0 / 0 / 0 |
| #3832 | 17065835295 / 17064087083 / 17064396306 | 해당 없음 | 8 / 7 / 0 | 해당 없음 |

#3830에서 GitHub의 0건만 보고 전체 소스에 경고가 없었다고 판단하면 안 된다.
주간 실행과 PR은 소스·버전·정책이 달라 두 숫자의 차이를 해결된 경고 수로 쓸 수도 없다.

| 실행 | Rust 무경고 추출 파일 | Rust 오류·경고 포함 파일 | JS·TS 추출 진단 건수 | Actions 추출 진단 건수 |
| --- | ---: | ---: | ---: | ---: |
| 주간 | 1,878 | 5 | 815 | 20 |
| #3830 | 1,792 | 7 | 936 | 21 |
| #3832 | 1,792 | 7 | 936 | 21 |

Rust는 `extraction.runs[0].metrics`의 두 파일 수가 근거다. `extractionErrors`는 각 실행 1건으로
파일 수와 다르다. JS·TS와 Actions는 `*/diagnostics/successfully-extracted-files` 진단 건수만 적었다.
기록기의 판정은 두 언어 모두 `coverage: unknown`이다.

#3830의 진단 위치 표본에서 실제 경로도 확인했다.

- Rust 위치 200개 중 경고 11개를 제외한 추출 진단은 `src/` 97개, `crates/` 76개, `tests/` 16개다.
  이 진단만으로 개별 파일의 무경고 추출을 증명하지는 않는다.
- JS·TS 위치 200개에서 `desktop/src/main/` 78개, `desktop/src/preload/` 3개, `desktop/src/renderer/` 24개,
  `desktop/scripts/` 18개, `assets/admin/game/` 16개 등을 확인했다.
- Actions 추출 진단 위치 21개 모두 `.github/workflows/`에 속한다.

위치 표본은 최대 200개다. 표본에 없는 경로를 분석 누락으로 분류하지 않는다.
PR을 시작하는 [경로 필터](https://github.com/RefinedStone/akra-desktop/blob/36fa9bdd8412ad86300e8dee227fb76c2f0b5df1/.github/workflows/quality-codeql.yml#L9-L25)는
실행 후 추출 경로와 다르다. 예를 들어 `assets/admin/game/`만 바꾸면 해당 필터에 걸리지 않지만
다른 경로로 시작된 분석에 이 폴더의 파일이 포함된 표본이 있다.

## 실행 비용과 남은 판정

GitHub jobs API의 `started_at`부터 `completed_at`까지 초 단위다. 합계는 병렬 job의 점유 시간으로,
Dev Gate 대기 시간이나 과금 시간이 아니다.

| 실행 | Rust | JS·TS | Actions | 합계 |
| --- | ---: | ---: | ---: | ---: |
| 주간 | 737 | 125 | 53 | 915 |
| #3830 | 839 | 118 | 58 | 1,015 |
| #3832 | 805 | 123 | 35 | 963 |
| [#3831, 비용만 대조](https://github.com/RefinedStone/akra-desktop/actions/runs/49938844510) | 802 | 114 | 38 | 954 |

#3831과 #3832의 CodeQL 합계 1,917초는 [Dependabot의 Dev PR Checks 집계](ci-dependabot-pilot-3101.md) 밖이다.
두 PR의 워크플로 변경은 현재 Rust 생략 허용 목록만으로 설명되지 않는다.
측정만으로 생략 목록을 넓히거나 게이트를 바꾸지 않는다.

증거 artifact 보존 기간은 7일이다. 같은 측정을 할 때는 각 run의 attempt와 job, artifact 목록부터
확인하고 압축 파일의 digest 및 기록기 출처를 검증한 뒤 위 항목을 대조한다. 만료된 자료를
0건으로 채우지 않는다. 동일 소스·환경의 반복 A/B, Rust 경고·오류 파일과 플랫폼별 조건부 코드의
범위, Sonar·zizmor 중복과 고유 검출 가치, 장애·복구 검증은 남아 있다. 이 표본으로 p90 예산이나
최종 KEEP 여부를 확정하지 않는다.

## 2026-12-25: 경고 40건 분류와 실행 비용

**열린 경고 40건에서 확인한 실제 취약점은 0건이다. Rust job의 p90은 851초로 15분 예산 안이다.**
최종 채택 판정은 아직 아니다. 남은 항목은 이 절의 끝에 적었다.

### 경고 분류

대상은 `prerelease@7bc13c732`의 주간 분석이 남긴 열린 경고 전부다. 경고마다 해당 소스 줄을 읽었다.
Sonar와 zizmor의 열린 경고와는 파일과 줄(±3줄)로 대조했다. GitHub의 경고 상태는 바꾸지 않았다.

| 규칙 | 건수 | 판단 | 다른 도구와 중복 |
| --- | ---: | --- | --- |
| `rust/cleartext-logging` | 12 | 10건은 시험의 단언 메시지, 1건은 수동 진단 시험의 출력이다. 나머지 `connection.rs`의 경고문에는 환경 변수 이름만 있고 값은 없다 | 없음 |
| `rust/hard-coded-cryptographic-value` | 8 | 암호값이 아니다. 시험이 작업 ID 순번과 완료 순서에 고정 숫자를 넣는다 | 없음 |
| `js/incomplete-url-substring-sanitization` | 5 | 시험이 화면이나 호출 기록의 문자열을 찾는다. URL 허용 판단이 아니다 | 없음 |
| `rust/insecure-cookie` | 3 | 수용한 위험이다. 관리자 서버는 `127.0.0.1`의 HTTP에서만 연결을 받는다. 쿠키는 `SameSite=Strict`다 | Sonar `rust:S2092` 3건과 같은 줄 |
| `rust/access-invalid-pointer` | 3 | `GetAce`의 반환값을 확인한 뒤 살아 있는 ACL 안의 ACE를 읽는다 | 없음 |
| `rust/unsafe-deserialization` | 3 | `serde_json`이 정해진 Rust 형식만 만든다. 2건은 시험이다 | 없음 |
| `js/shell-command-injection-from-environment` | 2 | 명령과 인자를 배열로 넘긴다. `shell`을 켜지 않는다 | 없음 |
| `js/unvalidated-dynamic-method-call` | 1 | 개발용 시나리오 화면이다. `Object.hasOwn`으로 등록된 모듈만 고른다 | 없음 |
| `js/bad-code-sanitization` | 1 | 코드에 넣는 값은 앱이 만든 `w<번호>`이고 `JSON.stringify`를 거친다 | 없음 |
| `js/biased-cryptographic-random` | 1 | Gitleaks 자체 시험의 가짜 토큰이다 | 없음 |
| `js/identity-replacement` | 1 | 시험의 문자열 치환이다. 보안 규칙이 아니다 | 없음 |

37건은 CodeQL만 보고했다. 그러나 이 표본에서 고유 경고는 고유 결함으로 이어지지 않았다.

### 실행 비용

2026-12-24 10:09 UTC부터 12-25 06:00 UTC까지 성공한 실행 200개의 job 시간이다. Rust job 86개는
변경 경로가 생략 대상이라 120초 전에 끝났다. 그 86개를 뺀 114개가 실제 분석이다.

| job | 표본 | 중앙값 | p90 | 최대 | 900초 초과 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Rust, 실제 분석 | 114 | 728.5초 | 851초 | 912초 | 1 |
| JavaScript·TypeScript | 200 | 122초 | 146초 | 183초 | 0 |
| Actions | 200 | 48초 | 55초 | 118초 | 0 |

200개 실행의 점유 합계는 118,717초(약 33시간)다. 약 20시간 동안의 값이다. 이 저장소가 바쁜 날의 표본이므로
월 비용으로 환산하지 않는다. 2026-12-11부터의 실행에는 성공 576건, 취소 187건, 실패 2건, timeout 0건이 있다.

### 판정

- **JavaScript·TypeScript와 Actions: KEEP.** 비용이 작고 예산 안이다.
- **Rust: 현재 설정을 유지하고 소유자 결정을 기다린다.** 시간 예산은 지킨다. 그러나 점유 시간의 대부분을 쓰고,
  지금까지 확인한 고유 결함은 없다. 선택지는 PR 분석 유지, 또는 주간과 승격 PR에서만 분석이다.
- 이 이슈를 닫으려면 네 가지가 더 필요하다.
  1. 같은 소스의 반복 A/B, 또는 소유자의 면제
  2. Rust 분석 주기의 소유자 결정
  3. Rust 추출의 경고·오류 파일과 플랫폼별 조건부 코드의 분석 범위
  4. 분석 실패, 업로드 거부, timeout의 실패와 복구 확인
