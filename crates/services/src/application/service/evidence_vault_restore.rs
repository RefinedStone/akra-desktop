/*
 * Evidence Vault 의 복원 서비스이다 (#2425). 복원 직전에 최신 게시본을 읽고, 저장한 연결과 같을 때만 평문을 준다.
 *
 * 연결은 세 값이다:
 * - `CurrentVersion` 레코드: 이 이슈(프로젝트, 서버, 저장소, 이슈)에서 지금 복원에 쓰는 판의 이름이다.
 * - `ConfirmedVersion(판)` 레코드: 필드마다 하나이다. 가림 구간의 묶음(표식, 바이트 위치, 평문)이다.
 * - 판의 이름: 게시본 해시와 저장 transaction의 불변 generation을 함께 식별한다.
 *
 * 최신 게시본의 해시가 `CurrentVersion` 과 다르거나, 표식이 저장한 위치에 없거나, 최신 조회가 실패하면 복원을
 * 보류한다 (`VaultRestoreHold`). 보류는 평문을 주지 않는다. 이 서비스는 게시본을 저장하지 않는다. 이전 조회의
 * 답을 근거로 쓰지 않는다.
 *
 * 재연결은 같은 이슈에서만 한다. 사용자가 검토한 게시본의 해시와 승인한 연결을 새 판에 저장하고, 마지막에
 * `CurrentVersion` 을 바꾼다. 그 저장 전에 멈추면 이전 연결이 남는다.
 *
 * 이 파일의 타입은 `Serialize` 를 구현하지 않는다. Kernel 이벤트와 Gateway 응답에 넣지 않는다.
 */
use std::fmt;
use std::sync::Arc;

use anyhow::Result;
use sha2::{Digest, Sha256};

use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultRestorePort, EvidenceVaultStorePort, VaultBindingCommitPolicy,
    VaultBindingCommitRequest, VaultBindingCommitResult, VaultBindingFields, VaultBindingSnapshot,
    VaultBindingState, VaultBindingToken, VaultBindingTransaction, VaultPlaintext,
    VaultRecordField, VaultRecordKey, VaultRecordLoadRequest, VaultRecordScope,
    VaultRestoreRequest, VaultRestoreResponse, VaultStoreError,
};
use crate::application::port::outbound::issue_snapshot_port::{
    IssueRawFields, IssueSnapshotPort, IssueSnapshotReadRequest,
};
use crate::application::service::evidence_vault_unlock::{
    EvidenceVaultUnlockService, VaultSharedCopyReason, VaultUnlockGrant,
};
use crate::application::service::issue_masking::{IssueMaskedSpan, IssueTextField};
use crate::application::service::issue_publish_journal::IssueRestorableField;
use crate::domain::issue_publish_intent::{
    IssuePublishVaultField, confirmed_version_matches_hash, confirmed_version_name,
};
use crate::domain::issue_work::{IssueFieldHash, IssueProvider, IssueReference};

const SPAN_BUNDLE_HEADER: &str = "akra.vault.spans.v1";
/// 검토 화면에 보이는 표식 앞뒤 글의 최대 바이트 수이다.
const REVIEW_CONTEXT_BYTES: usize = 80;
const FIELDS: [VaultRecordField; 2] = [VaultRecordField::Title, VaultRecordField::Body];

/// 가림 구간 하나의 연결이다: 게시본의 필드, 표식, 표식이 시작하는 바이트 위치, 가린 평문.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultRestorableSpan {
    pub field: VaultRecordField,
    pub marker: String,
    pub position: usize,
    pub plaintext: VaultPlaintext,
}

