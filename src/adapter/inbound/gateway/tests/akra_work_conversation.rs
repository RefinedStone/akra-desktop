//! Real Gateway entry point -> real host -> real SQLite; fake upstream/dots only.
use super::*;
use crate::adapter::inbound::gateway::session::GatewayServices;
use crate::application::port::inbound::akra_work_host_port::{
    WORK_ANSWER_METHOD, WORK_CHANGED_NOTIFICATION, WORK_READ_METHOD, WORK_SAY_METHOD,
    WORK_STOP_METHOD,
};
use crate::composition::akra_work::AkraWorkTestWorld;
use crate::domain::akra_work::Work;

const PATHS: [&str; 3] = ["/", "/host/cloud", "/host/akra-control"];

fn seed_question(world: &AkraWorkTestWorld) -> u64 {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    let mut work: Work = serde_json::from_value(
        fixture["methods"]["read"]["results"]["deciding"]["works"][0]["work"].clone(),
    )
    .unwrap();
    work.version = 0;
    let revision = work.revision;
    world.seed_conversation_work(work);
    revision
}

#[tokio::test]
async fn conversation_entry_persists_answers_and_announces_to_each_connected_client() {
    for path in PATHS {
        let mut world = AkraWorkTestWorld::new();
        seed_question(&world);
        let services = GatewayServices {
            akra_work: Some(world.host()),
            ..Default::default()
        };
        let mut client = connect_with_services(path, services.clone()).await;
        let mut observer = connect_with_services(path, services).await;
        let initial = kernel_request(
            &mut observer,
            "initial",
            WORK_READ_METHOD,
            json!({"after":0}),
        )
        .await;
        assert_eq!(
            initial["result"]["works"][0]["work"]["questions"][0]["id"],
            "q-place"
        );

        let sent = kernel_request(
            &mut client,
            "say",
            WORK_SAY_METHOD,
            json!({
                "text": "  후기 원문  ", "workspace": "/work/sample-booking"
            }),
        )
        .await;
        assert!(
            sent["result"]["number"].as_u64().is_some(),
            "{path}: {sent}"
        );
        let changed =
            next_json_matching(&mut observer, |v| v["method"] == WORK_CHANGED_NOTIFICATION).await;
        assert_eq!(changed["params"], json!({}));
        assert!(changed.get("id").is_none());

        let answered = kernel_request(
            &mut client,
            "answer",
            WORK_ANSWER_METHOD,
            json!({
                "workId": "w-1", "questionId": "q-place", "optionId": "below"
            }),
        )
        .await;
        let number = answered["result"]["number"].as_u64().unwrap();
        assert!(number > sent["result"]["number"].as_u64().unwrap());
        next_json_matching(&mut observer, |v| v["method"] == WORK_CHANGED_NOTIFICATION).await;
        let snapshot =
            kernel_request(&mut observer, "read", WORK_READ_METHOD, json!({"after":0})).await;
        assert_eq!(snapshot["result"]["said"][0]["text"], "  후기 원문  ");
        assert_eq!(snapshot["result"]["said"][1]["text"], "체험 소개 바로 아래");
        assert_eq!(snapshot["result"]["said"][1]["workId"], "w-1");
        assert_eq!(
            snapshot["result"]["works"][0]["work"]["questions"],
            json!([])
        );
        let duplicate = kernel_request(
            &mut client,
            "duplicate",
            WORK_ANSWER_METHOD,
            json!({
                "workId": "w-1", "questionId": "q-place", "optionId": "page"
            }),
        )
        .await;
        assert_eq!(duplicate["error"]["code"], -32602);

        client.close(None).await.unwrap();
        observer.close(None).await.unwrap();
        drop((client, observer));
        world.restart();
        let mut reopened = connect_with_services(
            path,
            GatewayServices {
                akra_work: Some(world.host()),
                ..Default::default()
            },
        )
        .await;
        let restored = kernel_request(
            &mut reopened,
            "restart",
            WORK_READ_METHOD,
            json!({"after":0}),
        )
        .await;
        assert_eq!(restored["result"], snapshot["result"]);
        let empty = kernel_request(
            &mut reopened,
            "delta",
            WORK_READ_METHOD,
            json!({"after":number}),
        )
        .await;
        assert_eq!(empty["result"]["said"], json!([]));
        assert_eq!(empty["result"]["works"], snapshot["result"]["works"]);
        reopened.close(None).await.unwrap();
    }
}

