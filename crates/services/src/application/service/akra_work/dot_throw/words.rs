//! dot 이 방에 한 말을 읽는다. 글은 장부에 적지 않는다.
use std::collections::BTreeSet;

use anyhow::{Context, Result, bail, ensure};

use super::{DotThrowService, request_id};
use crate::application::port::outbound::dots_port::DotsPort;
use crate::application::service::akra_work::look::NUDGE_KEY;
use crate::domain::akra_work::attempt::{Attempt, MessageKind, Throw};

const MAX_PAGES: usize = 100;
/// 새것부터 이만큼만 읽힌다. 물음은 마지막 말에 있다.
const MAX_WORDS: usize = 20;
const MAX_CHARS: usize = 6_000;

/// 오래된 것부터 온다.
pub(in super::super) struct Words {
    pub last_id: String,
    pub texts: Vec<String>,
}

impl DotThrowService {
    /// 이 던지기에 마지막으로 시킨 말 뒤에 dot 이 한 말이다. 없거나, 시킨 말이 갔는지 모르면 없다. 다른 말에 단 답장은 뺀다.
    pub(in super::super) fn words(&self, attempt: &Attempt) -> Result<Option<Words>> {
        let thrown = attempt.throw.as_ref().context("akra_throw_missing")?;
        ensure!(
            (self.account)().as_ref() == Some(&thrown.account)
                && is_bound(self.dots.as_ref(), thrown),
            "akra_dot_changed"
        );
        // PR 을 달라는 고정한 재촉은 답이 아니다. 그 앞의 물음을 가리지 않는다.
        let nudge = request_id(&attempt.id, &format!("nudge\0{NUDGE_KEY}"));
        let mut told = thrown.messages.iter().rev();
        let last =
            told.find(|it| it.kind != MessageKind::Stop && !it.not_sent && it.request_id != nudge);
        let Some(sent) = last.and_then(|it| it.sent.as_ref()) else {
            return Ok(None);
        };
        let sent_ids: BTreeSet<_> = thrown
            .messages
            .iter()
            .filter_map(|it| it.sent.as_ref())
            .map(|sent| sent.message_id.as_str())
            .collect();
        let mut words: Vec<(String, String)> = Vec::new();
        let mut after = sent.message_id.clone();
        for _ in 0..MAX_PAGES {
            let page = self.dots.room_messages_after(&thrown.room_id, &after)?;
            let [member] = page.dot_member_ids.as_slice() else {
                bail!("akra_dot_changed");
            };
            let said = page.messages.into_iter().filter(|it| {
                let ours = it.reply_to.as_deref();
                it.from_dot
                    && it.sender_id == *member
                    && !it.text.trim().is_empty()
                    && ours.is_none_or(|id| sent_ids.contains(id))
            });
            words.extend(said.map(|it| (it.id, it.text)));
            match page.next_after {
                Some(next) if next != after => after = next,
                Some(_) => bail!("akra_room_unread"),
                None => return Ok(newest(words)),
            }
        }
        bail!("akra_room_unread")
    }
}

fn newest(words: Vec<(String, String)>) -> Option<Words> {
    let last_id = words.last()?.0.clone();
    let mut left = MAX_CHARS;
    let mut texts: Vec<String> = Vec::new();
    for (_, text) in words.into_iter().rev().take(MAX_WORDS) {
        // 긴 보고의 물음은 끝에 있다.
        let count = text.chars().count();
        texts.push(text.chars().skip(count.saturating_sub(left)).collect());
        left = left.saturating_sub(count);
        if left == 0 {
            break;
        }
    }
    texts.reverse();
    Some(Words { last_id, texts })
}

/// A room membership list alone does not identify the configured dot. Check the dot-to-room binding.
pub(in super::super) fn is_bound(dots: &dyn DotsPort, thrown: &Throw) -> bool {
    dots.list_dots().is_ok_and(|bindings| {
        bindings.iter().any(|dot| {
            dot.id == thrown.dot_id && dot.messaging_room_id.as_deref() == Some(&thrown.room_id)
        })
    })
}
