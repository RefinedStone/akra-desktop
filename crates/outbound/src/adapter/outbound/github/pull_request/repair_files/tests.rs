use super::*;
use crate::adapter::outbound::github::pr_validation::{
    GithubPrValidationAdapter, GithubValidationApi, GithubValidationApiResponse,
};
use crate::adapter::outbound::github::pull_request::GithubMergeApi;
use crate::adapter::outbound::github::review_poller::ValidationHttpExchange;
use crate::application::port::outbound::github_pull_request_port::GithubPullRequestPort;
use crate::domain::github_review::GithubCommitSha;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const REPO: &str = "/repos/acme/widgets";
const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";

#[derive(Default)]
struct Fake {
    responses: Mutex<BTreeMap<String, VecDeque<Value>>>,
    gets: Mutex<Vec<String>>,
}

impl Fake {
    fn answer(&self, path: impl Into<String>, body: Value) {
        self.responses
            .lock()
            .unwrap()
            .insert(path.into(), VecDeque::from([body]));
    }

    fn change(&self, path: &str, change: impl FnOnce(&mut Value)) {
        let mut responses = self.responses.lock().unwrap();
        change(responses.get_mut(path).unwrap().front_mut().unwrap());
    }

    fn adapter(self: &Arc<Self>) -> GithubPullRequestAdapter {
        GithubPullRequestAdapter {
            reads: GithubPrValidationAdapter { api: self.clone() },
            writer: self.clone(),
        }
    }
}

impl GithubValidationApi for Fake {
    fn get(&self, endpoint: &str) -> Reading<GithubValidationApiResponse> {
        self.gets.lock().unwrap().push(endpoint.into());
        let mut responses = self.responses.lock().unwrap();
        let queue = responses.get_mut(endpoint).ok_or_else(refused)?;
        let body = if queue.len() > 1 {
            queue.pop_front()
        } else {
            queue.front().cloned()
        }
        .ok_or_else(refused)?;
        Ok(GithubValidationApiResponse {
            body: body.to_string(),
            metadata: Default::default(),
        })
    }

    fn post(&self, _: &str, _: &str) -> Reading<GithubValidationApiResponse> {
        panic!("repair proof cannot POST")
    }
}
impl GithubMergeApi for Fake {
    fn ensure_write_identity(&self) -> anyhow::Result<()> {
        panic!("no write authentication")
    }
    fn send_merge(&self, _: &str, _: &str) -> Reading<ValidationHttpExchange> {
        panic!("no merge")
    }
}

fn blob(path: &str, mode: &str, bytes: &[u8]) -> Entry {
    Entry {
        path: path.into(),
        mode: mode.into(),
        kind: "blob".into(),
        sha: object_id("blob", bytes).unwrap(),
        size: Some(bytes.len()),
    }
}

fn directory(name: &str, sha: &str) -> Entry {
    Entry {
        path: name.into(),
        mode: "040000".into(),
        kind: "tree".into(),
        sha: sha.into(),
        size: None,
    }
}

fn tree_object(fake: &Fake, entries: &[Entry]) -> String {
    let sha = tree_id(entries).unwrap();
    let rows: Vec<_> = entries.iter().map(|entry| json!({
        "path": entry.path, "mode": entry.mode, "type": entry.kind, "sha": entry.sha, "size": entry.size,
    })).collect();
    fake.answer(
        format!("{REPO}/git/trees/{sha}"),
        json!({"sha":sha, "truncated":false, "tree":rows}),
    );
    sha
}

fn answer_blob(fake: &Fake, entry: &Entry, bytes: &[u8]) {
    let encoded = STANDARD.encode(bytes);
    // Represent the line-wrapped encoding actually returned by GitHub.
    let content = encoded
        .as_bytes()
        .chunks(60)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    fake.answer(format!("{REPO}/git/blobs/{}", entry.sha), json!({
        "sha":entry.sha, "size":bytes.len(), "encoding":"base64", "content":format!("{content}\n"),
    }));
}

