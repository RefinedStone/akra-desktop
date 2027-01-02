use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use serde_json::{Value, json};

use super::{connect_with_services, kernel_request};
use crate::adapter::inbound::gateway::session::GatewayServices;
use crate::application::port::inbound::akra_work_host_port::{
    AkraWorkHostPort, AkraWorkRequestError, DOTS_LOOK_METHOD, DOTS_THROW_METHOD,
    DOTS_THROWS_METHOD, WORK_LISTEN_METHOD,
};

/// Desktop 의 dot 방은 `/host/cloud` 로, CLI 는 `/host/akra-control` 로 묻는다.
const PATHS: [&str; 3] = ["/", "/host/cloud", "/host/akra-control"];

#[derive(Default)]
struct HostProbe(Mutex<Vec<(String, Value)>>);

impl AkraWorkHostPort for HostProbe {
    fn request(
        self: Arc<Self>,
        method: String,
        params: Value,
    ) -> BoxFuture<'static, Result<Value, AkraWorkRequestError>> {
        let refused = method == DOTS_THROW_METHOD;
        self.0.lock().unwrap().push((method, params));
        Box::pin(async move {
            if refused {
                Err(AkraWorkRequestError::Refused("dot_off".into()))
            } else {
                Ok(json!({"throws": []}))
            }
        })
    }

    fn changes(&self) -> BoxStream<'static, ()> {
        Box::pin(stream::pending())
    }

    fn engines_changed(self: Arc<Self>) {}

    fn has_pending_work(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn throws_reach_the_host_on_every_connection_that_uses_them() {
    let host = Arc::new(HostProbe::default());
    let services = GatewayServices {
        akra_work: Some(host.clone()),
        ..Default::default()
    };
    let params = json!({"id": "w-4", "workspace": "/work/sample-booking", "task": "task"});
    for path in PATHS {
        let mut client = connect_with_services(path, services.clone()).await;
        let read = kernel_request(&mut client, "read", DOTS_THROWS_METHOD, json!({})).await;
        assert_eq!(read["result"], json!({"throws": []}), "{path}: {read}");
        let refused = kernel_request(&mut client, "throw", DOTS_THROW_METHOD, params.clone()).await;
        assert_eq!(refused["error"]["code"], -32000, "{path}: {refused}");
        assert_eq!(refused["error"]["message"], "dot_off");
        let looked =
            kernel_request(&mut client, "look", DOTS_LOOK_METHOD, json!({"id":"w-4"})).await;
        assert!(looked.get("result").is_some(), "{looked}");
        let heard = kernel_request(&mut client, "listen", WORK_LISTEN_METHOD, json!({})).await;
        assert!(heard.get("result").is_some(), "{heard}");
        let calls = std::mem::take(&mut *host.0.lock().unwrap());
        let expected = [
            (DOTS_THROWS_METHOD.to_owned(), json!({})),
            (DOTS_THROW_METHOD.to_owned(), params.clone()),
            (DOTS_LOOK_METHOD.to_owned(), json!({"id":"w-4"})),
            (WORK_LISTEN_METHOD.to_owned(), json!({})),
        ];
        assert_eq!(calls, expected, "{path}");
    }
}

#[tokio::test]
async fn throws_are_unknown_methods_when_dots_is_off() {
    for path in PATHS {
        let mut client = connect_with_services(path, GatewayServices::default()).await;
        for method in [
            DOTS_THROW_METHOD,
            DOTS_THROWS_METHOD,
            DOTS_LOOK_METHOD,
            WORK_LISTEN_METHOD,
        ] {
            let denied = kernel_request(&mut client, method, method, json!({})).await;
            assert_eq!(denied["error"]["code"], -32601, "{path} {method}: {denied}");
        }
    }
}
