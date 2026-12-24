use super::*;
use crate::domain::kernel_event::KernelEvent;

#[test]
fn host_fact_keeps_execution_metadata_and_omits_private_capabilities_and_contents() {
    let event = sample_task_verification_event();
    event.validate().unwrap();
    let record = KernelEvent::task_evidence(&event);
    assert_eq!(record.task_evidence_event_id(), Some(event.event_id()));
    assert_eq!(record.issue_work_event_id(), None);
    assert_eq!(record.op_id(), None);
    assert_eq!(record.thread_id(), "");
    let encoded = serde_json::to_value(&record).unwrap();
    assert_eq!(encoded["kind"], "task_verification_finished");
    assert_eq!(
        encoded["verification"]["result"]["observation"]["outcome"]["exit_code"],
        0
    );
    assert_eq!(
        encoded["verification"]["result"]["observation"]["stdout"]["size_bytes"],
        0
    );
    for private in [
        "request_id",
        "slot_id",
        "lease_generation",
        "session_key",
        "owner_token",
        "run_token",
        "artifact_path",
        "argv",
        "private-session",
        "private-request",
        "private-slot",
    ] {
        assert!(!encoded.to_string().contains(private), "{private}");
    }
    assert_eq!(
        serde_json::from_value::<KernelEvent>(encoded).unwrap(),
        record
    );
}
