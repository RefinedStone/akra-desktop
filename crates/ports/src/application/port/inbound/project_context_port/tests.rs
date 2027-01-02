use super::*;
use serde::de::DeserializeOwned;
use serde_json::Value;

fn contract() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/project_context_contract_v1.json"
    ))
    .unwrap()
}

fn closed<T: DeserializeOwned + Serialize>(sample: &Value) {
    let value: T = serde_json::from_value(sample.clone()).unwrap();
    assert_eq!(serde_json::to_value(value).unwrap(), *sample);
    for broken in broken_copies(sample) {
        assert!(
            serde_json::from_value::<T>(broken.clone()).is_err(),
            "{broken}"
        );
    }
}

fn broken_copies(value: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    match value {
        Value::Object(fields) => {
            let mut unknown = fields.clone();
            unknown.insert("unknown".into(), Value::Null);
            out.push(Value::Object(unknown));
            for (key, field) in fields {
                let closed = [
                    "kind",
                    "status",
                    "sourceKind",
                    "recipient",
                    "provider",
                    "speaker",
                ]
                .contains(&key.as_str());
                let broken = if closed {
                    vec![Value::String("unknown".into())]
                } else {
                    broken_copies(field)
                };
                for item in broken {
                    let mut copy = fields.clone();
                    copy.insert(key.clone(), item);
                    out.push(Value::Object(copy));
                }
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                for broken in broken_copies(item) {
                    let mut copy = items.clone();
                    copy[index] = broken;
                    out.push(Value::Array(copy));
                }
            }
        }
        _ => {}
    }
    out
}

fn method<P: DeserializeOwned + Serialize, R: DeserializeOwned + Serialize>(
    name: &str,
    method: &str,
) {
    let fixture = contract();
    let sample = &fixture["methods"][name];
    assert_eq!(sample["method"], method);
    closed::<P>(&sample["params"]);
    closed::<R>(&sample["result"]);
}

#[test]
fn methods_round_trip_and_reject_unknown_fields_and_values() {
    method::<Empty, ContextStatus>("status", PROJECT_STATUS_METHOD);
    method::<ConfigureRequest, ContextStatus>("configure", PROJECT_CONFIGURE_METHOD);
    method::<SetReadingRequest, ContextStatus>("setReading", PROJECT_READING_METHOD);
    method::<SetClaudeRequest, ContextStatus>("setClaude", PROJECT_CLAUDE_METHOD);
    method::<Empty, ListResponse>("list", PROJECT_LIST_METHOD);
    method::<FindRequest, FindResponse>("find", PROJECT_FIND_METHOD);
    method::<LendRequest, LendResponse>("lend", PROJECT_LEND_METHOD);
    method::<LendsRequest, LendResponse>("lends", PROJECT_LENDS_METHOD);
    method::<PutPieceRequest, Piece>("putPiece", PROJECT_PIECE_PUT_METHOD);
    method::<EditPieceRequest, Piece>("editPiece", PROJECT_PIECE_EDIT_METHOD);
    method::<PinPieceRequest, Piece>("pinPiece", PROJECT_PIECE_PIN_METHOD);
    method::<DeletePieceRequest, Empty>("deletePiece", PROJECT_PIECE_DELETE_METHOD);
    method::<LockRequest, Project>("lock", PROJECT_LOCK_METHOD);
    method::<ForgetRequest, ForgottenProject>("forget", PROJECT_FORGET_METHOD);
    method::<ClearIndexRequest, ContextStatus>("clearIndex", PROJECT_CLEAR_INDEX_METHOD);
    method::<ModelRequest, ModelStatus>("model", PROJECT_MODEL_METHOD);
    let fixture = contract();
    closed::<IndexedTalk>(&fixture["indexedTalk"]);
    closed::<TalkCheckpoint>(&fixture["checkpoint"]);
    for sample in fixture["progressByPhase"].as_object().unwrap().values() {
        closed::<ReadProgress>(sample);
    }
    assert_eq!(
        fixture["methods"].as_object().unwrap().len(),
        PROJECT_METHODS.len()
    );
}

#[test]
fn the_notification_round_trips() {
    let fixture = contract();
    assert_eq!(fixture["changed"]["method"], PROJECT_CHANGED_NOTIFICATION);
    closed::<ProjectChanged>(&fixture["changed"]["params"]);
}

#[test]
fn disabled_is_not_unsupported_and_never_defaults_on() {
    let fixture = contract();
    assert_eq!(
        serde_json::to_value(ContextStatus::default()).unwrap(),
        fixture["methods"]["status"]["result"]
    );
    let allowed: Vec<_> = PROJECT_METHODS
        .iter()
        .copied()
        .filter(|m| available_when_disabled(m))
        .collect();
    assert_eq!(
        serde_json::to_value(allowed).unwrap(),
        fixture["disabled"]["allowedMethods"]
    );
    assert_eq!(
        ProjectContextError::Disabled.to_string(),
        fixture["disabled"]["error"]["message"]
    );
    assert_eq!(
        ProjectContextError::Stale.to_string(),
        fixture["stale"]["error"]["message"]
    );
    assert!(
        PROJECT_METHODS
            .iter()
            .all(|method| is_project_method(method))
    );
    assert!(!is_project_method("akra/context/status"));
    assert!(!available_when_disabled("akra/project/unknown"));
}

