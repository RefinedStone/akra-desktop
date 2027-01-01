//! Akra 가 일을 맡기는 곳과 그 특성이다 (plan 65 §3.3). 이 표 하나를 고르는 코드와 프롬프트가 함께 읽는다.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Engine {
    Dot,
    Codex,
    Claude,
    Tunnel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineTraits {
    /// 지금 부를 수 있다. 아니면 설정에 "준비 중" 으로 보이고 켤 수 없다.
    pub ready: bool,
    /// 직접 만들고 PR 까지 간다.
    pub ships: bool,
    /// 결과를 정한 모양으로 돌려준다.
    pub returns: bool,
    /// 도중에 주고받는다.
    pub talks: bool,
    /// 모델과 effort 를 고를 수 있다.
    pub picks_model: bool,
}

impl Engine {
    pub const ALL: [Self; 4] = [Self::Dot, Self::Codex, Self::Claude, Self::Tunnel];

    /// 확인하지 않은 특성은 없는 것으로 둔다.
    pub const fn traits(self) -> EngineTraits {
        match self {
            Self::Dot => EngineTraits {
                ready: true,
                ships: true,
                returns: false,
                talks: false,
                picks_model: false,
            },
            Self::Codex => EngineTraits {
                ready: true,
                ships: true,
                returns: true,
                talks: true,
                picks_model: true,
            },
            Self::Claude => EngineTraits {
                ready: false,
                ships: true,
                returns: true,
                talks: true,
                picks_model: true,
            },
            Self::Tunnel => EngineTraits {
                ready: false,
                ships: false,
                returns: false,
                talks: false,
                picks_model: false,
            },
        }
    }
}

/// `model/list` 가 준 이름 그대로이다. 코드와 프롬프트에 이름을 적지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelChoice {
    pub model: String,
    pub effort: String,
}

/// 설정의 "Akra 가 일을 맡기는 곳" 이다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EngineSettings {
    /// 켠 곳이다. `ready` 가 아닌 곳은 넣지 못한다.
    pub on: Vec<Engine>,
    /// 말을 걸 dot 이다. 없으면 dot 을 켜도 던지지 않는다.
    pub dot_id: Option<String>,
    /// 늘 이것으로 기획한다. 없으면 자동이다.
    pub plan: Option<ModelChoice>,
    /// Manual overrides outside planning. Missing roles use Auto.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub stages: std::collections::BTreeMap<super::attempt::Role, ModelChoice>,
}

/// 저장한 것이 없을 때의 처음 값이다: dot 은 내 이름으로 말하므로 꺼져 있다.
impl Default for EngineSettings {
    fn default() -> Self {
        Self {
            on: vec![Engine::Codex],
            dot_id: None,
            plan: None,
            stages: Default::default(),
        }
    }
}

impl EngineSettings {
    /// Validate persisted data as well as incoming requests. Unready engines and
    /// ambiguous delegation targets must never be usable, even from edited files.
    pub fn valid(&self) -> bool {
        let identifier = |id: &str| {
            !id.is_empty()
                && id.len() <= 256
                && !id.chars().any(|c| c.is_whitespace() || c.is_control())
        };
        self.on
            .iter()
            .enumerate()
            .all(|(i, engine)| engine.traits().ready && !self.on[..i].contains(engine))
            && self.dot_id.as_deref().is_none_or(identifier)
            && (!self.on.contains(&Engine::Dot) || self.dot_id.is_some())
            && !self.stages.contains_key(&super::attempt::Role::Plan)
            && self
                .plan
                .iter()
                .chain(self.stages.values())
                .all(|choice| identifier(&choice.model) && identifier(&choice.effort))
    }

    /// The caller must supply the exact dot identity that it is about to address.
    pub fn allows(&self, engine: Engine, dot_id: Option<&str>) -> bool {
        self.valid()
            && self.on.contains(&engine)
            && (engine != Engine::Dot || self.dot_id.as_deref() == dot_id)
    }
}
