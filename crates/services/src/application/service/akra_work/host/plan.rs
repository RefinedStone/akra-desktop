//! 기획을 부르는 곳이다 (#4451). 읽기만 하므로 순환의 스위치 없이, 설정에서 Codex 가 켜져 있으면 돈다. 일마다 하나씩 도는 것은
//! `host/cycle.rs` 의 것을 같이 쓴다: 조각이 정해지면 같은 자리에서 만들기로 이어진다.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;

use super::AkraWorkHost;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotPort;
use crate::application::port::outbound::akra_work_code_port::AkraWorkCodePort;
use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::application::service::akra_work::SpecialistService;
use crate::application::service::akra_work::cycle::Step;
use crate::application::service::akra_work::plan::PlanService;

pub(super) struct Planner {
    bot: Arc<dyn AkraWorkBotPort>,
    settings: Arc<dyn EngineSettingsPort>,
    pub(super) code: Arc<dyn AkraWorkCodePort>,
}

impl AkraWorkHost {
    /// 봇을 잇고, 앞의 실행이 끝내지 못한 기획부터 한다. 잇지 않은 호스트는 기획하지 않는다.
    pub fn start_planning(
        self: &Arc<Self>,
        bot: Arc<dyn AkraWorkBotPort>,
        settings: Arc<dyn EngineSettingsPort>,
        code: Arc<dyn AkraWorkCodePort>,
    ) {
        let _ = self.throws.watch_code.set(code.clone());
        let planner = Planner {
            bot,
            settings,
            code,
        };
        let _ = self.planner.set(planner);
        self.find_cycles();
        self.start_guards();
    }

    /// 기획의 다음 하나를 한다. 모델을 기다린다. `cancel` 은 이번 한 번만의 것이다.
    pub(super) fn plan(&self, work: &super::Work, cancel: &AtomicBool) -> Result<Step> {
        let Some(planner) = self.planner.get() else {
            return Ok(Step::Idle);
        };
        if self.waits_for_codex(planner.bot.as_ref(), planner.settings.as_ref()) {
            return Ok(Step::Idle);
        }
        let service = PlanService {
            specialist: SpecialistService {
                dots: Some(self.throws.as_ref()),
                ledger: self.store.as_ref(),
                bot: planner.bot.as_ref(),
                check_project: Some(&self.project_check(work)),
            },
            settings: planner.settings.as_ref(),
            code: planner.code.as_ref(),
            building: self.cycle.is_some(),
            now: self.now.as_ref(),
        };
        let step =
            service.step_with_context(&work.id, cancel, self.project_context().map(AsRef::as_ref));
        // 실패해도 앞에 적은 것이 있을 수 있다.
        if !matches!(step, Ok(Step::Idle)) {
            self.changes.send_replace(());
        }
        step
    }
}

/// 도는 것이 버려지면 (Gateway 가 멈추면) 부르던 봇도 멈춘다. 그러지 않으면 Gateway 가 모델의 답을 기다린다.
pub(super) struct StopOnDrop(pub Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
