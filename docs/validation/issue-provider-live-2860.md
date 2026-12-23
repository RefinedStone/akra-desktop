# 이슈 공급자 실계정 접근 확인 (#2860)

2026-12-10 KST, Windows 11 Pro x64 빌드 26300. Akra의 비교 기준은 `dev@fa1cf913112500a0317c98f55cd731601cfb857d`다. 이번 실행은 연결된 공급자와 GitHub CLI의 읽기 경계만 확인했다. 모델 턴과 공급자 쓰기는 각각 0회였다. 계정 식별자, 자격 증명, 프로젝트·페이지 제목과 본문은 이 기록에서 제외했다.

| 공급자 | 읽은 대상과 방법 | 관찰 결과 | 남은 제품 검증 |
| --- | --- | --- | --- |
| Jira Cloud | Atlassian Rovo의 `getAccessibleAtlassianResources` 뒤 각 연결에 `getVisibleJiraProjects`를 `browse`로 요청 | 연결 리소스 2개가 같은 프로젝트 11개를 반환했다. 페이지 끝을 확인했다. 쓰기 시험에 지정된 샌드박스는 확인되지 않았다. | Akra의 계정 연결과 프로젝트 binding, 발견, 재동기화, 같은 댓글의 생성·갱신, ADF 정규화와 선택적 전이 |
| Linear | 현재 세션의 플러그인 목록에서 Linear 연결 상태 확인 | Linear 플러그인을 찾았고 현재 설치 상태는 미설치였다. 실계정 팀과 쓰기 샌드박스는 미확인이다. | Akra에서 연결 사용자와 팀 확인, 페이지 읽기, 발견·재동기화, Markdown으로 생성·갱신한 댓글의 본문 hash 대조 |
| Notion | 연결된 Notion에서 `Akra Desktop` 검색 뒤 결과 한 건의 페이지 읽기 | 검색 API가 결과 2건을 반환했고 페이지 본문·메타데이터 읽기가 성공했다. | Akra Desktop 패널의 로그인, 자격 증명 위치, 목록·상세·변경 감지 |
| GitHub Projects | `gh project list --owner RefinedStone --limit 1 --format json` | CLI가 `read:project` 범위 누락을 반환했다. | 프로젝트 목록, 보드 및 필드 형식의 실제 응답을 Akra 패널과 fixture에서 대조 |

Jira와 Notion의 결과는 연결된 앱의 읽기 증거다. Akra 어댑터의 실계정 통합 검증은 위 표에 남아 있다. 실제 어댑터가 받은 응답의 필드·정규화·페이지 경계를 확보한 뒤 해당 fixture에 차이를 반영한다.

## 2026-12-11 Jira Cloud 검색과 ADF 읽기

Atlassian Rovo에서 접근 가능한 Jira Cloud 연결 한 개를 사용했다. Akra의 비교
기준은 `dev@aebc7254b65cbfd72b39b84cfbbd04ba6da5f139`다.

- JQL 검색 첫 페이지는 이슈 2개와 문자열 `nextPageToken`을 반환했다. 같은 검색에
  토큰을 다시 보내 다른 이슈 2개를 읽었다. 첫 페이지의 두 이슈로 범위를 좁힌 검색은
  두 이슈를 반환하고 `isLast: true`로 끝났다. 다음 페이지에 사용할 토큰은 없었다.
  [Jira Cloud JQL 검색](https://developer.atlassian.com/cloud/jira/platform/rest/v3/api-group-issue-search/)
- 이슈 상세 4개의 본문은 ADF `doc` 버전 1이었다. 두 본문에서 이미지 블록
  `mediaSingle`과 그 안의 파일 `media`를 확인했다. 한 이슈는 댓글 3개를 반환했다.
  첫 댓글의 본문도 ADF `doc` 버전 1이었다. 검색 응답의 상태 ID는 문자열이었고
  상세의 수정 시각에서 `+0900` 형식을 확인했다.
  [Jira Cloud REST API의 ADF 필드](https://developer.atlassian.com/cloud/jira/platform/rest/v3/)
- [기존 페이지 시험](../../crates/outbound/src/adapter/outbound/jira/issue_source/tests/pagination.rs)은
  다음 토큰 전달과 마지막 페이지 처리를 포함한다.
  [관찰 시험](../../crates/outbound/src/adapter/outbound/jira/issue_source/tests/observations.rs)은 합성
  `+0900` 값의 원문 보존과 이미지 블록의 `UnsupportedAdf` 표시를 확인한다.

이 증거는 Rovo의 읽기 결과다. 공급자 쓰기와 모델 턴은 각각 0회였다. Akra 경유
실계정 발견·재동기화, 샌드박스에서 같은 댓글의 생성·갱신, Linear와 GitHub Projects의
실제 응답 대조는 남아 있다. 시험 기록에는 응답의 필드 형태만 사용했다.

관련 계약은 [Jira Cloud](../reference/issue-jira-cloud.md), [Linear](../reference/issue-linear.md), [GitHub Projects](../plan/17-akra-desktop/roadmap/R11-github-projects.md)에 있다.