/// 복원을 보류한 이유이다. 어떤 값도 평문이나 게시본의 글을 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultRestoreHold {
    /// 잠금 해제 권한이 없거나 끝났다.
    Locked(VaultSharedCopyReason),
    /// 최신 게시본을 읽지 못했다. 이전에 읽은 글로 복원하지 않는다.
    LatestReadFailed,
    /// 이 프로젝트, 서버, 저장소, 이슈에 묶인 연결이 없다. 다른 이슈로 복사한 글이 이 상태이다.
    NotBound,
    /// 게시본의 글이 연결한 판과 다르다. 표식은 모두 한 번씩, 같은 순서로 있다.
    PublishedCopyChanged,
    /// 표식이 다른 필드나 다른 순서로 옮겨졌거나, 저장한 위치에 없다.
    MarkerMoved,
    /// 같은 표식이 두 번 이상 있다.
    MarkerDuplicated,
    /// 표식이 게시본에 없다.
    MarkerMissing,
    /// 사용자가 검토한 뒤에 게시본이나 로컬 연결이 바뀌었다. 재연결을 확정하지 않았다.
    ChangedDuringReview,
    /// 승인한 연결이 저장한 표식이나 지금 게시본의 위치와 맞지 않는다. 재연결을 확정하지 않았다.
    MappingRejected,
    /// 연결 레코드를 읽거나 쓰지 못했다.
    RecordUnavailable(VaultStoreError),
}

impl fmt::Display for VaultRestoreHold {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked(reason) => write!(formatter, "the vault is locked: {reason:?}"),
            Self::LatestReadFailed => {
                formatter.write_str("the latest published copy could not be read")
            }
            Self::NotBound => formatter.write_str("this issue has no restore binding"),
            Self::PublishedCopyChanged => {
                formatter.write_str("the published copy differs from the bound version")
            }
            Self::MarkerMoved => formatter.write_str("a mask marker moved"),
            Self::MarkerDuplicated => formatter.write_str("a mask marker is duplicated"),
            Self::MarkerMissing => formatter.write_str("a mask marker is missing"),
            Self::ChangedDuringReview => formatter.write_str(
                "the published copy or local binding changed during the reconnect review",
            ),
            Self::MappingRejected => {
                formatter.write_str("the approved mapping does not match the published copy")
            }
            Self::RecordUnavailable(error) => {
                write!(formatter, "the restore binding record failed: {error}")
            }
        }
    }
}

impl std::error::Error for VaultRestoreHold {}

/// 게시본에서 표식이 있는 자리이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultMarkerPlace {
    pub field: VaultRecordField,
    /// 필드의 글에서 표식이 시작하는 바이트 위치이다.
    pub position: usize,
}

/// 재연결 검토에서 표식 하나의 상태이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultReconnectMarker {
    pub marker: String,
    /// 연결한 판에서의 자리이다.
    pub previous: VaultMarkerPlace,
    /// 지금 게시본에서 이 표식이 있는 모든 자리이다. 없으면 비어 있다.
    pub candidates: Vec<VaultMarkerPlace>,
}

/// 재연결 검토에 보이는 값이다. 평문은 없다. 게시본의 글은 다른 사람이 고친 원시 값이다 (`Debug` 가 가린다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultReconnectReview {
    pub issue: IssueReference,
    /// 검토한 게시본의 필드 해시이다. 승인은 이 값에 묶인다.
    pub reviewed_hash: IssueFieldHash,
    pub published: IssueRawFields,
    pub markers: Vec<VaultReconnectMarker>,
    // 공개 검토 값을 수정해도 저장의 대상, 원본 판, CAS 기준을 바꿀 수 없다.
    basis: VaultReconnectBasis,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VaultReconnectBasis {
    issue: IssueReference,
    expected: VaultBindingToken,
    source_version: String,
    reviewed_hash: IssueFieldHash,
}

impl VaultReconnectReview {
    /// 지금 게시본에서 `place` 앞뒤의 글이다. 신뢰된 로컬 검토 화면만 부른다.
    pub fn context(&self, place: &VaultMarkerPlace) -> &str {
        let text = field_text(&self.published, place.field);
        let mut start = place
            .position
            .saturating_sub(REVIEW_CONTEXT_BYTES)
            .min(text.len());
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = place
            .position
            .saturating_add(REVIEW_CONTEXT_BYTES)
            .min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        text.get(start..end).unwrap_or("")
    }
}

/// 사용자가 승인한 연결 하나이다: 저장한 표식과 지금 게시본에서의 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultApprovedMapping {
    pub marker: String,
    pub place: VaultMarkerPlace,
}

/// 사용자의 재연결 승인이다. 검토한 게시본의 해시와 승인한 연결 전체를 묶는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultReconnectApproval {
    basis: VaultReconnectBasis,
    // 승인하지 않은 표식은 새 판에 연결하지 않고 복원본에서도 표식으로 남긴다.
    mappings: Vec<VaultApprovedMapping>,
    operation_id: String,
    approval_digest: [u8; 32],
}

