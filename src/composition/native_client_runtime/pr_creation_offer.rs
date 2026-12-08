//! PR 생성 제안의 기록이다 (#2819). 관찰과 만료는 core 를 거치지 않으므로 커널의 턴 자리와 연산을 바꾸지 않는다.
//!
//! 등록 결정은 두 걸음이다. 커널이 명령을 받아 기록하고(`command_received`), worker 가 작업 트리, GitHub, 리뷰 설정을
//! 읽는다. 읽은 값이 돌아오면 커널 스레드가 저장소 거래 하나로 결정을 적용하고 명령의 끝을 기록한다. 커널 스레드는
//! git, 네트워크, 하위 프로세스를 부르지 않는다. 시작할 때 리뷰 시작을 적지 못한 등록도 worker 가 마친다.
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender};

use super::*;
use crate::application::service::pr_creation_offer::{
    PrCreationOfferResolved, PrCreationOfferService,
};
use crate::domain::pr_creation_offer::{
    OfferDecision, PrCreationObservation, PrCreationOfferResolution, PrDecisionEvidence,
    PrPollEvidence,
};

/// 만료를 확인하는 간격이다. 만료 시각은 분 단위이므로 이 만큼 늦어도 된다.
const EXPIRY_CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// worker 에 일을 넘긴다. 제품은 스레드를 만들고, 시뮬레이션은 그 자리에서 실행한다.
pub(crate) type PrCreationWorker = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// 저장소 커널 하나의 PR 생성 제안 상태이다.
pub(crate) struct PrCreationOffers {
    service: Arc<PrCreationOfferService>,
    next_expiry: Option<Instant>,
    work_sender: Sender<PrCreationWork>,
    work: Receiver<PrCreationWork>,
    pending: BTreeMap<u64, PendingPrDecision>,
    next_ticket: u64,
    run_work: PrCreationWorker,
}

/// worker 가 커널에 돌려주는 일이다.
enum PrCreationWork {
    Evidence {
        ticket: u64,
        evidence: Box<Result<PrDecisionEvidence, String>>,
    },
    Recovered(Vec<PrCreationOfferResolved>),
}

/// 받고 기록했지만 증거를 기다리는 등록 결정이다.
struct PendingPrDecision {
    command: StoredCommand,
    admission: Option<CommandAdmission>,
    caller: Option<String>,
}

/// 등록 결정을 받은 결과이다. `Reading` 이면 호스트가 답을 들고 있다가 `finish_pr_creation_work` 의 같은 번호로 답한다.
pub(crate) enum PrDecisionStart {
    Done(ClientCommandDispatch),
    Reading(u64),
}

impl NativeClientRuntime {
    /// 저장소 커널만 붙인다. 없으면 관찰을 버린다. 붙이면 리뷰 시작을 적지 못한 등록을 한 번 마친다.
    pub(crate) fn attach_pr_creation_offers(&mut self, service: Arc<PrCreationOfferService>) {
        let run_work: PrCreationWorker = Arc::new(|work| {
            drop(
                crate::composition::core_effect_worker::spawn_worker_with_panic_fallback(
                    work,
                    || tracing::warn!("PR creation offer work stopped after a panic"),
                ),
            );
        });
        self.attach_pr_creation_offers_with(service, run_work);
    }

    pub(crate) fn attach_pr_creation_offers_with(
        &mut self,
        service: Arc<PrCreationOfferService>,
        run_work: PrCreationWorker,
    ) {
        let (work_sender, work) = std::sync::mpsc::channel();
        let offers = PrCreationOffers {
            service,
            next_expiry: None,
            work_sender,
            work,
            pending: BTreeMap::new(),
            next_ticket: 1,
            run_work,
        };
        self.start_review_recovery(&offers);
        self.pr_creation_offers = Some(offers);
    }

