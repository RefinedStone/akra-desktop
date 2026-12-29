use std::collections::BTreeSet;

use crate::application::port::outbound::dots_port::DotsPort;
use crate::domain::akra_work::attempt::{MessageKind, Throw};
use crate::domain::akra_work::observation::{Observation, PullReply};

const MAX_PAGES: usize = 100;
const MAX_REPLIES: usize = 300;

/// A room membership list alone does not identify the configured dot. Check the dot-to-room binding,
/// require a one-dot room, and then compare each sender to that room's one provider member.
pub(super) fn read(
    dots: &dyn DotsPort,
    thrown: &Throw,
    first: &str,
    repository: &str,
    state: &mut Observation,
) -> bool {
    let Ok(bindings) = dots.list_dots() else {
        return false;
    };
    if !bindings.iter().any(|dot| {
        dot.id == thrown.dot_id && dot.messaging_room_id.as_deref() == Some(&thrown.room_id)
    }) {
        return false;
    }
    let mut after = state.after_message.clone().unwrap_or_else(|| first.into());
    let mut visited = BTreeSet::new();
    let mut uncertain_reply = false;
    for _ in 0..MAX_PAGES {
        if !visited.insert(after.clone()) {
            return false;
        }
        let Ok(page) = dots.room_messages_after(&thrown.room_id, &after) else {
            return false;
        };
        let [member] = page.dot_member_ids.as_slice() else {
            return false;
        };
        if member.trim().is_empty() {
            return false;
        }
        for message in &page.messages {
            if message.id.trim().is_empty() {
                return false;
            }
            if !message.from_dot || &message.sender_id != member {
                continue;
            }
            let Ok(at) = chrono::DateTime::parse_from_rfc3339(&message.created_at) else {
                return false;
            };
            let sent = message.reply_to.as_ref().and_then(|reply_to| {
                thrown
                    .messages
                    .iter()
                    .filter(|m| m.kind != MessageKind::Stop)
                    .filter_map(|m| m.sent.as_ref())
                    .filter(|sent| sent.service_time)
                    .find(|sent| &sent.message_id == reply_to)
            });
            if message.reply_to.is_none()
                && thrown
                    .messages
                    .first()
                    .and_then(|first| first.sent.as_ref())
                    .is_some_and(|first| first.service_time && at.timestamp_millis() >= first.at)
            {
                state.saw_dot_message = true;
            }
            if sent.is_none()
                && message.reply_to.as_ref().is_some_and(|target| {
                    thrown
                        .messages
                        .iter()
                        .filter(|m| m.kind != MessageKind::Stop && !m.not_sent)
                        .any(|m| {
                            m.sent
                                .as_ref()
                                .is_none_or(|s| !s.service_time && s.message_id == *target)
                        })
                })
                && !pull_numbers(&message.text, repository).is_empty()
            {
                uncertain_reply = true;
            }
            let Some(sent) = sent.filter(|sent| at.timestamp_millis() >= sent.at) else {
                continue;
            };
            state.saw_dot_message = true;
            for number in pull_numbers(&message.text, repository) {
                let reply = PullReply {
                    message_id: message.id.clone(),
                    reply_to: sent.message_id.clone(),
                    replied_at: at.timestamp_millis(),
                    number,
                };
                if !state.replies.contains(&reply) {
                    if state.replies.len() >= MAX_REPLIES {
                        return false;
                    }
                    state.replies.push(reply);
                }
            }
        }
        match page.next_after {
            Some(next) if next != after && !next.trim().is_empty() => {
                state.after_message = Some(next.clone());
                after = next;
            }
            Some(_) => return false,
            None => {
                if let Some(last) = page.messages.last() {
                    state.after_message = Some(last.id.clone());
                }
                return !uncertain_reply;
            }
        }
    }
    false
}

/// Only full GitHub URLs scoped to the known repository and standalone #numbers. URLs to another
/// repository never donate a trailing number. Text is data; there is no instruction interpretation.
fn pull_numbers(text: &str, repository: &str) -> BTreeSet<u64> {
    let mut found = BTreeSet::new();
    let expected = format!("https://github.com/{repository}/pull/");
    let tokens: Vec<_> = text
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | '[' | '<' | '"' | '\'' | '`' | '*'))
        .collect();
    let folded = text.to_ascii_lowercase();
    let has_url = folded.contains("://") || folded.contains("github.com/") || text.contains("](");
    for token in tokens {
        let token = token.trim_start_matches(['(', '[', '<', '"', '\'']);
        if token
            .get(..expected.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&expected))
            && let Some(rest) = token.get(expected.len()..)
        {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let boundary = rest[digits.len()..].chars().next();
            if boundary.is_none_or(|c| matches!(c, ')' | ']' | '>' | ',' | '.' | '#' | '?' | '/'))
                && let Ok(number) = digits.parse::<u64>()
                && number > 0
            {
                found.insert(number);
            }
        } else if !has_url && let Some(rest) = token.strip_prefix('#') {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let boundary = rest[digits.len()..].chars().next();
            if boundary.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
                && let Ok(number) = digits.parse::<u64>()
                && number > 0
            {
                found.insert(number);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_this_repository_urls_and_bare_numbers_are_hints() {
        assert_eq!(
            pull_numbers(
                "https://github.com/owner/repo/pull/42 https://github.com/other/repo/pull/43 #44, #0 #45x",
                "owner/repo",
            ),
            BTreeSet::from([42])
        );
    }
    #[test]
    fn markdown_or_uppercase_foreign_links_cannot_donate_a_number_but_same_repo_url_is_valid() {
        assert!(
            pull_numbers(
                "[PR #42](HTTPS://github.com/other/repo/issues/42)",
                "owner/repo"
            )
            .is_empty()
        );
        assert!(pull_numbers("[PR #42](//github.com/other/repo/pull/42)", "owner/repo").is_empty());
        assert_eq!(
            pull_numbers("HTTPS://GITHUB.COM/Owner/Repo/pull/42", "owner/repo"),
            BTreeSet::from([42])
        );
        assert_eq!(
            pull_numbers("PR **#42** and `#43`", "owner/repo"),
            BTreeSet::from([42, 43])
        );
    }
}
