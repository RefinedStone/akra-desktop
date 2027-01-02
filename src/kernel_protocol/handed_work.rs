//! `hand_over_work` 와 `handed_work` 의 입력 검사이다 (plan 65 C5).
use super::KernelProtocolError;

pub(super) fn valid_attempt_id(attempt_id: &str) -> Result<&str, KernelProtocolError> {
    crate::application::port::outbound::planning_work_order_repository_port::validate_work_order_id(
        attempt_id,
    )
    .map_err(|_| KernelProtocolError::invalid_params("invalid attempt_id"))?;
    Ok(attempt_id)
}

/// 줄인 SHA 는 뒤에 다른 커밋도 가리킬 수 있으므로 전체 SHA 만 받는다.
pub(super) fn valid_start_commit(
    sha: Option<String>,
) -> Result<Option<String>, KernelProtocolError> {
    let valid = sha.as_ref().is_none_or(|sha| {
        matches!(sha.len(), 40 | 64) && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    if valid {
        return Ok(sha);
    }
    Err(KernelProtocolError::invalid_params(
        "start_commit_sha must be a full commit SHA",
    ))
}

#[cfg(test)]
mod tests {
    use crate::kernel_protocol::{KernelCommand, KernelQuery};
    use serde_json::json;

    #[test]
    fn a_request_that_cannot_name_one_attempt_or_one_commit_is_refused() {
        let command = |changes: serde_json::Value| {
            let mut input = json!({
                "type":"hand_over_work","attempt_id":"attempt-1","title":"Add the button",
                "task":"Write the button.","base_branch":"dev","start_commit_sha":"a".repeat(40)
            });
            input
                .as_object_mut()
                .unwrap()
                .extend(changes.as_object().unwrap().clone());
            serde_json::from_value::<KernelCommand>(input)
                .unwrap()
                .into_input("/repo")
        };
        assert!(command(json!({})).is_ok());
        assert!(command(json!({"start_commit_sha":null})).is_ok());
        for wrong in [
            json!({"attempt_id":" "}),
            json!({"attempt_id":"line\nbreak"}),
            json!({"attempt_id":"a".repeat(513)}),
            json!({"title":""}),
            json!({"task":" "}),
            json!({"base_branch":""}),
            json!({"start_commit_sha":""}),
            json!({"start_commit_sha":"abc1234"}),
            json!({"start_commit_sha":"g".repeat(40)}),
        ] {
            assert!(command(wrong.clone()).is_err(), "{wrong}");
        }
        for wrong in [" ", "line\nbreak"] {
            let query: KernelQuery =
                serde_json::from_value(json!({"type":"handed_work","attempt_id":wrong})).unwrap();
            assert!(query.handed_attempt_id().is_err());
        }
    }
}
