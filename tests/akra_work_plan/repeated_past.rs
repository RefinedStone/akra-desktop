use super::{
    AkraWorkStorePort, DecidedBy, WorkChange, World, borrowed_plan, context, found, person, pick,
    research,
};
use serde_json::{Value, json};

fn after_lookup(name: &str, label: &str) -> Value {
    let mut again = borrowed_plan();
    again["result"] = json!("person");
    again["artifact"]["coverage"][0]["decision"] = json!(name);
    let items = again["artifact"]["plan"]["decisions"]
        .as_array_mut()
        .unwrap();
    items[0]["ask"] = json!(name);
    items[0]["personAsk"] = json!(label);
    items[0]["check"] = json!("새 확인 방법");
    items.push(found("취소", "남는다", "app/reserve.rs"));
    items.push(person("색상", &["빨강", "파랑"]));
    again
}

fn repeated(again: Value) -> World {
    let mut first = borrowed_plan();
    first["result"] = json!("facts");
    first["artifact"]["plan"]["decisions"]
        .as_array_mut()
        .unwrap()
        .push(research("취소"));
    let mut world = World::new([first, pick(&["app/reserve.rs"]), again]);
    world.context = Some(context());
    world
}

#[test]
fn a_new_lookup_name_does_not_repeat_a_visible_choice_in_the_same_plan() {
    let world = repeated(after_lookup("저장 위치 location", "저장 위치"));
    world.step().unwrap();
    let saved = world.work().decisions[0].clone();
    world.run();
    let work = world.work();
    assert_eq!(
        work.decisions
            .iter()
            .filter(|d| d.by == DecidedBy::Past)
            .count(),
        1
    );
    assert_eq!(work.decisions[0], saved);
    let sheet = serde_json::to_string(&work.sheet).unwrap();
    assert!(sheet.contains("찾은 물음 0개") && sheet.contains("이번에는 아님 0개"));
    assert_eq!(work.decisions[1].answer.as_deref(), Some("남는다"));
    assert_eq!(work.questions.len(), 1);
    assert_eq!(work.questions[0].text, "색상");
    assert_eq!(world.calls().len(), 3);
}

#[test]
fn one_piece_can_support_another_visible_choice() {
    let world = repeated(after_lookup("복구 위치", "복구본 위치"));
    world.run();
    let work = world.work();
    assert_eq!(
        work.decisions
            .iter()
            .filter(|d| d.by == DecidedBy::Past)
            .count(),
        2
    );
    assert_eq!(world.calls().len(), 3);
}

#[test]
fn repeating_a_choice_still_requires_a_valid_piece_source_answer_and_check() {
    for key in [
        "pieceId",
        "projectId",
        "answer",
        "source",
        "check",
        "options",
    ] {
        let mut again = after_lookup("저장 위치 location", "저장 위치");
        let artifact = &mut again["artifact"];
        match key {
            "pieceId" | "projectId" => artifact["coverage"][0][key] = json!("other"),
            "options" => artifact["plan"]["decisions"][0][key] = json!(["other"]),
            _ => artifact["plan"]["decisions"][0][key] = json!(""),
        }
        assert_rejected(again);
    }
}

fn assert_rejected(again: Value) {
    let world = repeated(again.clone());
    world.then(again);
    world.step().unwrap();
    let saved = world.work().decisions;
    world.run();
    assert_eq!(world.calls().len(), 4);
    assert_eq!(world.work().decisions, saved);
    assert_eq!(world.work().questions.len(), 1);
    assert!(world.work().questions[0].text.contains("두 번"));
}

#[test]
fn a_repeated_choice_cannot_take_over_another_lookup() {
    let mut again = after_lookup("취소", "저장 위치");
    // 같은 항목을 두 번 제안하지 않아도, 내부 이름이 진행 중인 다른 결정과 부딪힌다.
    again["artifact"]["plan"]["decisions"]
        .as_array_mut()
        .unwrap()
        .remove(1);
    assert_rejected(again);
}

