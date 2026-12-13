//! ChatGPT 의 모델과 effort 를 Codex v2 의 값으로 잇는 표이다 (plan 37 B6, Q-37-6). Thinking 과 그 effort 단계만
//! 고른다. Pro 는 도구 없는 턴에만 쓴다.
//!
//! 표의 열쇠는 Codex 쪽 글자(`model/list` 의 `id`, `turn/start` 의 `model` 과 `effort`)이다. 값은 core `ChatRequest`
//! 의 입력이다: picker 행 id(`model-switcher-*` 또는 `position:<n>`)와 effort slider 위치. 지금은 정적 기본 표를
//! 쓴다. B1 은 core `models()` 가 읽은 실제 목록으로 [`ChatgptModelCatalog::new`] 를 불러 표를 바꿀 수 있다.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::wire::MODEL_ID;

/// The picker's first model row ("Latest"). The page gives its rows no `model-switcher-*` id.
const LATEST_ROW: &str = "position:1";
/// The slider's last level is Pro.
const PRO_POSITION: u32 = 4;
/// Not a picker row: the turn keeps the page's current model and level and opens no picker.
pub(super) const PAGE_ROW: &str = "page";
/// The model used after the page refuses a choice, as on a plan without the picker.
pub(super) const PAGE_MODEL_ID: &str = "chatgpt-page";

/// `model/list` 의 모델 하나와 그 picker 행이다.
pub(super) struct ChatgptModel {
    /// v2 `Model.id` 이고 `turn/start` 의 `model` 값이다.
    pub(super) id: String,
    pub(super) display_name: String,
    pub(super) description: String,
    /// core `ChatRequest.model` 이다.
    pub(super) picker_row: String,
    /// false 면 도구(connector)를 쓰는 턴에 고를 수 없다 (Pro, Q-37-6).
    pub(super) allows_tools: bool,
    pub(super) efforts: Vec<ChatgptEffort>,
    /// `efforts` 가운데 하나의 `effort` 이다.
    pub(super) default_effort: String,
}

/// effort 단계 하나이다.
pub(super) struct ChatgptEffort {
    /// v2 `ReasoningEffort` 이고 `turn/start` 의 `effort` 값이다.
    pub(super) effort: String,
    pub(super) description: String,
    /// core `ChatRequest.effort` 이다. None 이면 slider 를 움직이지 않는다.
    pub(super) slider_position: Option<u32>,
}

/// shim 이 driver 에 넘길 모델 선택이다. core `ChatRequest` 의 `model` 과 `effort` 가 된다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ChatgptDriverInput {
    pub(super) model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) effort: Option<u32>,
}

pub(super) struct ChatgptModelCatalog {
    /// 첫 모델이 기본이다. 비어 있지 않다.
    models: Vec<ChatgptModel>,
}

impl ChatgptModelCatalog {
    /// 모델이 없거나 기본 effort 가 단계 목록에 없는 모델이 있으면 None 이다. v2 `Model` 은 기본 effort 를 꼭 가진다.
    pub(super) fn new(models: Vec<ChatgptModel>) -> Option<Self> {
        let valid = !models.is_empty()
            && models.iter().all(|model| {
                model
                    .efforts
                    .iter()
                    .any(|level| level.effort == model.default_effort)
            });
        valid.then_some(Self { models })
    }