#[test]
fn a_status_from_before_claude_has_no_consent() {
    let mut old = contract()["methods"]["configure"]["result"].clone();
    old.as_object_mut().unwrap().remove("claudeTalks").unwrap();
    let status: ContextStatus = serde_json::from_value(old).unwrap();
    assert!(status.enabled && !status.claude_talks);
}

#[test]
fn old_work_records_omit_empty_context_and_new_records_preserve_snapshots() {
    use crate::domain::akra_work::{Decision, Said};
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    for result in fixture["methods"]["read"]["results"]
        .as_object()
        .unwrap()
        .values()
    {
        for sample in result["said"].as_array().unwrap() {
            closed::<Said>(sample);
            let said: Said = serde_json::from_value(sample.clone()).unwrap();
            assert!(said.read_pieces.is_empty() && said.project_candidates.is_empty());
            assert!(said.project_id.is_none());
        }
        for view in result["works"].as_array().unwrap() {
            for sample in view["work"]["decisions"].as_array().unwrap() {
                closed::<Decision>(sample);
                assert!(
                    serde_json::from_value::<Decision>(sample.clone())
                        .unwrap()
                        .borrowed
                        .is_none()
                );
            }
        }
    }
    closed::<Said>(&fixture["projectContext"]["said"]);
    closed::<Said>(&fixture["projectContext"]["picked"]);
    closed::<Decision>(&fixture["projectContext"]["decision"]);
}

#[test]
fn every_listed_enum_and_author_shape_round_trips_and_rejects_unknown_values() {
    fn values<T: DeserializeOwned + Serialize>(samples: &Value) {
        closed::<Vec<T>>(samples);
        for value in samples.as_array().unwrap() {
            closed::<T>(value);
        }
        assert!(serde_json::from_value::<T>(Value::String("unknown".into())).is_err());
    }
    let fixture = contract();
    values::<PieceKind>(&fixture["values"]["pieceKind"]);
    values::<PieceStatus>(&fixture["values"]["pieceStatus"]);
    values::<SourceKind>(&fixture["values"]["sourceKind"]);
    values::<ContextRecipient>(&fixture["values"]["recipient"]);
    values::<TalkProvider>(&fixture["values"]["provider"]);
    values::<TalkSpeaker>(&fixture["values"]["speaker"]);
    values::<ReadState>(&fixture["values"]["readState"]);
    values::<ModelState>(&fixture["values"]["modelState"]);
    values::<PieceAuthor>(&fixture["authors"]);
    closed::<Vec<ReadPiece>>(&fixture["readPiecesByStatus"]);
    closed::<Vec<ListedPiece>>(&fixture["listedPiecesByStatus"]);
    assert!(serde_json::from_value::<PieceAuthor>(serde_json::json!({"kind":"bot"})).is_err());
}

#[test]
fn a_snapshot_kind_and_source_status_are_explicit_without_claiming_a_check() {
    let fixture = contract();
    let piece: Piece =
        serde_json::from_value(fixture["methods"]["putPiece"]["result"].clone()).unwrap();
    let snapshot = ReadPiece::from(&piece);
    assert_eq!(snapshot.kind, piece.kind);
    assert_eq!(snapshot.status, PieceStatus::Unchecked);
    let snapshots: Vec<ReadPiece> =
        serde_json::from_value(fixture["readPiecesByStatus"].clone()).unwrap();
    assert_eq!(snapshots.len(), 5);
    assert_eq!(snapshots[2].status, PieceStatus::NeedsReview);
    assert_eq!(snapshots[3].status, PieceStatus::Checking);
    assert_eq!(snapshots[4].status, PieceStatus::SourceMissing);
    let state: Piece =
        serde_json::from_value(fixture["methods"]["list"]["result"]["pieces"][1]["piece"].clone())
            .unwrap();
    assert_eq!(state.kind, PieceKind::State);
    assert!(
        snapshots
            .iter()
            .all(|sample| sample.kind == PieceKind::State
                && sample.text == state.text
                && sample.ask.is_none())
    );
    let listed: Vec<ListedPiece> =
        serde_json::from_value(fixture["listedPiecesByStatus"].clone()).unwrap();
    assert_eq!(
        listed.iter().map(|entry| entry.status).collect::<Vec<_>>(),
        snapshots
            .iter()
            .map(|entry| entry.status)
            .collect::<Vec<_>>()
    );
    assert!(listed.iter().all(|entry| entry.piece == state));
}