impl VaultReconnectApproval {
    /// 한 검토의 대상, 원본 연결, 게시본과 사용자가 고른 전체 mapping을 고정한다.
    pub fn from_review(
        review: &VaultReconnectReview,
        mut mappings: Vec<VaultApprovedMapping>,
    ) -> Result<Self, VaultRestoreHold> {
        if review.issue != review.basis.issue
            || review.reviewed_hash != review.basis.reviewed_hash
            || review.published.field_hash() != review.basis.reviewed_hash
        {
            return Err(VaultRestoreHold::MappingRejected);
        }
        mappings.sort_by(|left, right| left.marker.cmp(&right.marker));
        if mappings
            .windows(2)
            .any(|pair| pair[0].marker == pair[1].marker)
            || mappings.iter().any(|mapping| {
                !review.markers.iter().any(|marker| {
                    marker.marker == mapping.marker && marker.candidates.contains(&mapping.place)
                })
            })
        {
            return Err(VaultRestoreHold::MappingRejected);
        }
        let (operation_id, approval_digest) = reconnect_identity(&review.basis, &mappings);
        Ok(Self {
            basis: review.basis.clone(),
            mappings,
            operation_id,
            approval_digest,
        })
    }
}

fn reconnect_identity(
    basis: &VaultReconnectBasis,
    mappings: &[VaultApprovedMapping],
) -> (String, [u8; 32]) {
    fn append(digest: &mut Sha256, value: &str) {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }

    let mut digest = Sha256::new();
    digest.update(b"akra.vault.reconnect.approval.v1\n");
    for value in [
        match basis.issue.provider {
            IssueProvider::GitHub => "github",
            IssueProvider::Jira => "jira",
            IssueProvider::Linear => "linear",
        },
        &basis.issue.server_id,
        &basis.issue.repository_id,
        &basis.issue.issue_id,
        &basis.issue.project_scope.workspace_dir,
        &basis.source_version,
        &basis.reviewed_hash.sha256,
    ] {
        append(&mut digest, value);
    }
    digest.update(basis.reviewed_hash.version.to_be_bytes());
    digest.update((mappings.len() as u64).to_be_bytes());
    for mapping in mappings {
        append(&mut digest, &mapping.marker);
        digest.update([match mapping.place.field {
            VaultRecordField::Title => 0,
            VaultRecordField::Body => 1,
        }]);
        digest.update((mapping.place.position as u64).to_be_bytes());
    }
    // expected token은 저장 transaction이 별도로 동일 승인 식별에 포함한다.
    let digest = digest.finalize();
    (format!("reconnect:{digest:x}"), digest.into())
}

/// 가림 결과를 게시 요청의 필드별 묶음으로 만든다 (`IssueJournaledPublishRequest::restorable`).
pub fn restorable_fields(masked_spans: &[IssueMaskedSpan]) -> Vec<IssueRestorableField> {
    [
        (IssueTextField::Title, IssuePublishVaultField::Title),
        (IssueTextField::Body, IssuePublishVaultField::Body),
    ]
    .into_iter()
    .filter_map(|(text_field, field)| {
        let spans = masked_spans
            .iter()
            .filter(|span| span.field == text_field)
            .map(|span| VaultRestorableSpan {
                field: record_field(text_field),
                marker: span.marker.clone(),
                position: span.position,
                plaintext: span.plaintext.clone(),
            })
            .collect::<Vec<_>>();
        (!spans.is_empty()).then(|| IssueRestorableField {
            field,
            plaintext: seal_field_spans(&spans),
        })
    })
    .collect()
}

fn record_field(field: IssueTextField) -> VaultRecordField {
    match field {
        IssueTextField::Title => VaultRecordField::Title,
        IssueTextField::Body => VaultRecordField::Body,
    }
}

/// 필드 하나의 가림 구간을 레코드 한 건의 평문으로 묶는다. 구간마다 `위치 표식길이 평문길이` 한 줄, 그다음
/// 표식과 평문의 바이트이다.
pub fn seal_field_spans(spans: &[VaultRestorableSpan]) -> VaultPlaintext {
    let mut bundle = format!("{SPAN_BUNDLE_HEADER}\n");
    for span in spans {
        let plaintext = span.plaintext.expose();
        bundle.push_str(&format!(
            "{} {} {}\n{}{}\n",
            span.position,
            span.marker.len(),
            plaintext.len(),
            span.marker,
            plaintext
        ));
    }
    VaultPlaintext::new(bundle)
}