struct Fixture {
    api: Arc<Fake>,
    request: GithubRepairFileRequest,
    base_root: String,
    head_root: String,
    base_child: String,
    head_child: String,
    base_blob: String,
    head_blob: String,
}

fn fixture_with(
    before: &[u8],
    after: &[u8],
    before_mode: &str,
    after_mode: &str,
    other_before: &[u8],
    other_after: &[u8],
) -> Fixture {
    let api = Arc::new(Fake::default());
    let base = blob("settings.json", before_mode, before);
    let head = blob("settings.json", after_mode, after);
    answer_blob(&api, &base, before);
    answer_blob(&api, &head, after);
    let base_child = tree_object(
        &api,
        &[base.clone(), blob("other.json", REGULAR, other_before)],
    );
    let head_child = tree_object(
        &api,
        &[head.clone(), blob("other.json", REGULAR, other_after)],
    );
    // Prefix ordering: config.txt sorts before the directory config/.
    let same = blob("config.txt", REGULAR, b"unchanged\n");
    let base_root = tree_object(&api, &[directory("config", &base_child), same.clone()]);
    let head_root = tree_object(&api, &[same, directory("config", &head_child)]);
    api.answer(
        format!("{REPO}/git/commits/{BASE}"),
        json!({"sha":BASE, "tree":{"sha":base_root}}),
    );
    api.answer(
        format!("{REPO}/git/commits/{HEAD}"),
        json!({"sha":HEAD, "tree":{"sha":head_root}}),
    );
    api.answer(REPO, json!({"node_id":"R_1", "full_name":"Acme/Widgets"}));
    Fixture {
        api,
        request: GithubRepairFileRequest {
            repository: "acme/widgets".into(),
            repository_id: "R_1".into(),
            base: GithubCommitSha::new(BASE),
            head: GithubCommitSha::new(HEAD),
            path: "config/settings.json".into(),
        },
        base_root,
        head_root,
        base_child,
        head_child,
        base_blob: base.sha,
        head_blob: head.sha,
    }
}

fn fixture() -> Fixture {
    fixture_with(
        b"{\"flag\":false}\r\n",
        b"{\"flag\":true}",
        REGULAR,
        REGULAR,
        b"before",
        b"before",
    )
}

impl Fixture {
    fn read(&self) -> Reading<GithubRepairFileAttestation> {
        self.api.adapter().attest_repair_files(&self.request)
    }
    fn rejected(&self) {
        assert!(self.read().is_err(), "unverified repair was accepted");
    }
}

#[test]
fn immutable_complete_tree_and_blob_bytes_are_attested_get_only() {
    let f = fixture();
    let result = f.read().unwrap();
    assert_eq!(result.request, f.request);
    assert_eq!(result.mode, REGULAR);
    assert_eq!(result.base_blob, f.base_blob);
    assert_eq!(result.head_blob, f.head_blob);
    // Do not normalize CRLF, a missing final newline, or any other bytes.
    // The guard integrating this provider will reject an unrelated EOF edit.
    assert_eq!(result.base_text.as_bytes(), b"{\"flag\":false}\r\n");
    assert_eq!(result.head_text.as_bytes(), b"{\"flag\":true}");
    assert_eq!(
        f.api.gets.lock().unwrap().as_slice(),
        [
            REPO.to_owned(),
            format!("{REPO}/git/commits/{BASE}"),
            format!("{REPO}/git/commits/{HEAD}"),
            format!("{REPO}/git/trees/{}", f.base_root),
            format!("{REPO}/git/trees/{}", f.head_root),
            format!("{REPO}/git/trees/{}", f.base_child),
            format!("{REPO}/git/trees/{}", f.head_child),
            format!("{REPO}/git/blobs/{}", f.base_blob),
            format!("{REPO}/git/blobs/{}", f.head_blob),
            REPO.to_owned(),
        ]
    );
    // Known independently computed Git blob object hash.
    assert_eq!(
        object_id("blob", b"test\n").unwrap(),
        "9daeafb9864cf43055ae93beb0afd6c7d144bfa4"
    );
}

