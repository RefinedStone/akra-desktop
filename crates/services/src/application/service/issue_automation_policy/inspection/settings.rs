use serde::Serialize;

use crate::domain::issue_automation::policy::IssueAutomationPolicy;

use super::super::provenance::PolicyProvenance;
use super::{
    IssueAutomationPolicyBlocked, IssueAutomationPolicyOrigin, IssueAutomationPolicyOriginScope,
    IssueAutomationPolicyResolution, IssueAutomationPolicyScope, IssueAutomationPolicySetting,
};

pub(super) fn from_policy(
    policy: &IssueAutomationPolicy,
    origins: &PolicyProvenance,
) -> Result<Vec<IssueAutomationPolicySetting>, IssueAutomationPolicyBlocked> {
    let mut settings = Settings {
        rows: Vec::new(),
        origins,
    };
    settings.add(
        "schema_version",
        "Policy schema version",
        &policy.schema_version,
    )?;
    settings.add(
        "binding.github.repository",
        "GitHub repository",
        &policy.binding.github.repository,
    )?;
    settings.add(
        "binding.github.mode",
        "Effective value of the requested autonomy level",
        &policy.binding.github.mode,
    )?;
    if let Some(board) = &policy.binding.github.board {
        settings.add(
            "binding.github.board",
            "GitHub Projects board field and column condition",
            board,
        )?;
        settings.add(
            "feedback.board_field",
            "Permit writes of the board field",
            &policy.feedback.board_field,
        )?;
    }
    if let Some(jira) = &policy.binding.jira {
        settings.add("binding.jira.site_url", "Jira Cloud site", &jira.site_url)?;
        settings.add(
            "binding.jira.cloud_id",
            "Jira Cloud stable ID",
            &jira.cloud_id,
        )?;
        settings.add(
            "binding.jira.project_id",
            "Jira project stable ID",
            &jira.project_id,
        )?;
        settings.add(
            "binding.jira.expected_account_id",
            "Jira account stable ID",
            &jira.expected_account_id,
        )?;
        settings.add("binding.jira.jql", "Jira discovery filter", &jira.jql)?;
        settings.add(
            "binding.jira.mode",
            "Effective value of the requested Jira autonomy level",
            &jira.mode,
        )?;
        settings.add(
            "binding.jira.close_transition",
            "Jira done transition that the user permitted",
            &jira.close_transition,
        )?;
    }
    if let Some(linear) = &policy.binding.linear {
        settings.add(
            "binding.linear.team_id",
            "Linear team stable ID",
            &linear.team_id,
        )?;
        settings.add(
            "binding.linear.expected_viewer_id",
            "Linear account stable ID",
            &linear.expected_viewer_id,
        )?;
        settings.add(
            "binding.linear.mode",
            "Effective value of the requested Linear autonomy level",
            &linear.mode,
        )?;
        settings.add(
            "binding.linear.close_state",
            "Linear done state change that the user permitted",
            &linear.close_state,
        )?;
    }
    settings.add(
        "authority.autonomy_cap",
        "Autonomy level limit",
        &policy.authority.autonomy_cap,
    )?;
    settings.add(
        "labels.auto",
        "Label that requests automatic processing",
        &policy.labels.auto,
    )?;
    settings.add(
        "labels.gated",
        "Label that requests gated processing",
        &policy.labels.gated,
    )?;
    settings.add(
        "labels.manual",
        "Label that requests manual processing",
        &policy.labels.manual,
    )?;
    settings.add("labels.hold", "Hold label", &policy.labels.hold)?;
    settings.add(
        "select.mode",
        "How issues are selected",
        &policy.select.mode,
    )?;
    settings.add(
        "select.labels_any",
        "Selection labels",
        &policy.select.labels_any,
    )?;
    settings.add(
        "select.trusted_actors",
        "Stable IDs of trusted actors",
        &policy.select.trusted_actors,
    )?;
    settings.add(
        "select.comment_commands",
        "Read comment commands of trusted actors",
        &policy.select.comment_commands,
    )?;
    settings.add(
        "classify.rule",
        "Order of the risk rules",
        &policy.classify.rule,
    )?;
    for (mode, mode_label, risks) in [
        ("propose", "Propose", &policy.gates.propose),
        ("gated", "Gated", &policy.gates.gated),
        ("auto", "Auto", &policy.gates.auto),
    ] {
        for (risk, risk_label, gates) in [
            ("low", "Low", &risks.low),
            ("normal", "Normal", &risks.normal),
            ("high", "High", &risks.high),
        ] {
            for (gate, gate_label, action) in [
                ("start", "Start", gates.start),
                ("spec", "Specification", gates.spec),
                ("plan", "Plan", gates.plan),
                ("delivery", "Delivery", gates.delivery),
                ("merge", "Merge", gates.merge),
            ] {
                settings.add(
                    &format!("gates.{mode}.{risk}.{gate}"),
                    &format!("{mode_label} · {risk_label} · {gate_label} gate"),
                    &action,
                )?;
            }
        }
    }
    settings.add(
        "timeouts.start",
        "Start time limit",
        &format!("{}s", policy.timeouts.start_seconds),
    )?;
    settings.add(
        "timeouts.remind_before",
        "Reminder time before the start",
        &format!("{}s", policy.timeouts.remind_before_seconds),
    )?;
    settings.add(
        "budget.max_running",
        "Limit of concurrent runs",
        &policy.budget.max_running,
    )?;
    settings.add(
        "budget.max_started_per_day",
        "Limit of starts per day",
        &policy.budget.max_started_per_day,
    )?;
    settings.add(
        "budget.max_attempts",
        "Limit of attempts",
        &policy.budget.max_attempts,
    )?;
    settings.add(
        "feedback.comment",
        "Permit writes of comments",
        &policy.feedback.comment,
    )?;
    settings.add(
        "arbiter.min_confidence",
        "Minimum confidence of the arbiter (1/10,000)",
        &policy.arbiter.min_confidence,
    )?;
    settings.add(
        "arbiter.max_running",
        "Limit of concurrent arbiter calls",
        &policy.arbiter.max_running,
    )?;
    settings.add(
        "arbiter.max_started_per_day",
        "Limit of arbiter calls per day",
        &policy.arbiter.max_started_per_day,
    )?;
    settings.add(
        "arbiter.timeout_seconds",
        "Time limit of an arbiter call (s)",
        &policy.arbiter.timeout_seconds,
    )?;
    settings.add(
        "feedback.labels",
        "Permit writes of labels",
        &policy.feedback.labels,
    )?;
    settings.add(
        "feedback.transition",
        "Permit writes of state transitions",
        &policy.feedback.transition,
    )?;
    settings.add(
        "feedback.telegram",
        "Permit Telegram notifications",
        &policy.feedback.telegram,
    )?;
    settings.add(
        "close.when",
        "When the external issue is closed",
        &policy.close.when,
    )?;
    settings.add(
        "protection.paths",
        "Protected paths",
        &policy.protection.paths,
    )?;
    settings.add(
        "human_required.rules",
        "Built-in conditions that need a person",
        &policy.human_required.rules,
    )?;
    settings.add(
        "human_required.additional",
        "Additional conditions that need a person",
        &policy.human_required.additional,
    )?;
    Ok(settings.rows)
}

