//! The completed work and budget shared by JSON, relocation and CI watch tests.
use super::WEEK;
use crate::domain::akra_work::{Budget, Work, WorkRepository, WorkStage, speech::ProjectKey};

pub(super) const NOW: i64 = 1_000_000;

pub(super) fn completed_work(id: &str) -> Work {
    Work {
        id: id.into(),
        version: 4,
        project: "alpha".into(),
        project_id: Some(ProjectKey {
            id: "project".into(),
            generation: 1,
        }),
        repository: Some(WorkRepository {
            id: "R_1".into(),
            workspace: "fixture".into(),
            base_branch: "dev".into(),
        }),
        goal: "feature".into(),
        check: None,
        revision: 3,
        stage: WorkStage::Done,
        decisions: vec![],
        questions: vec![],
        sheet: vec![],
        chunks: vec![],
        budget: Budget {
            sends_left: 9,
            until: NOW + WEEK,
        },
    }
}
