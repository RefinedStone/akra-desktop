# Dependabot 첫 PR 묶음과 CI 사용량 (#3101)

2026년 12월 9일 KST에 Dependabot이 약 3분 동안 버전 갱신 PR 8개를 `dev`로 열었다. 여덟 최종 `Dev Gate`가 통과했고 PR은 일반 dev 경로로 병합됐다.

| 종류 | PR | 최종 Dev PR Checks runner 초 | 실행 |
| --- | --- | ---: | --- |
| npm 저장소 도구 그룹 | #3329 | 212 | [48204746507](https://github.com/RefinedStone/akra-desktop/actions/runs/48204746507) |
| Desktop 런타임 그룹 | #3330 | 94 | [48204754438](https://github.com/RefinedStone/akra-desktop/actions/runs/48204754438) |
| Desktop Node 타입 | #3331 | 475 | [48228145283](https://github.com/RefinedStone/akra-desktop/actions/runs/48228145283) |
| Desktop 개발 의존성 그룹 | #3332 | 108 | [48204947308](https://github.com/RefinedStone/akra-desktop/actions/runs/48204947308) |
| Actions 그룹 | #3333 | 476 | [48228149770](https://github.com/RefinedStone/akra-desktop/actions/runs/48228149770) |
| Setup Node 주요 버전 | #3334 | 189 | [48204984013](https://github.com/RefinedStone/akra-desktop/actions/runs/48204984013) |
| Cargo 그룹 | #3335 | 479 | [48205075771](https://github.com/RefinedStone/akra-desktop/actions/runs/48205075771) |
| Cargo base64 | #3336 | 475 | [48205093006](https://github.com/RefinedStone/akra-desktop/actions/runs/48205093006) |

표는 각 최종 실행의 attempt 1에 대해 `ci-performance.mjs summarize`가 집계한 값이다. 합은 runner 2,508초다. 두 PR에서는 첫 실행 이후 소스가 바뀌었다. 그 첫 실행 두 개까지 합하면 관측한 `Dev PR Checks`는 runner 2,886초를 썼다. 이 집계에서 독립 advisory workflow와 병합 후 실행은 제외했다.

- #3331은 첫 Dev Gate 통과 뒤 Dependabot이 커밋을 다시 만들었다. 첫 실행은 198초였고, 두 번째 실행은 475초였다. [첫 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48204756586) · [두 번째 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48228145283)
- #3333은 첫 실패 뒤 검토자가 CodeQL 정책 pin을 수정했다. 첫 실행은 180초였다. 검토로 인한 재검증 비용으로 기록한다. [첫 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48204972549) · [수정 후 실행](https://github.com/RefinedStone/akra-desktop/actions/runs/48228149770)

현재 `dev`는 `Dev Gate`를 요구한다. 모든 PR에 최신 base 재적용을 요구하는 설정은 꺼져 있다. 자동 rebase를 끈 새 설정은 `prerelease` 승격 후 GitHub가 읽는다. 충돌이나 검토 수정에는 필요한 재검증을 적용한다. 처음 관측한 8개 PR은 주당 3개 제안 예산을 넘었다. 2주 관측과 설정 변경 후의 절감 실측이 남아 있다.

## 12월 10일 추가 관측

| PR | 확인한 동작 | Dev PR Checks runner 초 | 실행 |
| --- | --- | ---: | --- |
| #3355 | 새 캐시 액션으로 Cargo registry와 컴파일 산출물 복원 | 200 | [48437347961](https://github.com/RefinedStone/akra-desktop/actions/runs/48437347961) |
| #3356 | 새 액션의 증거 업로드와 Dev Gate의 lane 보고서 다운로드 | 213 | [48437369383](https://github.com/RefinedStone/akra-desktop/actions/runs/48437369383) |

두 PR은 위 검증을 재사용해 `dev`에 병합했다. 두 PR을 포함한 첫 주의 진행 중 관측은 10개 PR, 12회 attempt, runner 3,299초다. 기준 시각은 2026-12-10 09:50 KST다. 이 시점에 진행 중인 attempt와 연결하지 못한 bot 실행은 각각 0개였다.

