use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use super::{DotChoices, DotSettings, Effect, EndReason};

pub(crate) const CHAT: &str = "chatgpt_chat";
pub(crate) const CODEX: &str = "codex_thread";
pub(crate) const OPENAI_TEXT: &str = "openai_text";
/// dot 메시지 방에 맡기는 백엔드이다 (plan 43). 저장소의 내용을 클라우드로 보내므로 사용자와 저장소가 모두 켜야 한다.
pub(crate) const DOT_ROOM: &str = "dot_room";
/// 지금 정책이 `dot_room` 을 켜지 않았다 (또는 dots 계정을 확인하지 못했다). 장애가 아니다: 기다리던 작업은 보내기 전
/// 검사가 사람에게 넘기고, 다른 경로로 보내지 않는다 (§5.4.1).
pub(crate) const DOT_BACKEND_DISABLED: &str = "dot_backend_disabled";
pub(crate) const DEFAULT_DEADLINE_MS: i64 = 30 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Route {
    pub revision: String,
    pub backends: Vec<Backend>,
    pub fall_back_on: Vec<EndReason>,
    pub deadline_ms: i64,
    pub effect: Effect,
    pub max_running: u32,
    pub max_started_per_day: u32,
    #[serde(default)]
    pub requires_defensive_isolation: bool,
    #[serde(default)]
    pub pr_comments_allowed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Backend {
    pub name: String,
    pub kind: String,
    pub model: Option<String>,
    pub max_concurrent: u32,
    #[serde(default)]
    pub max_resumes: Option<u32>,
    /// `dot_room` 이 제출 때 묶는 값이다. 다른 종류는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dot: Option<DotRoute>,
}

/// `dot_room` 경로의 값이다. 작업과 함께 장부에 남아, 보내기 전에 지금 정책과 견준다 (plan 43 §5.4, §5.4.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DotRoute {
    pub dot_id: String,
    pub workspace: String,
    pub subagent_model: String,
    pub subagent_effort: String,
    /// dots 가 보낼 때 쓰는 자격 증명의 계정 지문(hex)이다. 정책 파일에는 없고, 제출할 때 composition 이 채운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// 보낼 때 고를 수 있는 모델과 effort 이다 (plan 45 §5.1). 비었으면 기본값 하나이다. 결속 비교에는 들지 않는다:
    /// 줄의 일은 고른 값이 아직 목록에 있는지만 본다 (§5.3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagent_models: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagent_efforts: Vec<String>,
}

impl DotRoute {
    pub(crate) fn choices(&self) -> DotChoices {
        let or_default = |list: &[String], default: &str| {
            if list.is_empty() {
                vec![default.to_owned()]
            } else {
                list.to_vec()
            }
        };
        DotChoices {
            models: or_default(&self.subagent_models, &self.subagent_model),
            efforts: or_default(&self.subagent_efforts, &self.subagent_effort),
            default_model: self.subagent_model.clone(),
            default_effort: self.subagent_effort.clone(),
        }
    }

    /// 빈 칸을 기본값으로 채운다. 목록에 없는 값은 거절한다: 다른 값으로 바꾸어 보내지 않는다 (§5.2).
    pub(crate) fn resolve(&self, requested: &DotSettings) -> Result<DotSettings> {
        let resolved = DotSettings {
            model: Some(
                requested
                    .model
                    .clone()
                    .unwrap_or_else(|| self.subagent_model.clone()),
            ),
            effort: Some(
                requested
                    .effort
                    .clone()
                    .unwrap_or_else(|| self.subagent_effort.clone()),
            ),
        };
        ensure!(self.allows(&resolved), "dot_settings_not_allowed");
        Ok(resolved)
    }

    /// 값이 지금 목록에 있다. 빈 칸은 기본값이므로 늘 있다.
    pub(crate) fn allows(&self, settings: &DotSettings) -> bool {
        let choices = self.choices();
        settings
            .model
            .as_ref()
            .is_none_or(|model| choices.models.contains(model))
            && settings
                .effort
                .as_ref()
                .is_none_or(|effort| choices.efforts.contains(effort))
    }

