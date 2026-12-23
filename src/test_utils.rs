use serde_json::Value;

// 아래 계층의 시험도 쓰는 도우미는 `akra-platform` 의 `test-support` 에 있다 (plan 50 C2b).
pub(crate) use akra_platform::test_utils::{
    NativeTestTimer, git_command, install_test_runtime_roots, platform_safe_temp_dir,
    process_environment_mutex,
};
pub(crate) use akra_ports::test_utils::vault_binding;

pub(crate) mod instant_replay;
pub(crate) mod kernel_services;
pub(crate) mod pr_review_loopback;

pub(crate) fn json_payload_contains(value: &Value, needle: &str) -> bool {
    match value {
        Value::String(value) => value.contains(needle),
        Value::Array(values) => values
            .iter()
            .any(|value| json_payload_contains(value, needle)),
        Value::Object(values) => values
            .values()
            .any(|value| json_payload_contains(value, needle)),
        _ => false,
    }
}
