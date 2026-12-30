//! Opt-in synthetic measurement; no timing threshold or user data.
use super::*;
use std::time::Instant;

#[test]
#[ignore = "synthetic 1k/10k corpus measurement; run explicitly with --ignored --nocapture"]
fn scoped_fts_search_cost() {
    for size in [1_000, 10_000] {
        let home = Home::new();
        let index = home.open();
        let records: Vec<_> = (0..size)
            .map(|id| {
                let mut record = talk(
                    "synthetic",
                    &format!("item-{id:05}"),
                    &format!(
                        "결제 checkout 배송 기록 {id} {}",
                        "일반 설명과 설계 근거를 보존한다 ".repeat(20)
                    ),
                );
                record.source_id = "synthetic-source".into();
                record
            })
            .collect();
        let started = Instant::now();
        index.put(&records, &checkpoint(&records[0])).unwrap();
        let put_ms = started.elapsed().as_millis();
        let mut samples = Vec::new();
        for _ in 0..5 {
            let started = Instant::now();
            let found = find(&index, &["synthetic"], "결제 checkout");
            samples.push(started.elapsed().as_millis());
            assert_eq!(found.len(), 10);
        }
        println!(
            "synthetic_docs={size} chars_per_doc={} put_ms={put_ms} search_ms={samples:?}",
            records[0].text.chars().count()
        );
    }
}
