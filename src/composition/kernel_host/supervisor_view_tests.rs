use std::sync::mpsc;

use super::{KernelHostInput, KernelHostLoop, KernelIdleClock};
use crate::composition::native_client_runtime::tests::recording_runtime_for_test;

#[test]
fn a_client_attached_before_pool_start_keeps_the_supervisor_view_until_last_detach() {
    let (mut runtime, _turns) = recording_runtime_for_test();
    // The repository kernel registers its workspace before clients can attach.
    runtime.bind_repository_workspace("/repo").unwrap();
    let (_inbox, inputs) = mpsc::channel();
    let mut host = KernelHostLoop::new(runtime, inputs, KernelIdleClock::default());
    let viewing = |host: &KernelHostLoop| host.runtime.supervisor_subscription_for_test();
    assert_eq!(host.runtime.execution_workspace(), Some("/repo"));
    assert_eq!(host.runtime.parallel_view_for_test(), None);
    assert!(!viewing(&host));
    let clock = std::time::Instant::now();
    host.run_cycle(clock, std::time::Duration::ZERO);
    assert_eq!(host.runtime.execution_workspace(), Some("/repo"));

    let (reply, answer) = mpsc::channel();
    assert!(!host.runtime.parallel_mode_enabled());
    host.handle_input(KernelHostInput::Attach { reply });
    let (first_client, _first_events) = answer.recv().expect("the host answers the attach");
    assert!(viewing(&host));
    let inspected = host
        .last_supervisor_inspection
        .expect("the first client gets one supervisor inspection");

    host.runtime.force_parallel_mode_for_test("/repo", true);
    host.sync_parallel_mode();
    assert!(host.parallel.enabled);
    assert!(viewing(&host));

    let (reply, answer) = mpsc::channel();
    host.handle_input(KernelHostInput::Attach { reply });
    let (second_client, _second_events) = answer.recv().expect("the second client attaches");
    host.handle_input(KernelHostInput::Detach {
        client_id: first_client,
    });
    assert!(viewing(&host));
    assert_eq!(host.runtime.execution_workspace(), Some("/repo"));
    host.handle_input(KernelHostInput::Detach {
        client_id: second_client,
    });
    assert!(!viewing(&host));
    assert_eq!(host.runtime.execution_workspace(), Some("/repo"));
    assert!(host.runtime.parallel_mode_enabled());
    host.run_cycle(
        clock + std::time::Duration::from_secs(2),
        std::time::Duration::ZERO,
    );
    assert_eq!(host.runtime.execution_workspace(), Some("/repo"));
    assert!(host.runtime.parallel_mode_enabled());
    assert_eq!(host.runtime.parallel_view_for_test(), None);

    // A client can reattach from another folder of the same repository.
    let (reply, answer) = mpsc::channel();
    host.handle_input(KernelHostInput::Attach { reply });
    let _attached = answer.recv().expect("the host answers the attach");
    assert!(viewing(&host));
    assert_eq!(
        host.last_supervisor_inspection,
        Some(inspected),
        "a recent inspection is reused"
    );
}
