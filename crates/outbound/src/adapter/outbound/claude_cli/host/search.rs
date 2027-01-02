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
        let term = folded(&one_line(params["searchTerm"].as_str()?));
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
    let lines = String::from_utf8_lossy(&bytes);
    let escaped = Value::from(term).to_string();
    let raw = &escaped[1..escaped.len() - 1];
    let cased = |letter: char| !letter.is_ascii() && letter.is_lowercase();
    let cased = term.chars().any(cased);
    // shortcut: 되돌린(rewind) 가지의 글도 찾는다. 가지를 가리려면 파일을 모두 해석해야 한다.
    // 바이트 조각의 `rsplit` 은 최적화하지 않은 빌드에서 바이트마다 함수를 부른다. 문자열의 것은 그렇지 않다.
    lines.rsplit('\n').find_map(|line| {
        // 해석은 글이 있는 줄만 한다. 대부분의 줄은 도구의 출력이고 길다.
        // ASCII 밖의 대문자는 찾는 글에 그런 글자가 있을 때만 바꾼다. 한글에는 필요 없고 느리다.
        let lowered = if cased {
            folded(line)
        } else {
            line.to_ascii_lowercase()
        };
        if !lowered.contains(raw) {
            return None;
        }
        let line: Value = serde_json::from_str(line).ok()?;
        said(&line).iter().find_map(|text| snippet(text, term))
    })
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 소문자로 바꾼다. 글자마다 하나로 바꾸어 글자 수를 지킨다. 그래야 찾은 자리가 원문의 자리이다.
fn folded(text: &str) -> String {
    text.chars()
        .map(|letter| letter.to_lowercase().next().unwrap_or(letter))
        .collect()
}

/// Codex 의 `thread/search` 와 같은 모양이다: 앞뒤를 잘랐으면 "..." 을 붙인다.
fn snippet(text: &str, term: &str) -> Option<String> {
    let text = one_line(text);
    let lowered = folded(&text);
    let at = lowered[..lowered.find(term)?].chars().count();
    let letters: Vec<char> = text.chars().collect();
    let start = at.saturating_sub(BEFORE_CHARS);
    let end = letters.len().min(at + term.chars().count() + AFTER_CHARS);
    let before = if start > 0 { "... " } else { "" };
    let after = if end < letters.len() { " ..." } else { "" };
    let shown: String = letters[start..end].iter().collect();
    Some(format!("{before}{shown}{after}"))
}

#[cfg(test)]
mod tests {
    use super::{last_said, snippet};

    #[test]
    fn the_last_words_are_found_and_broken_lines_are_left_out() {
        let path = std::env::temp_dir().join(format!(
            "akra-search-{}.jsonl",
            super::super::super::new_uuid()
        ));
        let said = |text: &str| {
            serde_json::json!({ "type": "user", "uuid": "u", "message": { "content": text } })
                .to_string()
        };
        let mut lines =
            format!("{}\r\n{}\n", said("a Border one"), said("a border two")).into_bytes();
        lines.extend(b"{ \"text\": \"border \xff\" }\n{ \"text\": \"border");
        std::fs::write(&path, lines).unwrap();
        assert_eq!(last_said(&path, "border").unwrap(), "a border two");
        assert_eq!(last_said(&path, "border one").unwrap(), "a Border one");
        assert_eq!(last_said(&path, "nothing"), None);
        std::fs::remove_file(&path).unwrap();
    }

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
        // "İ" 는 소문자에서 바이트 수가 바뀐다. 자리는 원문의 것이다.
        assert_eq!(snippet("İİ Ein CAFÉ", "café").unwrap(), "İİ Ein CAFÉ");
    }
}
