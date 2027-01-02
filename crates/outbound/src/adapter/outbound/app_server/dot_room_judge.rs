//! plan 43 §5.2.1: dot 방의 메시지, activity item, live 상태로 위임 시도 하나의 상태를 정한다.
//!
//! 순수 함수이다. 읽기와 저장은 부르는 쪽(`dot_room` 백엔드, P1d)이 한다. 결과는 API 의 칸(`reply_to`, 보낸 쪽 id,
//! live 의 `turn_status` 와 turn id 의 시각)으로만 잇는다. 글자나 순서로 추측하지 않는다. live 상태가 일하는 중이 아닌
//! 것(`interrupted`)은 끝이 아니다: dot 은 subagent 를 기다리는 동안 턴을 `interrupted` 로 끝낸다 (2026-12-17 측정).
// P1d 의 `dot_room` 백엔드가 부를 때까지 시험만 부른다.
#![cfg_attr(not(test), allow(dead_code))]

use chrono::DateTime;

use crate::application::port::outbound::dots_port::{
    DotActivityItem, DotActivityTopic, DotMessage,
};
use crate::domain::delegation::Phase;

/// live 서비스의 시계와 메시지 서비스의 시계 차이를 견디는 폭이다. 봉투가 시작한 턴은 봉투보다 0.5–1.5 초 뒤에 시작했다.
/// 앞 일의 마지막 턴은 다음 봉투보다 적어도 그 턴의 길이(측정에서 8 초 넘게)만큼 앞에 시작한다.
const TURN_CLOCK_SLACK_MS: i64 = 2_000;

/// 판정에 쓰는 읽은 값이다.
pub(crate) struct DotAttempt<'a> {
    /// `dispatch` 가 장부에 고정한 봉투 메시지 id 이다.
    pub envelope_id: &'a str,
    /// 제출 때 결속한 dot 의 방 구성원 id 이다 (`account_user_id`). 이 id 가 보낸 메시지만 dot 의 답이다.
    pub dot_member_id: &'a str,
    /// 봉투 뒤의 방 메시지 전부이다 (`after` cursor 로 끝까지 읽음).
    pub messages: &'a [DotMessage],
    /// 다시 읽은 topic 들의 item 이다. 다른 일의 item 이 섞여도 된다.
    pub items: &'a [DotActivityItem],
    /// 봉투 메시지의 서비스 시각이다 (ms). 모르면 완료를 정하지 않는다.
    pub envelope_at: Option<i64>,
    /// 방의 dot thread 가 정상으로 끝낸(`turn_status == completed`) 마지막 턴의 시작 시각이다 (ms, turn id 의
    /// UUIDv7 시각). 방 메시지를 읽기 전에 본 값이다.
    pub finished_turn_started_at: Option<i64>,
    /// 장부에 저장한 `needs_attention` 시작 시각이다 (ms). 없으면 이번에 처음 본다.
    pub attention_since: Option<i64>,
    pub now: i64,
    /// 관찰 마감이다 (ms). `needs_attention` 이 이보다 오래 이어지면 사람을 부른다.
    pub attention_grace_ms: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DotJudgement {
    pub phase: Phase,
    pub reason: Option<&'static str>,
    /// dot 이 이 봉투에 답하기 시작했다 (봉투에 답장한 dot 메시지나 이 시도의 item 이 있다).
    pub progress: bool,
    /// 받아들인 결과 메시지 id 이다. `phase == Complete` 일 때만 채운다.
    pub accepted: Vec<String>,
    /// 장부에 저장할 `needs_attention` 시작 시각이다. `None` 이면 지운다.
    pub attention_since: Option<i64>,
}

