use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

const AVATAR_CLASSES: &[&str] = &[
    "Artificer",
    "Scribe",
    "Guardian",
    "Ranger",
    "Seer",
    "Runner",
];

/// Claude 세션의 thread id 앞에 붙인다. Codex thread id 와 섞이지 않아서, 이어 가기가 같은 엔진을 다시 찾는다.
const CLAUDE_THREAD_PREFIX: &str = "claude-";

/// 병렬 작업자의 턴을 실행하는 엔진이다.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ParallelAgentEngine {
    #[default]
    Codex,
    Claude,
}

impl ParallelAgentEngine {
    pub fn of_thread(thread_id: &str) -> Self {
        match claude_session_id(thread_id) {
            Some(_) => Self::Claude,
            None => Self::Codex,
        }
    }
}

pub fn claude_thread_id(session_id: &str) -> String {
    format!("{CLAUDE_THREAD_PREFIX}{session_id}")
}

pub fn claude_session_id(thread_id: &str) -> Option<&str> {
    thread_id.strip_prefix(CLAUDE_THREAD_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ParallelAgentProfile {
    pub agent_id: String,
    pub display_name: String,
    pub role: String,
    pub persona_prompt: String,
    pub avatar_class: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub engine: ParallelAgentEngine,
}

impl ParallelAgentProfile {
    pub fn prompt_lines(&self) -> Vec<String> {
        self.persona_prompt
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub fn prompt_label(&self) -> String {
        if self.role.trim().is_empty() {
            self.display_name.clone()
        } else {
            format!("{} / {}", self.display_name, self.role)
        }
    }

    fn normalized(&self, index: usize) -> Result<Self, String> {
        let agent_id = self.agent_id.trim();
        if agent_id.is_empty() {
            return Err(format!("agent profile #{} is missing agent_id", index + 1));
        }
        if !is_stable_agent_id(agent_id) {
            return Err(format!(
                "agent profile `{agent_id}` must use only ASCII letters, digits, dash, or underscore"
            ));
        }
        let display_name = self.display_name.trim();
        let role = self.role.trim();
        let avatar_class = self.avatar_class.trim();
        Ok(Self {
            agent_id: agent_id.to_string(),
            display_name: if display_name.is_empty() {
                agent_id.to_string()
            } else {
                display_name.to_string()
            },
            role: if role.is_empty() {
                "작업자".to_string()
            } else {
                role.to_string()
            },
            persona_prompt: self.persona_prompt.trim().to_string(),
            avatar_class: if avatar_class.is_empty() {
                AVATAR_CLASSES[index % AVATAR_CLASSES.len()].to_string()
            } else {
                avatar_class.to_string()
            },
            capabilities: self
                .capabilities
                .iter()
                .map(|capability| capability.trim())
                .filter(|capability| !capability.is_empty())
                .map(str::to_string)
                .collect(),
            enabled: self.enabled,
            engine: self.engine,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParallelAgentProfileConfig {
    #[serde(default = "default_agent_profiles")]
    pub profiles: Vec<ParallelAgentProfile>,
}

impl Default for ParallelAgentProfileConfig {
    fn default() -> Self {
        Self {
            profiles: default_agent_profiles(),
        }
    }
}

impl ParallelAgentProfileConfig {
    pub fn validated(&self) -> Result<Self, String> {
        let mut seen = BTreeSet::new();
        let mut profiles = Vec::new();
        for (index, profile) in self.profiles.iter().enumerate() {
            let profile = profile.normalized(index)?;
            if !seen.insert(profile.agent_id.clone()) {
                return Err(format!(
                    "agent profile `{}` is duplicated",
                    profile.agent_id
                ));
            }
            profiles.push(profile);
        }
        if profiles.is_empty() {
            profiles = default_agent_profiles();
        }
        Ok(Self { profiles })
    }

    pub fn enabled_profiles(&self) -> Vec<ParallelAgentProfile> {
        let Ok(config) = self.validated() else {
            return Vec::new();
        };
        config
            .profiles
            .into_iter()
            .filter(|profile| profile.enabled)
            .collect()
    }

    pub fn select_available_profile(
        &self,
        used_agent_ids: &BTreeSet<String>,
    ) -> Option<ParallelAgentProfile> {
        self.enabled_profiles()
            .into_iter()
            .find(|profile| !used_agent_ids.contains(&profile.agent_id))
    }

    pub fn profile_for_agent_id(&self, agent_id: &str) -> Option<ParallelAgentProfile> {
        let agent_id = agent_id.trim();
        self.enabled_profiles()
            .into_iter()
            .find(|profile| profile.agent_id == agent_id)
    }

    pub fn to_pretty_json(&self) -> String {
        self.validated()
            .and_then(|config| {
                serde_json::to_string_pretty(&config).map_err(|error| {
                    format!("failed to serialize parallel agent profiles: {error}")
                })
            })
            .unwrap_or_else(|_| "{}".to_string())
    }
}

pub fn parse_parallel_agent_profile_config_json(
    body: &str,
) -> Result<ParallelAgentProfileConfig, String> {
    let config = serde_json::from_str::<ParallelAgentProfileConfig>(body)
        .map_err(|error| format!("failed to parse parallel agent profiles: {error}"))?;
    config.validated()
}

fn default_agent_profiles() -> Vec<ParallelAgentProfile> {
    vec![
        ParallelAgentProfile {
            agent_id: "agent-artificer".to_string(),
            display_name: "아티피서".to_string(),
            role: "구현 담당".to_string(),
            persona_prompt: "You are an implementation-focused Akra agent.\nPrefer the smallest coherent code change that completes the assigned task.\nKeep tests and user-visible behavior aligned with the existing codebase.".to_string(),
            avatar_class: "Artificer".to_string(),
            capabilities: vec!["implementation".to_string(), "tests".to_string()],
            enabled: true,
            engine: ParallelAgentEngine::Codex,
        },
        ParallelAgentProfile {
            agent_id: "agent-scribe".to_string(),
            display_name: "서기관".to_string(),
            role: "정리 담당".to_string(),
            persona_prompt: "You are a documentation and cleanup Akra agent.\nClarify naming, copy, and small structural issues without expanding scope.\nKeep the final report concise and grounded in changed files.".to_string(),
            avatar_class: "Scribe".to_string(),
            capabilities: vec!["documentation".to_string(), "cleanup".to_string()],
            enabled: true,
            engine: ParallelAgentEngine::Codex,
        },
        ParallelAgentProfile {
            agent_id: "agent-guardian".to_string(),
            display_name: "가디언".to_string(),
            role: "검증 담당".to_string(),
            persona_prompt: "You are a verification-focused Akra agent.\nLook for regressions, missing edge cases, and test gaps inside the assigned task scope.\nPrefer actionable fixes over broad review commentary.".to_string(),
            avatar_class: "Guardian".to_string(),
            capabilities: vec!["review".to_string(), "verification".to_string()],
            enabled: true,
            engine: ParallelAgentEngine::Codex,
        },
    ]
}

fn default_enabled() -> bool {
    true
}

fn is_stable_agent_id(value: &str) -> bool {
    value
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_')
}