/// 묶음을 구간으로 푼다. 형식이 다르면 `None` 이다.
fn open_field_spans(
    field: VaultRecordField,
    bundle: &VaultPlaintext,
) -> Option<Vec<VaultRestorableSpan>> {
    let mut rest = bundle
        .expose()
        .strip_prefix(SPAN_BUNDLE_HEADER)?
        .strip_prefix('\n')?;
    let mut spans = Vec::new();
    while !rest.is_empty() {
        let (head, tail) = rest.split_once('\n')?;
        let mut numbers = head.split(' ').map(|number| number.parse::<usize>().ok());
        let position = numbers.next()??;
        let marker_end = numbers.next()??;
        let plaintext_end = marker_end.checked_add(numbers.next()??)?;
        if marker_end == 0 || numbers.next().is_some() {
            return None;
        }
        spans.push(VaultRestorableSpan {
            field,
            marker: tail.get(..marker_end)?.to_string(),
            position,
            plaintext: VaultPlaintext::new(tail.get(marker_end..plaintext_end)?.to_string()),
        });
        rest = tail.get(plaintext_end..)?.strip_prefix('\n')?;
    }
    Some(spans)
}

fn field_text(fields: &IssueRawFields, field: VaultRecordField) -> &str {
    match field {
        VaultRecordField::Title => fields.expose_title(),
        VaultRecordField::Body => fields.expose_body(),
    }
}

/// 지금 게시본에서 `marker` 가 있는 모든 자리이다. 제목이 먼저이다.
fn marker_places(marker: &str, published: &IssueRawFields) -> Vec<VaultMarkerPlace> {
    FIELDS
        .into_iter()
        .flat_map(|field| {
            field_text(published, field)
                .match_indices(marker)
                .map(move |(position, _)| VaultMarkerPlace { field, position })
        })
        .collect()
}

/// 표식을 필드와 위치의 순서로 늘어놓는다.
fn marker_order(mut places: Vec<(VaultRecordField, usize, &str)>) -> Vec<(VaultRecordField, &str)> {
    places.sort_by_key(|(field, position, _)| (*field == VaultRecordField::Body, *position));
    places
        .into_iter()
        .map(|(field, _, marker)| (field, marker))
        .collect()
}

/// 해시가 다른 게시본에서 보류의 원인을 정한다.
fn changed_cause(spans: &[VaultRestorableSpan], published: &IssueRawFields) -> VaultRestoreHold {
    let places = spans
        .iter()
        .map(|span| marker_places(&span.marker, published))
        .collect::<Vec<_>>();
    if places.iter().any(|places| places.len() > 1) {
        return VaultRestoreHold::MarkerDuplicated;
    }
    if places.iter().any(Vec::is_empty) {
        return VaultRestoreHold::MarkerMissing;
    }
    let bound = marker_order(
        spans
            .iter()
            .map(|span| (span.field, span.position, span.marker.as_str()))
            .collect(),
    );
    let current = marker_order(
        spans
            .iter()
            .zip(&places)
            .map(|(span, places)| (places[0].field, places[0].position, span.marker.as_str()))
            .collect(),
    );
    if bound != current {
        return VaultRestoreHold::MarkerMoved;
    }
    VaultRestoreHold::PublishedCopyChanged
}

/// 필드의 글에서 표식을 평문으로 바꾼다. 표식이 저장한 위치에 없거나 구간이 겹치면 보류한다.
fn restored_field(
    text: &str,
    field: VaultRecordField,
    spans: &[VaultRestorableSpan],
) -> Result<VaultPlaintext, VaultRestoreHold> {
    let mut spans = spans
        .iter()
        .filter(|span| span.field == field)
        .collect::<Vec<_>>();
    spans.sort_by_key(|span| span.position);
    let mut restored = String::with_capacity(text.len());
    let mut cursor = 0;
    for span in spans {
        let at_marker = text
            .get(span.position..)
            .is_some_and(|rest| rest.starts_with(&span.marker));
        if span.position < cursor || !at_marker {
            return Err(VaultRestoreHold::MarkerMoved);
        }
        restored.push_str(&text[cursor..span.position]);
        restored.push_str(span.plaintext.expose());
        cursor = span.position + span.marker.len();
    }
    restored.push_str(&text[cursor..]);
    Ok(VaultPlaintext::new(restored))
}

