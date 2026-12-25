//! 턴의 모델과 추론 수준이다. 대화에서 고른 값이 없으면 사용자가 터미널의 `claude` 에 저장한 값을 따른다.
//! 이 host 의 턴은 `--restricted` 라서 사용자의 설정 파일을 읽지 않는다. 그래서 그 값만 골라 넘긴다.
use std::path::Path;

use serde_json::{Map, Value, json};

use super::store::ThreadRecord;

/// `claude --model` 의 별명이다. 그 계열의 최신 모델이다.
// shortcut: 목록을 CLI 에 묻지 않는다. 새 계열이 나오면 여기에 더한다.
const MODELS: [(&str, &str); 4] = [
    ("opus", "Opus"),
    ("sonnet", "Sonnet"),
    ("haiku", "Haiku"),
    ("fable", "Fable"),
];
/// 목록의 첫 줄이다. 고르면 대화에 고정한 것을 모두 지운다. 터미널의 설정이 바뀌면 그 대화도 바뀐다.
const TERMINAL: &str = "terminal";
/// `claude --effort` 의 값이다.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// 사용자가 저장한 수준이 없을 때 Claude Code 가 쓰는 값이다 (2.1.358 에서 확인).
const DEFAULT_EFFORT: &str = "medium";

/// 한 턴이 쓸 값이다.
pub(super) struct TurnSettings {
    /// 화면에 보일 값이다. 수준을 모르면 없다.
    pub model: String,
    pub effort: Option<String>,
    /// 대화에 고정한 값의 인자이다.
    pub arguments: Vec<String>,
    /// `--settings` 에 더할 터미널의 값이다. Claude 가 터미널에서처럼 모델마다 수준을 고른다.
    pub terminal: Value,
}

/// 사용자가 터미널의 `/model` 과 `/effort` 로 저장한 값이다.
pub(super) struct TerminalSettings {
    model: Option<String>,
    efforts: Map<String, Value>,
}

impl TerminalSettings {
    pub(super) fn read(claude_config_dir: &Path) -> Self {
        let settings: Value = std::fs::read(claude_config_dir.join("settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        // 다른 설정은 넘기지 않는다. `--restricted` 의 제한을 넓힐 수 있다.
        let efforts = settings["modelSettings"].as_object().into_iter().flatten();
        Self {
            model: settings["model"].as_str().map(str::to_string),
            efforts: efforts
                .filter(|(_, saved)| {
                    saved["effortLevel"]
                        .as_str()
                        .is_some_and(|effort| EFFORTS.contains(&effort))
                })
                .map(|(model, saved)| {
                    let effort = json!({ "effortLevel": saved["effortLevel"] });
                    (model.clone(), effort)
                })
                .collect(),
        }
    }

    /// 별명은 그 계열에서 이름이 가장 뒤인(최신) 모델의 값이다.
    fn effort(&self, model: &str) -> Option<&str> {
        let known = self.efforts.iter().filter(|(id, _)| id.contains(model));
        let (_, saved) = known.max_by_key(|(id, _)| *id)?;
        saved["effortLevel"].as_str()
    }

    /// 목록에는 수준이 꼭 있어야 한다. 모델을 저장하지 않았으면 Claude Code 의 기본 계열(Opus)로 본다.
    fn listed_effort(&self) -> &str {
        self.effort(self.model.as_deref().unwrap_or("opus"))
            .unwrap_or(DEFAULT_EFFORT)
    }

    pub(super) fn resolve(&self, thread: &ThreadRecord) -> TurnSettings {
        let chosen = [
            ("--model", &thread.chosen_model),
            ("--effort", &thread.chosen_effort),
        ];
        // 터미널이 어느 모델을 쓰는지 모르면 수준도 모른다. Claude 가 저장한 값에서 고른다.
        let model = thread.chosen_model.as_ref().or(self.model.as_ref());
        let saved = model.and_then(|model| self.effort(model));
        let mut terminal = json!({ "modelSettings": self.efforts });
        if let Some(model) = &self.model {
            terminal["model"] = json!(model);
        }
        TurnSettings {
            model: thread.chosen_model.as_deref().unwrap_or(TERMINAL).into(),
            effort: thread
                .chosen_effort
                .clone()
                .or_else(|| saved.map(str::to_string)),
            arguments: chosen
                .into_iter()
                .filter_map(|(flag, value)| Some([flag.to_string(), value.clone()?]))
                .flatten()
                .collect(),
            terminal,
        }
    }

    /// 요청이 고른 값을 대화에 고정한다.
    pub(super) fn choose(&self, thread: &mut ThreadRecord, params: &Value) -> Result<(), String> {
        let refused = |name: &str, value: &str| {
            format!("the Claude host does not support the {name} `{value}`")
        };
        let model = params["model"].as_str();
        let effort = params["effort"].as_str();
        if let Some(model) = model {
            if model != TERMINAL && !MODELS.iter().any(|(id, _)| *id == model) {
                return Err(refused("model", model));
            }
            thread.chosen_model = Some(model.to_string()).filter(|model| model != TERMINAL);
            thread.chosen_effort = None;
        }
        if let Some(effort) = effort {
            if !EFFORTS.contains(&effort) {
                return Err(refused("effort", effort));
            }
            // 화면은 모델을 고르면 목록이 준 그 모델의 기본 수준을 함께 보낸다. 사람이 고른 수준이 아니다.
            if model != Some(TERMINAL) || effort != self.listed_effort() {
                thread.chosen_effort = Some(effort.to_string());
            }
        }
        Ok(())
    }

    /// v2 `ModelListResponse` 이다.
    pub(super) fn model_list(&self) -> Value {
        let name = self.model.as_deref().unwrap_or("기본 모델");
        let own = (
            TERMINAL,
            format!("{name} · 터미널 설정"),
            self.listed_effort(),
        );
        let fixed = MODELS.map(|(id, name)| {
            let effort = self.effort(id).unwrap_or(DEFAULT_EFFORT);
            (id, name.to_string(), effort)
        });
        let models: Vec<Value> = std::iter::once(own)
            .chain(fixed)
            .map(|(id, name, effort)| {
                json!({
                    "id": id, "model": id, "displayName": name, "description": "",
                    "hidden": false, "isDefault": id == TERMINAL,
                    "defaultReasoningEffort": effort,
                    "supportedReasoningEfforts": EFFORTS.map(|effort| json!({
                        "reasoningEffort": effort, "description": effort,
                    })),
                })
            })
            .collect();
        json!({ "data": models, "nextCursor": null })
    }
}
