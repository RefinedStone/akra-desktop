use crate::domain::akra_work::attempt::ReceiptResult;
use crate::domain::akra_work::engine::ModelChoice;
use crate::domain::akra_work::{Chunk, ChunkState, Work};
use anyhow::{Context, Result, ensure};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Split {
    chunks: Vec<Task>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Task {
    title: String,
    task: String,
    needs: Vec<usize>,
    keeps: Vec<String>,
    expected_lines: u32,
    model: String,
    effort: String,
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
            (result == ReceiptResult::Gap) == self.chunks.is_empty(),
            "akra_invalid_split"
        );
        if result == ReceiptResult::Gap {
            return Ok(Vec::new());
        }
        work.revision = work
            .revision
            .checked_add(1)
            .context("akra_revision_overflow")?;
        for chunk in &mut work.chunks {
            match chunk.state {
                ChunkState::Waiting => chunk.state = ChunkState::Dropped,
                ChunkState::Merged | ChunkState::Dropped => (),
                _ => anyhow::bail!("akra_split_in_progress"),
            }
        }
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
            let needs = task
                .needs
                .into_iter()
                .map(|index| ids.get(index).cloned().context("akra_invalid_dependency"))
                .collect::<Result<_>>()?;
            let model = ModelChoice {
                model: task.model,
                effort: task.effort,
            };
            let key = format!("{id}/chunk/{}", ids.len());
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
