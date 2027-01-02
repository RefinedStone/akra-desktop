use super::codex_runtime_capabilities;
use crate::adapter::outbound::app_server::CodexAppServerAdapter;
use crate::application::port::outbound::interactive_turn_runtime_port::{
    ConversationRuntimeCapabilities, InteractiveTurnRuntimePort, RuntimeFeatureSupport,
};

#[test]
fn runtime_capabilities_codex_manifest_matches_schema_and_does_not_probe_a_server() {
    let adapter = CodexAppServerAdapter::new("capability-contract", "test");
    let manifest = adapter.runtime_capabilities();
    assert_eq!(manifest, codex_runtime_capabilities());
    assert_eq!(manifest.contract_version, 3);
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../../schema/codex_app_server_protocol.v2.schemas.json"
    ))
    .unwrap();
    assert_eq!(
        manifest.protocol_baseline,
        Some(format!(
            "{} / {}",
            schema["version"].as_str().unwrap(),
            schema["x-source-cli-version"].as_str().unwrap()
        ))
    );
    assert_eq!(manifest.observed_runtime_version, None);
    assert_eq!(manifest.runtime_namespace, "codex-app-server");
    for feature in [
        &manifest.start,
        &manifest.resume,
        &manifest.interrupt,
        &manifest.steer,
        &manifest.approval,
        &manifest.usage,
    ] {
        assert!(
            matches!(feature, RuntimeFeatureSupport::Supported { scope, limitations }
            if !scope.is_empty() && !limitations.is_empty())
        );
    }
    assert!(
        matches!(&manifest.auxiliary_title, RuntimeFeatureSupport::Unsupported { reason }
        if reason.contains("tool-less"))
    );
    assert!(
        matches!(&manifest.auxiliary_next_prompt, RuntimeFeatureSupport::Unsupported { reason }
        if reason.contains("tool-less") && reason.contains("prediction route"))
    );
    let encoded = serde_json::to_string(&manifest).unwrap();
    assert_eq!(
        serde_json::from_str::<ConversationRuntimeCapabilities>(&encoded).unwrap(),
        manifest
    );
}

#[test]
fn runtime_capabilities_next_prompt_declaration_survives_dto_and_is_absent_in_v2() {
    let mut encoded = serde_json::to_value(codex_runtime_capabilities()).unwrap();
    assert_eq!(encoded["auxiliary_next_prompt"]["support"], "unsupported");
    assert_eq!(
        serde_json::to_value(ConversationRuntimeCapabilities::default()).unwrap()["auxiliary_next_prompt"]
            ["support"],
        "not_declared"
    );

    // An older manifest has no next-prompt declaration; its title support is not a fallback.
    encoded["contract_version"] = serde_json::json!(2);
    encoded
        .as_object_mut()
        .unwrap()
        .remove("auxiliary_next_prompt");
    let legacy: ConversationRuntimeCapabilities = serde_json::from_value(encoded).unwrap();
    assert_eq!(legacy.contract_version, 2);
    assert!(matches!(
        legacy.auxiliary_next_prompt,
        RuntimeFeatureSupport::NotDeclared { .. }
    ));
    assert!(matches!(
        legacy.auxiliary_title,
        RuntimeFeatureSupport::Unsupported { .. }
    ));
}

#[test]
fn runtime_capabilities_unsupported_and_undeclared_remain_distinct_on_the_wire() {
    let unsupported = RuntimeFeatureSupport::Unsupported {
        reason: "fixture engine does not report token usage".to_string(),
    };
    let value = serde_json::to_value(&unsupported).unwrap();
    assert_eq!(value["support"], "unsupported");
    assert_eq!(
        serde_json::from_value::<RuntimeFeatureSupport>(value).unwrap(),
        unsupported
    );
    assert_eq!(
        serde_json::to_value(RuntimeFeatureSupport::not_declared()).unwrap()["support"],
        "not_declared"
    );
}
