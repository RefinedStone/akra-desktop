//! A search in some talks only.
use super::*;
use crate::application::port::outbound::talk_index_port::TalkKey;

fn among(index: &SqliteTalkIndex, projects: &[&str], talks: &[&str]) -> Vec<TalkMatch> {
    let talks = talks.iter().map(|id| TalkKey {
        provider: TalkProvider::Codex,
        source_id: format!("source-{id}"),
    });
    let request = TalkSearch {
        talks: Some(talks.collect()),
        ..query(projects, "결제 카드")
    };
    index.find(&request).unwrap()
}

#[test]
fn only_the_given_talks_are_counted_and_ranked() {
    let home = Home::new();
    let index = home.open();
    let texts = ["결제는 카드로 한다", "카드 화면을 본다", "배송은 배로 한다"];
    for (at, text) in texts.iter().enumerate() {
        put(&index, &talk("orchard", &format!("given-{at}"), text));
    }
    let given = ["given-0", "given-1", "given-2"];
    let alone = find(&index, &["orchard"], "결제 카드");
    assert_eq!(alone.len(), 2);
    for at in 0..30 {
        put(
            &index,
            &talk("orchard", &format!("other-{at}"), "결제 카드"),
        );
        put(&index, &talk("harbor", &format!("far-{at}"), "카드 카드"));
    }
    let mut claude = talk("orchard", "given-0", "결제 카드 결제 카드");
    claude.provider = TalkProvider::Claude;
    put(&index, &claude);
    assert_ne!(find(&index, &["orchard", "harbor"], "결제 카드"), alone);
    assert_eq!(among(&index, &["orchard", "harbor"], &given), alone);
    assert!(among(&index, &["orchard", "harbor"], &[]).is_empty());
    assert!(among(&index, &["orchard"], &["unknown"]).is_empty());
}

#[test]
fn a_talk_of_a_locked_or_forgotten_project_is_not_found_by_its_id() {
    let home = Home::new();
    let index = home.open();
    put(&index, &talk("orchard", "open", "결제 카드"));
    put(&index, &talk("harbor", "private", "결제 카드"));
    let given = ["open", "private"];
    assert_eq!(among(&index, &["orchard", "harbor"], &given).len(), 2);
    // The corpus with both projects is still in memory.
    let found = among(&index, &["orchard"], &given);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].excerpt.project_id, "orchard");
    let forgotten = ForgottenProject {
        project_id: "orchard".into(),
        generation: 1,
        source_ids: vec![],
    };
    index.forget(&forgotten).unwrap();
    assert!(among(&index, &["orchard"], &given).is_empty());
}
