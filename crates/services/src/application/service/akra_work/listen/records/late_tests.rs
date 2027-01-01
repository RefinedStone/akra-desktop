//! 확인을 기다리는 동안 프로젝트 목록이 달라졌다 (#4784).
use super::*;
use akra_ports::test_utils::project_context::FakeProjectContext;

#[test]
fn a_new_generation_or_unreadable_list_cannot_restore_either_source() {
    for (replace, fail) in [(false, false), (true, false), (false, true)] {
        let context = Arc::new(FakeProjectContext::from_fixture());
        let (first, second, generation) = {
            let mut state = context.state.lock().unwrap();
            state.status.enabled = true;
            let pieces = &state.listed.pieces;
            (
                ReadPiece::from(&pieces[0].piece),
                pieces[1].piece.clone(),
                state.listed.projects[0].project.generation,
            )
        };
        let shown = Projects::from([first.project_id.clone()]);
        let (finish, puts) = channel();
        let late = Late {
            asked: vec![Asked {
                quoted: true,
                periods: vec![],
                text: second.text.clone(),
                old: String::new(),
                seen: shown.clone(),
            }],
            puts,
            refused_quote: false,
            locked: false,
            generations: vec![(first.project_id.clone(), generation)],
            pending: Some(PendingReply {
                answer: SourceReply::default(),
                read: vec![first],
                shown,
            }),
        };
        let reader = Reader::default();
        let port: Arc<dyn ProjectContextPort> = context.clone();
        let (say, heard) = channel();
        reader.finish(&port, None, late, move |pieces, text| {
            say.send((pieces, text)).unwrap()
        });
        {
            let mut state = context.state.lock().unwrap();
            if replace {
                state.listed.projects[0].project.generation += 1;
            }
            if fail {
                state.fails = Some("known");
            }
        }
        finish.send(Ok(second)).unwrap();
        let (pieces, text) = heard.recv_timeout(Duration::from_secs(5)).unwrap();
        let visible = !replace && !fail;
        assert_eq!(pieces.len(), if visible { 2 } else { 0 });
        if visible {
            assert!(pieces.iter().all(|p| text.contains(&p.text)));
        } else {
            assert!(text.contains("출처를 확인하지 못했습니다"));
        }
    }
}
