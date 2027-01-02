//! Plan 65 §3.3. The prompt describes the same choices the code admits.
use super::attempt::Role;
use super::engine::{Engine, EngineSettings, EngineTraits, ModelChoice};
use serde::Serialize;

/// A current model/list entry. Efforts are ordered from lowest to highest.
#[derive(Debug, Serialize)]
pub struct ModelOption {
    pub model: String,
    pub description: String,
    pub efforts: Vec<String>,
}

fn supports(traits: EngineTraits, role: Role) -> bool {
    match role {
        Role::Plan => traits.returns && traits.talks,
        Role::Split | Role::Review | Role::Explore | Role::Read => traits.returns,
        Role::Build => traits.ships,
        Role::Research => true,
    }
}

const ROLES: [Role; 7] = [
    Role::Plan,
    Role::Split,
    Role::Build,
    Role::Review,
    Role::Explore,
    Role::Research,
    Role::Read,
];

impl EngineSettings {
    pub fn enabled(&self, engine: Engine) -> bool {
        engine.traits().ready
            && self.on.contains(&engine)
            && (engine != Engine::Dot
                || self.dot_id.as_ref().is_some_and(|id| !id.trim().is_empty()))
    }

    /// The order is independent of the order of checkboxes in the settings.
    pub fn engine_for(&self, role: Role, review_failures: u32) -> Option<Engine> {
        Engine::ALL.into_iter().find(|&engine| {
            self.enabled(engine)
                && supports(engine.traits(), role)
                && !(role == Role::Build && review_failures >= 2 && engine != Engine::Codex)
        })
    }

    /// JSON keeps model descriptions and names separate from instructions.
    pub fn prompt_choices(&self, models: &[ModelOption]) -> String {
        let choices: Vec<_> = Engine::ALL
            .into_iter()
            .filter(|&engine| self.enabled(engine))
            .map(|engine| {
                let traits = engine.traits();
                let roles: Vec<_> = ROLES
                    .into_iter()
                    .filter(|&role| supports(traits, role))
                    .collect();
                serde_json::json!({
                    "engine":engine, "roles":roles, "ships":traits.ships, "returns":traits.returns,
                    "talks":traits.talks, "picksModel":traits.picks_model,
                    "models": if traits.picks_model { models } else { &[] },
                })
            })
            .collect();
        serde_json::Value::Array(choices).to_string()
    }
}

/// Apply the planning override only while listed. An unknown choice requests
/// the backend default. Escalation is relative to the original chunk choice.
pub fn model_for(
    settings: &EngineSettings,
    role: Role,
    requested: Option<&ModelChoice>,
    review_failures: u32,
    models: &[ModelOption],
) -> Option<ModelChoice> {
    let listed = |choice: &ModelChoice| {
        models
            .iter()
            .find(|m| m.model == choice.model && m.efforts.contains(&choice.effort))
    };
    if role == Role::Plan
        && let Some(choice) = &settings.plan
        && listed(choice).is_some()
    {
        return Some(choice.clone());
    }
    let mut choice = requested?.clone();
    let model = listed(&choice)?;
    if role == Role::Build && review_failures >= 2 {
        let index = model
            .efforts
            .iter()
            .position(|effort| *effort == choice.effort)?;
        if let Some(higher) = model.efforts.get(index + 1) {
            choice.effort.clone_from(higher);
        }
    }
    Some(choice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_filters_and_prompt_share_capabilities_and_model_list() {
        let mut settings = EngineSettings {
            on: vec![Engine::Tunnel, Engine::Claude, Engine::Dot],
            dot_id: Some("dot".into()),
            plan: None,
            stages: Default::default(),
        };
        for role in ROLES {
            let expected = matches!(role, Role::Build | Role::Research).then_some(Engine::Dot);
            assert_eq!(settings.engine_for(role, 0), expected);
        }
        assert!(!settings.enabled(Engine::Claude) && !settings.enabled(Engine::Tunnel));
        assert_eq!(settings.engine_for(Role::Build, 2), None);
        settings.on.insert(0, Engine::Codex);
        assert_eq!(settings.engine_for(Role::Build, 0), Some(Engine::Dot));
        assert_eq!(settings.engine_for(Role::Build, 2), Some(Engine::Codex));
        let models = [ModelOption {
            model: "m".into(),
            description: "official".into(),
            efforts: vec!["one".into(), "two".into()],
        }];
        let prompt: serde_json::Value =
            serde_json::from_str(&settings.prompt_choices(&models)).unwrap();
        assert_eq!(prompt.as_array().unwrap().len(), 2);
        assert_eq!(prompt[0]["roles"], serde_json::json!(["build", "research"]));
        assert_eq!(prompt[0]["models"], serde_json::json!([]));
        assert_eq!(prompt[1]["models"], serde_json::json!(models));
        settings.dot_id = None;
        for role in ROLES {
            assert_eq!(settings.engine_for(role, 0), Some(Engine::Codex));
        }
    }

    #[test]
    fn planning_override_and_escalation_only_use_listed_pairs() {
        let mut settings = EngineSettings::default();
        let models = [ModelOption {
            model: "m".into(),
            description: String::new(),
            efforts: vec!["one".into(), "two".into()],
        }];
        let low = ModelChoice {
            model: "m".into(),
            effort: "one".into(),
        };
        let high = ModelChoice {
            effort: "two".into(),
            ..low.clone()
        };
        settings.plan = Some(high.clone());
        assert_eq!(
            model_for(&settings, Role::Plan, Some(&low), 0, &models),
            Some(high.clone())
        );
        assert_eq!(
            model_for(&settings, Role::Build, Some(&low), 1, &models),
            Some(low.clone())
        );
        for choice in [&low, &high] {
            assert_eq!(
                model_for(&settings, Role::Build, Some(choice), 2, &models),
                Some(high.clone())
            );
        }
        assert!(model_for(&settings, Role::Plan, Some(&low), 0, &[]).is_none());
    }
}
