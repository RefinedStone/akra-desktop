use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

use super::*;
use crate::application::port::outbound::gateway_upstream_port::{
    GatewayUpstreamSnapshot, GatewayUpstreamStream,
};
use crate::domain::handed_work::HANDED_WORK_MARK;

/// 지어낸 app-server 이다. 아이템은 `(턴, 아이템)` 의 차례대로 있고, cursor 는 `<세대>:<다음 자리>` 이다.
#[derive(Default)]
struct History {
    entries: Vec<Value>,
    /// 바꾸면 전에 준 cursor 를 모두 거절한다.
    cursor_generation: u32,
    /// 아이템 쪽을 하나 줄 때마다 끝에 더하는 아이템이다.
    arriving: Vec<Value>,
    talk_pages: Vec<Value>,
    requests: Vec<Value>,
    /// `thread/items/read` 가 없는 옛 Codex 이다.
    old: bool,
}

impl History {
    fn answer(&mut self, method: &str, params: &Value) -> std::result::Result<Value, String> {
        self.requests
            .push(json!({ "method": method, "params": params }));
        let cursor = params["cursor"].as_str();
        match method {
            "initialize" => Ok(json!({})),
            "thread/items/list" => {
                assert_eq!(params["sortDirection"], "asc");
                let start = match cursor.map(|cursor| cursor.split_once(':').unwrap()) {
                    None => 0,
                    Some((generation, start))
                        if generation == self.cursor_generation.to_string() =>
                    {
                        start.parse::<usize>().unwrap()
                    }
                    Some(_) => return Err("invalid cursor".into()),
                };
                let turn = &params["turnId"];
                let in_turn = |entry: &&Value| turn.is_null() || entry["turnId"] == *turn;
                let entries: Vec<_> = self.entries.iter().filter(in_turn).cloned().collect();
                let end = (start + params["limit"].as_u64().unwrap() as usize).min(entries.len());
                let data = entries[start.min(end)..end].to_vec();
                let next =
                    (end < entries.len()).then(|| format!("{}:{end}", self.cursor_generation));
                if !self.arriving.is_empty() {
                    let arrived = self.arriving.remove(0);
                    self.entries.push(arrived);
                }
                Ok(json!({ "data": data, "nextCursor": next }))
            }
            "thread/items/read" if self.old => Err("unknown variant".into()),
            "thread/items/read" => {
                let wanted = |entry: &&Value| {
                    let ids = params["itemIds"].as_array().unwrap();
                    entry["turnId"] == params["turnId"] && ids.contains(&entry["item"]["id"])
                };
                let data: Vec<_> = self.entries.iter().filter(wanted).collect();
                Ok(json!({ "data": data }))
            }
            "thread/list" => {
                let index = cursor.map_or(0, |cursor| cursor.parse::<usize>().unwrap());
                Ok(self.talk_pages[index].clone())
            }
            other => panic!("unexpected method: {other}"),
        }
    }

    fn item_requests(&self) -> usize {
        self.requests
            .iter()
            .filter(|request| request["method"] == "thread/items/list")
            .count()
    }
}

struct FakeUpstream(Arc<Mutex<History>>);

impl GatewayUpstreamPort for FakeUpstream {
    fn open_session(&self) -> Result<Box<dyn GatewayUpstreamStream>> {
        let (client, server) = tokio::io::duplex(1 << 16);
        let history = self.0.clone();
        tokio::spawn(async move {
            let mut socket = tokio_tungstenite::accept_async(server).await.unwrap();
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                let call: Value = serde_json::from_str(text.as_str()).unwrap();
                if call.get("id").is_none() {
                    continue;
                }
                let answer = history
                    .lock()
                    .unwrap()
                    .answer(call["method"].as_str().unwrap(), &call["params"]);
                let response = match answer {
                    Ok(result) => json!({ "jsonrpc": "2.0", "id": call["id"], "result": result }),
                    Err(message) => {
                        json!({ "jsonrpc": "2.0", "id": call["id"], "error": { "message": message } })
                    }
                };
                let _ = socket.send(Message::text(response.to_string())).await;
            }
        });
        Ok(Box::new(client))
    }
    fn snapshot(&self) -> GatewayUpstreamSnapshot {
        unreachable!()
    }
    fn generation(&self) -> tokio::sync::watch::Receiver<u64> {
        tokio::sync::watch::channel(0).1
    }
    fn shutdown(&self) {}
}

