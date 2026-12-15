use super::*;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::adapter::outbound::gateway_kernel_client::KernelValueUpdate;
use crate::composition::gateway_kernel_client_runtime::ClientUpdate;
use crate::composition::gateway_kernel_client_runtime::fixture::{
    GatewayRequest, accepted_operation, conversation, gateway_fixture,
};
use serde_json::json;

fn gateway_app() -> (
    NativeTuiApp,
    mpsc::Sender<ClientUpdate>,
    mpsc::Receiver<GatewayRequest>,
) {
    let (client, updates, requests) =
        gateway_fixture("/repo", vec![("thread-1".into(), conversation("thread-1"))]);
    for value in [
        json!({"type":"sessions","status":"ready","sessions":[
            {"thread_id":"thread-1","title":"Saved history","workspace":"/repo","updated_at_epoch":7}
        ]}),
        json!({"type":"thread_activity","threads":[
            {"thread_id":"thread-1","running":true,"active_turn_id":"turn-1","auto_follow_active":false}
        ]}),
    ] {
        updates
            .send(KernelValueUpdate::Value(value).into())
            .unwrap();
    }
    updates
        .send(KernelValueUpdate::Synchronized.into())
        .unwrap();
    let mut app = NativeTuiApp::new_gateway_kernel_client_for_test(Box::new(client));
    app.dispatch_shell_chrome(ShellChromeEvent::StartupCheckRequested);
    app.run_client_runtime_host_cycle(Instant::now(), 16);
    app.toggle_session_overlay();
    app.open_conversation_shell();
    finish_until(&mut app, |app| {
        matches!(
            &app.conversation.lifecycle.conversation_state,
            ConversationState::Ready(conversation) if conversation.thread_id == "thread-1"
        )
    });
    assert_eq!(
        ready_conversation_mut(&mut app).active_turn_id(),
        Some("turn-1")
    );
    (app, updates, requests)
}