#[test]
fn requests_with_unapproved_path_or_mutable_identity_make_no_gets() {
    for path in [
        "../settings.json",
        ".git/settings.json",
        "a/../settings.json",
        "/settings.json",
        "a\\settings.json",
        "settings.txt",
        "a//b.json",
    ] {
        let mut f = fixture();
        f.request.path = path.into();
        f.rejected();
        assert!(f.api.gets.lock().unwrap().is_empty());
    }
    for name in ["acme/widgets/pulls", "../widgets", "acme/w?x"] {
        let mut f = fixture();
        f.request.repository = name.into();
        f.rejected();
        assert!(f.api.gets.lock().unwrap().is_empty());
    }
    let mut f = fixture();
    f.request.head = GithubCommitSha::new("origin/dev");
    f.rejected();
    assert!(f.api.gets.lock().unwrap().is_empty());
}

#[test]
fn repository_node_id_and_name_are_checked_before_and_after() {
    for identity in [
        json!({"node_id":"R_other","full_name":"acme/widgets"}),
        json!({"node_id":"R_1","full_name":"acme/other"}),
    ] {
        let f = fixture();
        f.api.answer(REPO, identity.clone());
        f.rejected();
        assert_eq!(f.api.gets.lock().unwrap().len(), 1);
        let f = fixture();
        f.api.responses.lock().unwrap().insert(
            REPO.into(),
            VecDeque::from([
                json!({"node_id":"R_1","full_name":"acme/widgets"}),
                identity,
            ]),
        );
        f.rejected();
        assert_eq!(f.api.gets.lock().unwrap().len(), 10);
    }
}

#[test]
fn rejects_wrong_commit_or_truncated_incomplete_tree_even_with_claimed_sha() {
    let f = fixture();
    f.api.change(&format!("{REPO}/git/commits/{HEAD}"), |v| {
        v["sha"] = json!(BASE)
    });
    f.rejected();
    let f = fixture();
    f.api
        .change(&format!("{REPO}/git/trees/{}", f.head_root), |v| {
            v["sha"] = json!(f.base_root)
        });
    f.rejected();
    let f = fixture();
    f.api
        .change(&format!("{REPO}/git/trees/{}", f.base_root), |v| {
            v["truncated"] = json!(true)
        });
    f.rejected();
    let f = fixture();
    f.api
        .change(&format!("{REPO}/git/trees/{}", f.head_child), |v| {
            v["tree"].as_array_mut().unwrap().pop();
        });
    f.rejected(); // canonical hash catches hidden sibling even when not truncated
    let f = fixture();
    f.api
        .change(&format!("{REPO}/git/trees/{}", f.head_child), |v| {
            let entries = v["tree"].as_array_mut().unwrap();
            entries.push(entries[0].clone());
        });
    f.rejected();
}

#[test]
fn refuses_duplicate_tree_entries_even_when_the_hash_matches_the_bad_listing() {
    let f = fixture();
    let duplicate = blob("settings.json", REGULAR, b"{\"flag\":true}");
    let child = tree_object(&f.api, &[duplicate.clone(), duplicate]);
    let root = tree_object(
        &f.api,
        &[
            directory("config", &child),
            blob("config.txt", REGULAR, b"unchanged\n"),
        ],
    );
    f.api.answer(
        format!("{REPO}/git/commits/{HEAD}"),
        json!({"sha":HEAD, "tree":{"sha":root}}),
    );
    f.rejected();
}

#[test]
fn refuses_executable_symlink_or_other_change_even_with_valid_git_hashes() {
    for (before_mode, after_mode) in [
        (REGULAR, "100755"),
        ("100755", "100755"),
        (REGULAR, "120000"),
    ] {
        let f = fixture_with(b"false", b"true", before_mode, after_mode, b"same", b"same");
        f.rejected();
    }
    let f = fixture_with(
        b"false",
        b"true",
        REGULAR,
        REGULAR,
        b"base other",
        b"head other",
    );
    f.rejected();
    // A symlink in place of a directory must never be traversed.
    let f = fixture();
    let root = tree_object(
        &f.api,
        &[
            blob("config", "120000", b"elsewhere"),
            blob("config.txt", REGULAR, b"unchanged\n"),
        ],
    );
    f.api.answer(
        format!("{REPO}/git/commits/{HEAD}"),
        json!({"sha":HEAD,"tree":{"sha":root}}),
    );
    f.rejected();
}

