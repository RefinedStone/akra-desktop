//! PR 생성 제안의 기록이다 (#2819). 관찰과 만료는 core 를 거치지 않으므로 커널의 턴 자리와 연산을 바꾸지 않는다.
use super::*;
use crate::application::service::pr_creation_offer::{
    PrCreationOfferResolved, PrCreationOfferService,
};
use crate::domain::pr_creation_offer::{PrCreationObservation, PrPollEvidence};

/// 만료를 확인하는 간격이다. 만료 시각은 분 단위이므로 이 만큼 늦어도 된다.
const EXPIRY_CHECK_INTERVAL: Duration = Duration::from_secs(5);

impl NativeClientRuntime {
    /// 저장소 커널만 붙인다. 없으면 관찰을 버린다.
    pub(crate) fn attach_pr_creation_offers(&mut self, service: Arc<PrCreationOfferService>) {
        self.pr_creation_offers = Some(service);
    }

    /// Gateway 가 본 명령과 GitHub 읽기가 맞으면 제안을 연다. 같은 PR 의 재전송은 기록하지 않는다.
    pub(crate) fn record_pr_creation_observed(
        &mut self,
        observation: PrCreationObservation,
        poll: PrPollEvidence,
    ) {
        let Some(service) = &self.pr_creation_offers else {
            return;
        };
        match service.observe(observation, &poll) {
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

    /// 결정 명령의 끝을 기록한다.
    pub(super) fn record_pr_creation_decision(&mut self, result: &StoredCommandResult) {
        if let StoredCommandResult::PrCreationOfferDecided {
            thread_id,
            repository,
            number,
            resolution,
            review,
        } = result
        {
            self.record_kernel_events(vec![KernelEvent::PrCreationOfferResolved {
                thread_id: thread_id.clone(),
                repository: repository.clone(),
                number: *number,
                resolution: *resolution,
                review: *review,
            }]);
        }
    }

    /// 마감이 지난 제안을 만료로 닫고 기록한다. 주기마다 부르지만 간격마다 한 번만 읽는다.
    pub(super) fn expire_pr_creation_offers(&mut self, now: Instant) {
        let Some(service) = &self.pr_creation_offers else {
            return;
        };
        if self.next_pr_creation_expiry.is_some_and(|next| next > now) {
            return;
        }
        self.next_pr_creation_expiry = Some(now + EXPIRY_CHECK_INTERVAL);
        match service.expire() {
            Ok(expired) => {
                let events = expired.into_iter().map(resolved_event).collect::<Vec<_>>();
                if !events.is_empty() {
                    self.record_kernel_events(events);
                }
            }
            Err(error) => tracing::warn!(error = %error, "PR creation offers could not expire"),
        }
    }
}

fn resolved_event(resolved: PrCreationOfferResolved) -> KernelEvent {
    KernelEvent::PrCreationOfferResolved {
        thread_id: resolved.thread_id,
        repository: resolved.pr.repository().to_owned(),
        number: resolved.pr.number(),
        resolution: resolved.resolution,
        review: resolved.review,
    }
}

/// 클라이언트가 읽는 RFC 3339 UTC 시각이다.
pub(crate) fn unix_seconds_text(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
