use crate::domain::akra_work::attempt::ReceiptResult;
use crate::domain::akra_work::engine::ModelChoice;
use crate::domain::akra_work::{Chunk, ChunkState, Decision, Work};
use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Split {
    chunks: Vec<Task>,
    /// 하지 않기로 바뀌어 만들 것이 없는 결정이다.
    unneeded: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Task {
    title: String,
    task: String,
    needs: Vec<usize>,
    /// 남아 있는 조각의 id 이다. `needs` 는 이번에 나눈 것만 가리킨다.
    after: Vec<String>,
    keeps: Vec<String>,
    expected_lines: u32,
    model: String,
    effort: String,
}

/// 맡을 조각을 새로 만들어야 하는 결정이다. 남아 있는 조각이 지금의 답을 지키면 빠진다. 합친 뒤에 답이 바뀐 것은 들어간다.
pub(in super::super) fn owed(work: &Work) -> Vec<String> {
    let kept = |decision: &&Decision| {
        work.chunks.iter().any(|chunk| {
            chunk.state != ChunkState::Dropped
                && chunk.keeps.contains(&decision.id)
                && chunk.revision >= decision.revision
        })
    };
    let owed = work.decisions.iter().filter(|decision| !kept(decision));
    owed.map(|decision| decision.id.clone()).collect()
}

/// Local speech and plan numbers repeat in fresh ledgers sharing the same
/// dot room. Persist the nonce with the chunk, before deriving the remote
/// request id and PR branch. Every subsequent attempt reads that stored id.
pub(in super::super) fn new_chunk_id(plan_id: &str, index: usize) -> String {
    format!("{plan_id}/chunk/{index}-{:032x}", rand::random::<u128>())
}

impl Split {
    pub(super) fn apply(
        self,
        work: &mut Work,
        id: &str,
        result: ReceiptResult,
        models: &[ModelChoice],
    ) -> Result<Vec<String>> {
        ensure!(
            (result == ReceiptResult::Gap) == (self.chunks.is_empty() && self.unneeded.is_empty()),
            "akra_invalid_split"
        );
        if result == ReceiptResult::Gap {
            return Ok(Vec::new());
        }
        work.revision = work
            .revision
            .checked_add(1)
            .context("akra_revision_overflow")?;
        // 만들 것이 없다고 할 수 있는 것은 결정이 바뀌어 뺀 조각이 지키던 것뿐이다. 처음 나눌 때는 결정마다 조각이 있어야 한다.
        let was_dropped = |id: &String| {
            let decision = work.decisions.iter().find(|it| it.id == *id);
            let mut dropped = work.chunks.iter();
            dropped.any(|it| {
                it.state == ChunkState::Dropped
                    && it.keeps.contains(id)
                    && decision.is_some_and(|decision| decision.revision == it.revision)
            })
        };
        ensure!(
            owed(work).iter().all(|id| {
                self.chunks.iter().any(|task| task.keeps.contains(id))
                    || (self.unneeded.contains(id) && was_dropped(id))
            }),
            "akra_decision_unowned"
        );
        let mut ids: Vec<String> = Vec::new();
        for task in self.chunks {
            ensure!(
                !task.title.trim().is_empty()
                    && !task.task.trim().is_empty()
                    && task.expected_lines > 0
                    && task.keeps.iter().all(|key| work
                        .decisions
                        .iter()
                        .any(|d| d.id == *key && d.answer.is_some())),
                "akra_invalid_task"
            );
            // Backward references only: no missing edge, cycle or self dependency.
            let mut needs = task
                .needs
                .into_iter()
                .map(|index| ids.get(index).cloned().context("akra_invalid_dependency"))
                .collect::<Result<Vec<_>>>()?;
            // 빠진 조각은 끝나지 않으므로 기다릴 수 없다.
            let left = |id: &String| {
                let mut chunks = work.chunks.iter();
                chunks.any(|it| it.id == *id && it.state != ChunkState::Dropped)
            };
            ensure!(task.after.iter().all(left), "akra_invalid_dependency");
            needs.extend(task.after);
            let model = ModelChoice {
                model: task.model,
                effort: task.effort,
            };
            let key = new_chunk_id(id, ids.len());
            ids.push(key.clone());
            work.chunks.push(Chunk {
                id: key,
                title: task.title,
                task: task.task,
                needs,
                keeps: task.keeps,
                expected_lines: task.expected_lines,
                model: models.contains(&model).then_some(model),
                revision: work.revision,
                state: ChunkState::Waiting,
                note: None,
                attempt_id: None,
                pull: None,
            });
        }
        Ok(ids)
    }
}