#[test]
fn rejects_blob_wrong_identity_size_encoding_hash_and_non_utf8() {
    for (key, value) in [
        ("sha", json!("0000000000000000000000000000000000000000")),
        ("size", json!(1)),
        ("encoding", json!("utf-8")),
        ("content", json!("not base64!")),
        ("content", json!(STANDARD.encode(b"{\"flag\":truz}"))), // same size, different bytes
    ] {
        let f = fixture();
        f.api
            .change(&format!("{REPO}/git/blobs/{}", f.head_blob), |v| {
                v[key] = value
            });
        f.rejected();
    }
    for bytes in [
        vec![0xff],
        b"before\0after".to_vec(),
        vec![b'a'; MAX_FILE_BYTES + 1],
    ] {
        let f = fixture_with(b"false", &bytes, REGULAR, REGULAR, b"same", b"same");
        f.rejected();
    }
}

#[test]
fn missing_provider_data_is_not_a_proof() {
    let f = fixture();
    f.api
        .responses
        .lock()
        .unwrap()
        .remove(&format!("{REPO}/git/blobs/{}", f.head_blob));
    f.rejected();
}

#[test]
fn canonical_tree_hash_uses_git_directory_prefix_order() {
    let mut regular = blob("config.txt", REGULAR, b"ignored");
    regular.sha = "1111111111111111111111111111111111111111".into();
    let dir = directory("config", "2222222222222222222222222222222222222222");
    // Independently computed Git raw tree SHA, with bytes:
    // 100644 config.txt NUL <20 bytes> 40000 config NUL <20 bytes>.
    assert_eq!(
        tree_id(&[dir, regular]).unwrap(),
        "26796182d734c62dbab0e0c03a9da9572c9aa315"
    );
}

#[test]
fn root_file_keeps_unchanged_siblings_including_gitlinks() {
    let f = fixture();
    let before = blob("preferences.json", REGULAR, b"{\"flag\":false}\n");
    let after = blob("preferences.json", REGULAR, b"{\"flag\":true}\n");
    let gitlink = Entry {
        path: "vendor".into(),
        mode: "160000".into(),
        kind: "commit".into(),
        sha: "9999999999999999999999999999999999999999".into(),
        size: None,
    };
    answer_blob(&f.api, &before, b"{\"flag\":false}\n");
    answer_blob(&f.api, &after, b"{\"flag\":true}\n");
    let base_root = tree_object(&f.api, &[before, gitlink.clone()]);
    let head_root = tree_object(&f.api, &[after, gitlink]);
    f.api.answer(
        format!("{REPO}/git/commits/{BASE}"),
        json!({"sha":BASE,"tree":{"sha":base_root}}),
    );
    f.api.answer(
        format!("{REPO}/git/commits/{HEAD}"),
        json!({"sha":HEAD,"tree":{"sha":head_root}}),
    );
    let mut request = f.request.clone();
    request.path = "preferences.json".into();
    let attestation = f.api.adapter().attest_repair_files(&request).unwrap();
    assert!(attestation.base_text.ends_with('\n') && attestation.head_text.ends_with('\n'));
    assert_eq!(f.api.gets.lock().unwrap().len(), 8);
}

#[test]
fn both_detected_collision_results_are_refused_instead_of_accepting_a_digest() {
    use sha1_checked::digest::Output;
    // This is an injected library result, not a collision payload. Exercise
    // both actual error variants, including the altered mitigated digest.
    let bytes = Output::<Sha1>::default();
    assert!(checked_oid(CollisionResult::Collision(bytes.clone())).is_err());
    assert!(checked_oid(CollisionResult::Mitigated(bytes)).is_err());
    let benign = Sha1::try_digest(b"hello world");
    assert!(!benign.has_collision());
    assert_eq!(
        checked_oid(benign).unwrap(),
        "2aae6c35c94fcfb415dbe95f408b9ce91ee846ed"
    );
}