    fn start_review_recovery(&self, offers: &PrCreationOffers) {
        let service = offers.service.clone();
        let sender = offers.work_sender.clone();
        let waker = self.host_waker();
        (offers.run_work)(Box::new(move || match service.recover_reviews() {
            Ok(recovered) if !recovered.is_empty() => {
                let _ = sender.send(PrCreationWork::Recovered(recovered));
                waker.wake();
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(error = %error, "PR registrations were not recovered"),
        }));
    }

    /// Gateway 가 본 명령과 GitHub 읽기가 맞으면 제안을 연다. 같은 PR 의 재전송은 기록하지 않는다.
    pub(crate) fn record_pr_creation_observed(
        &mut self,
        observation: PrCreationObservation,
        poll: PrPollEvidence,
    ) {
        let Some(offers) = &self.pr_creation_offers else {
            return;
        };
        match offers.service.observe(observation, &poll) {
            Ok(Some(offered)) => self.record_kernel_events(vec![KernelEvent::PrCreationOffered {
                thread_id: offered.thread_id,
                repository: offered.pr.repository().to_owned(),
                number: offered.pr.number(),
                head_sha: offered.head_sha,
                revision: offered.revision,
                expires_at: unix_seconds_text(offered.expires_at),
            }]),
            Ok(None) => {}
            Err(error) => tracing::warn!(error = %error, "PR creation offer was not stored"),
        }
    }

    /*
     * 등록 결정을 받는다. 다시 보낸 키와 거절은 바로 답한다. 처음 받은 등록은 기록하고 증거 읽기를 worker 에 넘긴다.
     * 무시 결정과 이미 증거가 있는 명령은 읽을 것이 없으므로 바로 실행한다.
     */
    pub(crate) fn begin_pr_creation_decision(
        &mut self,
        command: KernelClientCommand,
        descriptor: Option<&KernelCommandDescriptor>,
    ) -> PrDecisionStart {
        let (repository, number) = match (&command, &self.pr_creation_offers) {
            (KernelClientCommand::Stored(stored), Some(_)) => match stored.as_ref() {
                StoredCommand::DecidePrCreationOffer {
                    repository,
                    number,
                    decision: OfferDecision::Accept,
                    evidence: None,
                    ..
                } => (repository.clone(), *number),
                _ => {
                    return PrDecisionStart::Done(
                        self.dispatch_client_command(command, descriptor),
                    );
                }
            },
            _ => return PrDecisionStart::Done(self.dispatch_client_command(command, descriptor)),
        };
        let admission = match self.admit_client_command(descriptor) {
            Ok(admission) => admission,
            Err(answered) => return PrDecisionStart::Done(*answered),
        };
        let KernelClientCommand::Stored(stored) = command else {
            unreachable!("the PR creation decision is a stored command");
        };
        let waker = self.host_waker();
        let offers = self
            .pr_creation_offers
            .as_mut()
            .expect("the PR creation offers were checked above");
        let ticket = offers.next_ticket;
        offers.next_ticket += 1;
        offers.pending.insert(
            ticket,
            PendingPrDecision {
                command: *stored,
                admission,
                caller: descriptor.and_then(|value| value.caller.clone()),
            },
        );
        let service = offers.service.clone();
        let sender = offers.work_sender.clone();
        (offers.run_work)(Box::new(move || {
            let read = crate::panic_observation::catch_redacted_worker_unwind(|| {
                service.read_decision_evidence(&repository, number)
            });
            let evidence = match read {
                Ok(Ok(evidence)) => Ok(evidence),
                Ok(Err(error)) => Err(command_failure_detail(&format!("{error:#}"))),
                Err(_) => Err("reading the PR creation evidence stopped after a panic".to_owned()),
            };
            let _ = sender.send(PrCreationWork::Evidence {
                ticket,
                evidence: Box::new(evidence),
            });
            waker.wake();
        }));
        PrDecisionStart::Reading(ticket)
    }

    /// 등록 결정이 증거를 기다리는가이다. 기다리는 동안 커널은 한가하지 않다.
    pub(super) fn has_pending_pr_creation_decision(&self) -> bool {
        self.pr_creation_offers
            .as_ref()
            .is_some_and(|offers| !offers.pending.is_empty())
    }

    /// worker 가 돌려준 일을 마친다. 증거가 온 등록 결정은 여기서 실행하고 그 번호와 함께 돌려준다.
    pub(crate) fn finish_pr_creation_work(&mut self) -> Vec<(u64, ClientCommandDispatch)> {
        let Some(offers) = &self.pr_creation_offers else {
            return Vec::new();
        };
        let work = offers.work.try_iter().collect::<Vec<_>>();
        let mut finished = Vec::new();
        for item in work {
            match item {
                PrCreationWork::Recovered(recovered) => {
                    let events = recovered.into_iter().filter_map(resolved_event).collect();
                    self.record_kernel_events(events);
                }
                PrCreationWork::Evidence { ticket, evidence } => {
                    if let Some(dispatch) = self.run_pending_pr_decision(ticket, *evidence) {
                        finished.push((ticket, dispatch));
                    }
                }
            }
        }
        finished
    }

    fn run_pending_pr_decision(
        &mut self,
        ticket: u64,
        read: Result<PrDecisionEvidence, String>,
    ) -> Option<ClientCommandDispatch> {
        let PendingPrDecision {
            mut command,
            admission,
            caller,
        } = self.pr_creation_offers.as_mut()?.pending.remove(&ticket)?;
        if let StoredCommand::DecidePrCreationOffer { evidence, .. } = &mut command {
            *evidence = Some(read);
        }
        Some(self.dispatch_stored_command(command, admission, caller.as_deref(), None))
    }

    /// 결정 명령의 끝을 기록한다. 바뀐 것이 없으면 기록하지 않는다. 다시 연 제안은 새 판의 제안으로 기록한다.
    pub(super) fn record_pr_creation_decision(&mut self, result: &StoredCommandResult) {
        let StoredCommandResult::PrCreationOfferDecided {
            thread_id,
            repository,
            number,
            resolution,
            review,
            changed: true,
            revision,
            head_sha,
            expires_at,
        } = result
        else {
            return;
        };
        let event = match resolution {
            PrCreationOfferResolution::Revalidated => KernelEvent::PrCreationOffered {
                thread_id: thread_id.clone(),
                repository: repository.clone(),
                number: *number,
                head_sha: head_sha.clone(),
                revision: *revision,
                expires_at: unix_seconds_text(*expires_at),
            },
            _ => KernelEvent::PrCreationOfferResolved {
                thread_id: thread_id.clone(),
                repository: repository.clone(),
                number: *number,
                resolution: *resolution,
                review: *review,
            },
        };
        self.record_kernel_events(vec![event]);
    }

    /// 마감이 지난 제안을 만료로 닫고 기록한다. 주기마다 부르지만 간격마다 한 번만 읽는다.
    pub(super) fn expire_pr_creation_offers(&mut self, now: Instant) {
        let Some(offers) = &mut self.pr_creation_offers else {
            return;
        };
        if offers.next_expiry.is_some_and(|next| next > now) {
            return;
        }
        offers.next_expiry = Some(now + EXPIRY_CHECK_INTERVAL);
        match offers.service.expire() {
            Ok(expired) => {
                let events = expired
                    .into_iter()
                    .filter_map(resolved_event)
                    .collect::<Vec<_>>();
                if !events.is_empty() {
                    self.record_kernel_events(events);
                }
            }
            Err(error) => tracing::warn!(error = %error, "PR creation offers could not expire"),
        }
    }
}

fn resolved_event(resolved: PrCreationOfferResolved) -> Option<KernelEvent> {
    resolved
        .changed
        .then(|| KernelEvent::PrCreationOfferResolved {
            thread_id: resolved.thread_id,
            repository: resolved.pr.repository().to_owned(),
            number: resolved.pr.number(),
            resolution: resolved.resolution,
            review: resolved.review,
        })
}

/// 클라이언트가 읽는 RFC 3339 UTC 시각이다.
pub(crate) fn unix_seconds_text(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