pub(crate) fn judge(attempt: &DotAttempt) -> DotJudgement {
    let envelope = attempt.envelope_id;
    let mut judgement = DotJudgement {
        phase: Phase::Working,
        reason: None,
        progress: false,
        accepted: Vec::new(),
        // item 이 잠깐 보이지 않아도 보류 시각은 이어 간다. 다른 상태로 돌아온 것을 볼 때만 지운다.
        attention_since: attempt.attention_since,
    };
    if attempt.dot_member_id.is_empty() {
        // 결속이 없으면 어느 답도 이 시도의 것이라 할 수 없다.
        return unknown(judgement, "dot_unbound");
    }
    // 봉투 id 가 없는 item 은 다른 시도나 다른 일이다. 같은 item 을 두 번 읽은 것은 하나로 센다.
    let mut items: Vec<&DotActivityItem> = attempt
        .items
        .iter()
        .filter(|item| item.source_message_ids.iter().any(|id| id == envelope))
        .collect();
    items.sort_by(|left, right| left.id.cmp(&right.id));
    items.dedup_by(|left, right| left.id == right.id);
    if items.len() > 1 {
        // 어느 item 이 이 시도인지 모른다. 입력 순서로 고르지 않는다.
        return unknown(judgement, "dot_activity_ambiguous");
    }
    let item = items.first().copied();
    let from_dot = |message: &DotMessage| is_from(message, attempt.dot_member_id);
    judgement.progress = item.is_some()
        || attempt
            .messages
            .iter()
            .any(|message| from_dot(message) && message.reply_to.as_deref() == Some(envelope));
    // item 의 출처로 묶는 것은 답장 연결이 없는 메시지뿐이다. 다른 메시지에 답장한 것은 이 시도의 것이 아니다.
    let bound = |message: &&DotMessage| {
        from_dot(message)
            && match message.reply_to.as_deref() {
                Some(reply_to) => reply_to == envelope,
                None => item.is_some_and(|item| item.source_message_ids.contains(&message.id)),
            }
    };
    // dot 이 이 일로 Codex 클라우드 세션을 열었다: 사용량을 쓴다 (§5.2 `dot_opened_codex`).
    if attempt
        .messages
        .iter()
        .filter(bound)
        .any(|message| !message.thread_attachments.is_empty())
    {
        return blocked(judgement, "dot_opened_codex");
    }
    // item 은 일부 일에만 생긴다 (2026-12-17 측정 4 건 중 1 건). 있으면 멈춤, 실패, 사람 필요를 따른다. 완료는 정하지
    // 않는다: 그 item 의 출처에는 결과 메시지가 없었다.
    if let Some(item) = item {
        let status = current_status(&item.status);
        if status != "needs_attention" {
            judgement.attention_since = None;
        }
        match status {
            "cancelled" => {
                return DotJudgement {
                    phase: Phase::Stopped,
                    reason: Some("dot_cancelled"),
                    ..judgement
                };
            }
            "failed" => {
                return DotJudgement {
                    phase: Phase::Failed,
                    reason: Some("dot_failed"),
                    ..judgement
                };
            }
            "needs_attention" => {
                let since = attempt.attention_since.unwrap_or(attempt.now);
                judgement.attention_since = Some(since);
                judgement.reason = Some("dot_needs_attention");
                // 끝 상태가 아니다. 관찰 마감 안에서는 일하는 중으로 두고 신호만 붙인다.
                if attempt.now.saturating_sub(since) >= attempt.attention_grace_ms {
                    judgement.phase = Phase::Blocked;
                }
                return judgement;
            }
            _ => {}
        }
    } else if judgement.attention_since.is_some() {
        // 사람 확인이 필요하다고 본 item 이 잠깐 보이지 않는다. 다시 진행으로 돌아온 것을 볼 때까지 끝을 정하지 않는다.
        return judgement;
    }
    finish(judgement, attempt)
}

