use super::*;
use crate::application::service::task_evidence_maintenance::tests::fixtures::{Fixture, count};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(1);

struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "akra-evidence-cli-unit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst),
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn plan(&self, plan: &TaskEvidenceMaintenancePlan) -> PathBuf {
        let path = self.0.join("plan.json");
        fs::write(&path, plan.to_json().unwrap()).unwrap();
        path
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn non_terminal_apply_and_invalid_arguments_do_not_construct_services_or_open_plan() {
    let args = ["cleanup", "apply", ".", "missing-plan.json"].map(OsString::from);
    let mut input = b"RETIRE anything\n".as_slice();
    let mut output = Vec::new();
    let result = run_with_factory(&args, false, &mut input, &mut output, |_| {
        panic!("non-terminal input must fail before composition");
    });
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("interactive confirmation")
    );
    let invalid = ["cleanup", "history", ".", "0"].map(OsString::from);
    assert!(
        run_with_factory(&invalid, false, &mut input, &mut output, |_| {
            panic!("invalid arguments must fail before composition");
        })
        .is_err()
    );
}

#[test]
fn relative_workspace_is_made_absolute_without_initializing_it() {
    let parsed = Request::parse(&["cleanup", "preview", "."].map(OsString::from)).unwrap();
    assert!(Path::new(&parsed.workspace).is_absolute());
}

#[test]
fn exact_phrase_confirms_the_displayed_plan_and_wrong_phrase_writes_nothing() {
    let fixture = Fixture::new(1);
    let plan = fixture.preview();
    let files = Files::new();
    let path = files.plan(&plan);
    let mut output = Vec::new();
    let wrong = format!("RETIRE {}x\n", plan.plan_sha256);
    assert_eq!(
        execute(
            fixture.service.as_ref(),
            Operation::Apply {
                plan_file: path.clone()
            },
            &mut wrong.as_bytes(),
            &mut output,
            &mut Vec::new(),
        )
        .unwrap(),
        1
    );
    assert_eq!(count(&fixture.state.permits), 0);
    assert_eq!(count(&fixture.state.mutations), 0);
    let correct = format!("RETIRE {}\r\n", plan.plan_sha256);
    output.clear();
    let mut prompts = Vec::new();
    assert_eq!(
        execute(
            fixture.service.as_ref(),
            Operation::Apply { plan_file: path },
            &mut correct.as_bytes(),
            &mut output,
            &mut prompts,
        )
        .unwrap(),
        0
    );
    let rendered = String::from_utf8(output).unwrap();
    let prompts = String::from_utf8(prompts).unwrap();
    assert!(prompts.contains(&plan.binding.canonical_workspace));
    assert!(prompts.contains(&plan.plan_sha256));
    assert!(!rendered.contains("Type RETIRE"));
    assert!(serde_json::from_str::<serde_json::Value>(&rendered).is_ok());
    assert!(rendered.contains("\"confirmed_refunded_bytes\": 3"));
    assert_eq!(count(&fixture.state.native_removals), 1);
}

#[test]
fn partial_unknown_outcome_has_exit_two_and_preserves_confirmed_byte_count() {
    let fixture = Fixture::new(2);
    *fixture.state.fail_after_event.lock().unwrap() = Some("event-2".to_owned());
    let plan = fixture.preview();
    let files = Files::new();
    let correct = format!("RETIRE {}\n", plan.plan_sha256);
    let mut output = Vec::new();
    assert_eq!(
        execute(
            fixture.service.as_ref(),
            Operation::Apply {
                plan_file: files.plan(&plan)
            },
            &mut correct.as_bytes(),
            &mut output,
            &mut Vec::new(),
        )
        .unwrap(),
        2
    );
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("\"pending_unknown\""));
    assert!(text.contains("\"confirmed_refunded_bytes\": 3"));
    assert!(!text.contains("fixture private error"));
}

#[test]
fn bounded_plan_reader_rejects_oversize_unknown_fields_and_modified_digest() {
    let fixture = Fixture::new(1);
    let plan = fixture.preview();
    let files = Files::new();
    let path = files.plan(&plan);
    let file = File::options().write(true).open(&path).unwrap();
    file.set_len(MAX_TASK_EVIDENCE_MAINTENANCE_PLAN_BYTES as u64 + 1)
        .unwrap();
    drop(file);
    assert!(read_plan(&path).is_err());
    let mut json = serde_json::to_value(&plan).unwrap();
    json["extra_approval"] = serde_json::Value::Bool(true);
    fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(read_plan(&path).is_err());
    json.as_object_mut().unwrap().remove("extra_approval");
    json["candidate_bytes"] = serde_json::Value::from(999);
    fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(read_plan(&path).is_err());
    assert_eq!(count(&fixture.state.mutations), 0);
}

#[test]
fn previous_plan_file_advances_the_page_and_keeps_its_original_time() {
    let fixture = Fixture::new(2);
    let first = fixture
        .service
        .preview(&TaskEvidenceMaintenanceQuery {
            cursor: None,
            limit: 1,
        })
        .unwrap();
    *fixture.state.now.lock().unwrap() = "2027-01-01T00:00:00Z".to_owned();
    let files = Files::new();
    let mut output = Vec::new();
    assert_eq!(
        execute(
            fixture.service.as_ref(),
            Operation::Preview {
                previous: Some(files.plan(&first))
            },
            &mut b"".as_slice(),
            &mut output,
            &mut Vec::new(),
        )
        .unwrap(),
        0
    );
    let second = TaskEvidenceMaintenancePlan::from_json(&output).unwrap();
    assert_eq!(second.planned_at, first.planned_at);
    assert_eq!(second.candidates[0].facts.receipt_event_id, "event-2");
    assert!(!second.truncated);
    assert_eq!(count(&fixture.state.permits), 0);
}

#[test]
fn history_is_json_and_does_not_request_approval() {
    let fixture = Fixture::new(1);
    let mut output = Vec::new();
    assert_eq!(
        execute(
            fixture.service.as_ref(),
            Operation::History {
                after_sequence: Some(1)
            },
            &mut b"unconsumed".as_slice(),
            &mut output,
            &mut Vec::new(),
        )
        .unwrap(),
        0
    );
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(value["entries"], serde_json::json!([]));
    assert_eq!(count(&fixture.state.histories), 1);
    assert_eq!(count(&fixture.state.permits), 0);
}