#[test]
fn a_repeated_choice_cannot_supersede_a_lock_or_a_different_snapshot() {
    for change in ["locked", "answer", "source"] {
        let again = after_lookup("저장 위치 location", "저장 위치");
        let world = repeated(again.clone());
        world.then(again);
        world.step().unwrap();
        let mut saved = world.work();
        let prior = &mut saved.decisions[0];
        match change {
            "locked" => prior.locked = true,
            "answer" => prior.answer = Some("이전 답".into()),
            _ => prior.source = Some("다른 출처".into()),
        }
        world.db.save(&mut saved, WorkChange::default()).unwrap();
        world.run();
        assert_eq!(world.work().decisions, saved.decisions, "{change}");
        assert_eq!(world.calls().len(), 4, "{change}");
    }
}

#[test]
fn only_new_choices_count_when_the_response_also_repeats_an_existing_one() {
    let mut again = after_lookup("저장 위치 location", "저장 위치");
    again["artifact"]["coverage"]
        .as_array_mut()
        .unwrap()
        .push(super::coverage(1, "색상", ""));
    let world = repeated(again);
    world.step().unwrap();
    {
        let mut state = world.context.as_ref().unwrap().state.lock().unwrap();
        let mut other = state.listed.pieces[0].clone();
        other.piece.id = "piece-2".into();
        other.piece.ask = Some("인쇄 색상은?".into());
        other.piece.text = "초록".into();
        let mut read = super::ReadPiece::from(&other.piece);
        read.status = super::PieceStatus::Current;
        state.listed.pieces.push(other);
        state.found.pieces.push(read);
    }
    world.run();
    let work = world.work();
    let sheet = serde_json::to_string(&work.sheet).unwrap();
    assert!(sheet.contains("찾은 물음 1개") && sheet.contains("이번에는 아님 0개"));
    assert_eq!(work.questions.len(), 1);
    assert_eq!(work.questions[0].options[0].label, "초록");
    assert_eq!(work.decisions.len(), 3);
}

#[test]
fn repeating_a_marked_choice_still_checks_the_source_when_the_reply_arrives() {
    for lock in [false, true] {
        let world = repeated(after_lookup("저장 위치 location", "저장 위치"));
        let context = world.context.clone().unwrap();
        let marked = "piece-1/saw/he-other";
        {
            let mut state = context.state.lock().unwrap();
            let mut source = state.listed.projects[0].clone();
            source.project.id = "project-of-the-other".into();
            source.project.places.clear();
            state.listed.projects.push(source);
            state.listed.pieces[0].piece.id = marked.into();
            state.found.pieces[0].piece_id = marked.into();
        }
        run_through_call(&world, 2);
        let saved = world.work().decisions;
        assert_eq!(saved[0].borrowed.as_ref().unwrap().piece_id, marked);
        world.during(move |_| {
            context.state.lock().unwrap().listed.projects[1]
                .project
                .locked = lock;
        });
        run_through_call(&world, 3);
        let third = &world.calls()[2];
        assert!(!third.to_string().contains("/saw/"));
        assert_eq!(
            third["pastQuestions"][0]["answers"][0]["piece"]["pieceId"],
            "piece-1"
        );
        let decisions = world.work().decisions;
        assert_eq!(decisions[0], saved[0]);
        if lock {
            assert_eq!(decisions, saved);
        } else {
            assert_eq!(decisions.len(), 3);
            assert_eq!(decisions[1].answer.as_deref(), Some("남는다"));
        }
    }
}

fn run_through_call(world: &World, number: usize) {
    for _ in 0..10 {
        world.step().unwrap();
        if world.calls().len() == number {
            return;
        }
    }
    panic!("missing call {number}");
}

#[test]
fn a_second_name_cannot_reuse_one_offered_piece_twice_in_a_response() {
    let mut again = borrowed_plan();
    let mut alias = again["artifact"]["plan"]["decisions"][0].clone();
    alias["ask"] = json!("저장 장소");
    again["artifact"]["plan"]["decisions"]
        .as_array_mut()
        .unwrap()
        .push(alias);
    let mut coverage = again["artifact"]["coverage"][0].clone();
    coverage["decision"] = json!("저장 장소");
    again["artifact"]["coverage"]
        .as_array_mut()
        .unwrap()
        .push(coverage);
    let world = super::with_context(again);
    world.step().unwrap();
    assert!(world.work().decisions.is_empty());
    assert!(world.db.receipts("said-1").unwrap().is_empty());
}