pub struct EvidenceVaultRestoreService {
    snapshots: Arc<dyn IssueSnapshotPort>,
    vault: Arc<dyn EvidenceVaultStorePort>,
    unlock: Arc<EvidenceVaultUnlockService>,
}

impl EvidenceVaultRestoreService {
    pub fn new(
        snapshots: Arc<dyn IssueSnapshotPort>,
        vault: Arc<dyn EvidenceVaultStorePort>,
        unlock: Arc<EvidenceVaultUnlockService>,
    ) -> Self {
        Self {
            snapshots,
            vault,
            unlock,
        }
    }

    /// 살아 있는 권한으로 이슈의 로컬 복원본을 준다. 보류하면 평문을 주지 않는다.
    pub fn restore_for_grant(
        &self,
        grant: &VaultUnlockGrant,
    ) -> Result<VaultRestoreResponse, VaultRestoreHold> {
        let key = self.key(grant)?;
        let restored = self.verified_restore(grant.issue(), &key)?;
        // 원격 읽기와 복호화 동안 세션이 끝났으면 늦은 결과를 주지 않는다.
        self.key(grant)?;
        Ok(restored)
    }

    /// 재연결 검토의 값을 만든다: 지금 게시본과, 저장한 표식마다 이전 자리와 지금 있는 자리이다.
    /// 연결이 없는 이슈는 `NotBound` 이다. 다른 이슈의 연결은 쓰지 않는다.
    pub fn review_reconnect(
        &self,
        grant: &VaultUnlockGrant,
    ) -> Result<VaultReconnectReview, VaultRestoreHold> {
        let key = self.key(grant)?;
        let issue = grant.issue();
        let published = self.read_latest(issue)?;
        let mut binding = self.begin_binding(issue, &key)?;
        let snapshot = binding.snapshot().clone();
        let source_version = Self::bound_version(&snapshot)?;
        let spans = Self::bound_spans(binding.as_mut(), &source_version)?;
        self.key(grant)?;
        let reviewed_hash = published.field_hash();
        let markers = spans
            .into_iter()
            .map(|span| VaultReconnectMarker {
                candidates: marker_places(&span.marker, &published),
                previous: VaultMarkerPlace {
                    field: span.field,
                    position: span.position,
                },
                marker: span.marker.clone(),
            })
            .collect();
        Ok(VaultReconnectReview {
            issue: issue.clone(),
            reviewed_hash: reviewed_hash.clone(),
            published,
            markers,
            basis: VaultReconnectBasis {
                issue: issue.clone(),
                expected: snapshot.token,
                source_version,
                reviewed_hash,
            },
        })
    }

    /// 검토 당시 연결에서 사용자가 승인한 묶음만 원자적으로 확정한다.
    pub fn reconnect(
        &self,
        grant: &VaultUnlockGrant,
        approval: &VaultReconnectApproval,
    ) -> Result<(), VaultRestoreHold> {
        self.reconnect_with_commit_gate(grant, approval, || Ok(()))
    }

