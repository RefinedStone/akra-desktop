//! dot 이 방에 한 말을 읽는다. 글은 장부에 적지 않는다.
use std::collections::BTreeSet;

use anyhow::{Context, Result, bail, ensure};

use super::DotThrowService;
use crate::application::port::outbound::dots_port::DotsPort;
use crate::domain::akra_work::attempt::{Attempt, MessageKind, Throw};

const MAX_PAGES: usize = 100;
/// 새것부터 이만큼만 읽힌다. 글자는 말마다 센다: 긴 보고가 앞의 물음을 밀어내지 않는다.
const MAX_WORDS: usize = 20;
const MAX_CHARS: usize = 2_000;

/// 오래된 것부터 온다.
pub(in super::super) struct Words {
    pub last_id: String,
    pub texts: Vec<String>,
    /// `texts` 와 같지만 우리 말에 단 답장만이다. 방에는 다른 일의 말도 섞인다.
    pub replies: Vec<String>,
}

struct Word {
    id: String,
    text: String,
    is_reply: bool,
}

impl DotThrowService {
    /// `since` 의 말 뒤에 dot 이 한 말이다. `since` 가 없으면 마지막으로 시킨 말부터이다. 없거나, 시킨 말이 갔는지 모르면
    /// 없다. 다른 말에 단 답장은 뺀다.
    pub(in super::super) fn words(
        &self,
        attempt: &Attempt,
        since: Option<&str>,
    ) -> Result<Option<Words>> {
        let thrown = attempt.throw.as_ref().context("akra_throw_missing")?;
        ensure!(
            (self.account)().as_ref() == Some(&thrown.account)
                && is_bound(self.dots.as_ref(), thrown),
            "akra_dot_changed"
        );
        // 재촉과 답은 시킨 말이 아니다. 그 앞의 물음을 가리지 않는다.
        let asks = |kind| matches!(kind, MessageKind::First | MessageKind::Fix);
        let mut told = thrown.messages.iter().rev();
        let last = told.find(|it| asks(it.kind) && !it.not_sent);
        let Some(sent) = last.and_then(|it| it.sent.as_ref()) else {
            return Ok(None);
        };
        let sent_ids: BTreeSet<_> = thrown
            .messages
            .iter()
            .filter_map(|it| it.sent.as_ref())
            .map(|sent| sent.message_id.as_str())
            .collect();
        let mut words: Vec<Word> = Vec::new();
        let mut after = since.unwrap_or(&sent.message_id).to_owned();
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
            words.extend(said.map(|it| Word {
                is_reply: it.reply_to.is_some(),
                id: it.id,
                text: it.text,
            }));
            match page.next_after {
                Some(next) if next != after => after = next,
                Some(_) => bail!("akra_room_unread"),
                None => return Ok(newest(words)),
            }
        }
        bail!("akra_room_unread")
    }
}

fn newest(words: Vec<Word>) -> Option<Words> {
    let last_id = words.last()?.id.clone();
    // 긴 보고의 물음은 끝에 있다.
    let end = |text: &String| {
        let count = text.chars().count();
        text.chars().skip(count.saturating_sub(MAX_CHARS)).collect()
    };
    let newest = |only_replies: bool| {
        let words = words.iter().rev().filter(|it| it.is_reply || !only_replies);
        let mut texts: Vec<String> = words.take(MAX_WORDS).map(|it| end(&it.text)).collect();
        texts.reverse();
        texts
    };
    Some(Words {
        last_id,
        texts: newest(false),
        replies: newest(true),
    })
}

/// A room membership list alone does not identify the configured dot. Check the dot-to-room binding.
pub(in super::super) fn is_bound(dots: &dyn DotsPort, thrown: &Throw) -> bool {
    dots.list_dots().is_ok_and(|bindings| {
        bindings.iter().any(|dot| {
            dot.id == thrown.dot_id && dot.messaging_room_id.as_deref() == Some(&thrown.room_id)
        })
    })
}
