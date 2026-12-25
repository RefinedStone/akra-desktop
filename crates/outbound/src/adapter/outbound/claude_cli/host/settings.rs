//! 턴의 모델과 추론 수준이다. 대화에서 고른 값이 먼저이고, 없으면 사용자가 터미널의 `claude` 에 저장한 값이다.
//! 이 host 의 턴은 `--restricted` 라서 사용자의 설정 파일을 읽지 않는다. 그래서 인자로 넘긴다.
use std::path::Path;

use serde_json::{Value, json};

use super::store::ThreadRecord;

/// `claude --model` 의 별명이다. 그 계열의 최신 모델이다.
// shortcut: 목록을 CLI 에 묻지 않는다. 새 계열이 나오면 여기에 더한다.
const MODELS: [(&str, &str); 4] = [
    ("opus", "Opus"),
    ("sonnet", "Sonnet"),
    ("haiku", "Haiku"),
    ("fable", "Fable"),
];
/// `claude --effort` 의 값이다.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// 사용자가 저장한 수준이 없을 때 Claude Code 가 쓰는 값이다 (2.1.358 에서 확인).
const DEFAULT_EFFORT: &str = "medium";
/// 사용자가 저장한 모델이 없다. `--model` 을 주지 않는다.
const DEFAULT_MODEL: (&str, &str) = ("default", "기본 모델");

/// 한 턴이 쓸 값이다. 없으면 Claude Code 의 기본값이다.
#[derive(Default)]
pub(super) struct TurnSettings {
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl TurnSettings {
    pub(super) fn model_id(&self) -> &str {
        self.model.as_deref().unwrap_or(DEFAULT_MODEL.0)
    }

    pub(super) fn arguments(&self) -> impl Iterator<Item = &str> {
        let pair = |flag, value| std::iter::once(flag).chain(std::iter::once(value));
        let model = self.model.as_deref().map(|model| pair("--model", model));
        let effort = self
            .effort
            .as_deref()
            .map(|effort| pair("--effort", effort));
        model.into_iter().chain(effort).flatten()
    }
}

/// 사용자가 터미널의 `/model` 과 `/effort` 로 저장한 값이다.
pub(super) struct UserDefaults {
    model: Option<String>,
    /// 모델 id 마다 `effortLevel` 이 있다.
    efforts: Value,
}

impl UserDefaults {
    pub(super) fn read(claude_config_dir: &Path) -> Self {
        let mut settings: Value = std::fs::read(claude_config_dir.join("settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let model = settings["model"]
            .as_str()
            // 인자의 값이 된다. 다른 옵션으로 읽히지 않게 한다.
            .filter(|model| !model.trim().is_empty() && !model.starts_with('-'))
            .map(str::to_string);
        Self {
            model,
            efforts: settings["modelSettings"].take(),
        }
    }

    /// 별명은 그 계열에서 이름이 가장 뒤인(최신) 모델의 값을 쓴다.
    fn effort(&self, model: &str) -> Option<&str> {
        let (_, settings) = self
            .efforts
            .as_object()?
            .iter()
            .filter(|(id, _)| id.contains(model))
            .max_by_key(|(id, _)| *id)?;
        settings["effortLevel"]
            .as_str()
            .filter(|effort| EFFORTS.contains(effort))
    }

    pub(super) fn resolve(&self, thread: &ThreadRecord) -> TurnSettings {
        let model = thread.chosen_model.clone().or_else(|| self.model.clone());
        let saved = || self.effort(model.as_deref()?).map(str::to_string);
        let effort = thread.chosen_effort.clone().or_else(saved);
        TurnSettings { model, effort }
    }

    /// 요청이 고른 값을 대화에 둔다. 터미널의 값과 같으면 두지 않는다: 그 대화는 터미널의 설정을 계속 따른다.
    pub(super) fn choose(&self, thread: &mut ThreadRecord, params: &Value) -> Result<(), String> {
        let refused = |name: &str, value: &str| {
            format!("the Claude host does not support the {name} `{value}`")
        };
        if let Some(model) = params["model"].as_str() {
            let own = model == self.model.as_deref().unwrap_or(DEFAULT_MODEL.0);
            if !own && !MODELS.iter().any(|(id, _)| *id == model) {
                return Err(refused("model", model));
            }
            thread.chosen_model = (!own).then(|| model.to_string());
        }
        if let Some(effort) = params["effort"].as_str() {
            if !EFFORTS.contains(&effort) {
                return Err(refused("effort", effort));
            }
            thread.chosen_effort = None;
            if self.resolve(thread).effort.as_deref() != Some(effort) {
                thread.chosen_effort = Some(effort.to_string());
            }
        }
        Ok(())
    }

    /// v2 `ModelListResponse` 이다. 터미널의 모델이 처음이고 기본이다.
    pub(super) fn model_list(&self) -> Value {
        let own = self.model.as_deref().map_or(DEFAULT_MODEL, |model| {
            let known = MODELS.iter().find(|(id, _)| *id == model);
            known.copied().unwrap_or((model, model))
        });
        let others = MODELS.iter().copied().filter(|(id, _)| *id != own.0);
        let models: Vec<Value> = std::iter::once(own)
            .chain(others)
            .map(|(id, name)| {
                json!({
                    "id": id, "model": id, "displayName": name, "description": "",
                    "hidden": false, "isDefault": id == own.0,
                    "defaultReasoningEffort": self.effort(id).unwrap_or(DEFAULT_EFFORT),
                    "supportedReasoningEfforts": EFFORTS.map(|effort| json!({
                        "reasoningEffort": effort, "description": effort,
                    })),
                })
            })
            .collect();
        json!({ "data": models, "nextCursor": null })
    }
}
