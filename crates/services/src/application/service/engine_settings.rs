//! The settings use case and the live pre-dispatch permission check.
use std::sync::{Arc, Mutex};

use crate::application::port::inbound::akra_work_host_port::{
    EngineSettingsHostPort, EnginesResponse, StaleEngineSettings, UpdateEnginesRequest,
};
use crate::application::port::outbound::akra_work_store_port::{
    EngineModelCatalogPort, EngineSettingsPort,
};
use crate::application::port::outbound::dots_port::DotsPort;
use crate::domain::akra_work::engine::{Engine, EngineSettings};

pub struct EngineSettingsService {
    store: Arc<dyn EngineSettingsPort>,
    models: Arc<dyn EngineModelCatalogPort>,
    dots: Option<Arc<dyn DotsPort>>,
    // Changes on every completed write, including an explicit no-op revocation.
    serial: Mutex<u64>,
    changed: Option<Box<dyn Fn() + Send + Sync>>,
}

impl EngineSettingsService {
    pub fn new(
        store: Arc<dyn EngineSettingsPort>,
        models: Arc<dyn EngineModelCatalogPort>,
        dots: Option<Arc<dyn DotsPort>>,
    ) -> Self {
        Self {
            store,
            models,
            dots,
            serial: Mutex::new(0),
            changed: None,
        }
    }

    /// 사람이 설정을 저장한 뒤마다 부른다.
    pub fn on_change(mut self, changed: Box<dyn Fn() + Send + Sync>) -> Self {
        self.changed = Some(changed);
        self
    }

    fn response(settings: EngineSettings) -> EnginesResponse {
        EnginesResponse {
            settings,
            ready: Engine::ALL
                .into_iter()
                .filter(|engine| engine.traits().ready)
                .collect(),
        }
    }

    fn current(&self) -> anyhow::Result<(EngineSettings, u64)> {
        let generation = self
            .serial
            .lock()
            .map_err(|_| anyhow::anyhow!("engine settings unavailable"))?;
        Ok((self.store.load(), *generation))
    }
}

impl EngineSettingsHostPort for EngineSettingsService {
    fn read(&self) -> anyhow::Result<EnginesResponse> {
        let (mut settings, generation) = self.current()?;
        let before = settings.clone();
        let choices: Vec<_> = settings
            .plan
            .iter()
            .chain(settings.stages.values())
            .collect();
        if !choices.is_empty()
            && let Ok(missing) = self.models.unsupported(&choices)
        {
            settings.plan = settings.plan.filter(|choice| !missing.contains(choice));
            settings
                .stages
                .retain(|_, choice| !missing.contains(choice));
        }
        if settings != before {
            // A confirmed missing choice reverts to Auto. A temporary catalog
            // failure retains the saved choice so revocation never needs a model read.
            let mut guard = self
                .serial
                .lock()
                .map_err(|_| anyhow::anyhow!("engine settings unavailable"))?;
            anyhow::ensure!(
                *guard == generation && self.store.load() == before,
                StaleEngineSettings
            );
            let next = guard.checked_add(1).ok_or(StaleEngineSettings)?;
            self.store.save(&settings)?;
            *guard = next;
        }
        Ok(Self::response(settings))
    }