    /// 정적 기본 표이다. 2026-12-06 의 실제 picker 를 따른다: 행에 `model-switcher-*` id 가 없어 첫 행
    /// ("Latest") 을 위치로 고르고, slider 하나(0–4)가 Instant, Medium, High, Extra High, Pro 이다.
    /// Thinking 과 Pro 는 같은 행이고 slider 위치로만 다르다.
    /// 행에 test id 가 있는 dropdown 화면은 `position:1` 을 찾지 못해 송신 전에 `model_unavailable` 로 거절한다
    /// (akra-tunnel-core 의 시험이 고정한다). 다른 모델을 고르지 않는다.
    // shortcut: test id 없는 화면에서 행 순서나 slider 단계의 뜻이 바뀌면 위치만으로는 알 수 없다; 화면을 바꾸면 core `models()` 가 읽은 목록으로 이 표를 만든다.
    pub(super) fn default_catalog() -> Self {
        let thinking_efforts = [
            ("low", "Instant", 0),
            ("medium", "Medium thinking", 1),
            ("high", "High thinking", 2),
            ("xhigh", "Extra high thinking", 3),
        ];
        let thinking = ChatgptModel {
            id: MODEL_ID.to_string(),
            display_name: "ChatGPT Thinking".to_string(),
            description: "ChatGPT Thinking through the ChatGPT PoC host (plan 37).".to_string(),
            picker_row: LATEST_ROW.to_string(),
            allows_tools: true,
            efforts: thinking_efforts
                .into_iter()
                .map(|(effort, description, position)| ChatgptEffort {
                    effort: effort.to_string(),
                    description: description.to_string(),
                    slider_position: Some(position),
                })
                .collect(),
            // The user's choice (2026-12-07): High thinking unless a turn asks for another level.
            default_effort: "high".to_string(),
        };
        let pro = ChatgptModel {
            id: "chatgpt-pro".to_string(),
            display_name: "ChatGPT Pro".to_string(),
            description: "ChatGPT Pro. Only for turns without tools (plan 37 Q-37-6).".to_string(),
            picker_row: LATEST_ROW.to_string(),
            allows_tools: false,
            efforts: vec![ChatgptEffort {
                effort: "high".to_string(),
                description: "The page's Pro thinking time".to_string(),
                slider_position: Some(PRO_POSITION),
            }],
            default_effort: "high".to_string(),
        };
        // A plan without the picker (Free, 2026-12-13) refuses any choice. This entry sends without one.
        let page = ChatgptModel {
            id: PAGE_MODEL_ID.to_string(),
            display_name: "ChatGPT (page's current model)".to_string(),
            description: "The page's current model and level, without the picker. Used after the page refuses a choice."
                .to_string(),
            picker_row: PAGE_ROW.to_string(),
            allows_tools: true,
            efforts: vec![ChatgptEffort {
                effort: "medium".to_string(),
                description: "The page's current level".to_string(),
                slider_position: None,
            }],
            default_effort: "medium".to_string(),
        };
        Self::new(vec![thinking, pro, page]).expect("the default catalog is valid")
    }

    /// The effective v2 model ID to report on thread/resume.
    pub(super) fn model_id(&self, previous: Option<&ChatgptDriverInput>) -> &str {
        previous
            .map(current_input)
            .and_then(|input| self.model_for(&input))
            .map_or(self.models[0].id.as_str(), |model| model.id.as_str())
    }

    /// The effective v2 reasoning effort to report on thread/start and thread/resume.
    pub(super) fn effort_id(&self, previous: Option<&ChatgptDriverInput>) -> &str {
        let previous = previous.map(current_input);
        let model = previous
            .as_ref()
            .and_then(|input| self.model_for(input))
            .unwrap_or(&self.models[0]);
        previous
            .and_then(|input| {
                model
                    .efforts
                    .iter()
                    .find(|level| level.slider_position == input.effort)
            })
            .map_or(model.default_effort.as_str(), |level| level.effort.as_str())
    }

    /// Models can share a picker row, so the row and the slider position together name the model.
    fn model_for(&self, input: &ChatgptDriverInput) -> Option<&ChatgptModel> {
        self.models.iter().find(|model| {
            model.picker_row == input.model
                && model
                    .efforts
                    .iter()
                    .any(|level| level.slider_position == input.effort)
        })
    }

    /// v2 `ModelListResponse` 이다. 모델이 적어 한 쪽에 모두 준다.
    pub(super) fn model_list(&self) -> Value {
        let data: Vec<Value> = self
            .models
            .iter()
            .enumerate()
            .map(|(index, model)| {
                let efforts: Vec<Value> = model
                    .efforts
                    .iter()
                    .map(|level| {
                        json!({ "reasoningEffort": level.effort, "description": level.description })
                    })
                    .collect();
                json!({
                    "id": model.id,
                    "model": model.id,
                    "displayName": model.display_name,
                    "description": model.description,
                    "hidden": false,
                    "isDefault": index == 0,
                    "defaultReasoningEffort": model.default_effort,
                    "supportedReasoningEfforts": efforts,
                })
            })
            .collect();
        json!({ "data": data, "nextCursor": null })
    }

    /// The choice that keeps the page's current model, for a turn after a refused choice.
    pub(super) fn page_input() -> ChatgptDriverInput {
        ChatgptDriverInput {
            model: PAGE_ROW.to_string(),
            effort: None,
        }
    }

