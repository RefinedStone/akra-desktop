//! 사람이 연월이나 날짜를 지정한 물음에 다른 때의 기록으로 답하지 않는다.
use super::super::Turn;
use super::Records;
use chrono::format::{Parsed, StrftimeItems, parse_and_remainder};
use chrono::{DateTime, Datelike};
use std::collections::BTreeMap;

/// 프로젝트를 달리 지목한 말끼리 날짜가 뒤바뀌지 않게 한다.
#[derive(Default)]
pub(super) struct Periods {
    named: BTreeMap<String, Vec<Period>>,
    shared: Vec<Period>,
}

impl Periods {
    pub(super) fn asked(records: &Records, turn: &Turn, speech: &str) -> Self {
        let mut result = Self::default();
        for (q, _) in &records.questions {
            if !turn.heard.contains(&q.number) {
                continue;
            }
            let dates = Period::in_text(&q.text);
            match &q.scope {
                Some(ids) if !ids.is_empty() => {
                    for id in ids {
                        result.named.entry(id.clone()).or_default().extend(&dates);
                    }
                }
                _ => result.shared.extend(dates),
            }
        }
        if turn.continues && result.shared.is_empty() && result.named.values().all(Vec::is_empty) {
            result.shared = Period::in_text(speech);
        }
        result
    }

    pub(super) fn for_project(&self, id: &str) -> &[Period] {
        self.named
            .get(id)
            .filter(|p| !p.is_empty())
            .unwrap_or(&self.shared)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Period {
    year: Option<i32>,
    month: Option<u32>,
    day: Option<u32>,
}

impl Period {
    /// 연도 없는 달은 그 달끼리 견준다. '사흘' 같은 기간과 '3일' 같은 수는 날짜로 보지 않는다.
    pub(super) fn in_text(mut text: &str) -> Vec<Self> {
        let mut found = Vec::new();
        while let Some(start) = text.find(|c: char| c.is_ascii_digit()) {
            let tail = &text[start..];
            text = tail.trim_start_matches(|c: char| c.is_ascii_digit());
            let formats: &[&str] = match tail.len() - text.len() {
                4 => &["%Y-%m-%d", "%Y년 %m월 %d일", "%Y년 %m월", "%Y년"],
                1 | 2 => &["%m월 %d일", "%m월"],
                _ => continue,
            };
            for format in formats {
                let mut parts = Parsed::new();
                if let Ok(rest) = parse_and_remainder(&mut parts, tail, StrftimeItems::new(format))
                    && !rest.starts_with(|c: char| c.is_ascii_digit())
                {
                    found.push(Self {
                        year: parts.year(),
                        month: parts.month(),
                        day: parts.day(),
                    });
                    text = rest;
                    break;
                }
            }
        }
        found
    }

    fn includes(&self, actual: &Self) -> bool {
        (self.year.is_none() || self.year == actual.year)
            && (self.month.is_none() || self.month == actual.month)
            && (self.day.is_none() || self.day == actual.day)
    }

    /// 글의 날짜를 먼저 본다. 없으면 말한 시각(봇에게도 UTC로 준다)만 쓴다.
    /// 읽은 시각은 언제 정한 것인지 보여 주지 않는다.
    pub(super) fn matches(asked: &[Self], text: &str, said_at: Option<i64>) -> bool {
        if asked.is_empty() {
            return true;
        }
        let mut known = Self::in_text(text);
        if known.is_empty()
            && let Some(when) = said_at.and_then(DateTime::from_timestamp_millis)
        {
            known.push(Self {
                year: Some(when.year()),
                month: Some(when.month()),
                day: Some(when.day()),
            });
        }
        known
            .iter()
            .any(|date| asked.iter().any(|ask| ask.includes(date)))
    }
}