#[test]
fn path_depth_limit_rejects_before_any_get() {
    let valid = format!("{}settings.json", "a/".repeat(11));
    assert!(valid_path(&valid));
    let mut f = fixture();
    f.request.path = format!("{}settings.json", "a/".repeat(12));
    assert!(!valid_path(&f.request.path));
    f.rejected();
    assert!(f.api.gets.lock().unwrap().is_empty());
}

#[test]
fn tree_entry_count_and_raw_bytes_are_bounded_exactly() {
    let short = (0..MAX_TREE_ENTRIES)
        .map(|i| blob(&format!("entry-{i}"), REGULAR, b"x"))
        .collect::<Vec<_>>();
    assert!(tree_id(&short).is_ok());
    let mut extra = short;
    extra.push(blob("overflow", REGULAR, b"x"));
    assert!(tree_id(&extra).is_err());

    // Ordinary file record: six mode bytes, one space, path, NUL, 20-byte OID.
    let overhead = 28;
    let width = 1024;
    let count = MAX_TREE_BYTES / (width + overhead);
    let remaining = MAX_TREE_BYTES % (width + overhead);
    let mut raw = Vec::with_capacity(count + 1);
    let sample = blob("placeholder", REGULAR, b"x");
    for i in 0..count {
        let mut entry = sample.clone();
        entry.path = format!("entry-{i:04}");
        entry.path.push_str(&"x".repeat(width - entry.path.len()));
        raw.push(entry);
    }
    assert!(remaining > overhead);
    let mut last = sample;
    last.path = "z".repeat(remaining - overhead);
    raw.push(last);
    assert!(tree_id(&raw).is_ok());
    raw.last_mut().unwrap().path.push('z');
    assert!(tree_id(&raw).is_err());
}

#[test]
fn maximum_blob_preserves_bytes_and_noncanonical_padding_is_refused() {
    let before = vec![b'a'; MAX_FILE_BYTES];
    let mut after = before.clone();
    after[MAX_FILE_BYTES - 1] = b'b';
    let f = fixture_with(&before, &after, REGULAR, REGULAR, b"same", b"same");
    let proof = f.read().unwrap();
    assert_eq!(proof.base_text.as_bytes(), before.as_slice());
    assert_eq!(proof.head_text.as_bytes(), after.as_slice());
    let f = fixture();
    f.api
        .change(&format!("{REPO}/git/blobs/{}", f.head_blob), |v| {
            let mut encoded = v["content"].as_str().unwrap().trim_end().to_owned();
            assert!(encoded.ends_with('='));
            encoded.pop();
            v["content"] = json!(encoded);
        });
    f.rejected();
    let f = fixture();
    f.api
        .change(&format!("{REPO}/git/blobs/{}", f.head_blob), |v| {
            v["content"] = json!("A".repeat(MAX_BASE64_BYTES + 1));
        });
    f.rejected();
}

#[test]
fn unsupported_provider_cannot_attest_a_repair() {
    use crate::application::port::outbound::github_pull_request_port::{
        GithubPullRequestListing, GithubPullRequestMergeOutcome, GithubPullRequestMergeRequest,
        GithubPullRequestObservation,
    };
    use crate::domain::github_review::GithubPullRequestTarget;
    struct Unsupported;
    impl GithubPullRequestPort for Unsupported {
        fn find_opened_since(
            &self,
            _: &str,
            _: chrono::DateTime<chrono::Utc>,
        ) -> Reading<GithubPullRequestListing> {
            panic!("unexpected read")
        }
        fn read(&self, _: &GithubPullRequestTarget) -> Reading<GithubPullRequestObservation> {
            panic!("unexpected read")
        }
        fn merge(
            &self,
            _: &GithubPullRequestMergeRequest,
        ) -> Reading<GithubPullRequestMergeOutcome> {
            panic!("unexpected write")
        }
    }
    assert!(Unsupported.attest_repair_files(&fixture().request).is_err());
}
