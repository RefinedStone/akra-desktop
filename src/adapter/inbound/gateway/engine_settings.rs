//! Engine settings RPC, independent of the ordinary interactive Dots controls.
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::application::port::inbound::akra_work_host_port::{
    ENGINES_READ_METHOD, ENGINES_UPDATE_METHOD, EngineSettingsHostPort, StaleEngineSettings,
};

pub(super) fn is_method(method: &str) -> bool {
    matches!(method, ENGINES_READ_METHOD | ENGINES_UPDATE_METHOD)
}

pub(super) fn spawn_request(
    settings: Arc<dyn EngineSettingsHostPort>,
    id: Value,
    method: String,
    text: String,
    outbox: mpsc::Sender<Message>,
) {
    super::lifecycle::spawn(async move {
        let fallback_id = id.clone();
        let response = super::lifecycle::spawn_blocking(move || {
            respond(settings.as_ref(), id, &method, &text)
        })
        .await
        .unwrap_or_else(|_| error(fallback_id, -32000, "engine settings unavailable"));
        let _ = outbox.send(Message::text(response)).await;
    });
}

fn respond(settings: &dyn EngineSettingsHostPort, id: Value, method: &str, text: &str) -> String {
    let Ok(request) = serde_json::from_str::<Value>(text) else {
        return error(id, -32602, "invalid settings request");
    };
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = match method {
        ENGINES_READ_METHOD if params == json!({}) => settings.read(),
        ENGINES_UPDATE_METHOD => match serde_json::from_value(params) {
            Ok(settings_request) => settings.update(settings_request),
            Err(_) => return error(id, -32602, "invalid engine settings"),
        },
        _ => return error(id, -32602, "invalid engine settings request"),
    };
    match result {
        Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
        // Never expose credentials, paths, or upstream RPC replies.
        Err(problem) if problem.is::<StaleEngineSettings>() => {
            error(id, -32009, "engine settings changed; read again")
        }
        Err(_) => error(id, -32000, "engine settings refused or unavailable"),
    }
}

fn error(id: Value, code: i64, message: &str) -> String {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::port::outbound::akra_work_store_port::{
        EngineModelCatalogPort, EngineSettingsPort,
    };
    use crate::application::service::engine_settings::EngineSettingsService;
    use crate::domain::akra_work::engine::{EngineSettings, ModelChoice};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Store(Mutex<EngineSettings>);
    impl EngineSettingsPort for Store {
        fn load(&self) -> EngineSettings {
            self.0.lock().unwrap().clone()
        }
        fn save(&self, settings: &EngineSettings) -> anyhow::Result<()> {
            *self.0.lock().unwrap() = settings.clone();
            Ok(())
        }
    }
    struct Catalog;
    impl EngineModelCatalogPort for Catalog {
        fn supports(&self, choice: &ModelChoice) -> anyhow::Result<bool> {
            Ok(choice.model == "available" && choice.effort == "medium")
        }
    }
    #[test]
    fn engine_settings_gateway_round_trips_legacy_plan_and_stage_choices() {
        let service =
            EngineSettingsService::new(Arc::new(Store::default()), Arc::new(Catalog), None);
        let choice = json!({"model":"available","effort":"medium"});
        let mut settings = json!({"on":["codex"],"dotId":null,"plan":choice});
        let save = |params: &Value| {
            let text = json!({"params":params}).to_string();
            serde_json::from_str::<Value>(&respond(
                &service,
                json!(1),
                ENGINES_UPDATE_METHOD,
                &text,
            ))
            .unwrap()
        };
        assert_eq!(save(&settings)["result"]["settings"], settings);
        settings["stages"] = json!({"review":choice,"build":choice});
        assert_eq!(save(&settings)["result"]["settings"], settings);
        settings["stages"]["review"]["effort"] = json!("removed");
        assert_eq!(save(&settings)["error"]["code"], -32000);
        settings["stages"] = json!({});
        assert_eq!(
            save(&settings)["result"]["settings"],
            json!({"on":["codex"],"dotId":null,"plan":choice})
        );
    }

    #[test]
    fn engine_settings_gateway_rejects_unready_and_stale_writes() {
        let service =
            EngineSettingsService::new(Arc::new(Store::default()), Arc::new(Catalog), None);
        let call = |method, params| {
            let text = json!({"id":1,"method":method,"params":params}).to_string();
            serde_json::from_str::<Value>(&respond(&service, json!(1), method, &text)).unwrap()
        };
        let first = call(ENGINES_READ_METHOD, json!({}));
        assert_eq!(first["result"]["settings"]["on"], json!(["codex"]));
        for denied in ["claude", "tunnel", "dot"] {
            assert_eq!(
                call(
                    ENGINES_UPDATE_METHOD,
                    json!({"on":[denied],"dotId":null,"plan":null})
                )["error"]["code"],
                -32000
            );
        }
        assert_eq!(
            call(
                ENGINES_UPDATE_METHOD,
                json!({"on":[],"dotId":null,"plan":null,"expected":{"on":[],"dotId":null,"plan":null}})
            )["error"]["code"],
            -32009
        );
        assert_eq!(
            call(
                ENGINES_UPDATE_METHOD,
                json!({"on":[],"dotId":null,"plan":null})
            )["result"]["settings"]["on"],
            json!([])
        );
    }
}