    fn update(&self, request: UpdateEnginesRequest) -> anyhow::Result<EnginesResponse> {
        let mut settings = request.settings();
        anyhow::ensure!(settings.valid(), "invalid or unavailable engine settings");
        let (before, generation) = self.current()?;
        if request.stages.is_none() {
            settings.stages.clone_from(&before.stages);
        }
        if let Some(expected) = request.expected {
            anyhow::ensure!(expected == before, StaleEngineSettings);
        }
        // Only a new delegation grant or changed target requires a Dot lookup.
        // Revocation and unrelated edits must not depend on provider availability.
        if settings.on.contains(&Engine::Dot)
            && (!before.on.contains(&Engine::Dot) || before.dot_id != settings.dot_id)
        {
            let dots = self
                .dots
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("dot list unavailable"))?;
            let available = dots
                .list_dots()
                .map_err(|_| anyhow::anyhow!("dot list unavailable"))?;
            anyhow::ensure!(
                available
                    .iter()
                    .any(|dot| Some(dot.id.as_str()) == settings.dot_id.as_deref()
                        && dot
                            .messaging_room_id
                            .as_ref()
                            .is_some_and(|id| !id.trim().is_empty())
                        && !dot.paused),
                "selected dot is unavailable"
            );
        }
        let changed = settings.stages.iter().filter_map(|(role, choice)| {
            (before.stages.get(role) != Some(choice)).then_some(choice)
        });
        let choices: Vec<_> = settings
            .plan
            .iter()
            .filter(|_| settings.plan != before.plan)
            .chain(changed)
            .collect();
        if !choices.is_empty() {
            anyhow::ensure!(
                before.allows(Engine::Codex, None) && settings.allows(Engine::Codex, None),
                "Codex model selection is disabled"
            );
            anyhow::ensure!(
                self.models
                    .unsupported(&choices)
                    .map_err(|_| anyhow::anyhow!("model catalog unavailable"))?
                    .is_empty(),
                "model or effort is unavailable"
            );
        }
        // A different request may revoke the grant while the provider is being
        // read. A no-op OFF or OFF -> ON -> OFF is still a revocation barrier.
        // The generation protects admitted requests; the optional wire expected
        // remains value-based for A1 compatibility, not a durable client revision.
        let mut guard = self
            .serial
            .lock()
            .map_err(|_| anyhow::anyhow!("engine settings unavailable"))?;
        anyhow::ensure!(
            *guard == generation && self.store.load() == before,
            StaleEngineSettings
        );
        // Check against the validated snapshot before committing any new grant.
        if !choices.is_empty() {
            anyhow::ensure!(
                settings.on == before.on && settings.dot_id == before.dot_id,
                "change execution permissions separately"
            );
        }
        let next = guard.checked_add(1).ok_or(StaleEngineSettings)?;
        self.store.save(&settings)?;
        *guard = next;
        drop(guard);
        if (before.on != settings.on || before.dot_id != settings.dot_id)
            && let Some(changed) = &self.changed
        {
            changed();
        }
        Ok(Self::response(settings))
    }

    /// Call immediately before a dispatch, with the exact destination identity.
    /// Reload from the Gateway-owned store on every send, not a UI/cache value.
    fn allows_send(&self, engine: Engine, dot_id: Option<&str>) -> bool {
        let Ok(_guard) = self.serial.lock() else {
            return false;
        };
        (engine != Engine::Dot || self.dots.is_some()) && self.store.load().allows(engine, dot_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::akra_work::engine::ModelChoice;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    struct Memory(Mutex<EngineSettings>);
    impl EngineSettingsPort for Memory {
        fn load(&self) -> EngineSettings {
            self.0.lock().unwrap().clone()
        }
        fn save(&self, settings: &EngineSettings) -> anyhow::Result<()> {
            *self.0.lock().unwrap() = settings.clone();
            Ok(())
        }
    }
    #[test]
    fn a_catalog_outage_uses_one_request_and_does_not_block_revocation() {
        use crate::domain::akra_work::attempt::Role;
        struct Outage(std::sync::atomic::AtomicUsize);
        impl EngineModelCatalogPort for Outage {
            fn supports(&self, _: &ModelChoice) -> anyhow::Result<bool> {
                panic!("must not open a session for each choice")
            }
            fn unsupported(&self, choices: &[&ModelChoice]) -> anyhow::Result<Vec<ModelChoice>> {
                assert_eq!(choices.len(), 5);
                self.0.fetch_add(1, Ordering::SeqCst);
                anyhow::bail!("catalog timeout")
            }
        }
        let catalog = Arc::new(Outage(Default::default()));
        let store = Arc::new(Memory::default());
        let choice = ModelChoice {
            model: "model".into(),
            effort: "high".into(),
        };
        let saved = EngineSettings {
            on: vec![Engine::Codex],
            plan: Some(choice.clone()),
            stages: [Role::Build, Role::Review, Role::Split, Role::Explore]
                .into_iter()
                .map(|role| (role, choice.clone()))
                .collect(),
            ..Default::default()
        };
        store.save(&saved).unwrap();
        let service = EngineSettingsService::new(store.clone(), catalog.clone(), None);
        assert_eq!(service.read().unwrap().settings, saved);
        let mut off = saved.clone();
        off.on.clear();
        service.update(request(off.clone(), Some(saved))).unwrap();
        assert_eq!(store.load(), off);
        assert_eq!(catalog.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn stage_retirement_is_selective_and_persistent() {
        use crate::domain::akra_work::attempt::Role;
        let supported = ModelChoice {
            model: "advertised".into(),
            effort: "advertised-effort".into(),
        };
        for retired in [
            ModelChoice {
                model: "removed".into(),
                ..supported.clone()
            },
            ModelChoice {
                effort: "removed".into(),
                ..supported.clone()
            },
        ] {
            let store = Arc::new(Memory::default());
            let catalog = Arc::new(Catalog(AtomicBool::new(true), AtomicBool::new(true)));
            let restart = || EngineSettingsService::new(store.clone(), catalog.clone(), None);
            let mut saved = EngineSettings {
                plan: Some(supported.clone()),
                stages: [(Role::Review, retired), (Role::Build, supported.clone())].into(),
                ..EngineSettings::default()
            };
            store.save(&saved).unwrap();
            assert_eq!(restart().read().unwrap().settings, saved);
            assert_eq!(store.load(), saved);
            catalog.1.store(false, Ordering::SeqCst);
            saved.stages.remove(&Role::Review);
            assert_eq!(restart().read().unwrap().settings, saved);
            catalog.1.store(true, Ordering::SeqCst);
            assert_eq!(restart().read().unwrap().settings, saved);
            let mut legacy = request(saved.clone(), None);
            legacy.stages = None;
            assert_eq!(restart().update(legacy).unwrap().settings, saved);
            let mut auto = saved.clone();
            auto.stages.clear();
            restart()
                .update(request(auto.clone(), Some(saved)))
                .unwrap();
            assert_eq!(store.load(), auto);
        }
    }

    struct Dots;
    impl DotsPort for Dots {
        fn list_dots(
            &self,
        ) -> anyhow::Result<Vec<crate::application::port::outbound::dots_port::DotSummary>>
        {
            use crate::application::port::outbound::dots_port::DotSummary;
            Ok(vec![DotSummary {
                id: "chosen".into(),
                display_name: "fake".into(),
                status: "active".into(),
                kind: "orbit".into(),
                paused: false,
                root_thread_id: Some("fake-thread".into()),
                messaging_room_id: Some("fake-room".into()),
            }])
        }
        fn room_messages(
            &self,
            _: &str,
        ) -> anyhow::Result<crate::application::port::outbound::dots_port::DotRoomMessages>
        {
            panic!("not needed")
        }
        fn watch_room(
            &self,
            _: &str,
            _: crate::application::port::outbound::dots_port::DotLiveListener,
        ) -> anyhow::Result<Box<dyn Send>> {
            panic!("not needed")
        }
        fn send_room_message(&self, _: &str, _: &str) -> anyhow::Result<()> {
            panic!("settings must not send anything")
        }
        fn send_room_request(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> anyhow::Result<crate::application::port::outbound::dots_port::DotSendReceipt> {
            panic!("settings must not send anything")
        }
        fn room_messages_after(
            &self,
            _: &str,
            _: &str,
        ) -> anyhow::Result<crate::application::port::outbound::dots_port::DotMessagePage> {
            panic!("not needed")
        }
        fn activity_topics(
            &self,
            _: &str,
            _: Option<&str>,
        ) -> anyhow::Result<crate::application::port::outbound::dots_port::DotActivityTopicPage>
        {
            panic!("not needed")
        }
        fn activity_items(
            &self,
            _: &str,
            _: &str,
        ) -> anyhow::Result<Vec<crate::application::port::outbound::dots_port::DotActivityItem>>
        {
            panic!("not needed")
        }
    }
    struct Catalog(AtomicBool, AtomicBool);
    impl EngineModelCatalogPort for Catalog {
        fn supports(&self, choice: &ModelChoice) -> anyhow::Result<bool> {
            anyhow::ensure!(!self.1.load(Ordering::SeqCst), "catalog unavailable");
            Ok(self.0.load(Ordering::SeqCst)
                && choice.model == "advertised"
                && choice.effort == "advertised-effort")
        }
    }
    fn request(settings: EngineSettings, expected: Option<EngineSettings>) -> UpdateEnginesRequest {
        UpdateEnginesRequest {
            on: settings.on,
            dot_id: settings.dot_id,
            plan: settings.plan,
            stages: Some(settings.stages),
            expected,
        }
    }

    #[test]
    fn only_permission_changes_interrupt_active_work() {
        let interrupted = Arc::new(AtomicBool::new(false));
        let signal = interrupted.clone();
        let service = EngineSettingsService::new(
            Arc::new(Memory::default()),
            Arc::new(Catalog(AtomicBool::new(true), AtomicBool::new(false))),
            None,
        )
        .on_change(Box::new(move || signal.store(true, Ordering::SeqCst)));
        let mut settings = EngineSettings::default();
        let choice = ModelChoice {
            model: "advertised".into(),
            effort: "advertised-effort".into(),
        };
        settings.plan = Some(choice.clone());
        settings
            .stages
            .insert(crate::domain::akra_work::attempt::Role::Read, choice);
        service.update(request(settings.clone(), None)).unwrap();
        assert!(!interrupted.load(Ordering::SeqCst));
        settings.on.clear();
        service.update(request(settings, None)).unwrap();
        assert!(interrupted.load(Ordering::SeqCst));
    }

    #[test]
    fn model_selection_cannot_grant_execution_or_use_dot_as_codex() {
        let store = Arc::new(Memory::default());
        let catalog = Arc::new(Catalog(AtomicBool::new(true), AtomicBool::new(false)));
        let service = EngineSettingsService::new(store.clone(), catalog, Some(Arc::new(Dots)));
        let mut settings = EngineSettings {
            on: vec![Engine::Dot, Engine::Codex],
            dot_id: Some("chosen".into()),
            ..EngineSettings::default()
        };
        let choice = ModelChoice {
            model: "advertised".into(),
            effort: "advertised-effort".into(),
        };
        settings.plan = Some(choice.clone());
        assert!(service.update(request(settings.clone(), None)).is_err());
        assert_eq!(store.load(), EngineSettings::default());

        settings.plan = None;
        settings.on = vec![Engine::Dot];
        service.update(request(settings.clone(), None)).unwrap();
        settings.plan = Some(choice);
        assert!(service.update(request(settings.clone(), None)).is_err());
        settings.on.push(Engine::Codex);
        assert!(service.update(request(settings, None)).is_err());
        assert!(!service.allows_send(Engine::Codex, None));
        assert!(store.load().plan.is_none());
    }

    #[test]
    fn settings_read_and_update_validate_models_engines_and_live_permission() {
        let store = Arc::new(Memory::default());
        let catalog = Arc::new(Catalog(AtomicBool::new(true), AtomicBool::new(false)));
        let service =
            EngineSettingsService::new(store.clone(), catalog.clone(), Some(Arc::new(Dots)));
        let first = service.read().unwrap();
        assert_eq!(first.settings, EngineSettings::default());
        assert_eq!(first.ready, vec![Engine::Dot, Engine::Codex]);
        assert!(!service.allows_send(Engine::Dot, Some("chosen")));
        assert!(service.allows_send(Engine::Codex, None));

        for engine in [Engine::Claude, Engine::Tunnel, Engine::Dot] {
            let bad = EngineSettings {
                on: vec![engine],
                ..first.settings.clone()
            };
            assert!(
                service
                    .update(request(bad, Some(first.settings.clone())))
                    .is_err()
            );
        }
        let bad_plan = EngineSettings {
            plan: Some(ModelChoice {
                model: "advertised".into(),
                effort: "unlisted".into(),
            }),
            ..first.settings.clone()
        };
        assert!(service.update(request(bad_plan, None)).is_err());
        let chosen = EngineSettings {
            plan: Some(ModelChoice {
                model: "advertised".into(),
                effort: "advertised-effort".into(),
            }),
            ..first.settings.clone()
        };
        assert_eq!(
            service
                .update(request(chosen.clone(), Some(first.settings.clone())))
                .unwrap()
                .settings,
            chosen
        );

        catalog.0.store(false, Ordering::SeqCst);
        assert_eq!(service.read().unwrap().settings.plan, None);
        assert_eq!(store.load().plan, None);

        let enabled = EngineSettings {
            on: vec![Engine::Dot, Engine::Codex],
            dot_id: Some("chosen".into()),
            plan: None,
            stages: Default::default(),
        };
        assert!(
            service
                .update(request(
                    EngineSettings {
                        dot_id: Some("not-found".into()),
                        ..enabled.clone()
                    },
                    None
                ))
                .is_err()
        );
        assert_eq!(
            service
                .update(request(enabled.clone(), None))
                .unwrap()
                .settings,
            enabled
        );
        assert!(service.allows_send(Engine::Dot, Some("chosen")));
        assert!(!service.allows_send(Engine::Dot, Some("other")));
        assert!(!service.allows_send(Engine::Dot, None));
        service
            .update(request(EngineSettings::default(), Some(enabled.clone())))
            .unwrap();
        assert!(!service.allows_send(Engine::Dot, Some("chosen")));
        assert!(
            service
                .update(request(enabled.clone(), Some(enabled)))
                .unwrap_err()
                .is::<StaleEngineSettings>()
        );
        assert!(!service.allows_send(Engine::Dot, Some("chosen")));
    }
    #[test]
    fn dot_revocation_preserves_saved_plan_when_the_catalog_is_unavailable() {
        let store = Arc::new(Memory::default());
        let catalog = Arc::new(Catalog(AtomicBool::new(true), AtomicBool::new(false)));
        let service =
            EngineSettingsService::new(store.clone(), catalog.clone(), Some(Arc::new(Dots)));
        let enabled = EngineSettings {
            on: vec![Engine::Dot, Engine::Codex],
            dot_id: Some("chosen".into()),
            plan: Some(ModelChoice {
                model: "advertised".into(),
                effort: "advertised-effort".into(),
            }),
            stages: Default::default(),
        };
        let granted = EngineSettings {
            plan: None,
            ..enabled.clone()
        };
        service.update(request(granted.clone(), None)).unwrap();
        service
            .update(request(enabled.clone(), Some(granted)))
            .unwrap();
        catalog.1.store(true, Ordering::SeqCst);
        assert_eq!(service.read().unwrap().settings, enabled);
        let revoked = EngineSettings {
            on: vec![Engine::Codex],
            ..enabled.clone()
        };
        assert_eq!(
            service
                .update(request(revoked.clone(), Some(enabled)))
                .unwrap()
                .settings,
            revoked
        );
        assert_eq!(store.load(), revoked);
        assert!(!service.allows_send(Engine::Dot, Some("chosen")));
    }
    #[test]
    fn a_slow_catalog_validation_cannot_restore_a_revoked_dot() {
        use std::sync::mpsc;
        use std::time::Duration;
        struct SlowCatalog {
            entered: mpsc::Sender<()>,
            release: Mutex<mpsc::Receiver<()>>,
        }
        impl EngineModelCatalogPort for SlowCatalog {
            fn supports(&self, _: &ModelChoice) -> anyhow::Result<bool> {
                self.entered.send(())?;
                self.release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))?;
                Ok(true)
            }
        }
        let store = Arc::new(Memory::default());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let service = Arc::new(EngineSettingsService::new(
            store,
            Arc::new(SlowCatalog {
                entered: entered_tx,
                release: Mutex::new(release_rx),
            }),
            Some(Arc::new(Dots)),
        ));
        let enabled = EngineSettings {
            on: vec![Engine::Dot, Engine::Codex],
            dot_id: Some("chosen".into()),
            plan: None,
            stages: Default::default(),
        };
        service.update(request(enabled.clone(), None)).unwrap();
        let worker = service.clone();
        let expected = enabled.clone();
        let thread = std::thread::spawn(move || {
            worker.update(request(
                EngineSettings {
                    plan: Some(ModelChoice {
                        model: "advertised".into(),
                        effort: "advertised-effort".into(),
                    }),
                    ..expected.clone()
                },
                Some(expected),
            ))
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        service
            .update(request(EngineSettings::default(), Some(enabled)))
            .unwrap();
        release_tx.send(()).unwrap();
        assert!(
            thread
                .join()
                .unwrap()
                .unwrap_err()
                .is::<StaleEngineSettings>()
        );
        assert!(!service.allows_send(Engine::Dot, Some("chosen")));
    }
    fn slow_grant_cannot_cross_revocation(aba: bool, with_expected: bool) {
        use std::sync::mpsc;
        use std::time::Duration;

        struct SlowCatalog {
            entered: mpsc::Sender<()>,
            release: Mutex<mpsc::Receiver<()>>,
        }
        impl EngineModelCatalogPort for SlowCatalog {
            fn supports(&self, _: &ModelChoice) -> anyhow::Result<bool> {
                self.entered.send(())?;
                self.release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))?;
                Ok(true)
            }
        }
        let store = Arc::new(Memory::default());
        let before = EngineSettings {
            dot_id: Some("chosen".into()),
            ..EngineSettings::default()
        };
        store.save(&before).unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let service = Arc::new(EngineSettingsService::new(
            store.clone(),
            Arc::new(SlowCatalog {
                entered: entered_tx,
                release: Mutex::new(release_rx),
            }),
            Some(Arc::new(Dots)),
        ));
        let worker = service.clone();
        let expected = with_expected.then(|| before.clone());
        let thread = std::thread::spawn(move || {
            worker.update(request(
                EngineSettings {
                    on: vec![Engine::Dot, Engine::Codex],
                    dot_id: Some("chosen".into()),
                    plan: Some(ModelChoice {
                        model: "advertised".into(),
                        effort: "advertised-effort".into(),
                    }),
                    stages: Default::default(),
                },
                expected,
            ))
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        if aba {
            service
                .update(request(
                    EngineSettings {
                        on: vec![Engine::Dot, Engine::Codex],
                        ..before.clone()
                    },
                    Some(before.clone()),
                ))
                .unwrap();
            assert!(service.allows_send(Engine::Dot, Some("chosen")));
        }
        // Successful explicit OFF must win even when the final value equals the
        // original snapshot. No catalog read is needed for either revocation.
        service.update(request(before.clone(), None)).unwrap();
        release_tx.send(()).unwrap();
        assert!(
            thread
                .join()
                .unwrap()
                .unwrap_err()
                .is::<StaleEngineSettings>()
        );
        assert_eq!(store.load(), before);
        assert!(!service.allows_send(Engine::Dot, Some("chosen")));
    }

    #[test]
    fn a_noop_off_write_invalidates_an_inflight_grant() {
        for with_expected in [false, true] {
            slow_grant_cannot_cross_revocation(false, with_expected);
        }
    }

    #[test]
    fn an_off_on_off_aba_invalidates_an_inflight_grant() {
        for with_expected in [false, true] {
            slow_grant_cannot_cross_revocation(true, with_expected);
        }
    }
}