    /// 이 경로 값 (계정의 지문, dot, 작업공간, 기본값, 목록) 의 판이다 (plan 45 §5.2). 식별자를 드러내지 않는다.
    pub(crate) fn target_version(&self) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(serde_json::to_vec(self).unwrap_or_default());
        digest[..8]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// 목록을 뺀 결속 값이 같다 (plan 43 §5.4.1).
    pub(crate) fn same_binding(&self, other: &Self) -> bool {
        let bound = |route: &Self| Self {
            subagent_models: Vec::new(),
            subagent_efforts: Vec::new(),
            ..route.clone()
        };
        bound(self) == bound(other)
    }
}

impl Default for Route {
    fn default() -> Self {
        Self {
            revision: "builtin-v1".into(),
            backends: vec![Backend {
                name: CHAT.into(),
                kind: CHAT.into(),
                model: None,
                max_concurrent: 1,
                max_resumes: None,
                dot: None,
            }],
            fall_back_on: vec![
                EndReason::Unavailable,
                EndReason::Quota,
                EndReason::Transient,
                EndReason::Interrupted,
            ],
            deadline_ms: DEFAULT_DEADLINE_MS,
            effect: Effect::ReadOnly,
            max_running: 2,
            max_started_per_day: 20,
            requires_defensive_isolation: false,
            pr_comments_allowed: false,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PolicyFile {
    pub schema_version: Option<u32>,
    #[serde(default)]
    pub backend: BTreeMap<String, BackendFile>,
    #[serde(default)]
    pub feature: BTreeMap<String, FeatureFile>,
    #[serde(default)]
    pub budget: BudgetFile,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackendFile {
    pub kind: Option<String>,
    pub enabled: Option<bool>,
    pub model: Option<String>,
    pub tool_access: Option<ToolAccess>,
    pub session: Option<Session>,
    pub sandbox: Option<String>,
    pub max_concurrent: Option<u32>,
    pub max_resumes: Option<u32>,
    /// `dot_room` 의 값이다. 사용자 정책에만 둔다 (plan 43 §5.4).
    pub dot: Option<String>,
    pub workspace: Option<String>,
    pub subagent_model: Option<String>,
    pub subagent_effort: Option<String>,
    /// 보낼 때 고를 수 있는 값이다 (plan 45 §5.1). 기본값을 담아야 한다.
    pub subagent_models: Option<Vec<String>>,
    pub subagent_efforts: Option<Vec<String>>,
}

impl BackendFile {
    fn has_dot_settings(&self) -> bool {
        self.dot.is_some()
            || self.workspace.is_some()
            || self.subagent_model.is_some()
            || self.subagent_effort.is_some()
            || self.subagent_models.is_some()
            || self.subagent_efforts.is_some()
    }
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolAccess {
    None,
    LocalRead,
    Tunnel,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Session {
    New,
    Temporary,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    Off,
    Observe,
    On,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FeatureFile {
    pub mode: Option<Mode>,
    pub route: Option<Vec<String>>,
    pub fall_back_on: Option<Vec<EndReason>>,
    pub deadline: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BudgetFile {
    pub max_running: Option<u32>,
    pub max_started_per_day: Option<u32>,
}

/// 작업공간을 모르는 경로이다 (시험용). `dot_room` 은 작업공간 하나에서만 쓰므로 이 경로에는 들지 않는다.
#[cfg(test)]
pub(crate) fn resolve(
    user: PolicyFile,
    repo: PolicyFile,
    feature: &str,
    revision: String,
) -> Result<Route> {
    resolve_for(user, repo, feature, revision, &|_| false)
}

/// `is_this_workspace` 는 사용자 정책이 적은 작업공간 경로가 이 저장소의 작업공간과 같은 실제 폴더인지 답한다.
/// 확인하지 못하면 false 이다. `dot_room` 은 true 일 때만 경로에 든다 (plan 43 §5.4).
pub(crate) fn resolve_for(
    user: PolicyFile,
    repo: PolicyFile,
    feature: &str,
    revision: String,
    is_this_workspace: &dyn Fn(&str) -> bool,
) -> Result<Route> {
    let assessment = feature == super::ISSUE_ASSESSMENT_FEATURE;
    let mut route = Route {
        requires_defensive_isolation: feature == "pr_review",
        ..Route::default()
    };
    if assessment {
        route.max_running = 1;
        route.max_started_per_day = 5;
        route.deadline_ms = 180_000;
        route.fall_back_on.clear();
    }
    for file in [&user, &repo] {
        ensure!(
            file.schema_version.is_none_or(|version| version == 1),
            "unsupported schema_version"
        );
        for (name, backend) in &file.backend {
            let kind = backend
                .kind
                .as_deref()
                .or_else(|| {
                    user.backend
                        .get(name)
                        .and_then(|backend| backend.kind.as_deref())
                })
                .unwrap_or(name);
            ensure!(is_backend_kind(kind), "unknown backend kind");
            ensure!(
                kind == DOT_ROOM || !backend.has_dot_settings(),
                "dot settings belong to a dot_room backend"
            );
            ensure!(
                backend
                    .tool_access
                    .as_ref()
                    .is_none_or(|access| match kind {
                        CODEX => *access == ToolAccess::LocalRead,
                        _ => *access == ToolAccess::None,
                    }),
                "tool access is unsupported"
            );
            ensure!(
                backend
                    .session
                    .as_ref()
                    .is_none_or(|session| *session == Session::New),
                "temporary sessions are unsupported"
            );
            ensure!(
                backend
                    .sandbox
                    .as_deref()
                    .is_none_or(|sandbox| sandbox == "read-only"),
                "only the read-only sandbox is supported"
            );
            ensure!(
                backend.max_resumes.is_none_or(|limit| limit <= 2),
                "recovery limit exceeds backend maximum"
            );
        }
    }
    ensure!(
        repo.backend
            .values()
            .all(|backend| !backend.has_dot_settings()),
        "repository cannot set dot settings"
    );
    // 한 dot 의 동시 수와 하루 상한을 설정 이름으로 나눠 피하지 못하게 dot_room 설정은 하나만 둔다.
    ensure!(
        user.backend
            .values()
            .filter(|backend| backend.kind.as_deref() == Some(DOT_ROOM))
            .count()
            + usize::from(
                user.backend
                    .get(DOT_ROOM)
                    .is_some_and(|backend| backend.kind.is_none())
            )
            <= 1,
        "only one dot_room backend is allowed"
    );
    route.revision = revision;
    let user_feature = user.feature.get(feature);
    let repo_feature = repo.feature.get(feature);
    let user_mode = user_feature.and_then(|f| f.mode).unwrap_or(Mode::On);
    let mode = repo_feature.and_then(|f| f.mode).unwrap_or(user_mode);
    route.pr_comments_allowed = feature == "pr_review" && mode == Mode::On;
    ensure!(
        mode <= user_mode
            && (mode == Mode::On || (feature == "pr_review" && mode == Mode::Observe)),
        "feature cannot dispatch"
    );
    let draft = feature == super::ISSUE_DRAFT_REVIEW_FEATURE;
    let codex_only = draft || assessment;
    let defaults = [if codex_only { CODEX } else { CHAT }.to_owned()];
    let user_order = user_feature
        .and_then(|f| f.route.as_deref())
        .unwrap_or(&defaults);
    let order = repo_feature
        .and_then(|f| f.route.as_deref())
        .unwrap_or(user_order);
    ensure!(order.len() <= 16, "route may contain at most 16 backends");
    ensure!(
        !assessment || order.len() == 1,
        "issue assessment requires exactly one backend"
    );
    route.backends.clear();
    for name in order {
        let user_backend = user.backend.get(name);
        let repo_backend = repo.backend.get(name);
        let enabled = user_backend
            .and_then(|b| b.enabled)
            .unwrap_or(name == CHAT || codex_only && name == CODEX);
        ensure!(
            !repo_backend.and_then(|b| b.enabled).unwrap_or(false) || enabled,
            "repository cannot enable a backend"
        );
        ensure!(
            user_order.contains(name),
            "repository cannot add a backend to the user route"
        );
        if !enabled || repo_backend.and_then(|b| b.enabled) == Some(false) {
            continue;
        }
        let kind = user_backend.and_then(|b| b.kind.as_deref()).unwrap_or(name);
        let dot = if kind == DOT_ROOM {
            // 일반 위임만 쓴다. PR 리뷰, 이슈 초안, 이슈 평가는 dot 의 답을 받는 틀이 다르다.
            ensure!(
                feature == "manual",
                "dot_room is only for manual delegation"
            );
            // 저장소의 내용을 클라우드로 보낸다. 백엔드 이름의 기본값과 상관없이, 사용자와 저장소가 모두 `enabled = true`
            // 를 적어야 경로에 든다 (plan 43 §5.4, plan 29 원칙 8).
            if user_backend.and_then(|b| b.enabled) != Some(true)
                || repo_backend.and_then(|b| b.enabled) != Some(true)
            {
                continue;
            }
            ensure!(
                user_backend
                    .and_then(|b| b.max_concurrent)
                    .is_none_or(|limit| limit == 1),
                "dot_room runs one task at a time"
            );
            let dot = dot_route(user_backend)?;
            // 작업공간 하나만: 사용자 정책이 적은 작업공간이 아니면 이 경로에 넣지 않는다.
            if !is_this_workspace(&dot.workspace) {
                continue;
            }
            Some(dot)
        } else {
            None
        };
        ensure!(
            kind != OPENAI_TEXT || feature == "pr_review",
            "model-only review backend is scoped to PR review"
        );
        ensure!(!draft || kind == CODEX, "issue draft review requires Codex");
        ensure!(
            !assessment || kind == CODEX,
            "issue assessment requires Codex"
        );
        ensure!(
            repo_backend
                .and_then(|b| b.kind.as_deref())
                .is_none_or(|value| value == kind),
            "repository cannot change backend kind"
        );
        let max_concurrent = user_backend.and_then(|b| b.max_concurrent).unwrap_or(1);
        let model = user_backend
            .and_then(|b| b.model.clone())
            .filter(|value| !value.is_empty());
        ensure!(
            kind != OPENAI_TEXT
                || model.as_ref().is_some_and(|v| v.len() <= 128
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))),
            "model-only review requires an explicit model ID"
        );
        ensure!(
            repo_backend
                .and_then(|b| b.model.as_ref())
                .is_none_or(|value| Some(value) == model.as_ref()),
            "repository cannot change backend model"
        );
        ensure!(
            !route.backends.iter().any(|backend| backend.name == *name),
            "duplicate route backend"
        );
        let max_resumes = repo_backend
            .and_then(|b| b.max_resumes)
            .map(|limit| {
                cap(
                    user_backend.and_then(|b| b.max_resumes).unwrap_or(2),
                    Some(limit),
                )
            })
            .transpose()?
            .or_else(|| user_backend.and_then(|b| b.max_resumes));
        route.backends.push(Backend {
            name: name.clone(),
            kind: kind.into(),
            model,
            max_concurrent: cap(max_concurrent, repo_backend.and_then(|b| b.max_concurrent))?,
            // An arbiter attempt is a single durable reservation. Recovery and fallback
            // must not silently spend another model call for the same decision basis.
            max_resumes: if assessment { Some(0) } else { max_resumes },
            dot,
        });
    }
    ensure!(!route.backends.is_empty(), "no enabled route");
    route.max_running = cap(
        user.budget.max_running.unwrap_or(route.max_running),
        repo.budget.max_running,
    )?;
    route.max_started_per_day = cap(
        user.budget
            .max_started_per_day
            .unwrap_or(route.max_started_per_day),
        repo.budget.max_started_per_day,
    )?;
    if let Some(reasons) = repo_feature
        .and_then(|f| f.fall_back_on.clone())
        .or_else(|| user_feature.and_then(|f| f.fall_back_on.clone()))
    {
        route.fall_back_on = reasons;
    }
    if assessment {
        ensure!(
            [user_feature, repo_feature].iter().all(|feature| {
                feature
                    .and_then(|feature| feature.fall_back_on.as_ref())
                    .is_none_or(Vec::is_empty)
            }),
            "issue assessment does not support fallback"
        );
    }
    let user_deadline_ms = user_feature
        .and_then(|feature| feature.deadline.as_deref())
        .map(parse_deadline)
        .transpose()?;
    if let Some(deadline) = repo_feature
        .and_then(|f| f.deadline.as_deref())
        .or_else(|| user_feature.and_then(|f| f.deadline.as_deref()))
    {
        let effective = parse_deadline(deadline)?;
        ensure!(
            !assessment || effective <= user_deadline_ms.unwrap_or(route.deadline_ms),
            "repository cannot increase the issue assessment deadline"
        );
        route.deadline_ms = effective;
    }
    Ok(route)
}

/// 사용자 정책의 `dot_room` 값을 읽는다. dot, 작업공간, subagent 모델과 effort 가 모두 있어야 한다. 고를 값의 목록은
/// 없어도 된다. 있으면 기본값을 담아야 한다 (plan 45 §5.1).
fn dot_route(backend: Option<&BackendFile>) -> Result<DotRoute> {
    let valid = |value: &String| {
        !value.is_empty()
            && value.len() <= 128
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
    };
    let setting = |value: Option<&String>| value.filter(|value| valid(value)).cloned();
    let list = |values: Option<&Vec<String>>, default: &str| -> Result<Vec<String>> {
        let Some(values) = values else {
            return Ok(Vec::new());
        };
        ensure!(
            values.len() <= 32 && values.iter().all(valid) && values.iter().any(|v| v == default),
            "dot_room choices need valid values and the default"
        );
        Ok(values.clone())
    };
    let backend = backend.ok_or_else(|| anyhow::anyhow!("dot_room needs user settings"))?;
    let workspace = backend
        .workspace
        .clone()
        .filter(|path| !path.trim().is_empty() && path.len() <= 4096);
    match (
        setting(backend.dot.as_ref()),
        workspace,
        setting(backend.subagent_model.as_ref()),
        setting(backend.subagent_effort.as_ref()),
    ) {
        (Some(dot_id), Some(workspace), Some(subagent_model), Some(subagent_effort)) => {
            Ok(DotRoute {
                subagent_models: list(backend.subagent_models.as_ref(), &subagent_model)?,
                subagent_efforts: list(backend.subagent_efforts.as_ref(), &subagent_effort)?,
                dot_id,
                workspace,
                subagent_model,
                subagent_effort,
                account: None,
            })
        }
        _ => anyhow::bail!("dot_room needs dot, workspace, subagent_model and subagent_effort"),
    }
}

/// 정책이 아는 백엔드 종류이다.
pub(crate) fn is_backend_kind(kind: &str) -> bool {
    matches!(kind, CHAT | CODEX | OPENAI_TEXT | DOT_ROOM)
}

/// 사용자 정책의 `dot_room` 이 허용한 작업공간이다. 설정이 없으면 없다.
pub(crate) fn dot_workspace(user: &PolicyFile) -> Option<&str> {
    user.backend
        .iter()
        .find(|(name, backend)| backend.kind.as_deref().unwrap_or(name) == DOT_ROOM)
        .and_then(|(_, backend)| backend.workspace.as_deref())
}

fn parse_deadline(deadline: &str) -> Result<i64> {
    let (number, factor) = if let Some(n) = deadline.strip_suffix('m') {
        (n, 60_000)
    } else if let Some(n) = deadline.strip_suffix('s') {
        (n, 1000)
    } else if let Some(n) = deadline.strip_suffix('h') {
        (n, 3_600_000)
    } else {
        anyhow::bail!("deadline must end in s, m, or h");
    };
    number
        .parse::<i64>()?
        .checked_mul(factor)
        .filter(|value| (1000..=86_400_000).contains(value))
        .ok_or_else(|| anyhow::anyhow!("deadline must be between one second and one day"))
}

fn cap(user: u32, repo: Option<u32>) -> Result<u32> {
    let effective = repo.unwrap_or(user);
    ensure!(
        effective <= user,
        "repository cannot increase a user budget"
    );
    Ok(effective)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> PolicyFile {
        toml::from_str(raw).unwrap()
    }

    #[test]
    fn delegation_repository_policy_may_reduce_user_limits_only() {
        let user = r#"
            [backend.remote]
            kind = "codex_thread"
            enabled = true
            [feature.manual]
            route = ["remote", "chatgpt_chat"]
            [budget]
            max_running = 3
        "#;
        let repo = r#"
            [feature.manual]
            route = ["remote"]
            deadline = "45s"
            [budget]
            max_running = 1
        "#;
        let route = resolve(parse(user), parse(repo), "manual", "v1".into()).unwrap();
        assert_eq!(route.backends[0].kind, CODEX);
        assert_eq!(route.max_running, 1);
        assert_eq!(route.deadline_ms, 45_000);
        assert_eq!(route.revision, "v1");
        for repo in [
            "[budget]\nmax_running = 4",
            "[backend.chatgpt_chat]\ntool_access = \"tunnel\"",
            "[feature.manual]\nroute = [\"codex_thread\"]",
        ] {
            assert!(resolve(parse(user), parse(repo), "manual", "v2".into()).is_err());
        }
    }

    const DOT_USER: &str = r#"
        [backend.dot_room]
        enabled = true
        dot = "dot-1"
        workspace = "/work/repo/"
        subagent_model = "gpt-6.3-astra"
        subagent_effort = "high"
        [feature.manual]
        route = ["dot_room", "chatgpt_chat"]
    "#;
    const DOT_REPO: &str = "[backend.dot_room]\nenabled = true";

    /// 시험의 작업공간 확인이다. 정책에 적힌 글자가 `/work/repo/` 이고 이 저장소가 `/work/repo` 일 때만 같다.
    fn manual(user: &str, repo: &str, workspace: &str) -> Result<Route> {
        let workspace = workspace.to_string();
        resolve_for(
            parse(user),
            parse(repo),
            "manual",
            "v1".into(),
            &move |configured| configured == "/work/repo/" && workspace == "/work/repo",
        )
    }

    #[test]
    fn dot_room_choices_hold_the_default_and_reject_other_values() {
        let dot = |extra: &str| {
            manual(
                &DOT_USER.replace("[feature.manual]", &format!("{extra}\n[feature.manual]")),
                DOT_REPO,
                "/work/repo",
            )
            .map(|route| route.backends[0].dot.clone().unwrap())
        };
        // 목록이 없으면 기본값 하나이다.
        let plain = dot("").unwrap();
        assert_eq!(plain.choices().efforts, ["high"]);
        let listed = dot("subagent_efforts = [\"medium\", \"high\", \"xhigh\"]").unwrap();
        let choices = listed.choices();
        assert_eq!(choices.models, ["gpt-6.3-astra"]);
        assert_eq!(choices.efforts, ["medium", "high", "xhigh"]);
        assert_eq!(choices.default_effort, "high");
        assert!(
            listed.same_binding(&plain),
            "lists are not part of the binding"
        );
        let resolved = listed
            .resolve(&DotSettings {
                model: None,
                effort: Some("xhigh".into()),
            })
            .unwrap();
        assert_eq!(resolved.model.as_deref(), Some("gpt-6.3-astra"));
        assert_eq!(resolved.effort.as_deref(), Some("xhigh"));
        let refused = listed.resolve(&DotSettings {
            model: Some("gpt-6.3-luna".into()),
            effort: None,
        });
        assert_eq!(refused.unwrap_err().to_string(), "dot_settings_not_allowed");
        // 목록은 기본값을 담고 값의 규칙을 따른다. 저장소는 목록을 적지 못한다.
        assert!(dot("subagent_efforts = [\"xhigh\"]").is_err());
        assert!(dot("subagent_models = [\"gpt-6.3-astra\", \"a b\"]").is_err());
        assert!(
            manual(
                DOT_USER,
                "[backend.dot_room]\nenabled = true\nsubagent_efforts = [\"high\"]",
                "/work/repo"
            )
            .is_err()
        );
    }

    #[test]
    fn dot_room_needs_the_user_the_repository_and_the_one_workspace() {
        let route = manual(DOT_USER, DOT_REPO, "/work/repo").unwrap();
        assert_eq!(route.backends[0].kind, DOT_ROOM);
        assert_eq!(
            route.backends[0].dot,
            Some(DotRoute {
                dot_id: "dot-1".into(),
                workspace: "/work/repo/".into(),
                subagent_model: "gpt-6.3-astra".into(),
                subagent_effort: "high".into(),
                account: None,
                subagent_models: Vec::new(),
                subagent_efforts: Vec::new(),
            })
        );
        assert_eq!(route.backends[1].dot, None);
        // 저장소가 켜지 않았거나, 다른 작업공간이거나, 작업공간을 모르면 dot_room 은 빠진다.
        for (repo, workspace) in [
            ("", "/work/repo"),
            ("[backend.dot_room]\nenabled = false", "/work/repo"),
            (DOT_REPO, "/work/other"),
            (DOT_REPO, ""),
        ] {
            let route = manual(DOT_USER, repo, workspace).unwrap();
            assert_eq!(route.backends.len(), 1, "{repo:?} {workspace:?}");
            assert_eq!(route.backends[0].kind, CHAT);
        }
        assert!(
            resolve(parse(DOT_USER), parse(DOT_REPO), "manual", "v1".into())
                .unwrap()
                .backends
                .iter()
                .all(|backend| backend.kind != DOT_ROOM)
        );
        // 사용자가 켜지 않았으면 기본은 꺼짐이고, 저장소는 켤 수 없다.
        let off = DOT_USER.replace("enabled = true", "enabled = false");
        assert!(manual(&off, DOT_REPO, "/work/repo").is_err());
        let unset = DOT_USER.replace("enabled = true\n", "");
        assert!(manual(&unset, DOT_REPO, "/work/repo").is_err());
        // 기본으로 켜진 이름을 dot_room 으로 바꾸어도 사용자가 `enabled = true` 를 적지 않으면 들지 않는다.
        let renamed = r#"
            [backend.chatgpt_chat]
            kind = "dot_room"
            dot = "dot-1"
            workspace = "/work/repo/"
            subagent_model = "gpt-6.3-astra"
            subagent_effort = "high"
            [backend.codex_thread]
            enabled = true
            [feature.manual]
            route = ["chatgpt_chat", "codex_thread"]
        "#;
        let route = manual(
            renamed,
            "[backend.chatgpt_chat]\nenabled = true",
            "/work/repo",
        )
        .unwrap();
        assert!(
            route
                .backends
                .iter()
                .all(|backend| backend.kind != DOT_ROOM)
        );
    }

    #[test]
    fn one_dot_room_backend_runs_one_task_at_a_time() {
        let twice = format!(
            "{DOT_USER}\n[backend.second]\nkind = \"dot_room\"\nenabled = true\ndot = \"dot-1\"\nworkspace = \"/work/other\"\nsubagent_model = \"m\"\nsubagent_effort = \"high\""
        );
        assert!(manual(&twice, DOT_REPO, "/work/repo").is_err());
        let wide = DOT_USER.replace("enabled = true", "enabled = true\nmax_concurrent = 2");
        assert!(manual(&wide, DOT_REPO, "/work/repo").is_err());
    }

    #[test]
    fn dot_room_settings_are_complete_user_only_and_not_for_pr_review() {
        for user in [
            DOT_USER.replace("        subagent_model = \"gpt-6.3-astra\"\n", ""),
            DOT_USER.replace("dot = \"dot-1\"", "dot = \"dot/1\""),
            DOT_USER.replace("workspace = \"/work/repo/\"", "workspace = \" \""),
            DOT_USER.replace(
                "[feature.manual]",
                "tool_access = \"local_read\"\n[feature.manual]",
            ),
        ] {
            assert!(manual(&user, DOT_REPO, "/work/repo").is_err(), "{user}");
        }
        for repo in [
            "[backend.dot_room]\nenabled = true\ndot = \"dot-2\"",
            "[backend.dot_room]\nenabled = true\nworkspace = \"/work/repo\"",
            "[backend.dot_room]\nenabled = true\nsubagent_effort = \"low\"",
        ] {
            assert!(manual(DOT_USER, repo, "/work/repo").is_err(), "{repo}");
        }
        assert!(manual("[backend.chatgpt_chat]\ndot = \"dot-1\"", "", "/work/repo").is_err());
        for feature in ["pr_review", super::super::ISSUE_DRAFT_REVIEW_FEATURE] {
            let other = DOT_USER.replace(
                "[feature.manual]",
                &format!("[feature.{feature}]\nmode = \"on\""),
            );
            assert!(
                resolve_for(
                    parse(&other),
                    parse(DOT_REPO),
                    feature,
                    "v1".into(),
                    &|_| true
                )
                .is_err(),
                "{feature}"
            );
        }
        assert_eq!(dot_workspace(&parse(DOT_USER)), Some("/work/repo/"));
        assert_eq!(dot_workspace(&parse("")), None);
    }

    #[test]
    fn delegation_pr_review_cannot_remove_its_isolation_requirement() {
        let source = "[feature.pr_review]\nmode = \"on\"\nroute = [\"chatgpt_chat\"]";
        let route = resolve(parse(source), parse(""), "pr_review", "v1".into()).unwrap();
        assert!(route.requires_defensive_isolation);
    }

    #[test]
    fn issue_assessment_is_a_single_read_only_codex_call_by_default() {
        let route = resolve(
            parse(""),
            parse(""),
            super::super::ISSUE_ASSESSMENT_FEATURE,
            "v1".into(),
        )
        .unwrap();
        assert_eq!(route.backends.len(), 1);
        assert_eq!(route.backends[0].kind, CODEX);
        assert_eq!(route.backends[0].max_resumes, Some(0));
        assert!(route.fall_back_on.is_empty());
        assert_eq!(route.effect, Effect::ReadOnly);
        assert!(!route.pr_comments_allowed);
        assert_eq!(
            (
                route.max_running,
                route.max_started_per_day,
                route.deadline_ms
            ),
            (1, 5, 180_000)
        );
    }

    #[test]
    fn issue_assessment_rejects_browser_routes_fallback_and_repository_expansion() {
        for source in [
            "[feature.issue_assessment]\nroute = [\"chatgpt_chat\"]",
            "[feature.issue_assessment]\nroute = [\"codex_thread\",\"chatgpt_chat\"]",
            "[feature.issue_assessment]\nfall_back_on = [\"quota\"]",
            "[feature.issue_assessment]\nmode = \"observe\"",
        ] {
            assert!(
                resolve(
                    parse(source),
                    parse(""),
                    super::super::ISSUE_ASSESSMENT_FEATURE,
                    "v1".into()
                )
                .is_err()
            );
        }
        let user = "[feature.issue_assessment]\ndeadline = \"90s\"\n[budget]\nmax_running = 2\nmax_started_per_day = 4";
        for repo in [
            "[feature.issue_assessment]\ndeadline = \"91s\"",
            "[budget]\nmax_running = 3",
            "[budget]\nmax_started_per_day = 5",
            "[backend.codex_thread]\nmodel = \"unapproved\"",
        ] {
            assert!(
                resolve(
                    parse(user),
                    parse(repo),
                    super::super::ISSUE_ASSESSMENT_FEATURE,
                    "v1".into()
                )
                .is_err()
            );
        }
        let route = resolve(parse(user), parse("[feature.issue_assessment]\ndeadline = \"60s\"\n[budget]\nmax_running = 1\nmax_started_per_day = 2"), super::super::ISSUE_ASSESSMENT_FEATURE, "v2".into()).unwrap();
        assert_eq!(
            (
                route.max_running,
                route.max_started_per_day,
                route.deadline_ms
            ),
            (1, 2, 60_000)
        );
    }

    #[test]
    fn issue_assessment_never_inherits_shared_backend_resume_permission() {
        let source = "[backend.codex_thread]\nmax_resumes = 2\nmodel = \"fixture-model\"\n[feature.issue_assessment]\ndeadline = \"5m\"";
        let route = resolve(
            parse(source),
            parse(""),
            super::super::ISSUE_ASSESSMENT_FEATURE,
            "v1".into(),
        )
        .unwrap();
        assert_eq!(route.backends[0].max_resumes, Some(0));
        assert_eq!(route.backends[0].model.as_deref(), Some("fixture-model"));
        assert_eq!(route.deadline_ms, 300_000);
    }
}
