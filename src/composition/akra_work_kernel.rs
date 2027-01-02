//! `AkraWorkKernelPort` 를 저장소 kernel 의 명령과 조회로 옮긴다 (plan 65 C5, #4450). 결정은 하지 않는다.
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::application::port::inbound::kernel_command_port::KernelCommandPort;
use crate::application::port::outbound::akra_work_kernel_port::{
    AkraWorkHandOver, AkraWorkKernelPort, HandOverOutcome, KernelWork,
};
use crate::domain::akra_work::WorkRepository;
use crate::domain::akra_work::attempt::PullRef;
use crate::domain::handed_work::HandedWorkState;
use crate::domain::kernel_spec::{KernelCallError, ReasonCode};
use crate::kernel_protocol::{
    CommandResponse, CommandResult, ERROR_INVALID_PARAMS, KernelCommand, KernelQuery,
    KernelQueryAnswer,
};

const CALLER_AKRA_WORK: &str = "akra-work";

pub(crate) type Connect = Box<dyn Fn(&str) -> Result<Box<dyn KernelCommandPort>> + Send + Sync>;

pub(crate) struct AkraWorkKernelAdapter {
    /// 저장소 폴더의 kernel 에 닿는 길이다. 만들기만 하고 아무것도 보내지 않는다.
    connect: Connect,
}

impl AkraWorkKernelAdapter {
    pub(crate) fn new() -> Self {
        Self::connected_by(Box::new(|workspace| {
            super::kernel_command_execution::build(Path::new(workspace), CALLER_AKRA_WORK)
        }))
    }

    pub(crate) fn connected_by(connect: Connect) -> Self {
        Self { connect }
    }

    /// 거절은 그 호출이 아무것도 하지 않았다는 뜻일 뿐이다. 앞의 호출이 맡긴 일이 있으면 그것이 답이다.
    fn settle_refusal(
        &self,
        repository: &WorkRepository,
        attempt_id: &str,
        reason: &str,
        message: String,
    ) -> HandOverOutcome {
        match self.look(repository, attempt_id) {
            // kernel 이 줄을 읽고 한 거절이 아니다. 답을 잃은 앞의 요청이 아직 그 줄에 있을 수 있다.
            Ok(KernelWork::NotKnown) if reason == ReasonCode::KernelUnreachable.name() => {
                unknown(&message)
            }
            Ok(KernelWork::NotKnown) => HandOverOutcome::Refused {
                reason: reason.to_owned(),
                message,
            },
            Ok(_) => HandOverOutcome::Accepted,
            Err(error) => unknown(&format!("{message} / {error:#}")),
        }
    }
}

impl AkraWorkKernelPort for AkraWorkKernelAdapter {
    fn hand_over(&self, request: AkraWorkHandOver<'_>) -> HandOverOutcome {
        let refused = |reason: &str, message| {
            self.settle_refusal(request.repository, request.attempt_id, reason, message)
        };
        let command = KernelCommand::HandOverWork {
            attempt_id: request.attempt_id.to_owned(),
            title: request.title.to_owned(),
            task: request.task.to_owned(),
            base_branch: request.repository.base_branch.0.clone(),
            start_commit_sha: request.start_commit_sha.map(str::to_owned),
            seen_projects: request.seen_projects.to_vec(),
            granted_projects: request.granted_projects.to_vec(),
        };
        let sent = (self.connect)(&request.repository.workspace.0).and_then(|kernel| {
            let payload = serde_json::to_value(&command)?;
            anyhow::ensure!(
                !request.cancel.load(std::sync::atomic::Ordering::Acquire),
                "akra_work_stopped"
            );
            kernel.command(command.kind(), payload, None)
        });
        let answer = match sent {
            Ok(answer) => answer,
            Err(error) => {
                return match error.downcast_ref::<KernelCallError>() {
                    Some(call) if call.code == ERROR_INVALID_PARAMS => {
                        refused("invalid_request", call.message.clone())
                    }
                    _ => unknown(&format!("{error:#}")),
                };
            }
        };
        let answer: CommandResponse = match serde_json::from_value(answer) {
            Ok(answer) => answer,
            Err(error) => return unknown(&format!("the kernel answer has another shape: {error}")),
        };
        if let Some(rejection) = answer.rejection {
            return refused(rejection.reason.name(), rejection.message);
        }
        match answer.result {
            Some(CommandResult::WorkHandedOver { .. }) => HandOverOutcome::Accepted,
            _ => unknown(
                answer
                    .failure
                    .as_deref()
                    .unwrap_or("the kernel did not confirm the work"),
            ),
        }
    }

    fn look(&self, repository: &WorkRepository, attempt_id: &str) -> Result<KernelWork> {
        let query = KernelQuery::HandedWork {
            attempt_id: attempt_id.to_owned(),
        };
        let answer = (self.connect)(&repository.workspace.0)?
            .query(serde_json::to_value(&query)?, false)
            .context("the kernel did not answer about the handed work")?;
        let KernelQueryAnswer::HandedWork {
            attempt_id: answered,
            work: Some(work),
        } = serde_json::from_value(answer).context("the kernel answer has another shape")?
        else {
            bail!("the kernel cannot read the handed work now");
        };
        if answered != attempt_id {
            bail!("the kernel answered about another attempt");
        }
        Ok(match work {
            HandedWorkState::NotKnown => KernelWork::NotKnown,
            HandedWorkState::Waiting => KernelWork::Waiting,
            HandedWorkState::Running => KernelWork::Running,
            HandedWorkState::Pull { number, head_sha } => KernelWork::Pull(PullRef {
                repository_id: repository.id.0.clone(),
                number,
                head_sha,
            }),
            HandedWorkState::Failed { reason } => KernelWork::Failed(reason),
        })
    }
}

fn unknown(detail: &str) -> HandOverOutcome {
    HandOverOutcome::Unknown {
        detail: detail.to_owned(),
    }
}

#[cfg(test)]
mod tests;
