//! 대화의 글에서 찾는다 (`thread/search`). 기록은 모두 합해 수백 MB 이므로 상태를 잠그지 않고 훑는다.
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::records::said;

const MAX_RESULTS: u64 = 50;
const BEFORE_CHARS: usize = 30;
const AFTER_CHARS: usize = 120;

pub(super) struct Search {
    term: String,
    limit: usize,
    /// 최근 순서의 대화와 그 기록이다.
    threads: Vec<(Value, PathBuf)>,
}

impl Search {
    /// 빈 글은 모든 줄에 있으므로 찾지 않는다.
    pub(super) fn new(params: &Value, threads: Vec<(Value, PathBuf)>) -> Option<Self> {
        let term = one_line(params["searchTerm"].as_str()?).to_ascii_lowercase();
        let limit = params["limit"].as_u64().unwrap_or(20).min(MAX_RESULTS);
        (!term.is_empty()).then_some(Self {
            term,
            limit: limit as usize,
            threads,
        })
    }

    /// `wanted` 가 거짓이면 다음 기록을 읽지 않고 그만둔다.
    pub(super) fn run(self, wanted: impl Fn() -> bool) -> Option<Value> {
        let mut found = Vec::new();
        for (thread, path) in self.threads {
            if !wanted() {
                return None;
            }
            if found.len() == self.limit {
                break;
            }
            if let Some(snippet) = last_said(&path, &self.term) {
                found.push(json!({ "thread": thread, "snippet": snippet }));
            }
        }
        Some(json!({ "data": found, "nextCursor": null, "backwardsCursor": null }))
    }
}

/// 사람의 글과 답에서 찾은 마지막 자리이다. 도구의 출력은 보지 않는다.
fn last_said(path: &Path, term: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let escaped = Value::from(term).to_string();
    let raw = &escaped[1..escaped.len() - 1];
    // shortcut: 되돌린(rewind) 가지의 글도 찾는다. 가지를 가리려면 파일을 모두 해석해야 한다.
    bytes.rsplit(|byte| *byte == b'\n').find_map(|line| {
        let line = std::str::from_utf8(line).ok()?;
        // 해석은 글이 있는 줄만 한다. 대부분의 줄은 도구의 출력이고 길다.
        if !line.to_ascii_lowercase().contains(raw) {
            return None;
        }
        let line: Value = serde_json::from_str(line).ok()?;
        said(&line).iter().find_map(|text| snippet(text, term))
    })
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Codex 의 `thread/search` 와 같은 모양이다: 앞뒤를 잘랐으면 "..." 을 붙인다.
fn snippet(text: &str, term: &str) -> Option<String> {
    let text = one_line(text);
    let at = text.to_ascii_lowercase().find(term)?;
    let start = text[..at]
        .char_indices()
        .rev()
        .take(BEFORE_CHARS)
        .last()
        .map_or(at, |(index, _)| index);
    let end = text[at..]
        .char_indices()
        .nth(term.chars().count() + AFTER_CHARS)
        .map_or(text.len(), |(index, _)| at + index);
    let before = if start > 0 { "... " } else { "" };
    let after = if end < text.len() { " ..." } else { "" };
    Some(format!("{before}{}{after}", &text[start..end]))
}

#[cfg(test)]
mod tests {
    use super::snippet;

    #[test]
    fn a_snippet_is_cut_between_letters() {
        assert_eq!(
            snippet("Fix the\n  Border", "the border").unwrap(),
            "Fix the Border"
        );
        let long = format!("{}Needle{}", "가".repeat(50), "나".repeat(200));
        let expected = format!("... {}Needle{} ...", "가".repeat(30), "나".repeat(120));
        assert_eq!(snippet(&long, "needle").unwrap(), expected);
        assert_eq!(snippet("nothing", "needle"), None);
    }
}
