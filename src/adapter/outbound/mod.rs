//! outbound adapter 는 `akra-outbound` package 에 있다 (plan 50). 이 crate 의 코드는 전과 같은 경로로 부른다.
//!
//! 여기에 남은 것은 adapter 와 서비스, 또는 adapter 와 조립을 함께 돌리는 시험뿐이다. outbound 는 서비스를 알지
//! 못하므로 그 시험은 이 crate 에 둔다. 모듈 나무는 시험의 이름을 전과 같게 지킨다.
pub use akra_outbound::adapter::outbound::*;

#[cfg(test)]
pub mod app_server {
    pub use akra_outbound::adapter::outbound::app_server::*;

    mod capabilities {
        mod tests;
    }
    pub mod codex_thread {
        pub use akra_outbound::adapter::outbound::app_server::codex_thread::*;

        pub mod auxiliary {
            pub use akra_outbound::adapter::outbound::app_server::codex_thread::auxiliary::*;

            mod tests;
        }
        #[cfg(unix)]
        mod tests {
            mod binding_admission;
        }
    }
    mod planning_worker_skill {
        mod tests;
    }
    #[cfg(unix)]
    mod tests {
        mod binding_admission;
    }
}

#[cfg(test)]
pub mod chatgpt_shim {
    pub use akra_outbound::adapter::outbound::chatgpt_shim::*;

    mod tests {
        mod goals;
        mod runtime;
    }
}

#[cfg(test)]
pub mod db {
    pub use akra_outbound::adapter::outbound::db::*;

    pub mod conversation_workspace_store {
        pub use akra_outbound::adapter::outbound::db::conversation_workspace_store::*;

        mod tests;
    }
    pub mod sqlite_issue_automation_store {
        pub use akra_outbound::adapter::outbound::db::sqlite_issue_automation_store::*;

        mod binding_pause {
            mod tests {
                mod service;
            }
        }
    }
    pub mod sqlite_planning_authority_adapter {
        pub use akra_outbound::adapter::outbound::db::sqlite_planning_authority_adapter::*;

        mod kernel_events {
            mod tests;
        }
        mod tests;
        mod work_orders {
            mod tests {
                mod publication_reference;
                mod remediation;
                mod task_authority_version;
                mod validation_recovery;
            }
        }
    }
}

#[cfg(test)]
pub mod filesystem {
    pub use akra_outbound::adapter::outbound::filesystem::*;

    pub mod evidence_vault_store {
        pub use akra_outbound::adapter::outbound::filesystem::evidence_vault_store::*;

        #[cfg(any(unix, windows))]
        mod binding {
            mod tests {
                mod publication;
            }
        }
        #[cfg(any(unix, windows))]
        mod tests {
            mod restore;
        }
    }
    pub mod issue_creation_journal {
        pub use akra_outbound::adapter::outbound::filesystem::issue_creation_journal::*;

        #[cfg(unix)]
        mod tests;
        #[cfg(windows)]
        mod windows {
            mod tests;
        }
    }
}

#[cfg(test)]
pub mod git {
    pub use akra_outbound::adapter::outbound::git::*;

    pub mod history {
        pub use akra_outbound::adapter::outbound::git::history::*;

        mod tests {
            mod filter_tests;
        }
    }
    pub mod issue_form_repository {
        pub use akra_outbound::adapter::outbound::git::issue_form_repository::*;

        mod tests;
    }
    pub mod workspace {
        pub use akra_outbound::adapter::outbound::git::workspace::*;

        #[path = "../workspace_tests.rs"]
        mod tests;
    }
}

#[cfg(test)]
pub mod github {
    pub use akra_outbound::adapter::outbound::github::*;

    pub mod automation {
        pub use akra_outbound::adapter::outbound::github::automation::*;

        mod tests {
            mod protected_lease;
        }
    }
}

#[cfg(test)]
pub mod issue_code_validator {
    pub use akra_outbound::adapter::outbound::issue_code_validator::*;

    #[cfg(target_os = "linux")]
    mod linux {
        mod native_tests;
    }
    #[cfg(windows)]
    mod windows {
        mod service_tests;
    }
}

#[cfg(test)]
pub mod jira {
    pub use akra_outbound::adapter::outbound::jira::*;

    pub mod issue_feedback {
        pub use akra_outbound::adapter::outbound::jira::issue_feedback::*;

        mod tests {
            mod policy_cases;
        }
    }
    mod publish_flow_tests;
}