    /// Native 세션은 마지막 권한 검사 뒤, 저장 시작 직전에 취소와 단회 진입을 선형화한다.
    /// gate가 성공한 뒤에는 취소가 이미 시작한 저장을 되돌린다고 보장하지 않는다.
    pub fn reconnect_with_commit_gate(
        &self,
        grant: &VaultUnlockGrant,
        approval: &VaultReconnectApproval,
        before_commit: impl FnOnce() -> Result<(), VaultRestoreHold>,
    ) -> Result<(), VaultRestoreHold> {
        let key = self.key(grant)?;
        let issue = grant.issue();
        if issue != &approval.basis.issue {
            return Err(VaultRestoreHold::NotBound);
        }
        let mut binding = self.begin_binding(issue, &key)?;
        self.key(grant)?;
        // 저장 경계를 기다린 뒤 최신 게시본을 읽어 오래 기다린 조회를 재사용하지 않는다.
        let published = self.read_latest(issue)?;
        if published.field_hash() != approval.basis.reviewed_hash {
            return Err(VaultRestoreHold::ChangedDuringReview);
        }
        // 첫 commit이 일부 표식만 남겼더라도 같은 승인은 원래 불변 판에서 재구성한다.
        let source_spans = Self::bound_spans(binding.as_mut(), &approval.basis.source_version)?;
        let mut approved: Vec<VaultRestorableSpan> = Vec::new();
        for mapping in &approval.mappings {
            let span = source_spans
                .iter()
                .find(|span| span.marker == mapping.marker)
                .ok_or(VaultRestoreHold::MappingRejected)?;
            if approved.iter().any(|span| span.marker == mapping.marker) {
                return Err(VaultRestoreHold::MappingRejected);
            }
            approved.push(VaultRestorableSpan {
                field: mapping.place.field,
                marker: mapping.marker.clone(),
                position: mapping.place.position,
                plaintext: span.plaintext.clone(),
            });
        }
        for field in FIELDS {
            restored_field(field_text(&published, field), field, &approved)
                .map_err(|_| VaultRestoreHold::MappingRejected)?;
        }
        let field_bundle = |field| {
            let spans = approved
                .iter()
                .filter(|span| span.field == field)
                .cloned()
                .collect::<Vec<_>>();
            Some(seal_field_spans(&spans))
        };
        let fields = VaultBindingFields {
            title: field_bundle(VaultRecordField::Title),
            body: field_bundle(VaultRecordField::Body),
        };
        self.key(grant)?;
        before_commit()?;
        // Review is read-only. Retain the source before a confirmed attempt can
        // replace its pointer, so an interrupted commit can replay the approval.
        binding
            .retain_reconnect_source(&approval.basis.source_version)
            .map_err(VaultRestoreHold::RecordUnavailable)?;
        match binding
            .commit(VaultBindingCommitRequest {
                expected: approval.basis.expected.clone(),
                operation_id: approval.operation_id.clone(),
                base_version: confirmed_version_name(&approval.basis.reviewed_hash),
                approval_digest: approval.approval_digest,
                fields,
                policy: VaultBindingCommitPolicy::ReplaceExpected,
            })
            .map_err(VaultRestoreHold::RecordUnavailable)?
        {
            VaultBindingCommitResult::Committed(_)
            | VaultBindingCommitResult::AlreadyCommitted(_) => Ok(()),
            VaultBindingCommitResult::Conflict => Err(VaultRestoreHold::ChangedDuringReview),
        }
    }

    fn key(&self, grant: &VaultUnlockGrant) -> Result<VaultRecordKey, VaultRestoreHold> {
        self.unlock
            .access(grant)
            .map(|access| access.key)
            .map_err(VaultRestoreHold::Locked)
    }

    fn verified_restore(
        &self,
        issue: &IssueReference,
        key: &VaultRecordKey,
    ) -> Result<VaultRestoreResponse, VaultRestoreHold> {
        let published = self.read_latest(issue)?;
        let mut binding = self.begin_binding(issue, key)?;
        let version = Self::bound_version(binding.snapshot())?;
        let spans = Self::bound_spans(binding.as_mut(), &version)?;
        if !confirmed_version_matches_hash(&version, &published.field_hash()) {
            return Err(changed_cause(&spans, &published));
        }
        Ok(VaultRestoreResponse {
            title: restored_field(published.expose_title(), VaultRecordField::Title, &spans)?,
            body: restored_field(published.expose_body(), VaultRecordField::Body, &spans)?,
        })
    }

    /// 지금 게시본을 읽는다. 답이 다른 이슈의 글이면 읽지 못한 것과 같다.
    fn read_latest(&self, issue: &IssueReference) -> Result<IssueRawFields, VaultRestoreHold> {
        self.snapshots
            .read(IssueSnapshotReadRequest {
                issue: issue.clone(),
            })
            .ok()
            .filter(|snapshot| snapshot.issue == *issue)
            .map(|snapshot| snapshot.raw_fields)
            .ok_or(VaultRestoreHold::LatestReadFailed)
    }

