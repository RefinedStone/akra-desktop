//! #3739. A project owns a goal that spans repositories. Each member goal runs in one repository;
//! the project orders them and joins their results. No clock, storage or provider here.
use super::{Goal, Phase};
use serde::{Deserialize, Serialize};

/// Project membership of one goal. `after` lists goals of the same project that must be done first.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectLink {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectGate {
    /// No prerequisite, or every prerequisite is done.
    Open,
    /// A prerequisite is still in progress.
    Wait,
    /// A prerequisite was cancelled or is gone. The goal must not run by itself.
    Broken,
}

pub(crate) fn project_gate(goals: &[Goal], goal: &Goal) -> ProjectGate {
    let Some(link) = &goal.project else {
        return ProjectGate::Open;
    };
    let mut gate = ProjectGate::Open;
    for id in &link.after {
        let prerequisite = goals.iter().find(|other| {
            &other.id == id && other.project.as_ref().is_some_and(|p| p.id == link.id)
        });
        match prerequisite.map(|other| other.phase) {
            Some(Phase::Done) => {}
            Some(Phase::Cancelled) | None => return ProjectGate::Broken,
            Some(_) => gate = ProjectGate::Wait,
        }
    }
    gate
}

/// The joined state of one project. Done only when every member goal is done.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectSummary {
    pub id: String,
    pub goals: Vec<String>,
    pub done: usize,
    pub cancelled: usize,
    pub complete: bool,
}

pub(crate) fn project_summaries(goals: &[Goal]) -> Vec<ProjectSummary> {
    let mut summaries: Vec<ProjectSummary> = Vec::new();
    for goal in goals {
        let Some(link) = &goal.project else { continue };
        let index = match summaries.iter().position(|summary| summary.id == link.id) {
            Some(index) => index,
            None => {
                summaries.push(ProjectSummary {
                    id: link.id.clone(),
                    goals: Vec::new(),
                    done: 0,
                    cancelled: 0,
                    complete: false,
                });
                summaries.len() - 1
            }
        };
        let summary = &mut summaries[index];
        summary.goals.push(goal.id.clone());
        summary.done += usize::from(goal.phase == Phase::Done);
        summary.cancelled += usize::from(goal.phase == Phase::Cancelled);
    }
    for summary in &mut summaries {
        summary.complete = summary.done == summary.goals.len();
    }
    summaries
}
