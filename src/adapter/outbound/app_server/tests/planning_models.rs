use super::{
    FakeCodex, PREFERRED_PLANNING_WORKER_MODEL, PlanningThreadLauncher,
    conversation_stream_channel, has_turn_completed, test_adapter_with_fake,
};

#[test]
fn hidden_planning_only_starts_turns_with_an_advertised_medium_model() {
    for (scenario, requested_model, expected_model) in [
        (
            "planning_preferred_model",
            Some(PREFERRED_PLANNING_WORKER_MODEL),
            Some(PREFERRED_PLANNING_WORKER_MODEL),
        ),
        ("planning_default_model", None, Some("gpt-applied")),
        ("planning_unsupported_default_model", None, None),
    ] {
        let fake_codex = FakeCodex::install_with_scenario(scenario, scenario);
        let adapter = test_adapter_with_fake(&fake_codex);
        let (sender, receiver) = conversation_stream_channel();
        let result =
            adapter.run_hidden_planning_thread("/repo", "refresh queue", None, None, sender, None);

        let requests = fake_codex.logged_requests();
        let catalogs: Vec<_> = requests
            .iter()
            .filter(|request| request["method"] == "model/list")
            .collect();
        if requested_model.is_some() {
            assert_eq!(catalogs.len(), 1);
        } else {
            assert_eq!(catalogs.len(), 2);
            assert_eq!(catalogs[1]["params"]["cursor"], "next-page");
        }
        assert!(catalogs[0]["params"]["cursor"].is_null());
        let thread_start = requests
            .iter()
            .find(|request| request["method"] == "thread/start")
            .expect("the app-server should resolve the thread model");
        assert_eq!(thread_start["params"]["model"].as_str(), requested_model);
        assert_eq!(thread_start["params"]["ephemeral"], true);

        let turn_start = requests
            .iter()
            .find(|request| request["method"] == "turn/start");
        if let Some(expected_model) = expected_model {
            result.expect("the advertised model should run");
            let turn_start = turn_start.expect("the supported model should receive a turn");
            assert_eq!(turn_start["params"]["model"], expected_model);
            assert_eq!(turn_start["params"]["effort"], "medium");
            assert!(has_turn_completed(&receiver.try_iter().collect::<Vec<_>>()));
        } else {
            let error = result.expect_err("a configured model without medium must fail");
            assert!(error.to_string().contains("with medium reasoning effort"));
            assert!(turn_start.is_none());
        }
    }
}