#[tokio::test]
async fn closing_the_writer_does_not_cancel_accepted_speech() {
    let world = AkraWorkTestWorld::new();
    let services = GatewayServices {
        akra_work: Some(world.host()),
        ..Default::default()
    };
    let mut observer = connect_with_services("/", services.clone()).await;
    kernel_request(&mut observer, "ready", WORK_READ_METHOD, json!({"after":0})).await;
    let mut writer = connect_with_services("/", services).await;
    writer
        .send(Message::text(
            json!({
                "jsonrpc":"2.0", "id":"lost-reply", "method":WORK_SAY_METHOD,
                "params":{"text":"응답을 받지 못한 말","workspace":null}
            })
            .to_string(),
        ))
        .await
        .unwrap();
    writer.close(None).await.unwrap();
    drop(writer);
    next_json_matching(&mut observer, |v| v["method"] == WORK_CHANGED_NOTIFICATION).await;
    let read = kernel_request(
        &mut observer,
        "recover",
        WORK_READ_METHOD,
        json!({"after":0}),
    )
    .await;
    assert_eq!(read["result"]["said"].as_array().unwrap().len(), 1);
    assert_eq!(read["result"]["said"][0]["text"], "응답을 받지 못한 말");
    observer.close(None).await.unwrap();
}

#[tokio::test]
async fn a_committed_answer_is_recovered_without_reading_its_rpc_reply() {
    let mut world = AkraWorkTestWorld::new();
    let revision = seed_question(&world);
    let services = GatewayServices {
        akra_work: Some(world.host()),
        ..Default::default()
    };
    let mut writer = connect_with_services("/", services.clone()).await;
    let before = kernel_request(
        &mut writer,
        "before",
        WORK_SAY_METHOD,
        json!({"text":"앞의 말","workspace":null}),
    )
    .await["result"]["number"]
        .as_u64()
        .unwrap();
    let mut observer = connect_with_services("/", services).await;
    kernel_request(
        &mut observer,
        "ready",
        WORK_READ_METHOD,
        json!({"after":before}),
    )
    .await;
    let choice = json!({"workId":"w-1","questionId":"q-place","optionId":"below"});
    writer
        .send(Message::text(
            json!({
                "jsonrpc":"2.0", "id":"unread-answer", "method":WORK_ANSWER_METHOD, "params":choice
            })
            .to_string(),
        ))
        .await
        .unwrap();
    // The second connection observes the commit. The submitting client never reads
    // either the notification or its JSON-RPC answer for this write.
    next_json_matching(&mut observer, |v| v["method"] == WORK_CHANGED_NOTIFICATION).await;
    writer.close(None).await.unwrap();
    observer.close(None).await.unwrap();
    drop((writer, observer));
    world.restart();

    let mut reopened = connect_with_services(
        "/",
        GatewayServices {
            akra_work: Some(world.host()),
            ..Default::default()
        },
    )
    .await;
    let read = kernel_request(
        &mut reopened,
        "recover",
        WORK_READ_METHOD,
        json!({"after":before}),
    )
    .await;
    let result = &read["result"];
    assert_eq!(result["said"].as_array().unwrap().len(), 1);
    let line = &result["said"][0];
    assert_eq!(line["number"], before + 1);
    assert_eq!(line["who"], "me");
    assert_eq!(line["workId"], "w-1");
    assert_eq!(line["text"], "체험 소개 바로 아래");
    let work = &result["works"][0]["work"];
    assert_eq!(work["questions"], json!([]));
    assert_eq!(work["revision"], revision + 1);
    let decision = work["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == "d-place")
        .unwrap();
    assert_eq!(decision["answer"], line["text"]);
    assert_eq!(decision["revision"], work["revision"]);
    let duplicate = kernel_request(&mut reopened, "retry", WORK_ANSWER_METHOD, choice).await;
    assert_eq!(duplicate["error"]["code"], -32602);
    let stable = kernel_request(
        &mut reopened,
        "stable",
        WORK_READ_METHOD,
        json!({"after":before}),
    )
    .await;
    assert_eq!(stable["result"], *result);
}

#[tokio::test]
async fn stopping_a_work_notifies_other_connections_without_a_turn() {
    let world = AkraWorkTestWorld::new();
    let revision = seed_question(&world);
    let services = GatewayServices {
        akra_work: Some(world.host()),
        ..Default::default()
    };
    let mut client = connect_with_services("/", services.clone()).await;
    let mut observer = connect_with_services("/", services).await;
    kernel_request(
        &mut observer,
        "initial",
        WORK_READ_METHOD,
        json!({"after":0}),
    )
    .await;
    let result = kernel_request(
        &mut client,
        "stop",
        WORK_STOP_METHOD,
        json!({"workId":"w-1","revision":revision}),
    )
    .await;
    assert_eq!(result["result"], json!({"workId":"w-1"}));
    next_json_matching(&mut observer, |v| v["method"] == WORK_CHANGED_NOTIFICATION).await;
    let snapshot =
        kernel_request(&mut observer, "again", WORK_READ_METHOD, json!({"after":0})).await;
    assert_eq!(snapshot["result"]["works"][0]["work"]["stage"], "stopped");
    assert_eq!(
        snapshot["result"]["works"][0]["work"]["questions"],
        json!([])
    );
}