fn finish_until(app: &mut NativeTuiApp, ready: impl Fn(&NativeTuiApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready(app) {
        assert!(
            Instant::now() < deadline,
            "Gateway UI did not reach the expected state"
        );
        for outcome in
            app.runtime
                .client_runtime
                .run_host_cycle(Instant::now(), Duration::from_millis(50), 16)
        {
            let _ = app.apply_native_client_dispatch_outcome(outcome);
        }
    }
}

fn confirm(app: &mut NativeTuiApp) {
    assert!(app.show_turn_steer_confirmation());
    assert!(
        app.handle_turn_steer_confirmation_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
    );
}

#[test]
fn gateway_steering_clears_only_the_confirmed_draft_after_terminal_success() {
    for edit_after_confirmation in [false, true] {
        let (mut app, _updates, requests) = gateway_app();
        ready_conversation_mut(&mut app).composer.input_buffer = "send this steering draft".into();
        confirm(&mut app);
        assert!(app.conversation.pending_turn_steer.is_some());
        let pending = render(&mut app, 100, 24);
        assert!(pending.contains("send this steering draft"), "{pending}");
        assert!(!pending.contains("active turn changed"), "{pending}");
        requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .answer(accepted_operation(71));
        let completion = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(completion.wait);
        assert_eq!(
            ready_conversation_mut(&mut app).composer.input_buffer,
            "send this steering draft",
            "admission alone must keep the draft"
        );
        if edit_after_confirmation {
            app.push_input_character('!');
        }
        let expected_draft = ready_conversation_mut(&mut app)
            .composer
            .input_buffer
            .clone();
        completion.answer(json!({"type":"operation","op_id":71,"state":"done","records":[]}));
        finish_until(&mut app, |app| {
            app.conversation.pending_turn_steer.is_none()
        });
        assert!(app.conversation.pending_turn_steer.is_none());
        let completed = render(&mut app, 100, 24);
        assert!(
            completed.contains("steered into active turn turn-1"),
            "{completed}"
        );
        if edit_after_confirmation {
            assert_eq!(
                ready_conversation_mut(&mut app).composer.input_buffer,
                expected_draft
            );
        } else {
            assert!(
                ready_conversation_mut(&mut app)
                    .composer
                    .input_buffer
                    .is_empty()
            );
            assert!(
                !completed.contains("send this steering draft"),
                "{completed}"
            );
        }
        println!(
            "--- Gateway steering pending ---\n{pending}\n--- Gateway steering complete ---\n{completed}"
        );
    }
}

#[test]
fn gateway_steering_failure_or_unknown_completion_keeps_the_draft() {
    for lost_reply in [false, true] {
        let (mut app, _updates, requests) = gateway_app();
        ready_conversation_mut(&mut app).composer.input_buffer = "keep this steering draft".into();
        confirm(&mut app);
        requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .answer(accepted_operation(81));
        let completion = requests.recv_timeout(Duration::from_secs(2)).unwrap();
        if lost_reply {
            completion
                .reply
                .send(Err(anyhow::anyhow!("fixture lost completion")))
                .unwrap();
        } else {
            completion.answer(json!({"type":"operation","op_id":81,"state":"failed","records":[]}));
        }
        finish_until(&mut app, |app| {
            app.conversation.pending_turn_steer.is_none()
        });
        assert!(app.conversation.pending_turn_steer.is_none());
        assert_eq!(
            ready_conversation_mut(&mut app).composer.input_buffer,
            "keep this steering draft"
        );
        let failed = render(&mut app, 100, 24);
        assert!(failed.contains("keep this steering draft"), "{failed}");
        assert!(failed.contains("steer rejected; draft kept"), "{failed}");
        if lost_reply {
            confirm(&mut app);
            assert!(app.conversation.pending_turn_steer.is_none());
            assert!(
                requests.try_recv().is_err(),
                "an uncertain steering must not be sent with a fresh idempotency key"
            );
        }
        println!("--- Gateway steering failure keeps the draft ---\n{failed}");
    }
}

#[test]
fn gateway_approval_ctrl_c_sends_stop_all_before_the_rejection_reply() {
    let (mut app, updates, requests) = gateway_app();
    updates.send(KernelValueUpdate::Value(json!({"type":"thread_activity","threads":[
        {"thread_id":"thread-1","running":true,"active_turn_id":"turn-1","auto_follow_active":false,
         "approval":{"approval_id":"approval-1","server_request_id":"request-1","summary":"run fixture command","details":[]}}
    ]})).into()).unwrap();
    finish_until(&mut app, NativeTuiApp::approval_overlay_active);
    assert!(app.approval_overlay_active());
    let before = render(&mut app, 100, 24);
    assert!(before.contains("run fixture command"), "{before}");
    app.handle_ctrl_c();
    // The two workers may enter the fake transport in either order. Neither reply has been released.
    let first = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    let second = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    let (approval, stop) = if first.params["command"]["type"] == "decide_approval" {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(
        approval.params["command"],
        json!({"type":"decide_approval","approval_id":"approval-1","server_request_id":"request-1","decision":"decline"})
    );
    assert_eq!(stop.params["command"], json!({"type":"stop_all"}));
    stop.answer(accepted_operation(92));
    finish_until(&mut app, |app| {
        matches!(&app.conversation.lifecycle.conversation_state,
        ConversationState::Ready(conversation) if conversation.status_text.contains("stop operation 92"))
    });
    assert!(
        ready_conversation_mut(&mut app)
            .status_text
            .contains("stop operation 92")
    );
    approval.answer(accepted_operation(91));
    finish_until(&mut app, |app| {
        matches!(&app.conversation.lifecycle.conversation_state,
        ConversationState::Ready(conversation) if conversation.status_text.contains("operation 91"))
    });
    println!("--- Gateway approval before Ctrl+C ---\n{before}");
}