    /// Resolve the thread's effective choice, not the shared page's last choice.
    /// Missing/null fields inherit the previous turn; changing model resets to its default effort.
    pub(super) fn resolve(
        &self,
        params: &Value,
        with_tools: bool,
        previous: Option<&ChatgptDriverInput>,
    ) -> Result<Option<ChatgptDriverInput>, String> {
        let previous = previous.map(current_input);
        let previous = previous.as_ref();
        let model_id = optional_string(params, "model")?;
        let effort = optional_string(params, "effort")?;
        let model = match model_id {
            None => match previous {
                None => &self.models[0],
                Some(input) => self.model_for(input).ok_or_else(|| {
                    "the thread's previous ChatGPT model is unavailable".to_string()
                })?,
            },
            Some(id) => self
                .models
                .iter()
                .find(|model| model.id == id)
                .ok_or_else(|| format!("the ChatGPT PoC host has no model `{id}`"))?,
        };
        if with_tools && !model.allows_tools {
            return Err(format!(
                "model `{}` cannot run a turn with tools (plan 37 Q-37-6)",
                model.id
            ));
        }
        let slider_position = match effort {
            None => {
                let inherited = previous
                    .filter(|input| input.model == model.picker_row)
                    .and_then(|input| input.effort);
                inherited
                    .filter(|position| {
                        model
                            .efforts
                            .iter()
                            .any(|level| level.slider_position == Some(*position))
                    })
                    .or_else(|| {
                        model
                            .efforts
                            .iter()
                            .find(|level| level.effort == model.default_effort)
                            .and_then(|level| level.slider_position)
                    })
            }
            Some(effort) => {
                model
                    .efforts
                    .iter()
                    .find(|level| level.effort == effort)
                    .ok_or_else(|| format!("model `{}` has no effort `{effort}`", model.id))?
                    .slider_position
            }
        };
        Ok(Some(ChatgptDriverInput {
            model: model.picker_row.clone(),
            effort: slider_position,
        }))
    }
}

/// Threads stored before 2026-12-06 name picker rows the page no longer has. The Thinking slider positions 0–3 are
/// unchanged; Pro moved from its own row to the slider's last position.
fn current_input(input: &ChatgptDriverInput) -> ChatgptDriverInput {
    match input.model.as_str() {
        "model-switcher-gpt-6-thinking" => ChatgptDriverInput {
            model: LATEST_ROW.to_string(),
            effort: input.effort,
        },
        "model-switcher-gpt-6-pro" => ChatgptDriverInput {
            model: LATEST_ROW.to_string(),
            effort: Some(PRO_POSITION),
        },
        _ => input.clone(),
    }
}

