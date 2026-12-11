use std::sync::mpsc;

use super::{
    KernelHostInput, KernelHostLoop, KernelIdleClock, NativeClientEvent, ParallelViewState,
};
use crate::composition::native_client_runtime::tests::recording_runtime_for_test;

#[test]
fn a_client_attached_before_pool_start_keeps_the_supervisor_view_until_last_detach() {
    let (mut runtime, _turns) = recording_runtime_for_test();
    // The repository kernel registers its workspace before clients can attach.
    let _ =
        runtime.dispatch_client_event(NativeClientEvent::ParallelViewChanged(ParallelViewState {
            workspace_directory: "/repo".to_string(),
            supervisor_view_active: false,
        }));
    let (_inbox, inputs) = mpsc::channel();
    let mut host = KernelHostLoop::new(runtime, inputs, KernelIdleClock::default());
    let viewing = |host: &KernelHostLoop| {
        host.runtime
            .parallel_view_for_test()
            .is_some_and(|view| view.supervisor_view_active)
    };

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
    host.handle_input(KernelHostInput::Detach {
        client_id: second_client,
    });
    assert!(!viewing(&host));
    assert!(host.runtime.parallel_mode_enabled());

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
