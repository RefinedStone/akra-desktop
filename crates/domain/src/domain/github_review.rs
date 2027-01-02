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

/// PR 하나를 가리킨다. 브랜치 이름은 바뀔 수 있으므로 저장소와 번호로만 비교한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubPullRequestTarget {
    // `owner/name` 형태의 repository full name이다.
    pub repository: String,
    pub number: u64,
}

impl GithubPullRequestTarget {
    pub fn new(repository: impl Into<String>, number: u64) -> Self {
        Self {
            repository: repository.into(),
            number,
        }
    }
}