struct Settings<'a> {
    rows: Vec<IssueAutomationPolicySetting>,
    origins: &'a PolicyProvenance,
}

impl Settings<'_> {
    fn add<T: Serialize>(
        &mut self,
        key: &str,
        label: &str,
        value: &T,
    ) -> Result<(), IssueAutomationPolicyBlocked> {
        // 검증한 효과값만 표시 문자열로 만든다. 입력 TOML, 주석, 실패 원문은 들어오지 않는다.
        let value =
            serde_json::to_string_pretty(value).map_err(|_| IssueAutomationPolicyBlocked {
                scope: IssueAutomationPolicyScope::Effective,
                field: "policy",
                reason: "canonical_encoding_failed",
            })?;
        let origin = self.origins.for_field(key);
        self.rows.push(IssueAutomationPolicySetting {
            key: key.to_owned(),
            label: label.to_owned(),
            value,
            origins: origin
                .scopes
                .into_iter()
                .map(|scope| IssueAutomationPolicyOrigin {
                    scope,
                    label: scope_label(scope).to_owned(),
                })
                .collect(),
            resolution: origin.resolution,
            resolution_summary: resolution_summary(origin.resolution).to_owned(),
        });
        Ok(())
    }
}

fn scope_label(scope: IssueAutomationPolicyOriginScope) -> &'static str {
    match scope {
        IssueAutomationPolicyOriginScope::Builtin => "Built-in default",
        IssueAutomationPolicyOriginScope::User => "User policy",
        IssueAutomationPolicyOriginScope::Project => "Repository policy",
    }
}

fn resolution_summary(resolution: IssueAutomationPolicyResolution) -> &'static str {
    match resolution {
        IssueAutomationPolicyResolution::Default => "Uses the built-in default.",
        IssueAutomationPolicyResolution::Derived => {
            "Makes the default selection from the final names of the automatic, gated, and manual labels."
        }
        IssueAutomationPolicyResolution::Override => {
            "Uses the set value that has the highest priority."
        }
        IssueAutomationPolicyResolution::Minimum => {
            "Uses the smaller of the built-in or user limit and the repository limit."
        }
        IssueAutomationPolicyResolution::Maximum => {
            "Uses the larger of the user minimum and the repository limit."
        }
        IssueAutomationPolicyResolution::And => {
            "On only if the built-in or user permission and the repository setting both permit it."
        }
        IssueAutomationPolicyResolution::Intersection => {
            "Keeps only actors that are in the built-in or user trust list and also in the repository list."
        }
        IssueAutomationPolicyResolution::Union => {
            "Adds the user and repository items to the built-in value and removes duplicates."
        }
        IssueAutomationPolicyResolution::Cap => {
            "Limits the requested level to the effective autonomy limit."
        }
    }
}