fn source(history: History) -> (AppServerThreadTranscript, Arc<Mutex<History>>) {
    let history = Arc::new(Mutex::new(history));
    let upstream = Arc::new(FakeUpstream(history.clone()));
    (AppServerThreadTranscript::new(upstream), history)
}

fn user(item: &str, text: &str) -> Value {
    json!({ "turnId": "turn", "item": {
        "type": "userMessage", "id": item, "content": [{ "type": "text", "text": text }]
    } })
}

/// 셋 중 하나는 도구이다. 나머지는 사람과 AI 의 말이다.
fn entry(index: usize) -> Value {
    let id = format!("i{index}");
    match index % 3 {
        0 => user(&id, &format!("물음 {index}")),
        1 => {
            json!({ "turnId": "turn", "item": { "type": "agentMessage", "id": id, "text": format!("답 {index}") } })
        }
        _ => {
            json!({ "turnId": "turn", "item": { "type": "commandExecution", "id": id, "command": "ls", "aggregatedOutput": "출력" } })
        }
    }
}

fn id_in(turn: &str, item: &str) -> String {
    format!(r#"["{turn}","{item}"]"#)
}

fn spoken_ids(range: std::ops::Range<usize>) -> Vec<String> {
    range
        .filter(|index| index % 3 != 2)
        .map(|index| id_in("turn", &format!("i{index}")))
        .collect()
}

/// 자리를 글로만 넘기며 끝까지 읽는다. 부를 때마다 새 연결이므로 멈췄다가 다시 켠 것과 같다.
fn read_on(
    source: &AppServerThreadTranscript,
    position: &mut Option<String>,
    mut between_calls: impl FnMut(),
) -> Vec<String> {
    let mut ids = Vec::new();
    loop {
        let page = source.talk_after("t", position.as_deref()).unwrap();
        ids.extend(page.fragments.into_iter().map(|said| said.item_id));
        *position = page.position;
        if !page.more {
            return ids;
        }
        between_calls();
    }
}

#[test]
fn a_talk_longer_than_one_call_is_read_to_the_end_while_it_grows() {
    let (source, history) = source(History {
        entries: (0..12_030).map(entry).collect(),
        arriving: (12_030..12_100).map(entry).collect(),
        ..Default::default()
    });
    let first = source.talk_after("t", None).unwrap();
    assert!(first.more);
    assert_eq!(history.lock().unwrap().item_requests(), MAX_PAGES);
    assert_eq!(first.fragments[0].text, "물음 0");
    assert_eq!(first.fragments[0].source, "user");
    assert_eq!(first.fragments[1].source, "agent");

    let mut ids: Vec<_> = first
        .fragments
        .into_iter()
        .map(|said| said.item_id)
        .collect();
    let mut position = first.position;
    ids.extend(read_on(&source, &mut position, || {}));
    assert_eq!(ids, spoken_ids(0..12_100));

    // 끝까지 읽은 자리로 다시 부르면 그 뒤의 말만 온다.
    assert!(read_on(&source, &mut position, || {}).is_empty());
    let grown = (12_100..12_350).map(entry);
    history.lock().unwrap().entries.extend(grown);
    let before = history.lock().unwrap().item_requests();
    let new = read_on(&source, &mut position, || {});
    assert_eq!(new, spoken_ids(12_100..12_350));
    assert!(history.lock().unwrap().item_requests() - before <= 4);
}

/// 인용한 말 하나를 확인하려고 긴 대화의 앞을 모두 읽지 않는다.
#[test]
fn one_item_of_a_long_talk_is_read_without_the_pages_before_it() {
    let in_turn = |turn: &str, index| {
        let mut entry = entry(index);
        entry["turnId"] = json!(turn);
        entry
    };
    let early = (0..20_000).map(|index| in_turn("early", index));
    let late = (0..300).map(|index| in_turn("late", index));
    let entries: Vec<_> = early.chain(late).collect();
    for old in [false, true] {
        let (source, history) = source(History {
            entries: entries.clone(),
            old,
            ..Default::default()
        });
        let read = |turn, item| {
            let id = id_in(turn, item);
            source.item_text("t", &id, &|| true).unwrap()
        };
        assert_eq!(read("late", "i150").as_deref(), Some("물음 150"));
        // 첫 말을 보는 쪽 하나와, 옛 Codex 이면 그 턴의 쪽 둘이다.
        let pages = history.lock().unwrap().item_requests();
        assert_eq!(pages, if old { 3 } else { 1 });
        assert_eq!(read("early", "i1").as_deref(), Some("답 1"));
        // 도구의 출력과 없는 아이템이다.
        assert_eq!((read("late", "i2"), read("late", "i300")), (None, None));
    }
}

/// 사람의 말이 없는 대화를 끝까지 읽지 않는다.
#[test]
fn one_item_of_a_talk_without_a_person_is_read_up_to_that_item() {
    let entries = (0..20_000).filter(|index| index % 3 != 0).map(entry);
    let (source, history) = source(History {
        entries: entries.collect(),
        ..Default::default()
    });
    let read = source.item_text("t", &id_in("turn", "i400"), &|| true);
    assert_eq!(read.unwrap().as_deref(), Some("답 400"));
    assert_eq!(history.lock().unwrap().item_requests(), 3);
}

/// 읽는 사이에 사람이 끄면 다음 쪽을 열지 않는다. "없음" 이라고 하지 않는다.
#[test]
fn one_item_is_not_searched_on_after_the_reading_is_stopped() {
    let entries = (0..1_000).filter(|index| index % 3 != 0).map(entry);
    let (source, history) = source(History {
        entries: entries.collect(),
        ..Default::default()
    });
    let asked = std::cell::Cell::new(0);
    let go_on = || asked.replace(asked.get() + 1) < 2;
    assert!(
        source
            .item_text("t", &id_in("turn", "i997"), &go_on)
            .is_err()
    );
    assert_eq!(history.lock().unwrap().item_requests(), 2);
}

/// 맡긴 일의 대화에는 다른 프로젝트의 글이 있다. 뒤의 말을 바로 읽어도 주지 않는다.
#[test]
fn one_item_of_a_handed_work_is_not_given() {
    let (source, _) = source(History {
        entries: vec![user("a", HANDED_WORK_MARK), user("b", "뒤의 말")],
        ..Default::default()
    });
    let read = source.item_text("t", &id_in("turn", "b"), &|| true);
    assert_eq!(read.unwrap(), None);
}

#[test]
fn a_refused_cursor_is_replaced_by_the_last_read_item() {
    let (source, history) = source(History {
        entries: (0..16_000).map(entry).collect(),
        ..Default::default()
    });
    let mut position = None;
    // 부를 때마다 전의 cursor 가 통하지 않는다. 아이템을 찾는 일이 한 번의 상한을 넘으면 다음에 이어서 찾는다.
    let mut calls = 0;
    let ids = read_on(&source, &mut position, || {
        calls += 1;
        if calls <= 2 {
            history.lock().unwrap().cursor_generation += 1;
        }
    });
    assert_eq!(ids, spoken_ids(0..16_000));
}

#[test]
fn a_reverted_talk_is_read_again_from_the_start() {
    let (source, history) = source(History {
        entries: (0..350).map(entry).collect(),
        ..Default::default()
    });
    let mut position = None;
    assert_eq!(read_on(&source, &mut position, || {}), spoken_ids(0..350));
    {
        let mut history = history.lock().unwrap();
        history.entries.truncate(340);
        history.entries.push(user("new", "다시"));
    }
    let mut expected = spoken_ids(0..340);
    expected.push(id_in("turn", "new"));
    assert_eq!(read_on(&source, &mut position, || {}), expected);
    assert!(read_on(&source, &mut position, || {}).is_empty());

    let unreadable = source.talk_after("t", Some("다른 모양")).unwrap();
    assert_eq!(unreadable.fragments[0].item_id, id_in("turn", "i0"));
}

#[test]
fn the_same_item_id_in_two_turns_is_two_words() {
    let in_turn = |turn: &str, text: &str| {
        let mut entry = user("same", text);
        entry["turnId"] = json!(turn);
        entry
    };
    let (source, history) = source(History {
        entries: vec![in_turn("a", "하나"), in_turn("b", "둘")],
        ..Default::default()
    });
    let page = source.talk_after("t", None).unwrap();
    let ids: Vec<_> = page.fragments.iter().map(|said| &said.item_id).collect();
    assert_eq!(ids, [&id_in("a", "same"), &id_in("b", "same")]);
    // 두 id 를 이은 글이 같아도 다른 아이템이다.
    assert_ne!(
        item_id(&json!({ "turnId": "a,b", "item": { "id": "c" } })).unwrap(),
        item_id(&json!({ "turnId": "a", "item": { "id": "b,c" } })).unwrap()
    );
    history.lock().unwrap().entries.push(in_turn("c", "셋"));
    let next = source.talk_after("t", page.position.as_deref()).unwrap();
    assert_eq!(next.fragments.len(), 1);
    assert_eq!(next.fragments[0].item_id, id_in("c", "same"));
}

/// 시각은 Codex 가 적은 아이템에만 있다. 없는 것을 다른 시각으로 채우지 않는다.
#[test]
fn words_carry_the_time_that_the_source_recorded() {
    let at = |item: &str, completed: Value, started: Value| {
        let mut entry = user(item, "말");
        entry["completedAtMs"] = completed;
        entry["startedAtMs"] = started;
        entry
    };
    let (source, _) = source(History {
        entries: vec![
            at("both", json!(2_000), json!(1_000)),
            at("started", Value::Null, json!(1_500)),
            at("none", Value::Null, Value::Null),
            user("old-server", "말"),
        ],
        ..Default::default()
    });
    let page = source.talk_after("t", None).unwrap();
    let times: Vec<_> = page.fragments.iter().map(|said| said.said_at).collect();
    assert_eq!(times, [Some(2_000), Some(1_500), None, None]);
}

#[test]
fn only_the_words_of_the_person_and_the_model_are_given() {
    let item = |item: Value| json!({ "turnId": "turn", "item": item });
    let (source, _) = source(History {
        entries: vec![
            item(
                json!({ "type": "reasoning", "id": "a", "summary": ["빼는 글"], "content": ["빼는 글"] }),
            ),
            item(
                json!({ "type": "commandExecution", "id": "b", "command": "빼는 글", "aggregatedOutput": "빼는 글" }),
            ),
            item(
                json!({ "type": "mcpToolCall", "id": "c", "arguments": { "q": "빼는 글" }, "result": { "content": "빼는 글" } }),
            ),
            item(
                json!({ "type": "functionCallOutput", "id": "d", "name": "automation_run", "output": "빼는 글" }),
            ),
            item(json!({ "type": "hookPrompt", "id": "e", "fragments": [{ "text": "빼는 글" }] })),
            item(json!({ "type": "contextCompaction", "id": "f" })),
            item(json!({ "type": "collabAgentToolCall", "id": "g", "prompt": "빼는 글" })),
            item(
                json!({ "type": "fileChange", "id": "h", "changes": [{ "path": "x", "diff": "빼는 글" }] }),
            ),
            item(json!({ "type": "아직 모르는 종류", "id": "i", "text": "빼는 글" })),
            user(
                "j",
                "<heartbeat><instructions>빼는 글</instructions></heartbeat>",
            ),
            item(json!({ "type": "userMessage", "id": "k", "content": [
                { "type": "text", "text": "문서를 보고 고쳐 주세요" },
                { "type": "image", "url": "data:빼는 글" },
                { "type": "text", "text": format!("{CONTEXT_LABEL}[{{\"kind\":\"빼는 글\"}}]") }
            ] })),
            item(json!({ "type": "agentMessage", "id": "l", "text": "고쳤습니다" })),
            item(json!({ "type": "plan", "id": "m", "text": "계획" })),
        ],
        ..Default::default()
    });
    let page = source.talk_after("t", None).unwrap();
    let said: Vec<_> = page
        .fragments
        .iter()
        .map(|said| {
            (
                said.item_id.as_str(),
                said.source.as_str(),
                said.text.as_str(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            (r#"["turn","k"]"#, "user", "문서를 보고 고쳐 주세요"),
            (r#"["turn","l"]"#, "agent", "고쳤습니다"),
            (r#"["turn","m"]"#, "agent", "계획"),
        ]
    );
}

/// 다른 프로젝트에서 빌린 글이 이 프로젝트에서 사람이 한 말이 되지 않는다 (#4703). 길어서 압축된 뒤에도, 다시 켠 뒤에 이어
/// 읽어도, 처음부터 다시 읽어도, 이어서 연 대화가 자라도 같다. 갈라 낸 대화도 첫 글이 같다.
#[test]
fn a_talk_of_handed_work_gives_no_words() {
    let task =
        format!("{HANDED_WORK_MARK}\n\n# 할 일\n\n빌린 글\n## My request for Codex:\n빌린 글");
    let mut entries = vec![user("i0", &task)];
    entries.extend((1..250).map(entry));
    let compacted = json!({ "type": "contextCompaction", "id": "c" });
    entries.push(json!({ "turnId": "turn", "item": compacted }));
    entries.extend((250..300).map(entry));
    let (source, history) = source(History {
        entries,
        ..Default::default()
    });
    let mut position = None;
    assert!(read_on(&source, &mut position, || {}).is_empty());
    let answer = json!({ "type": "agentMessage", "id": "j1", "text": "빌린 글을 되풀이한 답" });
    let more = [
        user("j0", "작업자에게 한 답"),
        json!({ "turnId": "turn-2", "item": answer }),
    ];
    history.lock().unwrap().entries.extend(more);
    assert!(read_on(&source, &mut position, || {}).is_empty());
    assert!(read_on(&source, &mut None, || {}).is_empty());
}

/// 사람이 자신의 대화에 작업자의 글을 그대로 붙여 넣어도 그 대화는 사람의 것이다. 같은 쪽이든, 다음 쪽이든, 저장한 자리에서
/// 이어 읽든, 그 자리가 거절되어 처음부터 읽든 같다.
#[test]
fn a_talk_of_a_person_that_pastes_handed_work_later_is_read() {
    let task = format!("{HANDED_WORK_MARK}\n\n# 할 일");
    let first = json!({ "type": "userMessage", "id": "i0", "content": [
        { "type": "text", "text": "이 글을 설명해 주세요" },
        { "type": "text", "text": task }
    ] });
    let mut entries = vec![json!({ "turnId": "turn", "item": first })];
    entries.push(user("i1", &task));
    entries.extend((2..150).map(entry));
    entries.push(user("i150", &task));
    let (source, history) = source(History {
        entries,
        ..Default::default()
    });
    let mut position = None;
    let mut all = read_on(&source, &mut position, || {});
    for id in ["i0", "i1", "i150"] {
        assert!(all.contains(&id_in("turn", id)), "{id}");
    }
    for (id, cursors_die) in [("i151", false), ("i152", true)] {
        let mut history = history.lock().unwrap();
        history.entries.push(user(id, &task));
        history.cursor_generation += u32::from(cursors_die);
        drop(history);
        assert_eq!(read_on(&source, &mut position, || {}), [id_in("turn", id)]);
        all.push(id_in("turn", id));
    }
    assert_eq!(read_on(&source, &mut None, || {}), all);
}

/// 표지를 인용한 사람의 대화와, Akra 의 다른 작업자의 대화는 그대로 모은다.
#[test]
fn a_talk_that_only_quotes_the_mark_of_handed_work_is_read() {
    let quoted = format!("이 줄이 무엇인가요?\n{HANDED_WORK_MARK}");
    let (source, _) = source(History {
        entries: vec![
            user(
                "i0",
                "# akra-sub-session-turn\n\n[queued-task-handoff]\n할 일",
            ),
            user("i1", &quoted),
        ],
        ..Default::default()
    });
    let ids = read_on(&source, &mut None, || {});
    assert_eq!(ids, [id_in("turn", "i0"), id_in("turn", "i1")]);
}

/// 값은 Desktop 의 `appRequest.test.ts` 와 같은 모양이다.
#[test]
fn text_that_an_app_put_around_the_request_is_removed() {
    let files = "\n# Files mentioned by the user:\n\n## 표.txt: C:/dev/표.txt\n\n## My request:\n표를 고치세요\n\n## My request:\n이 제목은 사람이 썼다";
    let browser = "\n<in-app-browser-context source=\"ambient-ui-state\">\n## My request:\n- 탭이 하나이다\n</in-app-browser-context>\n\n## My request for Codex:\n단추를 옮기세요";
    let words = "표를 고치세요\n\n## My request:\n이 제목은 사람이 썼다";
    assert_eq!(own_words(files).unwrap(), words);
    assert_eq!(
        own_words(&files.replace("mentioned", "pasted")).unwrap(),
        words
    );
    assert_eq!(
        own_words(&files.replace('\n', "\r\n")).unwrap(),
        words.replace('\n', "\r\n")
    );
    assert_eq!(own_words(browser).unwrap(), "단추를 옮기세요");
    let both = format!(
        "{}{}",
        browser.split("## My request for").next().unwrap(),
        files.trim()
    );
    assert_eq!(own_words(&both).unwrap(), words);

    for text in [
        "## My request:\n그대로",
        "# Files mentioned by the user:\n뒤에 제목이 없다",
        "설명: <heartbeat> 는 무엇입니까?",
        &browser.replace("</in-app-browser-context>", ""),
    ] {
        assert_eq!(own_words(text).unwrap(), text);
    }
}

/// 값은 Desktop 의 `fileMessage` 가 쓰는 모양이다.
#[test]
fn only_a_message_with_every_field_of_an_attachment_is_cut() {
    let file = json!({
        "filePath": "a.rs", "sourceKind": "worktree_file", "side": "new", "startLine": 1, "endLine": 2,
        "before": "", "selected": "빼는 글", "after": "", "diffExcerpt": "", "feedback": "이름이 길다",
        "partial": false, "useOriginal": false, "manifestId": "m"
    });
    let viewing = json!({ "kind": "browser", "url": "https://example.invalid", "title": null });
    let words = |message: &Value| {
        let text = serde_json::to_string_pretty(message).unwrap();
        let words = own_words(&text).unwrap();
        (words != text).then_some(words)
    };
    let attached =
        json!({ "instruction": "이 줄을 고치세요", "quotedContext": [file], "viewing": viewing });
    assert_eq!(words(&attached).unwrap(), "이 줄을 고치세요\n이름이 길다");
    for viewing in [
        json!({ "kind": "commit", "cwd": "/w", "commit": "c" }),
        json!({ "kind": "issue", "provider": "p", "repositoryId": "r", "issueId": "i", "number": 3 }),
    ] {
        let looked = json!({ "instruction": "이것", "viewing": viewing });
        assert_eq!(words(&looked).unwrap(), "이것");
    }

    // 칸이 없거나, 종류가 다르거나, 모르는 칸이 있으면 사람이 쓴 JSON 이다. 한 글자도 빼지 않는다.
    for key in file
        .as_object()
        .unwrap()
        .keys()
        .filter(|key| *key != "manifestId")
    {
        let mut missing = attached.clone();
        missing["quotedContext"][0]
            .as_object_mut()
            .unwrap()
            .remove(key);
        assert_eq!(words(&missing), None, "{key}");
        let mut other_type = attached.clone();
        other_type["quotedContext"][0][key] = json!([]);
        assert_eq!(words(&other_type), None, "{key}");
    }
    for (key, value) in [
        ("note", json!("사람이 쓴 칸")),
        ("instruction", json!(1)),
        ("quotedContext", json!("글")),
        ("viewing", json!({ "kind": "모르는 자리" })),
        (
            "viewing",
            json!({ "kind": "browser", "url": "https://example.invalid" }),
        ),
    ] {
        let mut changed = attached.clone();
        changed[key] = value;
        assert_eq!(words(&changed), None, "{key}");
    }
    assert_eq!(words(&json!({ "instruction": "사람이 쓴 JSON" })), None);
}

#[test]
fn every_page_of_talks_is_listed_with_the_latest_change_first() {
    let thread = |id: &str, updated: i64| json!({ "id": id, "cwd": format!("/work/{id}"), "updatedAt": updated, "preview": "" });
    let (source, history) = source(History {
        talk_pages: vec![
            json!({ "data": [thread("c", 10), thread("b", 30)], "nextCursor": "1" }),
            json!({ "data": [], "nextCursor": "2" }),
            json!({ "data": [thread("a", 20)], "nextCursor": null }),
        ],
        ..Default::default()
    });
    history.lock().unwrap().talk_pages[0]["data"][1]["gitInfo"] = json!({
        "sha": null, "branch": "main", "originUrl": "https://made-up-user:made-up-password@code.example.invalid/team/sample.git"
    });
    history.lock().unwrap().talk_pages[0]["data"][0]["gitInfo"] = json!({ "originUrl": null });
    let talks = source.talks(&|| true).unwrap();
    let ids: Vec<_> = talks.iter().map(|talk| talk.id.as_str()).collect();
    assert_eq!(ids, ["b", "a", "c"]);
    assert_eq!(talks[0].cwd, "/work/b");
    assert_eq!(talks[0].updated_at, 30);
    assert_eq!(
        talks[0].repository,
        RepositoryAddress::parse("git@code.example.invalid:team/sample.git")
    );
    assert!(talks[0].repository.is_some());
    assert!(talks[1..].iter().all(|talk| talk.repository.is_none()));
    assert!(!format!("{talks:?}").contains("made-up"));
    assert_eq!(
        history.lock().unwrap().requests[1]["params"]["modelProviders"],
        json!([])
    );

    history.lock().unwrap().talk_pages[2]["nextCursor"] = json!("1");
    assert!(source.talks(&|| true).is_err());
}
