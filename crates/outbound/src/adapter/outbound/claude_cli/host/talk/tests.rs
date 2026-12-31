//! 지어낸 기록만 읽는다. Claude 를 부르지 않는다.
use std::time::{Duration, SystemTime};

use serde_json::json;

use super::super::super::new_uuid;
use super::super::ClaudeGatewayUpstream;
use super::super::store::{StoreRecord, ThreadRecord, TurnStatus};
use super::*;
use crate::domain::handed_work::HANDED_WORK_MARK;

const AT: &str = "2026-01-01T00:00:00Z";
const AT_MS: i64 = 1_767_225_600_000;

struct Pc(PathBuf);

impl Pc {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("akra-claude-talk-{}", new_uuid()));
        std::fs::create_dir_all(root.join("claude/projects/-work-booking")).unwrap();
        Self(root)
    }

    /// Gateway 를 다시 켠 것과 같다.
    fn talks(&self) -> ClaudeTalks {
        let config = self.0.join("claude");
        let host = ClaudeGatewayUpstream::open(&self.0.join("host"), config, false).unwrap();
        host.talks()
    }

    fn file(&self, session: &str) -> PathBuf {
        let directory = self.0.join("claude/projects/-work-booking");
        directory.join(format!("{session}.jsonl"))
    }

    /// Desktop 에서 시작한 대화와 그 턴이다. 턴은 시작과 끝의 초이다.
    fn host_has(&self, thread_id: &str, session_id: &str, turns: &[(i64, Option<i64>)]) {
        drop(self.talks());
        let thread = StoreRecord::Thread(ThreadRecord {
            id: thread_id.into(),
            session_id: session_id.into(),
            session_started: true,
            created_at: 0,
            updated_at: 0,
            cwd: "/work/booking".into(),
            preview: String::new(),
            chosen_model: None,
            chosen_effort: None,
        });
        let turn = |(index, (start, end)): (usize, &(i64, Option<i64>))| {
            StoreRecord::Turn(TurnRecord {
                id: format!("host-{index}"),
                thread_id: thread_id.into(),
                status: TurnStatus::Completed,
                started_at_ms: AT_MS + start * 1000,
                completed_at_ms: end.map(|end| AT_MS + end * 1000),
                error: None,
            })
        };
        let records = std::iter::once(thread).chain(turns.iter().enumerate().map(turn));
        let store: Vec<_> = records.map(|record| json!(record)).collect();
        std::fs::write(self.0.join("host/store.jsonl"), text(&store)).unwrap();
    }

    fn write(&self, session: &str, lines: &[Value]) {
        std::fs::write(self.file(session), text(lines)).unwrap();
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(lines: &[Value]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn line(kind: &str, id: &str, parent: &str, content: Value) -> Value {
    json!({
        "type": kind, "uuid": id, "parentUuid": (!parent.is_empty()).then_some(parent), "timestamp": AT,
        "cwd": "/work/booking", "entrypoint": "cli", "message": { "content": content },
    })
}

fn user(id: &str, parent: &str, words: &str) -> Value {
    line("user", id, parent, json!(words))
}

fn answer(id: &str, parent: &str, words: &str) -> Value {
    let block = json!({ "type": "text", "text": words });
    line("assistant", id, parent, json!([block]))
}

fn with(mut line: Value, name: &str, value: Value) -> Value {
    line[name] = value;
    line
}

/// 물음과 답이 이어진 대화이다. 셋째마다 도구의 결과이다.
fn long(lines: usize) -> Vec<Value> {
    let id = |at: usize| format!("l{at}");
    let line = |at: usize| {
        let parent = at.checked_sub(1).map(id).unwrap_or_default();
        match at % 3 {
            0 => user(&id(at), &parent, &format!("물음 {at}")),
            1 => answer(&id(at), &parent, &format!("답 {at}")),
            _ => {
                let result =
                    json!([{ "type": "tool_result", "tool_use_id": "t", "content": "출력" }]);
                line("user", &id(at), &parent, result)
            }
        }
    };
    (0..lines).map(line).collect()
}

/// `more` 가 거짓이 될 때까지 읽는다. 쪽마다 새로 켠 Gateway 가 읽는다.
fn read_on(pc: &Pc, talk: &str, mut position: Option<String>) -> (Vec<String>, Option<String>) {
    let mut words = Vec::new();
    loop {
        let page = pc.talks().talk_after(talk, position.as_deref()).unwrap();
        words.extend(page.fragments.into_iter().map(|it| it.text));
        assert!(
            !page.more || page.position != position,
            "the reading stands"
        );
        position = page.position;
        if !page.more {
            return (words, position);
        }
    }
}

#[test]
fn only_what_a_person_and_claude_said_is_read() {
    let pc = Pc::new();
    let block = |block: Value| json!([block]);
    let tool = json!({ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "빼는 인자" } });
    let result = json!({ "type": "tool_result", "tool_use_id": "t1", "content": "빼는 출력" });
    let thought = json!({ "type": "thinking", "thinking": "빼는 추론" });
    let queued = |origin: &str, words: &str| json!({ "type": "queued_command", "origin": { "kind": origin }, "prompt": words });
    let failed = with(
        answer("a4", "q2", "빼는 API 오류"),
        "message",
        json!({ "model": "<synthetic>", "content": [{ "type": "text", "text": "빼는 API 오류" }] }),
    );
    let ide = "<ide_opened_file>빼는 파일</ide_opened_file>";
    let reminder = "<system-reminder>빼는 안내</system-reminder>";
    let quoted = "왜 <system-reminder>인용</system-reminder> 이 보이지?";
    let desktop = "{\n  \"instruction\": \"이 파일을 보세요\",\n  \"viewing\": { \"kind\": \"commit\", \"cwd\": \"/빼는 곳\", \"commit\": \"abc\" }\n}";
    pc.write(
        "talk",
        &[
            json!({ "type": "summary", "summary": "빼는 제목" }),
            with(user("m1", "", "빼는 안내"), "isMeta", json!(true)),
            user("u1", "m1", "환불은 어떻게 정했지?"),
            line("assistant", "a1", "u1", block(thought)),
            line("assistant", "a2", "a1", block(tool)),
            line("user", "r1", "a2", block(result)),
            with(
                answer("s1", "a2", "빼는 하위 에이전트"),
                "isSidechain",
                json!(true),
            ),
            answer("a3", "r1", "전액 환불입니다"),
            with(
                line("attachment", "q1", "a3", json!(null)),
                "attachment",
                queued("human", "표도 고쳐 줘"),
            ),
            with(
                line("attachment", "q2", "q1", json!(null)),
                "attachment",
                queued("peer", "빼는 다른 에이전트"),
            ),
            failed,
            json!({ "type": "system", "subtype": "away_summary", "uuid": "y1", "parentUuid": "a4", "content": "빼는 요약" }),
            json!({ "type": "system", "subtype": "compact_boundary", "uuid": "c1", "parentUuid": null, "logicalParentUuid": "y1" }),
            with(
                user("c2", "c1", "빼는 압축 요약"),
                "isCompactSummary",
                json!(true),
            ),
            with(
                user("n1", "c2", "빼는 알림"),
                "origin",
                json!({ "kind": "task-notification" }),
            ),
            user("n2", "n1", "<bash-input>빼는 명령</bash-input>"),
            line(
                "user",
                "u2",
                "n2",
                json!([
                    { "type": "text", "text": ide },
                    { "type": "text", "text": "사흘 전까지로 바꿔요" },
                    { "type": "text", "text": reminder },
                ]),
            ),
            user("u3", "u2", quoted),
            user("u4", "u3", desktop),
        ],
    );
    let talks = pc.talks();
    let page = talks.talk_after("claude-talk", None).unwrap();
    let read: Vec<_> = page
        .fragments
        .iter()
        .map(|it| (it.item_id.as_str(), it.source.as_str(), it.text.as_str()))
        .collect();
    assert_eq!(
        read,
        [
            (r#"["u1","u1"]"#, "user", "환불은 어떻게 정했지?"),
            (r#"["u1","a3"]"#, "agent", "전액 환불입니다"),
            (r#"["u1","q1"]"#, "user", "표도 고쳐 줘"),
            (r#"["u2","u2"]"#, "user", "사흘 전까지로 바꿔요"),
            (r#"["u3","u3"]"#, "user", quoted),
            (r#"["u4","u4"]"#, "user", "이 파일을 보세요"),
        ]
    );
    assert!(page.fragments.iter().all(|it| it.said_at == Some(AT_MS)));
    assert!(!page.more);
    // 두 번 읽어도 같다.
    let again = talks.talk_after("claude-talk", None).unwrap();
    assert_eq!(again.fragments, page.fragments);
}

/// 화면은 이 id 의 턴을 연다. 압축 요약과 안내는 화면에서 턴을 시작하지 않는다.
#[test]
fn words_after_a_hidden_line_stay_in_the_turn_of_the_screen() {
    let pc = Pc::new();
    pc.write(
        "talk",
        &[
            user("u1", "", "물음"),
            json!({ "type": "system", "subtype": "compact_boundary", "uuid": "c1", "parentUuid": null, "logicalParentUuid": "u1" }),
            with(user("c2", "c1", "압축 요약"), "isCompactSummary", json!(true)),
            answer("a1", "c2", "요약 뒤의 답"),
            with(user("m1", "a1", "안내"), "isMeta", json!(true)),
            answer("a2", "m1", "안내 뒤의 답"),
        ],
    );
    let page = pc.talks().talk_after("claude-talk", None).unwrap();
    let ids: Vec<_> = page.fragments.iter().map(|it| &*it.item_id).collect();
    assert_eq!(ids, [r#"["u1","u1"]"#, r#"["u1","a1"]"#, r#"["u1","a2"]"#]);
}

/// Desktop 에서 보낸 턴의 id 는 host 가 만든다. 같은 대화를 터미널에서 이은 턴은 기록의 id 이다.
#[test]
fn words_of_a_desktop_turn_open_the_turn_that_the_host_shows() {
    let pc = Pc::new();
    let at = |line: Value, seconds: i64| {
        let time = chrono::DateTime::from_timestamp(AT_MS / 1000 + seconds, 0).unwrap();
        with(line, "timestamp", json!(time.to_rfc3339()))
    };
    let desktop = |line: Value| with(line, "entrypoint", json!("sdk-cli"));
    pc.write(
        "session",
        &[
            desktop(at(user("u1", "", "첫 물음"), 1)),
            desktop(at(answer("a1", "u1", "첫 답"), 2)),
            at(user("u2", "a1", "터미널의 물음"), 20),
            at(answer("a2", "u2", "터미널의 답"), 21),
            desktop(at(user("u3", "a2", "둘째 물음"), 31)),
        ],
    );
    pc.host_has("claude-first", "session", &[(0, Some(10)), (30, None)]);
    let page = pc.talks().talk_after("claude-first", None).unwrap();
    let turns: Vec<_> = page
        .fragments
        .iter()
        .map(|it| serde_json::from_str::<[String; 2]>(&it.item_id).unwrap()[0].clone())
        .collect();
    assert_eq!(turns, ["host-0", "host-0", "u2", "u2", "host-1"]);

    // 화면이 읽는 대화에 그 턴이 모두 있다.
    let config = pc.0.join("claude");
    let host = ClaudeGatewayUpstream::open(&pc.0.join("host"), config, false).unwrap();
    let (outbox, mut replies) = tokio::sync::mpsc::unbounded_channel();
    let read = json!({
        "id": 1, "method": "thread/read",
        "params": { "threadId": "claude-first", "includeTurns": true },
    });
    let mut state = host.host.state();
    let connection = state.connect(outbox);
    state.handle_text(connection, &read.to_string());
    let reply: Value = serde_json::from_str(&replies.try_recv().unwrap()).unwrap();
    let shown = reply["result"]["thread"]["turns"].as_array().unwrap();
    let shown: Vec<_> = shown.iter().map(|turn| turn["id"].as_str()).collect();
    assert_eq!(shown, [Some("host-0"), Some("u2"), Some("host-1")]);
}

#[test]
fn a_long_talk_stopped_at_any_page_goes_on_without_a_gap_or_a_repeat() {
    let pc = Pc::new();
    let lines = long(1700);
    pc.write("talk", &lines);
    let first = pc.talks().talk_after("claude-talk", None).unwrap();
    assert!(first.more && first.fragments.len() == PAGE_WORDS);
    let ids: HashSet<_> = first.fragments.iter().map(|it| &it.item_id).collect();
    assert_eq!(ids.len(), PAGE_WORDS);
    let (words, position) = read_on(&pc, "claude-talk", None);
    let expected: Vec<String> = (0..1700)
        .filter(|at| at % 3 != 2)
        .map(|at| format!("{} {at}", ["물음", "답"][at % 3]))
        .collect();
    assert_eq!(words, expected);

    // 그 뒤에 생긴 말만 온다. 같은 자리로 다시 읽어도 같은 말이다.
    let mut lines = lines;
    lines.push(user("later", "l1699", "그 뒤의 말"));
    pc.write("talk", &lines);
    for _ in 0..2 {
        assert_eq!(
            read_on(&pc, "claude-talk", position.clone()).0,
            ["그 뒤의 말"]
        );
    }
}

/// 한 줄이 아주 길어도 한 쪽은 그 줄에서 끝나고, 말이 없는 쪽도 앞으로 간다.
#[test]
fn a_page_ends_after_so_many_bytes_even_without_words() {
    let pc = Pc::new();
    let output = "x".repeat(PAGE_BYTES);
    let result = |id: &str, parent: &str| {
        let result = json!([{ "type": "tool_result", "tool_use_id": "t", "content": output }]);
        line("user", id, parent, result)
    };
    pc.write(
        "talk",
        &[
            result("r1", ""),
            result("r2", "r1"),
            user("u1", "r2", "끝의 말"),
        ],
    );
    let page = pc.talks().talk_after("claude-talk", None).unwrap();
    assert!(page.more && page.fragments.is_empty());
    assert_eq!(read_on(&pc, "claude-talk", page.position).0, ["끝의 말"]);
}

#[test]
fn a_line_that_is_still_written_is_read_when_it_is_whole() {
    let pc = Pc::new();
    let one = text(&[user("u1", "", "물음")]);
    let two = answer("a1", "u1", "답은 전액 환불").to_string();
    // 글자의 가운데에서 잘린 것도 있다.
    for cut in [1, two.find('답').unwrap() + 1, two.len() - 1] {
        let half = [one.as_bytes(), &two.as_bytes()[..cut]].concat();
        std::fs::write(pc.file("talk"), half).unwrap();
        let (words, position) = read_on(&pc, "claude-talk", None);
        assert_eq!(words, ["물음"]);
        // 줄 바꿈은 아직 없을 수 있다.
        std::fs::write(pc.file("talk"), format!("{one}{two}")).unwrap();
        let (words, position) = read_on(&pc, "claude-talk", position);
        assert_eq!(words, ["답은 전액 환불"]);
        std::fs::write(pc.file("talk"), format!("{one}{two}\n")).unwrap();
        assert!(read_on(&pc, "claude-talk", position).0.is_empty());
    }
}

/// 글자의 반쪽 (`\ud83d`) 은 JSON 의 모양은 맞지만 글로 풀 수 없다.
#[test]
fn a_line_that_cannot_be_decoded_does_not_stop_the_talk() {
    let pc = Pc::new();
    let lines = text(&[
        user("u1", "", "물음"),
        answer("a1", "u1", "HALF"),
        answer("a2", "a1", "답"),
    ]);
    std::fs::write(pc.file("talk"), lines.replace("HALF", "\\ud83d")).unwrap();
    assert_eq!(read_on(&pc, "claude-talk", None).0, ["물음", "답"]);
}

#[test]
fn a_rewound_talk_starts_again_with_the_same_ids_and_without_the_dropped_words() {
    let pc = Pc::new();
    let mut lines = vec![
        user("u1", "", "물음"),
        answer("a1", "u1", "답"),
        user("u2", "a1", "되돌린 말"),
        answer("a2", "u2", "되돌린 답"),
    ];
    pc.write("talk", &lines);
    let talks = pc.talks();
    let before = talks.talk_after("claude-talk", None).unwrap();
    assert_eq!(before.fragments.len(), 4);
    lines.push(user("u3", "a1", "고친 말"));
    pc.write("talk", &lines);
    let after = talks
        .talk_after("claude-talk", before.position.as_deref())
        .unwrap();
    let words: Vec<_> = after.fragments.iter().map(|it| &*it.text).collect();
    assert_eq!(words, ["물음", "답", "고친 말"]);
    assert_eq!(after.fragments[..2], before.fragments[..2]);
    // 읽을 수 없는 자리도 처음부터이다.
    let again = talks.talk_after("claude-talk", Some("모르는 자리"));
    assert_eq!(again.unwrap().fragments, after.fragments);
}

/// 다 읽은 대화는 파일이 그대로이면 열지 않는다. Gateway 를 켤 때마다 다 읽은 대화를 모두 확인한다.
#[test]
fn an_unchanged_file_is_not_opened_again() {
    let pc = Pc::new();
    pc.write("talk", &[user("u1", "", "물음")]);
    let (_, position) = read_on(&pc, "claude-talk", None);
    let modified = std::fs::metadata(pc.file("talk"))
        .and_then(|file| file.modified())
        .unwrap();
    pc.write("talk", &[user("u2", "", "다름")]);
    let file = File::options().write(true).open(pc.file("talk")).unwrap();
    file.set_modified(modified).unwrap();
    assert!(read_on(&pc, "claude-talk", position.clone()).0.is_empty());
    file.set_modified(modified + Duration::from_secs(1))
        .unwrap();
    assert_eq!(read_on(&pc, "claude-talk", position).0, ["다름"]);
}

#[test]
fn the_list_has_the_folders_of_what_a_person_talked_about() {
    let pc = Pc::new();
    let write = |session: &str, seconds: u64, lines: &[Value]| {
        pc.write(session, lines);
        let file = File::options().write(true).open(pc.file(session)).unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        file.set_modified(at).unwrap();
    };
    let automated = |line: Value| with(line, "entrypoint", json!("sdk-cli"));
    // 목록의 상한 (Desktop 은 100개이다) 이 없다.
    for index in 0..120 {
        let said = with(user("u1", "", "물음"), "cwd", json!("/work/memo"));
        write(&format!("memo-{index:03}"), 1_000 + index, &[said]);
    }
    write(
        "talk",
        3_000,
        &[
            json!({ "type": "file-history-snapshot" }),
            user("u1", "", "물음"),
            // 대화 도중에 옮긴 폴더가 아니라 시작한 폴더이다.
            with(answer("a1", "u1", "답"), "cwd", json!("/work/other")),
        ],
    );
    // Akra 의 작업자처럼 AI 가 시킨 것, Desktop 에서 사람이 Claude 와 한 것, 하위 에이전트의 옛 기록, 말이 없는 기록이다.
    write("worker", 4_000, &[automated(user("u1", "", "시킨 일"))]);
    // 사람이 터미널에서 작업자의 대화를 갈라 내면 시작한 방법이 사람의 것으로 바뀐다. 첫 글은 그대로이다 (#4703).
    let handed = user("u1", "", &format!("{HANDED_WORK_MARK}\n\n빌린 글"));
    write("handed-fork", 4_000, &[handed, user("u2", "u1", "물음")]);
    write("desktop", 2_000, &[automated(user("u1", "", "물음"))]);
    write(
        "agent-1",
        4_000,
        &[with(user("u1", "", "시킨 일"), "isSidechain", json!(true))],
    );
    write("empty", 4_000, &[json!({ "type": "summary" })]);
    let agents = pc.file("talk").with_extension("").join("subagents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(
        agents.join("agent-2.jsonl"),
        text(&[user("u1", "", "시킨 일")]),
    )
    .unwrap();

    pc.host_has("claude-first", "desktop", &[]);
    let talks = pc.talks();
    let listed = talks.talks(&|| true).unwrap();
    let shown: Vec<_> = listed[..3]
        .iter()
        .map(|talk| (&*talk.id, &*talk.cwd, talk.updated_at))
        .collect();
    assert_eq!(
        shown,
        [
            ("claude-talk", "/work/booking", 3_000),
            ("claude-first", "/work/booking", 2_000),
            ("claude-memo-119", "/work/memo", 1_119),
        ]
    );
    assert_eq!(listed.len(), 122);
    assert!(listed.iter().all(|talk| talk.repository.is_none()));
    let desktop = talks.talk_after("claude-first", None).unwrap();
    assert_eq!(desktop.fragments[0].text, "물음");
    for unknown in ["claude-none", "none", "claude-../talk"] {
        assert!(talks.talk_after(unknown, None).is_err(), "{unknown}");
    }

    // 다음 목록에서는 첫 글을 쓴 기록도 대화이고, 지운 기록은 없다.
    write("empty", 5_000, &[user("u1", "", "물음")]);
    std::fs::remove_file(pc.file("talk")).unwrap();
    let ids: Vec<_> = talks
        .talks(&|| true)
        .unwrap()
        .into_iter()
        .map(|it| it.id)
        .collect();
    assert_eq!(ids[..2], ["claude-empty", "claude-first"]);
}

/// 기록이 없는 PC 이다.
#[test]
fn a_pc_without_records_has_no_talks() {
    let pc = Pc::new();
    std::fs::remove_dir_all(pc.0.join("claude")).unwrap();
    assert_eq!(pc.talks().talks(&|| true).unwrap(), []);
}

/// 도는 동안 사람이 동의를 거두면 다음 파일부터 열지 않는다. 반만 본 목록은 주지 않는다.
#[test]
fn a_stopped_list_opens_no_other_file() {
    let pc = Pc::new();
    for talk in ["one", "two", "three", "four"] {
        pc.write(talk, &[user("u1", "", "물음")]);
    }
    let talks = pc.talks();
    let asked = std::cell::Cell::new(0);
    let stopped = talks.talks(&|| {
        asked.set(asked.get() + 1);
        asked.get() <= 2
    });
    assert!(stopped.is_err());
    assert_eq!((asked.get(), lock(&talks.heads).len()), (3, 2));
    assert_eq!(talks.talks(&|| true).unwrap().len(), 4);
}
