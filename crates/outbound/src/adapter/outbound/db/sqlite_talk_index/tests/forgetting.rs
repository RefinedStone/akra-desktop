use super::*;

fn contract() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../../../../../../tests/fixtures/project_context_contract_v1.json"
    ))
    .unwrap()
}

#[test]
fn m1_qualified_source_identity_blocks_unindexed_and_reassociated_source() {
    let home = Home::new();
    let index = home.open();
    let value = contract();
    let mut record: IndexedTalk = serde_json::from_value(value["indexedTalk"].clone()).unwrap();
    let forgotten: ForgottenProject =
        serde_json::from_value(value["methods"]["forget"]["result"].clone()).unwrap();
    // Replay the authoritative marker into an empty (or rebuilt) derived index.
    index.forget(&forgotten).unwrap();
    record.generation = forgotten.generation;
    assert!(matches!(
        index.put(std::slice::from_ref(&record), &checkpoint(&record)),
        Err(StoreError::Stale)
    ));
    record.project_id = "reassociated".into();
    assert!(matches!(
        index.put(std::slice::from_ref(&record), &checkpoint(&record)),
        Err(StoreError::Stale)
    ));
    record.provider = TalkProvider::Claude;
    put(&index, &record);
    assert_eq!(
        index.source_ids("reassociated").unwrap(),
        vec!["claude:thread-example"]
    );
}

#[test]
fn forgetting_one_provider_does_not_poison_same_raw_source_in_another_provider() {
    let home = Home::new();
    let index = home.open();
    let codex = talk("orchard", "same", "결제");
    let mut claude = codex.clone();
    claude.project_id = "harbor".into();
    claude.provider = TalkProvider::Claude;
    put(&index, &codex);
    put(&index, &claude);
    assert_eq!(
        index.source_ids("orchard").unwrap(),
        vec!["codex:source-same"]
    );
    index
        .forget(&ForgottenProject {
            project_id: "orchard".into(),
            generation: 1,
            source_ids: vec![],
        })
        .unwrap();
    // The implicit IDs collected by forget must also be provider-qualified.
    put(&index, &claude);
    assert_eq!(find(&index, &["harbor"], "결제").len(), 1);
    let mut old = codex;
    old.project_id = "reassociated".into();
    old.generation = 1;
    assert!(matches!(
        index.put(std::slice::from_ref(&old), &checkpoint(&old)),
        Err(StoreError::Stale)
    ));
}
