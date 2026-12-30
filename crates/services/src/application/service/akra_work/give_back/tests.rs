use super::*;

const MERGED: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// 봇이 적은 주소를 조각의 출처로 옮긴다. 옮길 수 없는 것은 적지 않는다.
#[test]
fn only_addresses_that_can_be_opened_again_become_sources() {
    use SourceKind::{Commit, Document, File, PullRequest};
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let page = "0123456789abcdef0123456789abcdef";
    let some = |kind, address: &str| Some((kind, address.to_owned()));
    for (source, expected) in [
        (
            "src/a.rs:3-9",
            some(File, &format!("{MERGED}:src/a.rs:3-9")),
        ),
        (
            "https://github.com/Acme/Widgets/pull/12/files",
            some(PullRequest, "acme/widgets#12"),
        ),
        (
            &format!("https://github.com/acme/widgets/commit/{sha}"),
            some(Commit, sha),
        ),
        (
            "https://github.com/acme/widgets/issues/7",
            some(Document, "github:acme/widgets#7"),
        ),
        (
            &format!("https://www.notion.so/Plan-{page}"),
            some(Document, &format!("notion:{page}")),
        ),
        ("https://github.com/acme/widgets/commit/0123456", None),
        ("https://example.invalid/guide", None),
        ("http://example.invalid:80", None),
        ("ftp://example.invalid:21", None),
    ] {
        assert_eq!(source_of(source, MERGED), expected, "{source}");
    }
    // 합친 커밋을 모르면 줄이 어느 때의 것인지 모른다.
    assert_eq!(source_of("src/a.rs:3", ""), None);
}