아래 명령은 12월 7일 00:00 KST부터 12월 21일 00:00 KST까지의 기간을 읽는다. 기본 브랜치가 이전 설정을 읽는 동안의 관측이다. 새 설정으로 절감된 시간은 승격 뒤 별도 기간에서 측정한다.

```sh
node scripts/ci-quality-dependabot-report.mjs RefinedStone/akra-desktop 2026-12-06T15:00:00Z 2026-12-20T15:00:00Z
```

## 12월 17일 중간 점검: 설정 승격 전

**아직 자동 rebase 중지 효과를 측정할 수 없다.** 2026-12-17 10:00 KST 기준
[기본 브랜치 `prerelease`](https://github.com/RefinedStone/akra-desktop/blob/bd998c869d0200224469e01901acf870408b0b66/.github/dependabot.yml)에는
[`dev`와 `main`](https://github.com/RefinedStone/akra-desktop/blob/36fa9bdd8412ad86300e8dee227fb76c2f0b5df1/.github/dependabot.yml)의
`rebase-strategy: disabled` 네 줄이 없다. 이 기간은 변경 전 기준선이다. [GitHub의 동시 열림 제한](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference#open-pull-requests-limit)은 주간 생성 한도가 아니다.

| 관측 구간(KST, 끝 제외) | dev 신규 PR | 병합 | Dev PR Checks 실행 | 점유 초 |
| --- | ---: | ---: | ---: | ---: |
| 12/07 00:00 ~ 12/14 00:00 | 10 | 10 | 12 | 3,299 |
| 12/14 00:00 ~ 12/17 10:00 | 7 | 2 | 11 | 2,842 |
| 합계 | 17 | 12 | 23 | 6,141 |

모두 `dev` 대상이며 조회 시 미병합 5건은 모두 열려 있었다. PR은 개설, 병합은 병합,
실행은 run 생성 시각으로 각각 집계했다. 23개 run 모두 attempt 1이다. 미계측 attempt와
연결되지 않은 bot run은 없었다. 점유 초는 병렬 job의 경과 시간 합계다.
실패한 검사도 포함하되, 과금 분이나 사람이 기다린 시간으로 해석하지 않는다.

### 둘째 주 실행 내역

| PR | 앞선 head 실행(초) | 현재 또는 병합 직전 head 실행(초) | 최종 Dev Gate |
| --- | ---: | ---: | --- |
| #3658 | [559](https://github.com/RefinedStone/akra-desktop/actions/runs/49184856067) | [502](https://github.com/RefinedStone/akra-desktop/actions/runs/49319652355) | 통과 |
| #3659 | [445](https://github.com/RefinedStone/akra-desktop/actions/runs/49184871575) | [455](https://github.com/RefinedStone/akra-desktop/actions/runs/49319965675) | 통과 |
| #3698 | 없음 | [200](https://github.com/RefinedStone/akra-desktop/actions/runs/49426406450) | 통과 |
| #3782 | [88](https://github.com/RefinedStone/akra-desktop/actions/runs/49680674741) | [96](https://github.com/RefinedStone/akra-desktop/actions/runs/49701798937) | 통과 |
| #3783 | [94](https://github.com/RefinedStone/akra-desktop/actions/runs/49680778365) | [87](https://github.com/RefinedStone/akra-desktop/actions/runs/49711535939) | 통과 |
| #3831 | 없음 | [141](https://github.com/RefinedStone/akra-desktop/actions/runs/49938844726) | 실패 |
| #3832 | 없음 | [175](https://github.com/RefinedStone/akra-desktop/actions/runs/49938851859) | 실패 |

앞선 head 4건은 1,186초, 마지막 head 7건은 1,656초다. 같은 run을 재시도한 것이 아니다.
앞선 실행을 모두 자동 rebase 탓으로 보거나 전부 절약할 수 있다고 보지 않는다.
#3831·#3832에서는 기존 `assets/admin/game` 의존성 감사가 막혔다. 이 경로는
현재 버전 업데이트 설정 대상이 아니다. 액션 핀 교체가 실패 원인이라는 증거는 없다.

이 집계에 독립 advisory, 승격, 병합 후 작업은 들어가지 않는다. 예를 들어 #3831과
#3832의 별도 [CodeQL](ci-codeql-observation-3095.md)은 합계 1,917초다.
따라서 위 점유 초만으로 전체 CI 사용량 증가율을 구할 수 없다.

### 재현과 다음 판정

```sh
node scripts/ci-quality-dependabot-report.mjs RefinedStone/akra-desktop 2026-12-06T15:00:00Z 2026-12-17T01:00:00Z
node scripts/ci-quality-dependabot-report.mjs RefinedStone/akra-desktop 2026-12-13T15:00:00Z 2026-12-17T01:00:00Z
```

끝 시각이 지난 조회 구간과 2주 인수 완료는 다르다. `openAtObservation`은 재조회 시점에 따라
달라진다. 두 구간 모두 주당 3개 제안치는 이미 넘겼지만 기존 전체 runner 시간 대비 10% 기준,
리뷰 부담과 보안 알림 해소까지 판정한 것은 아니다. 정상 승격 후 새 설정을 확인한 시점부터
14일을 따로 측정한다. [기존 PR은 개설 뒤 30일까지 rebase될 수 있으므로](https://docs.github.com/en/code-security/reference/supply-chain-security/dependabot-options-reference#rebase-strategy)
승격 전후 개설 집단과 수동 수정 이력을 나눠 본다. 설정과 보안 알림 상태는 바꾸지 않았다.

## 12월 25일: 첫 2주 관측 종료, 설정 적용 뒤 관측 진행 중

첫 관측 기간(2026-12-07 ~ 2026-12-20 KST)이 끝났다. `rebase-strategy: disabled`는 #3873으로
2026-12-20 11:24:32 UTC에 `prerelease`에 들어갔다. 14일 관측은 2027-01-03 11:24:32 UTC에 끝난다.

| 구간 | 신규 PR | 병합 | attempt | runner 초 | 미계측 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 첫 2주 | 25 | 18 | 33 | 8,507 | 0 |
| 설정 적용 뒤, 2026-12-25 06:00 UTC까지 | 8 | 0 | 9 | 2,108 | 0 |

두 구간은 3시간 35분 28초(2026-12-20 11:24:32 ~ 15:00:00 UTC)가 겹친다. #3874~#3880의 PR 7개가 양쪽에
들어 있다. 두 행을 더하지 않는다. 두 행의 차이를 설정의 효과로 읽지 않는다.

- 첫 2주의 신규 PR은 주당 12.5개다. 제안 예산인 주당 3개를 넘었다.
- 같은 기간의 `Dev PR Checks` 실행 745건 가운데 Dependabot의 attempt는 33건이다. 실행 수의 비율이며
  runner 시간의 비율이 아니다.
- 설정 적용 뒤에는 PR 8개에 attempt가 9개다. 기간이 끝나지 않아 절감 효과를 판정하지 않는다.
- 보안 알림의 해소 경로는 확인했다. 알림 1~5번(rustls, cookie)은 2026-12-09 승격에서, 6~9번(vite)은
  2026-12-20 승격에서 `fixed`로 바뀌었다.
- 열린 알림 25개는 모두 `desktop/packaging/package-lock.json`의 `tar`, `minimatch`, `semver`다. 이 폴더는
  Dependabot 버전 갱신 대상이 아니다.

**중간 판정: ADJUST 후보.** 관측이 끝나면 아래 명령을 다시 실행한다. 그때도 주당 3개를 넘으면 주기를
월간으로 바꾸거나 `open-pull-requests-limit`을 1로 줄인다.

```sh
node scripts/ci-quality-dependabot-report.mjs RefinedStone/akra-desktop 2026-12-20T11:24:32Z 2027-01-03T11:24:32Z
```
