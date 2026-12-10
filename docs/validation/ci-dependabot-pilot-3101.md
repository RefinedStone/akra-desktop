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
