/// Transport-neutral alert shared by operator-facing clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorAlert {
    pub(crate) kind: OperatorAlertKind,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) audible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OperatorAlertKind {
    PlanningQueueDrained,
}

impl OperatorAlert {
    pub(crate) fn planning_queue_drained() -> Self {
        Self {
            kind: OperatorAlertKind::PlanningQueueDrained,
            title: "All planning tasks complete".to_string(),
            detail: "No actionable or proposed planning work remains.".to_string(),
            audible: true,
        }
    }
}
