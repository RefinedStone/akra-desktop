use std::path::Path;

/// Opaque GitHub identifier shared by normalized read contracts.
///
/// GitHub identifiers are not assumed to fit a Rust integer and are never parsed by
/// application code. Endpoint provenance supplies the namespace when identities are compared.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GithubOpaqueId(String);

impl GithubOpaqueId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Immutable commit identity used to bind validation observations to one PR revision.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GithubCommitSha(String);

impl GithubCommitSha {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/*
 * GitHub review polling은 adapter가 GitHub REST 응답을 그대로 흘려보내지 않고, application/TUI가
 * 필요한 PR 단위 activity model로 줄여서 다룬다. 이 파일의 타입들은 "어떤 PR을 보고 있는가",
 * "이번 poll에서 어떤 event가 새로 보였는가", "footer notice에는 어떤 짧은 문구를 보여 줄 것인가"를
 * adapter와 service 사이에서 공유하는 domain vocabulary다.
 */
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubPullRequestTarget {
    // `owner/name` 형태의 repository full name이다. adapter query와 TUI status label이 같은 값을 쓴다.
    pub repository: String,
    // GitHub PR number다. issue number와 같은 namespace라 display label에서는 `repo#number`로 노출한다.
    pub number: u64,
}

impl GithubPullRequestTarget {
    /*
     * The target constructor is the seam where environment overrides, branch
     * auto-discovery, and tests all become the same domain identity. From this point
     * onward polling code should compare PR activity by repository plus number, not by
     * branch names that can move or be renamed.
     */
    pub fn new(repository: impl Into<String>, number: u64) -> Self {
        Self {
            repository: repository.into(),
            number,
        }
    }