/// dot 의 방 thread 가 이 일의 턴을 정상으로 끝냈으면 봉투에 답장한 dot 메시지를 모두 받는다. 그 턴은 봉투 뒤에
/// 시작했고, 그 턴 안에서 dot 이 봉투에 답했다 (턴 시작 ≤ 마지막 답장). 앞 일의 턴과 메시지 없이 따로 돈 턴은 빠진다.
fn finish(judgement: DotJudgement, attempt: &DotAttempt) -> DotJudgement {
    let replies: Vec<&DotMessage> = attempt
        .messages
        .iter()
        .filter(|message| {
            is_from(message, attempt.dot_member_id)
                && message.reply_to.as_deref() == Some(attempt.envelope_id)
        })
        .collect();
    let last_reply_at = replies
        .iter()
        .filter_map(|message| DateTime::parse_from_rfc3339(&message.created_at).ok())
        .map(|at| at.timestamp_millis())
        .max();
    let (Some(envelope_at), Some(turn_started_at), Some(last_reply_at)) = (
        attempt.envelope_at,
        attempt.finished_turn_started_at,
        last_reply_at,
    ) else {
        return judgement;
    };
    if turn_started_at < envelope_at.saturating_sub(TURN_CLOCK_SLACK_MS)
        || turn_started_at > last_reply_at
    {
        return judgement;
    }
    // 봉투 뒤에 dot 이 아닌 쪽이 쓴 메시지가 있다. 끝난 턴이 그 말에 답한 것일 수 있다: 자동으로 받지 않고 사람이 본다.
    if attempt
        .messages
        .iter()
        .any(|message| !is_from(message, attempt.dot_member_id))
    {
        return blocked(judgement, "dot_other_message");
    }
    DotJudgement {
        phase: Phase::Complete,
        accepted: replies.iter().map(|message| message.id.clone()).collect(),
        ..judgement
    }
}

/// 다시 읽을 topic 을 고른다: 봉투를 보낸 뒤에 움직인 topic 이다. `created_at` 으로 거르지 않는다: 오래된 topic 이
/// 새 메시지 뒤에 다시 움직인다. 시각을 읽지 못한 topic 도 고른다 (더 읽어도 해가 없다). 둘째 값이 true 이면 쪽의
/// 마지막 topic 까지 보낸 뒤에 움직였으므로 다음 쪽도 읽는다. 목록은 최근에 움직인 topic 부터 온다.
pub(crate) fn topics_to_read(topics: &[DotActivityTopic], sent_at_ms: i64) -> (Vec<&str>, bool) {
    let moved_after_send = |topic: &&DotActivityTopic| {
        DateTime::parse_from_rfc3339(&topic.last_activity_at)
            .ok()
            .is_none_or(|at| at.timestamp_millis() >= sent_at_ms)
    };
    let chosen: Vec<&str> = topics
        .iter()
        .filter(moved_after_send)
        .map(|topic| topic.id.as_str())
        .collect();
    let read_next_page = topics.last().is_some_and(|last| moved_after_send(&last));
    (chosen, read_next_page)
}

/// 옛 상태 이름을 지금 이름으로 바꾼다 (공식 앱과 같은 대응).
fn current_status(raw: &str) -> &str {
    match raw {
        "active" => "in_progress",
        "inactive" => "complete",
        "blocked" => "needs_attention",
        other => other,
    }
}

fn unknown(judgement: DotJudgement, reason: &'static str) -> DotJudgement {
    DotJudgement {
        phase: Phase::Unknown,
        reason: Some(reason),
        ..judgement
    }
}

/// 결속한 dot 이 보낸 메시지이다. 결속한 id 가 비어 있으면 아무 메시지도 dot 의 답이 아니다.
fn is_from(message: &DotMessage, dot_member_id: &str) -> bool {
    !dot_member_id.is_empty() && message.sender_id == dot_member_id
}