fn optional_string<'a>(params: &'a Value, field: &str) -> Result<Option<&'a str>, String> {
    match params.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(format!("`{field}` must be a string or null")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(params: Value, with_tools: bool) -> Result<Option<ChatgptDriverInput>, String> {
        ChatgptModelCatalog::default_catalog().resolve(&params, with_tools, None)
    }

    fn input(model: &str, effort: Option<u32>) -> Option<ChatgptDriverInput> {
        Some(ChatgptDriverInput {
            model: model.to_string(),
            effort,
        })
    }

    #[test]
    fn no_model_and_no_effort_use_the_catalog_default() {
        let default = input(LATEST_ROW, Some(2));
        assert_eq!(resolve(json!({}), true), Ok(default.clone()));
        assert_eq!(
            resolve(json!({ "model": null, "effort": null }), true),
            Ok(default)
        );
    }

    #[test]
    fn inherited_choice_does_not_follow_the_shared_page() {
        let catalog = ChatgptModelCatalog::default_catalog();
        let pro = input(LATEST_ROW, Some(PRO_POSITION)).unwrap();
        let thinking = input(LATEST_ROW, Some(3)).unwrap();
        assert_eq!(
            catalog.resolve(&json!({}), false, Some(&pro)),
            Ok(Some(pro.clone()))
        );
        assert!(catalog.resolve(&json!({}), true, Some(&pro)).is_err());
        assert!(
            catalog
                .resolve(&json!({"effort":"low"}), false, Some(&pro))
                .is_err()
        );
        assert_eq!(
            catalog.resolve(&json!({"model":null,"effort":null}), true, Some(&thinking)),
            Ok(Some(thinking.clone()))
        );
        assert_eq!(
            catalog.resolve(&json!({"model":"chatgpt-thinking"}), true, Some(&pro)),
            Ok(input(LATEST_ROW, Some(2)))
        );
        assert_eq!(catalog.model_id(Some(&pro)), "chatgpt-pro");
        assert_eq!(catalog.model_id(Some(&thinking)), MODEL_ID);
        assert_eq!(catalog.effort_id(Some(&pro)), "high");
        assert_eq!(catalog.effort_id(Some(&thinking)), "xhigh");
        assert_eq!(
            catalog.effort_id(input(LATEST_ROW, Some(0)).as_ref()),
            "low"
        );
        assert_eq!(catalog.effort_id(None), "high");
    }

    #[test]
    fn a_choice_stored_before_the_picker_change_continues_on_the_current_rows() {
        let catalog = ChatgptModelCatalog::default_catalog();
        let thinking = input("model-switcher-gpt-6-thinking", Some(2)).unwrap();
        let pro = input("model-switcher-gpt-6-pro", None).unwrap();
        assert_eq!(catalog.model_id(Some(&thinking)), MODEL_ID);
        assert_eq!(catalog.model_id(Some(&pro)), "chatgpt-pro");
        assert_eq!(
            catalog.resolve(&json!({}), true, Some(&thinking)),
            Ok(input(LATEST_ROW, Some(2)))
        );
        assert_eq!(
            catalog.resolve(&json!({}), false, Some(&pro)),
            Ok(input(LATEST_ROW, Some(PRO_POSITION)))
        );
    }

    #[test]
    fn known_model_and_effort_map_to_the_picker_row_and_slider_position() {
        assert_eq!(
            resolve(
                json!({ "model": "chatgpt-thinking", "effort": "xhigh" }),
                true
            ),
            Ok(input(LATEST_ROW, Some(3)))
        );
        assert_eq!(
            resolve(json!({ "model": "chatgpt-thinking" }), true),
            Ok(input(LATEST_ROW, Some(2)))
        );
        // effort 만 오면 기본 모델(Thinking)의 단계이다.
        assert_eq!(
            resolve(json!({ "effort": "low" }), true),
            Ok(input(LATEST_ROW, Some(0)))
        );
        // Pro 는 같은 행의 slider 마지막 단계이다.
        assert_eq!(
            resolve(json!({ "model": "chatgpt-pro", "effort": "high" }), false),
            Ok(input(LATEST_ROW, Some(PRO_POSITION)))
        );
    }

    #[test]
    fn unknown_or_malformed_values_are_refused() {
        assert!(resolve(json!({ "model": "gpt-6-codex" }), false).is_err());
        assert!(
            resolve(
                json!({ "model": "chatgpt-thinking", "effort": "minimal" }),
                false
            )
            .is_err()
        );
        assert!(resolve(json!({ "model": "chatgpt-pro", "effort": "low" }), false).is_err());
        assert!(resolve(json!({ "model": 7 }), false).is_err());
        assert!(resolve(json!({ "effort": ["high"] }), false).is_err());
    }

    #[test]
    fn the_page_model_opens_no_picker_and_is_inherited() {
        let catalog = ChatgptModelCatalog::default_catalog();
        let page = ChatgptModelCatalog::page_input();
        assert_eq!(catalog.model_id(Some(&page)), PAGE_MODEL_ID);
        assert_eq!(catalog.effort_id(Some(&page)), "medium");
        assert_eq!(
            catalog.resolve(&json!({}), true, Some(&page)),
            Ok(Some(page.clone()))
        );
        assert_eq!(
            resolve(json!({ "model": PAGE_MODEL_ID }), true),
            Ok(Some(page.clone()))
        );
        // A later explicit choice leaves the page model.
        assert_eq!(
            catalog.resolve(&json!({"model":"chatgpt-thinking"}), true, Some(&page)),
            Ok(input(LATEST_ROW, Some(2)))
        );
    }

    #[test]
    fn pro_is_refused_on_a_turn_with_tools() {
        let refused = resolve(json!({ "model": "chatgpt-pro" }), true).unwrap_err();
        assert!(refused.contains("Q-37-6"), "{refused}");
    }

    #[test]
    fn a_catalog_needs_a_model_with_a_listed_default_effort() {
        assert!(ChatgptModelCatalog::new(Vec::new()).is_none());
        let without_efforts = ChatgptModel {
            id: "x".to_string(),
            display_name: "x".to_string(),
            description: "x".to_string(),
            picker_row: "position:1".to_string(),
            allows_tools: true,
            efforts: Vec::new(),
            default_effort: "medium".to_string(),
        };
        assert!(ChatgptModelCatalog::new(vec![without_efforts]).is_none());
    }
}
