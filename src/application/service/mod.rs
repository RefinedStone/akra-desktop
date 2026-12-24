//! service 는 `akra-services` package 에 있다 (plan 50). 이 crate 의 코드는 전과 같은 경로로 부른다.
//!
//! 여기에 남은 것은 서비스와 outbound adapter, 또는 서비스와 조립을 함께 돌리는 시험뿐이다. 서비스는 adapter 를
//! 알지 못하므로 그 시험은 이 crate 에 둔다. 모듈 나무는 시험의 이름을 전과 같게 지킨다.
pub use akra_services::application::service::*;

#[cfg(test)]
pub mod evidence_vault_backup {
    pub use akra_services::application::service::evidence_vault_backup::*;

    mod rejected_archive_tests;
    #[cfg(unix)]
    mod tests;
}
#[cfg(test)]
pub mod evidence_vault_restore {
    pub use akra_services::application::service::evidence_vault_restore::*;

    mod tests;
}
#[cfg(test)]
pub mod evidence_vault_unlock {
    pub use akra_services::application::service::evidence_vault_unlock::*;

    mod process_initialization_tests;
    mod tests;
}
#[cfg(test)]
pub mod issue_collection {
    pub use akra_services::application::service::issue_collection::*;

    mod tests;
}
#[cfg(test)]
pub mod issue_comment_command {
    pub use akra_services::application::service::issue_comment_command::*;

    mod tests;
}
#[cfg(test)]
pub mod issue_coordinator {
    pub use akra_services::application::service::issue_coordinator::*;

    mod tests;
}
#[cfg(test)]
pub mod issue_decision {
    pub use akra_services::application::service::issue_decision::*;

    pub(crate) use tests::gateway_fixture::seed_human_decision_for_gateway;

    mod tests;
}
#[cfg(test)]
pub mod issue_draft {
    pub use akra_services::application::service::issue_draft::*;

    mod tests;
}
#[cfg(test)]
pub mod issue_intervention {
    pub use akra_services::application::service::issue_intervention::*;

    mod tests;
}
#[cfg(test)]
pub mod issue_review {
    pub use akra_services::application::service::issue_review::*;

    mod tests;
}
#[cfg(test)]
pub mod issue_triage {
    pub use akra_services::application::service::issue_triage::*;

    mod tests;
}
#[cfg(test)]
pub mod parallel_mode {
    pub use akra_services::application::service::parallel_mode::*;

    mod test_helpers;
    pub(crate) use test_helpers::*;
    pub mod control_plane {
        pub use akra_services::application::service::parallel_mode::control_plane::*;

        mod coverage_tests;
    }
    pub mod distributor {
        pub use akra_services::application::service::parallel_mode::distributor::*;

        mod test_helpers;
        pub(crate) use test_helpers::*;
        pub mod store {
            pub use akra_services::application::service::parallel_mode::distributor::store::*;

            mod test_helpers;
            pub(crate) use test_helpers::*;
        }
    }
    pub mod git_sequence {
        pub use akra_services::application::service::parallel_mode::git_sequence::*;

        mod tests;
    }
    pub mod orchestrator_loop {
        pub use akra_services::application::service::parallel_mode::orchestrator_loop::*;

        mod tests;
    }
    pub mod pool {
        pub use akra_services::application::service::parallel_mode::pool::*;

        mod test_helpers;
        pub(crate) use test_helpers::*;
        pub mod cleanup {
            pub use akra_services::application::service::parallel_mode::pool::cleanup::*;

            mod test_helpers;
            pub(crate) use test_helpers::*;
        }
        pub mod inventory {
            pub use akra_services::application::service::parallel_mode::pool::inventory::*;

            mod tests;
        }
        pub mod paths {
            pub use akra_services::application::service::parallel_mode::pool::paths::*;

            mod test_helpers;
            pub(crate) use test_helpers::*;
            mod tests;
        }
        mod tests;
    }
    pub mod readiness {
        pub use akra_services::application::service::parallel_mode::readiness::*;

        mod test_helpers;
        pub(crate) use test_helpers::*;
    }
    pub mod tests;
    pub mod turn {
        pub use akra_services::application::service::parallel_mode::turn::*;

        mod tests;
    }
}
#[cfg(test)]
pub mod planning {
    pub use akra_services::application::service::planning::*;

    pub mod admin {
        pub use akra_services::application::service::planning::admin::*;

        pub mod crud {
            pub use akra_services::application::service::planning::admin::crud::*;

            mod tests;
        }
        pub mod direction_mutation {
            pub use akra_services::application::service::planning::admin::direction_mutation::*;

            mod tests;
        }
        pub mod documents {
            pub use akra_services::application::service::planning::admin::documents::*;

            mod tests;
        }
        pub mod draft_session {

            mod tests;
        }
        pub mod file_sync {
            pub use akra_services::application::service::planning::admin::file_sync::*;

            mod tests;
        }
        pub mod overview {

            mod tests;
        }
        pub mod reset {

            mod tests;
        }
    }
    pub mod authoring {
        pub use akra_services::application::service::planning::authoring::*;

        pub mod init {
            pub use akra_services::application::service::planning::authoring::init::*;

            mod tests;
        }
        pub mod proposal_promotion {
            pub use akra_services::application::service::planning::authoring::proposal_promotion::*;

            mod tests;
        }
    }
    pub mod repair {
        pub use akra_services::application::service::planning::repair::*;

        pub mod doctor {
            pub use akra_services::application::service::planning::repair::doctor::*;

            mod tests;
        }
        pub mod reconciliation {
            pub use akra_services::application::service::planning::repair::reconciliation::*;

            mod tests;
        }
        pub mod reset {
            pub use akra_services::application::service::planning::repair::reset::*;

            mod tests;
        }
    }
    pub mod runtime {
        pub use akra_services::application::service::planning::runtime::*;

        pub mod intake {
            pub use akra_services::application::service::planning::runtime::intake::*;

            mod tests;
        }
        pub mod manual_intake {
            pub use akra_services::application::service::planning::runtime::manual_intake::*;

            mod tests;
        }
    }
    pub mod shared {
        pub use akra_services::application::service::planning::shared::*;

        pub mod authority_seed {
            pub use akra_services::application::service::planning::shared::authority_seed::*;

            mod tests;
        }
    }
    pub mod use_cases {
        pub use akra_services::application::service::planning::use_cases::*;

        mod coverage_tests;
        mod tests;
    }
    pub mod worker {

        pub mod orchestration {
            pub use akra_services::application::service::planning::worker::orchestration::*;

            mod tests;
        }
    }
}
#[cfg(test)]
pub mod post_turn_evaluation {
    pub use akra_services::application::service::post_turn_evaluation::*;

    pub mod repair {

        mod tests;
    }
    mod tests;
}
#[cfg(test)]
pub mod pr_review {
    pub use akra_services::application::service::pr_review::*;

    mod tests;
}
#[cfg(test)]
pub mod provider_credentials {
    pub use akra_services::application::service::provider_credentials::*;

    mod tests;
}
#[cfg(test)]
pub mod task_verification {
    pub use akra_services::application::service::task_verification::*;

    mod tests;
}
#[cfg(test)]
pub mod work_context {
    pub use akra_services::application::service::work_context::*;

    pub mod path_observation {

        mod tests;
    }
    mod tests;
}