    // polling 상태와 footer copy에서 사람이 식별하기 쉬운 짧은 PR label이다.
    pub fn display_label(&self) -> String {
        format!("{}#{}", self.repository, self.number)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubPullRequestActivitySnapshot {
    // 이 snapshot이 어느 PR에서 왔는지 나타낸다. poll state는 target별로만 비교할 수 있다.
    pub target: GithubPullRequestTarget,
    // PR title/url/branches는 notice copy와 debug surface에서 GitHub를 다시 열지 않고 보여 주기 위한 metadata다.
    pub title: String,
    pub url: String,
    pub head_branch: String,
    pub base_branch: String,
    // review, review comment, issue comment를 하나의 시간순 stream으로 합친 activity list다.
    pub events: Vec<GithubPullRequestActivityEvent>,
}

impl GithubPullRequestActivitySnapshot {
    /*
     * GitHub API는 review, review comment, issue comment를 서로 다른 endpoint로 준다. service가 diff를
     * 계산하기 전에 이 method로 하나의 deterministic order를 만든다. timestamp가 같은 event는 id와 kind로
     * 다시 정렬해 매 poll마다 같은 ordering을 얻는다.
     */
    pub fn sort_events(&mut self) {
        self.events.sort_by(|left, right| {
            left.submitted_at
                .cmp(&right.submitted_at)
                .then_with(|| left.id.cmp(&right.id))
                .then_with(|| left.kind.cmp(&right.kind))
        });
    }

    /*
     * poll state는 "마지막 timestamp까지 봤고, 그 timestamp에 어떤 event ids를 이미 봤는가"만 저장한다.
     * 같은 timestamp에 여러 GitHub event가 뒤늦게 추가될 수 있어 timestamp 하나만 cursor로 쓰지 않고,
     * latest timestamp 안의 identity set을 함께 저장한다.
     */
    pub fn poll_state(&self) -> GithubPullRequestPollState {
        /*
         * The snapshot must already be sorted before this cursor is meaningful. The
         * latest timestamp is taken from the last event, then every event sharing that
         * timestamp is recorded so a later poll can notice additional same-timestamp
         * GitHub activity without replaying already seen events.
         */
        let Some(latest_submitted_at) = self.events.last().map(|event| event.submitted_at.clone())
        else {
            return GithubPullRequestPollState::default();
        };

        let mut seen_events_at_latest_timestamp = self
            .events
            .iter()
            .filter(|event| event.submitted_at == latest_submitted_at)
            .map(GithubPullRequestActivityEvent::identity)
            .collect::<Vec<_>>();
        seen_events_at_latest_timestamp.sort();
        seen_events_at_latest_timestamp.dedup();

        GithubPullRequestPollState {
            latest_submitted_at: Some(latest_submitted_at),
            seen_events_at_latest_timestamp,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GithubPullRequestPollState {
    // 이전 poll에서 관찰한 가장 최신 submitted_at 값이다. 비어 있으면 첫 poll로 간주한다.
    pub latest_submitted_at: Option<String>,
    // 최신 timestamp에 이미 처리한 event identity들이다. 같은 초/동일 timestamp event 중복 알림을 막는다.
    pub seen_events_at_latest_timestamp: Vec<GithubPullRequestActivityIdentity>,
}

impl GithubPullRequestPollState {
    /*
     * Callers use this helper instead of constructing cursors by hand. That keeps the
     * "latest timestamp plus same-timestamp identities" rule attached to the snapshot
     * type and prevents services from accidentally storing only a timestamp cursor.
     */
    pub fn from_snapshot(snapshot: &GithubPullRequestActivitySnapshot) -> Self {
        snapshot.poll_state()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubPullRequestPollResult {
    // 이번 poll에서 adapter가 가져온 전체 activity snapshot이다.
    pub snapshot: GithubPullRequestActivitySnapshot,
    // 이전 poll state와 비교해 TUI에 새로 알려야 하는 event들이다.
    pub changes: Vec<GithubPullRequestActivityEvent>,
    // 다음 background poll에 넘길 cursor다.
    pub next_state: GithubPullRequestPollState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubPullRequestActivityEvent {
    // GitHub event id다. review/review-comment/issue-comment endpoint마다 kind와 함께 identity를 이룬다.
    pub id: u64,
    // 서로 다른 GitHub activity source를 하나의 enum으로 접은 값이다.
    pub kind: GithubPullRequestActivityKind,
    // GitHub submitted/created timestamp 문자열이다. adapter가 정렬 가능한 ISO timestamp로 채워 넣는다.
    pub submitted_at: String,
    // footer notice에 바로 쓸 수 있는 GitHub login이다.
    pub author_login: String,
    // TUI footer summary에 붙일 원문 body다. 너무 길면 `notice_summary`에서 잘린다.
    pub body: String,
    // review event의 state(APPROVED, CHANGES_REQUESTED 등)다. comment 계열 event에서는 없을 수 있다.
    pub state: Option<String>,
    // 사용자가 상세 내용을 열 때 사용할 GitHub URL이다.
    pub url: String,
    // review comment가 달린 파일 경로다. review/issue comment에는 없을 수 있다.
    pub path: Option<String>,
}

impl GithubPullRequestActivityEvent {
    /*
     * Poll identity intentionally ignores mutable display fields such as body, URL, or
     * author copy. GitHub review activity is considered "seen" by endpoint kind and id;
     * edits to the text can still appear in the full snapshot without being announced
     * as a new activity event.
     */
    pub fn identity(&self) -> GithubPullRequestActivityIdentity {
        GithubPullRequestActivityIdentity {
            kind: self.kind,
            event_id: self.id,
        }
    }

    /*
     * notice label은 footer나 status panel에서 event를 한 줄로 구분하기 위한 제목이다. review comment는
     * 파일명이 있으면 파일 단위 action처럼 보이게 하고, review event는 state를 사람이 읽는 문구로 바꾼다.
     */
    pub fn notice_label(&self) -> String {
        match self.kind {
            GithubPullRequestActivityKind::Review => self.review_notice_label(),
            GithubPullRequestActivityKind::ReviewComment => {
                match self.path.as_deref().and_then(review_comment_file_label) {
                    Some(file_label) => format!("comment on {file_label} by {}", self.author_login),
                    None => format!("review comment by {}", self.author_login),
                }
            }
            GithubPullRequestActivityKind::IssueComment => {
                format!("comment by {}", self.author_login)
            }
        }
    }

    /*
     * Review states are external vocabulary. Known states become short product copy,
     * while unknown states are normalized instead of hidden so operators can see schema
     * drift in the notice surface without breaking rendering.
     */
    fn review_notice_label(&self) -> String {
        match self
            .state
            .as_deref()
            .map(str::trim)
            .filter(|state| !state.is_empty())
        {
            Some("APPROVED") => format!("approved review by {}", self.author_login),
            Some("CHANGES_REQUESTED") => {
                format!("changes requested by {}", self.author_login)
            }
            Some("COMMENTED") => format!("review by {}", self.author_login),
            Some("DISMISSED") => format!("dismissed review by {}", self.author_login),
            Some("PENDING") => format!("pending review by {}", self.author_login),
            Some(state) => format!(
                "review ({}) by {}",
                normalize_review_state(state),
                self.author_login
            ),
            None => format!("review by {}", self.author_login),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GithubPullRequestActivityKind {
    Review,
    ReviewComment,
    IssueComment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GithubPullRequestActivityIdentity {
    /*
     * GitHub ids are unique inside an endpoint family, not a guarantee across every PR
     * timeline endpoint. Including kind keeps a review submission and an inline review
     * comment with the same numeric id from collapsing into one cursor entry.
     */
    pub kind: GithubPullRequestActivityKind,
    pub event_id: u64,
}

/*
 * Review comment paths can be deep repository paths, but footer notices are scanned
 * quickly. Prefer the file name when available and fall back to the original trimmed
 * path so unusual path strings still produce useful copy.
 */
fn review_comment_file_label(path: &str) -> Option<&str> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }

    Path::new(trimmed)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .or(Some(trimmed))
}

/*
 * Unknown review states should be visible but readable. Lowercasing and replacing
 * underscores keeps future GitHub state values from leaking screaming-snake API
 * vocabulary into TUI copy.
 */
fn normalize_review_state(state: &str) -> String {
    state.trim().to_ascii_lowercase().replace('_', " ")
}

#[cfg(test)]
mod tests {
    use super::{
        GithubPullRequestActivityEvent, GithubPullRequestActivityKind,
        GithubPullRequestActivitySnapshot, GithubPullRequestTarget,
    };

    fn event(
        kind: GithubPullRequestActivityKind,
        author_login: &str,
        state: Option<&str>,
        path: Option<&str>,
    ) -> GithubPullRequestActivityEvent {
        GithubPullRequestActivityEvent {
            id: 42,
            kind,
            submitted_at: "2026-04-08T09:00:00Z".to_string(),
            author_login: author_login.to_string(),
            body: String::new(),
            state: state.map(|value| value.to_string()),
            url: "https://example.invalid/pr/42".to_string(),
            path: path.map(|value| value.to_string()),
        }
    }

    #[test]
    fn review_notice_uses_review_state_and_author() {
        let event = event(
            GithubPullRequestActivityKind::Review,
            "reviewer",
            Some("APPROVED"),
            None,
        );

        assert_eq!(event.notice_label(), "approved review by reviewer");
    }

    #[test]
    fn pull_request_target_display_label_keeps_repository_and_number() {
        let target = GithubPullRequestTarget::new("RefinedStone/codex-exec-loop", 1781);

        assert_eq!(target.display_label(), "RefinedStone/codex-exec-loop#1781");
    }

    #[test]
    fn activity_snapshot_sort_orders_timestamp_id_and_kind_ties() {
        let mut review = event(
            GithubPullRequestActivityKind::Review,
            "reviewer",
            Some("APPROVED"),
            None,
        );
        review.id = 7;
        review.submitted_at = "2026-04-08T09:00:01Z".to_string();
        let mut issue_comment = event(
            GithubPullRequestActivityKind::IssueComment,
            "reviewer",
            None,
            None,
        );
        issue_comment.id = 7;
        issue_comment.submitted_at = "2026-04-08T09:00:01Z".to_string();
        let mut older_review_comment = event(
            GithubPullRequestActivityKind::ReviewComment,
            "reviewer",
            None,
            Some("src/lib.rs"),
        );
        older_review_comment.id = 99;
        older_review_comment.submitted_at = "2026-04-08T09:00:00Z".to_string();
        let mut snapshot = GithubPullRequestActivitySnapshot {
            target: GithubPullRequestTarget::new("owner/repo", 42),
            title: "Review queue".to_string(),
            url: "https://example.invalid/pr/42".to_string(),
            head_branch: "feature".to_string(),
            base_branch: "prerelease".to_string(),
            events: vec![issue_comment, review, older_review_comment],
        };

        snapshot.sort_events();

        assert_eq!(
            snapshot
                .events
                .iter()
                .map(|event| event.kind)
                .collect::<Vec<_>>(),
            vec![
                GithubPullRequestActivityKind::ReviewComment,
                GithubPullRequestActivityKind::Review,
                GithubPullRequestActivityKind::IssueComment,
            ]
        );
    }

    #[test]
    fn review_comment_notice_uses_file_name_when_available() {
        let event = event(
            GithubPullRequestActivityKind::ReviewComment,
            "reviewer",
            None,
            Some("src/adapter/inbound/tui/app/shell_presentation.rs"),
        );

        assert_eq!(
            event.notice_label(),
            "comment on shell_presentation.rs by reviewer"
        );
    }

    #[test]
    fn notice_labels_cover_comment_fallbacks_and_review_state_vocabulary() {
        assert_eq!(
            event(
                GithubPullRequestActivityKind::ReviewComment,
                "reviewer",
                None,
                None,
            )
            .notice_label(),
            "review comment by reviewer"
        );
        assert_eq!(
            event(
                GithubPullRequestActivityKind::ReviewComment,
                "reviewer",
                None,
                Some("   "),
            )
            .notice_label(),
            "review comment by reviewer"
        );
        assert_eq!(
            event(
                GithubPullRequestActivityKind::IssueComment,
                "operator",
                None,
                None,
            )
            .notice_label(),
            "comment by operator"
        );

        for (state, expected) in [
            ("CHANGES_REQUESTED", "changes requested by reviewer"),
            ("DISMISSED", "dismissed review by reviewer"),
            ("PENDING", "pending review by reviewer"),
        ] {
            assert_eq!(
                event(
                    GithubPullRequestActivityKind::Review,
                    "reviewer",
                    Some(state),
                    None,
                )
                .notice_label(),
                expected
            );
        }
        assert_eq!(
            event(
                GithubPullRequestActivityKind::Review,
                "reviewer",
                None,
                None
            )
            .notice_label(),
            "review by reviewer"
        );
    }

    #[test]
    fn review_notice_normalizes_unknown_states() {
        let event = event(
            GithubPullRequestActivityKind::Review,
            "reviewer",
            Some("READY_FOR_REVIEW"),
            None,
        );

        assert_eq!(
            event.notice_label(),
            "review (ready for review) by reviewer"
        );
    }
}
