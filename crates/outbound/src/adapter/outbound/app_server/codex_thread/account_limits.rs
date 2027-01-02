//! A full read from the *same* authenticated app-server that will receive the turn. No cache,
//! notification, token count or reset timestamp is a substitute for backend permission.
use crate::application::port::outbound::issue_account_quota_port::IssueAccountQuota;
use crate::domain::delegation::usage::{UsageReading, UsageWindow};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limits {
    ordinary_usage_allowed: Option<bool>,
    rate_limits: Option<Bucket>,
    rate_limits_by_limit_id: Option<CodexBuckets>,
}

#[derive(Deserialize)]
struct CodexBuckets {
    codex: Option<Bucket>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bucket {
    limit_id: Option<String>,
    primary: Option<Window>,
    secondary: Option<Window>,
    spend_control_reached: Option<bool>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    used_percent: u16,
    window_duration_mins: Option<i64>,
    resets_at: Option<i64>,
}

pub(in super::super) fn admission(reply: Value) -> IssueAccountQuota {
    match evaluate(reply) {
        Ok(()) => IssueAccountQuota::Allowed,
        Err(reason) => reason,
    }
}

/// plan 43 §5.5 계량 가드가 견줄 사용량이다. `admission` 과 같은 버킷을 고른다. ChatGPT 계정을 모르면 없다.
pub(in super::super) fn usage_reading(account: &Value, reply: Value) -> Option<UsageReading> {
    let account = &account["account"];
    let (Some(email), Some(plan)) = (account["email"].as_str(), account["planType"].as_str())
    else {
        return None;
    };
    if account["type"] != "chatgpt" {
        return None;
    }
    let limits: Limits = serde_json::from_value(reply).ok()?;
    let (bucket, _) = select_bucket(&limits)?;
    let windows = [
        ("primary", &bucket.primary),
        ("secondary", &bucket.secondary),
    ]
    .into_iter()
    .filter_map(|(slot, window)| {
        window.as_ref().map(|window| UsageWindow {
            slot,
            minutes: window.window_duration_mins,
            resets_at: window.resets_at,
            used_percent: window.used_percent.into(),
        })
    })
    .collect();
    Some(UsageReading {
        account: format!("{:x}", Sha256::digest(format!("{email}\n{plan}"))),
        limit_id: bucket.limit_id.clone().unwrap_or_else(|| "codex".into()),
        windows,
    })
}

// The evaluator's reported windows and admission must select exactly the
// same bucket, including rejection of a contradictory modern codex limit ID.
fn select_bucket(limits: &Limits) -> Option<(&Bucket, bool)> {
    if let Some(bucket) = limits
        .rate_limits_by_limit_id
        .as_ref()
        .and_then(|b| b.codex.as_ref())
    {
        return matches!(bucket.limit_id.as_deref(), None | Some("codex"))
            .then_some((bucket, true));
    }
    limits
        .rate_limits
        .as_ref()
        .filter(|b| b.limit_id.as_deref() == Some("codex"))
        .map(|b| (b, false))
}

#[cfg(any(test, feature = "test-support"))]
pub(in super::super) fn selected_codex_bucket(reply: &Value) -> Option<&Value> {
    let limits: Limits = serde_json::from_value(reply.clone()).ok()?;
    let (_, modern) = select_bucket(&limits)?;
    Some(if modern {
        &reply["rateLimitsByLimitId"]["codex"]
    } else {
        &reply["rateLimits"]
    })
}

fn evaluate(reply: Value) -> Result<(), IssueAccountQuota> {
    use IssueAccountQuota::{Exhausted, Unknown};
    let limits: Limits = serde_json::from_value(reply).map_err(|_| Unknown)?;
    match limits.ordinary_usage_allowed {
        Some(false) => return Err(Exhausted),
        None => return Err(Unknown),
        Some(true) => {}
    }
    let bucket = select_bucket(&limits).ok_or(Unknown)?.0;
    if bucket.spend_control_reached == Some(true) {
        return Err(Exhausted);
    }
    match (&bucket.primary, &bucket.secondary) {
        (None, None) => Err(Unknown),
        (primary, secondary)
            if primary
                .iter()
                .chain(secondary.iter())
                .any(|window| window.used_percent >= 100) =>
        {
            Err(Exhausted)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use IssueAccountQuota::{Allowed, Exhausted, Unknown};
    use serde_json::json;
    #[test]
    fn only_a_fresh_positive_reply_with_remaining_codex_capacity_permits_a_call() {
        let snapshot = |allowed: Value, bucket: &str, used: Value| json!({"ordinaryUsageAllowed":allowed,"rateLimits":{"limitId":bucket,"primary":{"usedPercent":12},"secondary":{"usedPercent":used,"resetsAt":1}}});
        assert_eq!(
            admission(snapshot(json!(true), "codex", json!(45))),
            Allowed
        );
        assert_eq!(
            admission(snapshot(json!(true), "codex", json!(100))),
            Exhausted
        );
        assert_eq!(
            admission(snapshot(json!(false), "codex", json!(0))),
            Exhausted
        );
        assert_eq!(admission(snapshot(Value::Null, "codex", json!(0))), Unknown);
        assert_eq!(admission(snapshot(json!(true), "other", json!(0))), Unknown);
        assert_eq!(
            admission(json!({"ordinaryUsageAllowed":true,"rateLimits":{"limitId":"codex"}})),
            Unknown
        );
        for (used, result) in [(99, Allowed), (100, Exhausted)] {
            assert_eq!(
                admission(json!({
                    "ordinaryUsageAllowed": true,
                    "rateLimits": {"limitId": "other", "primary": {"usedPercent": 0}},
                    "rateLimitsByLimitId": {"codex": {"primary": {"usedPercent": used}}}
                })),
                result
            );
        }
    }

    #[test]
    fn a_usage_reading_uses_the_admission_bucket_and_needs_a_chatgpt_account() {
        let account =
            json!({"account": {"type": "chatgpt", "email": "a@example.com", "planType": "pro"}});
        let reply = json!({
            "rateLimits": {"limitId": "other", "primary": {"usedPercent": 90}},
            "rateLimitsByLimitId": {"codex": {
                "primary": {"usedPercent": 12, "windowDurationMins": 300, "resetsAt": 100},
                "secondary": {"usedPercent": 40, "windowDurationMins": 10080, "resetsAt": 900}
            }}
        });
        let reading = usage_reading(&account, reply.clone()).unwrap();
        assert_eq!(reading.limit_id, "codex");
        assert_eq!(
            reading.windows,
            vec![
                UsageWindow {
                    slot: "primary",
                    minutes: Some(300),
                    resets_at: Some(100),
                    used_percent: 12
                },
                UsageWindow {
                    slot: "secondary",
                    minutes: Some(10080),
                    resets_at: Some(900),
                    used_percent: 40
                },
            ]
        );
        // 지문은 계정만 가린다. 글자를 담지 않는다.
        assert!(!reading.account.contains("example"));
        let other =
            json!({"account": {"type": "chatgpt", "email": "b@example.com", "planType": "pro"}});
        assert_ne!(
            usage_reading(&other, reply.clone()).unwrap().account,
            reading.account
        );
        for account in [
            json!({"account": {"type": "apiKey"}}),
            json!({"account": {"type": "chatgpt", "email": null, "planType": "pro"}}),
            json!({"account": null}),
        ] {
            assert_eq!(usage_reading(&account, reply.clone()), None);
        }
        assert_eq!(
            usage_reading(&account, json!({"rateLimits": {"limitId": "other"}})),
            None
        );
    }
}