    fn begin_binding(
        &self,
        issue: &IssueReference,
        key: &VaultRecordKey,
    ) -> Result<Box<dyn VaultBindingTransaction + '_>, VaultRestoreHold> {
        self.vault
            .begin_binding(VaultRecordLoadRequest {
                scope: VaultRecordScope::current_version(issue.clone()),
                key: key.clone(),
            })
            .map_err(VaultRestoreHold::RecordUnavailable)
    }

    fn bound_version(snapshot: &VaultBindingSnapshot) -> Result<String, VaultRestoreHold> {
        match &snapshot.state {
            VaultBindingState::Readable { version } => Ok(version.clone()),
            VaultBindingState::Missing => Err(VaultRestoreHold::NotBound),
            VaultBindingState::Deleted => Err(VaultRestoreHold::RecordUnavailable(
                VaultStoreError::IssueDeleted,
            )),
            VaultBindingState::Unreadable { error } => {
                Err(VaultRestoreHold::RecordUnavailable(error.clone()))
            }
        }
    }

    /// 같은 transaction이 고정한 이슈와 키로 판의 필드들을 읽는다.
    fn bound_spans(
        binding: &mut dyn VaultBindingTransaction,
        version: &str,
    ) -> Result<Vec<VaultRestorableSpan>, VaultRestoreHold> {
        let fields = binding
            .load_version_fields(version)
            .map_err(VaultRestoreHold::RecordUnavailable)?;
        let mut spans = Vec::new();
        for (field, bundle) in [
            (VaultRecordField::Title, fields.title),
            (VaultRecordField::Body, fields.body),
        ] {
            if let Some(bundle) = bundle {
                spans.extend(open_field_spans(field, &bundle).ok_or(
                    VaultRestoreHold::RecordUnavailable(VaultStoreError::CorruptRecord),
                )?);
            }
        }
        Ok(spans)
    }
}

impl EvidenceVaultRestorePort for EvidenceVaultRestoreService {
    /// 보류는 `VaultRestoreHold` 오류이다 (`downcast_ref` 로 꺼낸다).
    fn restore(&self, request: VaultRestoreRequest) -> Result<VaultRestoreResponse> {
        self.unlock
            .validate_confirmation(&request.confirmation)
            .map_err(VaultRestoreHold::Locked)?;
        let restored = self.verified_restore(request.confirmation.issue(), &request.key)?;
        self.unlock
            .validate_confirmation(&request.confirmation)
            .map_err(VaultRestoreHold::Locked)?;
        Ok(restored)
    }
}

#[cfg(test)]
mod tests {

    use serde::Serialize;

    use super::*;

    #[test]
    fn a_span_bundle_round_trips_and_rejects_a_broken_record() {
        let spans = [
            VaultRestorableSpan {
                field: VaultRecordField::Body,
                marker: "[[akra-mask:1]]".to_string(),
                position: 0,
                plaintext: VaultPlaintext::new("첫 줄\n둘째 줄 3 4 5\n".to_string()),
            },
            VaultRestorableSpan {
                field: VaultRecordField::Body,
                marker: "[[akra-mask:2]]".to_string(),
                position: 40,
                plaintext: VaultPlaintext::new(String::new()),
            },
        ];
        let bundle = seal_field_spans(&spans);

        assert_eq!(
            open_field_spans(VaultRecordField::Body, &bundle).unwrap(),
            spans
        );
        assert!(
            open_field_spans(VaultRecordField::Body, &seal_field_spans(&[]))
                .unwrap()
                .is_empty()
        );
        let cut = &bundle.expose()[..bundle.expose().len() - 4];
        for broken in [cut, "masked log line", ""] {
            assert_eq!(
                open_field_spans(
                    VaultRecordField::Body,
                    &VaultPlaintext::new(broken.to_string())
                ),
                None
            );
        }
    }

    #[test]
    fn restore_and_reconnect_types_are_not_serializable() {
        trait NotSerialize<Marker> {
            fn proven() {}
        }
        impl<T: ?Sized> NotSerialize<()> for T {}
        impl<T: ?Sized + Serialize> NotSerialize<u8> for T {}

        <VaultRestorableSpan as NotSerialize<_>>::proven();
        <VaultReconnectReview as NotSerialize<_>>::proven();
        <VaultReconnectApproval as NotSerialize<_>>::proven();
        <VaultRestoreHold as NotSerialize<_>>::proven();
    }
}
