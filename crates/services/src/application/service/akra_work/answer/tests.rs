use super::*;

#[test]
fn source_must_be_an_actual_location_quoted_with_its_claim() {
    let raw = "사실 (https://example.test/doc)\n다른 말 src/test.rs:12\n출처 없음";
    for (text, source, accepted) in [
        ("사실", "https://example.test/doc", true),
        ("다른 말", "src/test.rs:12", true),
        ("없음", "출처", false),
        ("사실", "https://example.test", false),
        ("사실", "src/test.rs:12", false),
        ("example", "https://example.test/doc", false),
    ] {
        let citation = Citation {
            text: text.into(),
            source: source.into(),
        };
        assert_eq!(citation.quoted_in(raw), accepted);
    }
}

#[test]
fn line_ranges_and_quoted_windows_paths_are_matched_in_full() {
    let raw = r"사실 `C:\Program Files\Akra\src\main.rs:42`
사실 src/review.rs:12-20
사실 src/review.rs:20-12";
    for (source, expected) in [
        (r"C:\Program Files\Akra\src\main.rs:42", true),
        ("src/review.rs:12-20", true),
        ("src/review.rs:12", false),
        ("src/review.rs:20-12", false),
    ] {
        let citation = Citation {
            text: "사실".into(),
            source: source.into(),
        };
        assert_eq!(citation.quoted_in(raw), expected);
    }
}

#[test]
fn review_result_and_evidence_cannot_disagree() {
    let input = SpecialistInput::ReviewPlan;
    let evidence = || Evidence {
        findings: vec![Citation {
            text: "위반".into(),
            source: "a:1".into(),
        }],
    };
    assert!(
        evidence()
            .checked("a", &input, ReceiptResult::Pass)
            .is_err()
    );
    assert!(
        Evidence { findings: vec![] }
            .checked("a", &input, ReceiptResult::Fix)
            .is_err()
    );
    let output = json!({"result":"resplit","line":"다시 나눔","artifact":{"findings":[]}});
    for input in [
        input,
        SpecialistInput::ReviewIntegrated {
            sha: "sha",
            diff: "diff",
        },
    ] {
        assert!(!jsonschema::is_valid(&schema(&input), &output));
    }
}

#[test]
fn split_rejects_invented_decisions_and_forward_dependencies() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../../../tests/fixtures/akra_work_contract_v1.json"
    ))
    .unwrap();
    let mut work: Work = serde_json::from_value(
        fixture["methods"]["read"]["results"]["feature"]["works"][0]["work"].clone(),
    )
    .unwrap();
    work.chunks.truncate(1);
    for (needs, keeps) in [
        (vec![0], vec![]),
        (vec![1], vec![]),
        (vec![], vec!["unknown"]),
    ] {
        let split: split::Split = serde_json::from_value(json!({"chunks":[{
            "task":"a","title":"a","expectedLines":10,"model":"","effort":"","needs":needs,"keeps":keeps
        }],"unneeded":[]})).unwrap();
        assert!(
            split
                .apply(&mut work.clone(), "a", ReceiptResult::Ready, &[])
                .is_err()
        );
    }
}

/// 실제로 부르기 전에는 아무도 거절하지 않는다. 만드는 곳이 strict 의 규칙을 본다.
#[test]
fn every_specialist_schema_is_one_that_strict_accepts() {
    contract::<plan::Plan>(&["ready"]);
    contract::<Picked>(&["done"]);
    contract::<split::Split>(&["ready"]);
    contract::<Evidence>(&["pass"]);
}
