use crate::application::port::outbound::issue_automation_policy_source_port::{
    IssueAutomationPolicySourceDocument, IssueAutomationPolicySourceRead,
    IssueAutomationPolicySourceSnapshot,
};

use super::{
    IssueAutomationPolicyBlocked, IssueAutomationPolicyFile, IssueAutomationPolicyFileScope,
    IssueAutomationPolicyFileStatus, IssueAutomationPolicyInspection,
    IssueAutomationPolicyInspectionBlocked, IssueAutomationPolicyOrigin,
    IssueAutomationPolicyOriginScope, IssueAutomationPolicyResolution, IssueAutomationPolicyScope,
    IssueAutomationPolicySetting, resolve_with_provenance,
};

mod settings;

pub(super) fn inspect(
    workspace_dir: &str,
    snapshot: IssueAutomationPolicySourceSnapshot,
) -> IssueAutomationPolicyInspection {
    let files = vec![
        file_view(IssueAutomationPolicyFileScope::User, &snapshot.user),
        file_view(IssueAutomationPolicyFileScope::Project, &snapshot.project),
    ];
    let resolved = (|| {
        let user = contents(&snapshot.user, IssueAutomationPolicyScope::User)?;
        let project = contents(&snapshot.project, IssueAutomationPolicyScope::Project)?;
        let (resolved, origins) = resolve_with_provenance(user, project)?;
        let settings = settings::from_policy(&resolved.policy, &origins)?;
        Ok::<_, IssueAutomationPolicyBlocked>((resolved.version, settings))
    })();
    match resolved {
        Ok((version, settings)) => IssueAutomationPolicyInspection::Ready {
            workspace: workspace_dir.to_owned(),
            version,
            settings,
            files,
        },
        Err(error) => IssueAutomationPolicyInspection::PolicyBlocked {
            workspace: workspace_dir.to_owned(),
            blocked: blocked_view(error),
            files,
        },
    }
}

fn contents(
    document: &IssueAutomationPolicySourceDocument,
    scope: IssueAutomationPolicyScope,
) -> Result<Option<&str>, IssueAutomationPolicyBlocked> {
    match &document.read {
        IssueAutomationPolicySourceRead::Missing => Ok(None),
        IssueAutomationPolicySourceRead::Contents(contents) => Ok(Some(contents)),
        IssueAutomationPolicySourceRead::Unavailable => {
            Err(IssueAutomationPolicyBlocked::unreadable(scope))
        }
    }
}

fn file_view(
    scope: IssueAutomationPolicyFileScope,
    document: &IssueAutomationPolicySourceDocument,
) -> IssueAutomationPolicyFile {
    let status = match &document.read {
        IssueAutomationPolicySourceRead::Missing => IssueAutomationPolicyFileStatus::Missing,
        IssueAutomationPolicySourceRead::Contents(_) => IssueAutomationPolicyFileStatus::Readable,
        IssueAutomationPolicySourceRead::Unavailable => {
            IssueAutomationPolicyFileStatus::Unavailable
        }
    };
    // 상대 경로나 손실 변환된 경로를 파일 열기의 근거로 쓰지 않는다.
    let path = document
        .location
        .as_ref()
        .filter(|path| path.is_absolute())
        .and_then(|path| path.to_str())
        .map(str::to_owned);
    let open_target =
        (path.is_some() && status != IssueAutomationPolicyFileStatus::Unavailable).then_some(scope);
    IssueAutomationPolicyFile {
        scope,
        label: match scope {
            IssueAutomationPolicyFileScope::User => "User automation policy",
            IssueAutomationPolicyFileScope::Project => "Repository automation policy",
        }
        .to_owned(),
        path,
        status,
        open_target,
    }
}

fn blocked_view(error: IssueAutomationPolicyBlocked) -> IssueAutomationPolicyInspectionBlocked {
    let summary = match error.reason {
        "source_unavailable" => "The automation policy file could not be read safely.",
        "invalid_toml_or_shape" => {
            "The TOML syntax or the structure of the automation policy is not correct."
        }
        "unsupported_version" => "This version of the automation policy is not supported.",
        "must_precede_start" => {
            "The reminder time before the start must be shorter than the start time limit."
        }
        "integration_requires_transition" => {
            "To close after the merge, you must also permit writes of state transitions."
        }
        "action_not_allowed_for_gate_or_mode" => {
            "This action is not permitted for that autonomy level or gate."
        }
        "canonical_encoding_failed" => {
            "The effective values of the automation policy could not be prepared for display."
        }
        _ => {
            "A value of the automation policy does not have a supported format or is not in the limits."
        }
    };
    let (next_summary, file_scopes) = match error.scope {
        IssueAutomationPolicyScope::User => (
            if error.reason == "source_unavailable" {
                "Check the location and the file access of the user automation policy, then load it again."
            } else {
                "Correct this setting in the user automation policy file, then load it again."
            },
            vec![IssueAutomationPolicyFileScope::User],
        ),
        IssueAutomationPolicyScope::Project => (
            if error.reason == "source_unavailable" {
                "Check the location and the file access of the repository automation policy, then load it again."
            } else {
                "Correct this setting in the repository automation policy file, then load it again."
            },
            vec![IssueAutomationPolicyFileScope::Project],
        ),
        IssueAutomationPolicyScope::Effective => (
            "Check this setting and the inherited values in the user policy and in the repository policy, then load them again.",
            vec![
                IssueAutomationPolicyFileScope::User,
                IssueAutomationPolicyFileScope::Project,
            ],
        ),
    };
    IssueAutomationPolicyInspectionBlocked {
        scope: error.scope,
        field: error.field,
        reason: error.reason,
        summary: summary.to_owned(),
        next_summary: next_summary.to_owned(),
        file_scopes,
    }
}

#[cfg(test)]
mod tests;