fn blocked(judgement: DotJudgement, reason: &'static str) -> DotJudgement {
    DotJudgement {
        phase: Phase::Blocked,
        reason: Some(reason),
        ..judgement
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENVELOPE: &str = "env~1";
    const DOT: &str = "calpico-9";
    const GRACE: i64 = 600_000;

    fn message(id: &str, from_dot: bool, reply_to: Option<&str>) -> DotMessage {
        DotMessage {
            id: id.to_string(),
            created_at: String::new(),
            author: String::new(),
            from_dot,
            text: "result".to_string(),
            reply_to: reply_to.map(str::to_string),
            thread_attachments: Vec::new(),
            sender_id: if from_dot { DOT } else { "user-1" }.to_string(),
            request_id: None,
        }
    }

    fn item(status: &str, completed: bool, sources: &[&str]) -> DotActivityItem {
        DotActivityItem {
            id: format!("item-{status}"),
            status: status.to_string(),
            created_at: String::new(),
            completed_at: completed.then(|| "2026-12-16T11:43:01Z".to_string()),
            source_message_ids: sources.iter().map(|id| id.to_string()).collect(),
        }
    }

    /// 봉투의 서비스 시각이다 (측정 3 의 봉투).
    const SENT: &str = "2026-12-17T05:22:15Z";

    fn at(seconds: i64) -> i64 {
        DateTime::parse_from_rfc3339(SENT)
            .unwrap()
            .timestamp_millis()
            + seconds * 1_000
    }

    /// 봉투 뒤 `seconds` 초에 dot 이 봉투에 답장한 메시지이다.
    fn reply(id: &str, seconds: i64) -> DotMessage {
        DotMessage {
            created_at: chrono::DateTime::from_timestamp_millis(at(seconds))
                .unwrap()
                .to_rfc3339(),
            ..message(id, true, Some(ENVELOPE))
        }
    }

    /// 측정 3 의 방: 접수 답장 (+4 초), 결과 4 조각 (+70, +128, +129, +130 초). 마지막 턴은 +83 초에 시작해
    /// `completed` 로 끝났다.
    fn replies() -> Vec<DotMessage> {
        vec![
            reply("ack", 4),
            reply("r1", 70),
            reply("r2", 128),
            reply("r3", 129),
            reply("r4", 130),
        ]
    }

    fn judge_with(
        messages: &[DotMessage],
        items: &[DotActivityItem],
        finished_turn_started_at: Option<i64>,
        attention_since: Option<i64>,
        now: i64,
    ) -> DotJudgement {
        judge(&DotAttempt {
            envelope_id: ENVELOPE,
            dot_member_id: DOT,
            messages,
            items,
            envelope_at: Some(at(0)),
            finished_turn_started_at,
            attention_since,
            now,
            attention_grace_ms: GRACE,
        })
    }

    fn judge_at(
        messages: &[DotMessage],
        items: &[DotActivityItem],
        attention_since: Option<i64>,
        now: i64,
    ) -> DotJudgement {
        judge_with(messages, items, None, attention_since, now)
    }

    /// M0 의 방: 접수 응답, 결과 3 건, 사람과 나눈 다른 대화, 사람 메시지에 인용된 결과 글.
    fn room() -> Vec<DotMessage> {
        vec![
            message("ack", true, Some(ENVELOPE)),
            message("human", false, None),
            message("chat", true, Some("human")),
            message("r1", true, Some(ENVELOPE)),
            message("quote", false, Some(ENVELOPE)),
            message("r2", true, Some(ENVELOPE)),
            message("r3", true, Some(ENVELOPE)),
        ]
    }

    #[test]
    fn an_ack_or_a_late_topic_is_still_working() {
        let ack_only = judge_at(&replies()[..1], &[], None, 0);
        assert_eq!((ack_only.phase, ack_only.reason), (Phase::Working, None));
        assert!(ack_only.progress && ack_only.accepted.is_empty());
        let nothing_yet = judge_at(&[], &[], None, 0);
        assert_eq!(nothing_yet.phase, Phase::Working);
        assert!(!nothing_yet.progress);
        let in_progress = judge_at(&[], &[item("in_progress", false, &[ENVELOPE])], None, 0);
        assert!(in_progress.progress);
        // 끝난 item 만으로는 끝나지 않는다: 측정의 item 출처에는 결과 메시지가 없었다.
        let item_only = judge_at(&replies(), &[item("complete", true, &[ENVELOPE])], None, 0);
        assert_eq!(item_only.phase, Phase::Working);
    }

    #[test]
    fn a_finished_turn_accepts_every_dot_reply_in_order() {
        let done = judge_with(&replies(), &[], Some(at(83)), None, 0);
        assert_eq!((done.phase, done.reason), (Phase::Complete, None));
        assert_eq!(done.accepted, ["ack", "r1", "r2", "r3", "r4"]);
        // 끝난 item 이 함께 있어도 같다.
        let with_item = judge_with(
            &replies(),
            &[item("complete", true, &[ENVELOPE])],
            Some(at(83)),
            None,
            0,
        );
        assert_eq!(with_item.accepted, done.accepted);
        // 한 턴으로 끝난 일: 턴은 봉투 바로 뒤에 시작했다. 두 서비스의 시계 차이를 견딘다.
        let one_turn = judge_with(&replies()[..2], &[], Some(at(-1)), None, 0);
        assert_eq!(one_turn.accepted, ["ack", "r1"]);
    }

    #[test]
    fn a_turn_that_is_not_this_work_does_not_end_it() {
        let messages = replies();
        let cases = [
            // 앞 일의 마지막 턴이다.
            ("earlier turn", Some(at(-10)), &messages[..]),
            // 마지막 답장 뒤에 메시지 없이 따로 돈 턴이다.
            ("later turn", Some(at(131)), &messages[..]),
            // 접수 답장만 보였다: 끝난 턴이 이 일의 답장을 보내지 않았다.
            ("ack turn only", Some(at(83)), &messages[..1]),
            ("no finished turn", None, &messages[..]),
            ("no reply", Some(at(1)), &[][..]),
        ];
        for (name, turn, messages) in cases {
            let judgement = judge_with(messages, &[], turn, None, 0);
            assert_eq!(judgement.phase, Phase::Working, "{name}");
            assert!(judgement.accepted.is_empty(), "{name}");
        }
        // 봉투의 시각을 모르면 끝을 정하지 않는다.
        let unknown_send = judge(&DotAttempt {
            envelope_id: ENVELOPE,
            dot_member_id: DOT,
            messages: &replies(),
            items: &[],
            envelope_at: None,
            finished_turn_started_at: Some(at(83)),
            attention_since: None,
            now: 0,
            attention_grace_ms: GRACE,
        });
        assert_eq!(unknown_send.phase, Phase::Working);
        // 시각을 읽지 못한 답장은 마지막 답장 시각에 들지 않는다.
        let unreadable = judge_with(&room(), &[], Some(at(1)), None, 0);
        assert_eq!(unreadable.phase, Phase::Working);
    }

    #[test]
    fn a_message_from_someone_else_holds_the_finished_work() {
        let mut human = message("human", false, None);
        human.created_at = replies()[1].created_at.clone();
        let mut stranger = reply("stranger", 90);
        stranger.sender_id = "calpico-other".to_string();
        for other in [human, stranger] {
            let mut messages = replies();
            messages.insert(2, other.clone());
            let held = judge_with(&messages, &[], Some(at(83)), None, 0);
            assert_eq!(
                (held.phase, held.reason),
                (Phase::Blocked, Some("dot_other_message")),
                "{}",
                other.id
            );
            assert!(held.accepted.is_empty());
        }
    }

    #[test]
    fn needs_attention_waits_for_the_grace_and_clears_on_return() {
        let attention = [item("needs_attention", false, &[ENVELOPE])];
        let first = judge_at(&[], &attention, None, 1_000);
        assert_eq!(
            (first.phase, first.reason, first.attention_since),
            (Phase::Working, Some("dot_needs_attention"), Some(1_000))
        );
        // 재시작 뒤에도 저장한 시각으로 이어 센다.
        let later = judge_at(&[], &attention, Some(1_000), 1_000 + GRACE - 1);
        assert_eq!(later.phase, Phase::Working);
        let over = judge_at(&[], &attention, Some(1_000), 1_000 + GRACE);
        assert_eq!(
            (over.phase, over.reason, over.attention_since),
            (Phase::Blocked, Some("dot_needs_attention"), Some(1_000))
        );
        // 턴이 끝나도 dot 이 사람을 기다리면 결과로 받지 않는다.
        let finished = judge_with(&replies(), &attention, Some(at(83)), None, 1_000);
        assert_eq!(
            (finished.phase, finished.reason),
            (Phase::Working, Some("dot_needs_attention"))
        );
        // 옛 이름 `blocked` 도 같다.
        let legacy = judge_at(&[], &[item("blocked", false, &[ENVELOPE])], None, 5);
        assert_eq!(legacy.reason, Some("dot_needs_attention"));
        // item 이 잠깐 보이지 않으면 시각을 지우지 않는다. 턴이 끝나도 결과로 받지 않는다.
        let missing = judge_with(&replies(), &[], Some(at(83)), Some(1_000), 1_000 + GRACE);
        assert_eq!(
            (missing.phase, missing.attention_since),
            (Phase::Working, Some(1_000))
        );
        assert!(missing.accepted.is_empty());
        let back = judge_at(
            &[],
            &[item("in_progress", false, &[ENVELOPE])],
            Some(1_000),
            9_000,
        );
        assert_eq!(
            (back.phase, back.reason, back.attention_since),
            (Phase::Working, None, None)
        );
    }

    #[test]
    fn cancelled_and_failed_items_end_the_attempt_without_a_result() {
        let cancelled = judge_with(
            &replies(),
            &[item("cancelled", false, &[ENVELOPE, "human"])],
            Some(at(83)),
            None,
            0,
        );
        assert_eq!(
            (cancelled.phase, cancelled.reason),
            (Phase::Stopped, Some("dot_cancelled"))
        );
        let failed = judge_with(
            &replies(),
            &[item("failed", true, &[ENVELOPE, "r1"])],
            Some(at(83)),
            None,
            0,
        );
        assert_eq!(
            (failed.phase, failed.reason),
            (Phase::Failed, Some("dot_failed"))
        );
        assert!(failed.accepted.is_empty());
    }

    #[test]
    fn other_work_does_not_change_this_attempt() {
        let mut codex_elsewhere = message("other-reply", true, Some("other-envelope"));
        codex_elsewhere.thread_attachments = vec!["thread-1".to_string()];
        let other = judge_at(
            &[codex_elsewhere, message("chat", true, Some("human"))],
            &[
                item("needs_attention", false, &["other-envelope"]),
                item("failed", true, &[]),
            ],
            None,
            0,
        );
        assert_eq!(
            other,
            DotJudgement {
                phase: Phase::Working,
                reason: None,
                progress: false,
                accepted: Vec::new(),
                attention_since: None,
            }
        );
    }

    #[test]
    fn only_the_bound_dot_answers_for_the_attempt() {
        // 같은 방의 다른 dot 프로필이 봉투에 답해도 이 시도의 답이 아니다.
        let mut stranger = reply("r1", 70);
        stranger.sender_id = "calpico-other".to_string();
        let not_progress = judge_with(std::slice::from_ref(&stranger), &[], Some(at(1)), None, 0);
        assert!(!not_progress.progress);
        assert_eq!(not_progress.phase, Phase::Working);
        // 결속한 id 가 없으면 진행, 완료, 멈춤, 실패 어느 것도 정하지 않는다.
        for status in ["complete", "cancelled", "failed", "in_progress"] {
            let unbound = judge(&DotAttempt {
                envelope_id: ENVELOPE,
                dot_member_id: "",
                messages: &replies(),
                items: &[item(status, true, &[ENVELOPE, "r1"])],
                envelope_at: Some(at(0)),
                finished_turn_started_at: Some(at(83)),
                attention_since: None,
                now: 0,
                attention_grace_ms: GRACE,
            });
            assert_eq!(
                (unbound.phase, unbound.reason, unbound.progress),
                (Phase::Unknown, Some("dot_unbound"), false),
                "{status}"
            );
        }
    }

    #[test]
    fn two_items_for_one_envelope_are_unknown_in_any_order() {
        let mut done = item("complete", true, &[ENVELOPE, "r1"]);
        done.id = "item-a".to_string();
        let mut failed = item("failed", true, &[ENVELOPE]);
        failed.id = "item-b".to_string();
        for items in [[done.clone(), failed.clone()], [failed, done.clone()]] {
            let ambiguous = judge_with(&replies(), &items, Some(at(83)), None, 0);
            assert_eq!(
                (ambiguous.phase, ambiguous.reason),
                (Phase::Unknown, Some("dot_activity_ambiguous"))
            );
        }
        // 같은 item 을 두 topic 읽기에서 두 번 받은 것은 하나이다.
        let twice = judge_with(&replies(), &[done.clone(), done], Some(at(83)), None, 0);
        assert_eq!(twice.phase, Phase::Complete);
    }

    #[test]
    fn a_thread_on_a_bound_dot_message_means_the_dot_opened_codex() {
        let mut reply = message("ack", true, Some(ENVELOPE));
        reply.thread_attachments = vec!["thread-1".to_string()];
        let opened = judge_at(&[reply], &[], None, 0);
        assert_eq!(
            (opened.phase, opened.reason),
            (Phase::Blocked, Some("dot_opened_codex"))
        );
        // item 의 메시지로 묶인 dot 메시지도 같다 (답장 지시를 따르지 않은 경우).
        let mut unlinked = message("r1", true, None);
        unlinked.thread_attachments = vec!["thread-1".to_string()];
        // 다른 봉투에 답장한 메시지는 item 의 출처에 있어도 이 시도의 것이 아니다.
        let mut elsewhere = message("r1", true, Some("other-envelope"));
        elsewhere.thread_attachments = vec!["thread-1".to_string()];
        let not_ours = judge_at(
            std::slice::from_ref(&elsewhere),
            &[item("in_progress", false, &[ENVELOPE, "r1"])],
            None,
            0,
        );
        assert_eq!(not_ours.reason, None);
        let via_item = judge_at(
            &[unlinked],
            &[item("in_progress", false, &[ENVELOPE, "r1"])],
            None,
            0,
        );
        assert_eq!(via_item.reason, Some("dot_opened_codex"));
    }

    #[test]
    fn topics_moved_after_the_send_are_read_whatever_their_age() {
        let topic = |id: &str, last_activity_at: &str| DotActivityTopic {
            id: id.to_string(),
            status: "in_progress".to_string(),
            created_at: "2026-11-01T00:00:00Z".to_string(),
            last_activity_at: last_activity_at.to_string(),
        };
        let sent = DateTime::parse_from_rfc3339("2026-12-16T11:40:14.500Z")
            .unwrap()
            .timestamp_millis();
        let page = [
            topic("old-but-moved", "2026-12-16T11:43:02Z"),
            topic("unreadable", "soon"),
            // 소수 자리가 다른 시각도 시각으로 견준다.
            topic("same-second-after", "2026-12-16T11:40:14.9Z"),
            topic("before", "2026-12-16T11:40:14Z"),
        ];
        let (chosen, next) = topics_to_read(&page, sent);
        assert_eq!(chosen, ["old-but-moved", "unreadable", "same-second-after"]);
        assert!(!next);
        let (_, next) = topics_to_read(&page[..3], sent);
        assert!(next);
        assert_eq!(topics_to_read(&[], sent), (Vec::new(), false));
    }
}
