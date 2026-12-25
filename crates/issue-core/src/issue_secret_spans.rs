//! 이슈 공유본을 만들 때 사용하는 비밀값 구간 탐지 규칙이다.
//! 원문 값은 반환하지 않고 해당 필드의 바이트 범위만 반환한다.

use std::ops::Range;

use crate::issue_masking::{IssueSensitiveSpan, IssueTextField};
use crate::issue_policy::IssueSensitiveSpanClass;

/// 접두사 뒤에 이 수 이상의 토큰 글자가 있어야 토큰으로 본다.
const MIN_TOKEN_TAIL_CHARS: usize = 16;
/// 키 뒤의 값과 `Bearer` 뒤의 값은 이 수 이상의 글자여야 비밀값으로 본다.
const MIN_SECRET_VALUE_CHARS: usize = 8;
const TOKEN_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "sk-",
    "AKIA",
];
/// `desk-`, `highs_` 처럼 보통 낱말에도 있는 접두사이다. 이 접두사만 앞 글자를 확인한다.
const PREFIXES_INSIDE_WORDS: &[&str] = &["sk-", "ghs_", "AKIA"];
const SECRET_KEYS: &[&str] = &["password", "passwd", "secret", "token", "api_key", "apikey"];

pub fn secret_spans(field: IssueTextField, text: &str) -> Vec<IssueSensitiveSpan> {
    secret_ranges(text)
        .into_iter()
        .map(|range| IssueSensitiveSpan {
            field,
            range,
            class: Some(IssueSensitiveSpanClass::Secret),
            user_decision: None,
        })
        .collect()
}

/// 비밀값으로 보이는 구간이다. 겹칠 수 있다. 모든 경계는 ASCII 글자 옆이므로 문자 경계이다.
/// shortcut: 알려진 모양(토큰 접두사, Bearer, URL 의 계정 정보, `키=값`, PEM 개인 키)만 찾는다. 이름과 경로는
/// 찾지 않는다. 다른 모양이 필요하면 사용자 지정 검증기(#2431)에서 구간을 받는다.
fn secret_ranges(text: &str) -> Vec<Range<usize>> {
    // ASCII 만 바꾸므로 바이트 위치가 `text` 와 같다.
    let lower = text.to_ascii_lowercase();
    let mut ranges = Vec::new();

    for prefix in TOKEN_PREFIXES {
        for (start, _) in text.match_indices(prefix) {
            let inside_word =
                PREFIXES_INSIDE_WORDS.contains(prefix) && ends_inside_word(&text[..start]);
            let tail_start = start + prefix.len();
            let tail = text[tail_start..]
                .bytes()
                .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                .count();
            if !inside_word && tail >= MIN_TOKEN_TAIL_CHARS {
                ranges.push(start..tail_start + tail);
            }
        }
    }

    for (start, matched) in lower.match_indices("bearer ") {
        let value_text = text[start + matched.len()..].trim_start_matches(['`', '"', '\'', '*']);
        let value = value_range(text, text.len() - value_text.len());
        if value.len() >= MIN_SECRET_VALUE_CHARS {
            ranges.push(value);
        }
    }

    for (start, matched) in text.match_indices("://") {
        let authority_start = start + matched.len();
        let authority = &text[authority_start..];
        let end = authority
            .find(|character: char| {
                character.is_whitespace()
                    || matches!(character, '/' | '?' | '#' | '"' | '\'' | '`' | '<' | '>')
            })
            .unwrap_or(authority.len());
        let authority = &authority[..end];
        if let Some(at) = authority.rfind('@')
            && authority[..at].contains(':')
        {
            ranges.push(authority_start..authority_start + at);
        }
    }

    for key in SECRET_KEYS {
        for (start, _) in lower.match_indices(key) {
            let after_key =
                text[start + key.len()..].trim_start_matches(['"', '\'', '`', '*', '_', '\\', ' ']);
            let Some(after_separator) = after_key.strip_prefix(['=', ':']) else {
                continue;
            };
            let value = assigned_value_range(text, start, text.len() - after_separator.len());
            if text[value.clone()].chars().count() >= MIN_SECRET_VALUE_CHARS {
                ranges.push(value);
            }
        }
    }

    for (start, matched) in text.match_indices("-----BEGIN ") {
        let rest = &text[start..];
        let header = rest.lines().next().unwrap_or_default();
        if !header.contains("PRIVATE KEY") {
            continue;
        }
        // 끝 줄이 없으면 글의 끝까지 버린다.
        let end = rest[matched.len()..]
            .find("-----END ")
            .map(|offset| matched.len() + offset)
            .and_then(|end_marker| {
                let after_marker = end_marker + "-----END ".len();
                rest[after_marker..]
                    .find("-----")
                    .map(|offset| after_marker + offset + "-----".len())
            })
            .unwrap_or(rest.len());
        ranges.push(start..start + end);
    }

    ranges
}

/// 글이 영문 낱말의 가운데에서 끝나면 참이다. 이스케이프(`\n`, `\u003d`, `%3D`)와 터미널 색 코드의 마지막
/// 글자는 낱말이 아니다.
fn ends_inside_word(before: &str) -> bool {
    let bytes = before.as_bytes();
    let Some((last, head)) = bytes.split_last() else {
        return false;
    };
    if !last.is_ascii_alphabetic() {
        return false;
    }
    let hex_escape = |mark: &[u8], digits: usize| {
        bytes.len().checked_sub(digits).is_some_and(|at| {
            bytes[..at].ends_with(mark) && bytes[at..].iter().all(u8::is_ascii_hexdigit)
        })
    };
    let escape = head.ends_with(b"\\") && matches!(last, b'n' | b'r' | b't' | b'b' | b'f')
        || hex_escape(b"%", 2)
        || hex_escape(b"\\x", 2)
        || hex_escape(b"\\u", 4);
    !escape && !ends_with_color_code(&before[..head.len()])
}

/// 색 코드(`ESC[1;32m`)에서 마지막 글자를 뺀 부분이면 참이다. 로그가 ESC 글자를 지웠으면 숫자가 있어야 한다.
fn ends_with_color_code(head: &str) -> bool {
    let intro = head.trim_end_matches(|character: char| {
        character.is_ascii_digit() || matches!(character, ';' | ':' | '?')
    });
    intro.strip_suffix('[').is_some_and(|before| {
        intro.len() < head.len()
            || ["\u{1b}", "1b", "1B", "033", "\\e"]
                .iter()
                .any(|escape| before.ends_with(escape))
    })
}

/// 구분자 바로 뒤(`start`)에서 시작하는 값의 범위이다. Markdown 표시와 여는 인용 부호는 값이 아니다.
fn assigned_value_range(text: &str, key_start: usize, start: usize) -> Range<usize> {
    let line_start = text[..start].rfind('\n').map_or(0, |offset| offset + 1);
    let line_code = open_code_run(&text[line_start..start]);
    let key_code = key_code_run(text, line_start, key_start, start).unwrap_or(line_code);
    let mut rest = &text[start..];
    // `키:` 값, **키:** 값: 키를 닫는 표시를 건너뛴다. 코드 표시를 닫으면 그 뒤는 코드가 아니다.
    let mut after_marks = rest;
    let mut code_after_marks = key_code;
    loop {
        if code_after_marks > 0 && backtick_run(after_marks) == code_after_marks {
            after_marks = &after_marks[code_after_marks..];
            code_after_marks = 0;
        } else if let Some(next) = after_marks.strip_prefix(['*', '_']) {
            after_marks = next;
        } else {
            break;
        }
    }
    if after_marks.starts_with(char::is_whitespace) {
        rest = after_marks;
    }
    let mut value_text = rest.trim_start();
    // 값을 감싼 강조 표시는 인용 부호나 코드 표시 앞에 있을 때만 건너뛴다.
    let inside_emphasis = value_text.trim_start_matches(['*', '_']);
    if inside_emphasis.starts_with(['`', '"', '\'']) {
        value_text = inside_emphasis;
    }
    let value_start = text.len() - value_text.len();
    let run = backtick_run(value_text);
    if run > 0 {
        let code = code_value_range(text, value_start + run, run);
        // 앞 문장의 홀수 백틱(Don`t)도 열린 코드로 보인다. 표시가 구분자에 붙어 있고 그 뒤가 문장일 때만 키를 닫은
        // 것으로 본다.
        let closes_key = line_code == run
            && key_code == run
            && !text[start..value_start].contains(char::is_whitespace)
            && text[code.clone()].contains(char::is_whitespace);
        if !closes_key {
            return code;
        }
    }
    if let Some(content) = value_text.strip_prefix('\\')
        && let Some(quote @ ('"' | '\'')) = content.chars().next()
    {
        return escaped_quote_value_range(text, text.len() - content.len() + 1, quote);
    }
    quoted_value_range(text, value_start)
}

/// 키 바로 앞의 백틱이 연 코드가 구분자(`start`)에서 아직 열려 있으면 그 길이이다. 앞 문장의 홀수 백틱(Don`t)은
/// 세지 않는다. 키 바로 앞에 백틱이 없으면 답하지 않는다.
fn key_code_run(text: &str, line_start: usize, key_start: usize, start: usize) -> Option<usize> {
    let before_key = text[line_start..key_start.max(line_start)].trim_end_matches(|mark: char| {
        mark.is_ascii_alphanumeric() || matches!(mark, '*' | '_' | '-' | '.' | '"' | '\'')
    });
    let opening = line_start + before_key.trim_end_matches('`').len();
    (opening < line_start + before_key.len()).then(|| open_code_run(&text[opening..start]))
}

fn backtick_run(text: &str) -> usize {
    text.len() - text.trim_start_matches('`').len()
}

/// 줄의 끝에서 아직 닫히지 않은 코드 표시의 길이이다. 같은 길이의 백틱 묶음만 코드를 닫는다.
fn open_code_run(line: &str) -> usize {
    let mut open = 0;
    let mut rest = line;
    while let Some(offset) = rest.find('`') {
        rest = &rest[offset..];
        let run = backtick_run(rest);
        rest = &rest[run..];
        if open == 0 {
            open = run;
        } else if open == run {
            open = 0;
        }
    }
    open
}

/// 코드 표시 안의 값이다. 닫는 묶음이 없으면 글의 끝까지 가린다.
fn code_value_range(text: &str, start: usize, run: usize) -> Range<usize> {
    let mut end = start;
    while let Some(offset) = text[end..].find('`') {
        end += offset;
        let closing = backtick_run(&text[end..]);
        if closing == run {
            return start..end;
        }
        end += closing;
    }
    start..text.len()
}

/// 문자열 안에 든 JSON 처럼 `\"` 로 연 값이다. 역사선 하나와 인용 부호가 값을 닫는다.
fn escaped_quote_value_range(text: &str, start: usize, quote: char) -> Range<usize> {
    let mut backslashes = 0;
    for (offset, character) in text[start..].char_indices() {
        match character {
            '\\' => backslashes += 1,
            _ if character == quote && backslashes == 1 => return start..start + offset - 1,
            _ => backslashes = 0,
        }
    }
    start..text.len()
}

/// 인용 값은 공백이나 쉼표를 포함할 수 있다. 닫히지 않은 인용 값은 나머지 전체를 가린다.
fn quoted_value_range(text: &str, start: usize) -> Range<usize> {
    let Some(quote @ ('"' | '\'')) = text[start..].chars().next() else {
        return value_range(text, start);
    };
    let value_start = start + quote.len_utf8();
    let mut escaped = false;
    for (offset, character) in text[value_start..].char_indices() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == quote {
            return value_start..value_start + offset;
        }
    }
    value_start..text.len()
}

/// `start` 에서 시작하는 값의 범위이다. 공백, 따옴표, 쉼표, 쌍반점 앞에서 끝난다.
fn value_range(text: &str, start: usize) -> Range<usize> {
    let end = text[start..]
        .find(|character: char| {
            character.is_whitespace() || matches!(character, '"' | '\'' | '`' | ',' | ';')
        })
        .map_or(text.len(), |offset| start + offset);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(text: &str) -> String {
        let mut copy = text.to_string();
        let mut ranges = secret_ranges(text);
        ranges.sort_by_key(|range| std::cmp::Reverse(range.start));
        ranges.dedup();
        for range in ranges {
            copy.replace_range(range, "***");
        }
        copy
    }

    #[test]
    fn markdown_and_escaped_json_values_are_masked() {
        for text in [
            "password: `hunter2hunter2`",
            "password: ``hunter2 hunter2``",
            "`password`: `hunter2hunter2`",
            "`password:` hunter2hunter2",
            "`password: hunter2hunter2`",
            "`password=\"hunter2 hunter2\"`",
            "**password**: hunter2hunter2",
            "**password:** hunter2hunter2",
            "**password:** `hunter2hunter2`",
            "password: `hunter2hunter2",
            "`password:` `hunter2hunter2`",
            "``password:`` `hunter2hunter2`",
            "**`password:`** `hunter2hunter2`",
            "*password:* hunter2hunter2",
            "password: **`hunter2hunter2`**",
            "password: ``hunter2`hunter2``",
            "`비밀` 뒤의 `password:` `hunter2hunter2`",
            "__password__: hunter2hunter2",
            "_password_: hunter2hunter2",
            "__password:__ `hunter2hunter2`",
            "Don`t share password: `hunter2hunter2`",
            "Don`t share password: `hunter2 hunter2`",
            "Don`t share password:`hunter2hunter2`",
            "Use ` as quote. password: `hunter2hunter2`",
            "``password: `hunter2hunter2` ``",
            "Don`t share **password:** `hunter2hunter2`",
            "Don`t share `password`: `hunter2hunter2`",
            "Don`t share `password:` `hunter2 hunter2`",
            "Don`t share **`password:`** `hunter2hunter2`",
            "Don`t share `password:` hunter2hunter2",
            "Don`t share `**password:**` `hunter2 hunter2`",
            "Don`t share `access_password:` `hunter2 hunter2`",
            "Don`t share `password`:`hunter2 hunter2`",
            "`비밀`password:`hunter2 hunter2`",
            "비밀번호는 ` 없이 쓴다. password: `hunter2hunter2` 이다",
            "Authorization: Bearer **`hunter2hunter2`**",
            "Authorization: Bearer `hunter2hunter2`",
            "Authorization: Bearer \"hunter2hunter2\"",
            r#"{\"token\":\"hunter2 \\\"hunter2\"}"#,
            r#"{\"token\":\"it\'s hunter2\"}"#,
        ] {
            let copy = masked(text);
            assert!(!copy.contains("hunter2"), "{text} -> {copy}");
            assert!(copy.contains("***"), "{text} -> {copy}");
        }
    }

    #[test]
    fn a_code_value_ends_at_its_own_mark() {
        for (text, copy) in [
            ("password: `________` 를 쓴다", "password: `***` 를 쓴다"),
            ("password: `____ ____` 를 쓴다", "password: `***` 를 쓴다"),
            (
                "`password:` `********` 를 쓴다",
                "`password:` `***` 를 쓴다",
            ),
            (
                "Don`t share `password:` `hunter2hunter2` 뒤의 설명",
                "Don`t share `password:` `***` 뒤의 설명",
            ),
            (
                "password: ` ` 는 비운다. 다음 단계는 `other-value-here` 이다",
                "password: ` ` 는 비운다. 다음 단계는 `other-value-here` 이다",
            ),
            (
                "password:` ` 는 비운다. 다음 단계는 `other-value-here` 이다",
                "password:` ` 는 비운다. 다음 단계는 `other-value-here` 이다",
            ),
        ] {
            assert_eq!(masked(text), copy);
        }
    }

    #[test]
    fn a_token_next_to_text_or_an_escape_is_masked() {
        const TAIL: &str = "0123456789abcdefghijABCDEFGHIJ012345";
        for prefix in TOKEN_PREFIXES {
            for before in [
                "토큰은",
                "값２",
                r#"{"log":"login ok\n"#,
                r"ok\\n",
                r"q\u003d",
                "\u{1b}[32m",
                "\u{1b}[01;31m\u{1b}[K",
                "\u{1b}[m",
                r"\u001b[1;32m",
                r"\x1b[m",
                "[0K",
                "?k=%20",
                "?k%3D",
                "%EC%9D%80",
                "?k=%2520",
            ] {
                let text = format!("{before}{prefix}{TAIL} 뒤");
                assert_eq!(masked(&text), format!("{before}*** 뒤"));
            }
        }
        // 낱말에 들어갈 수 없는 접두사는 앞 글자를 보지 않는다.
        assert_eq!(masked(&format!("xghp_{TAIL}")), "x***");
    }

    #[test]
    fn each_known_shape_is_masked_from_its_first_to_its_last_byte() {
        for (text, copy) in [
            ("앞 ghp_0123456789abcdef 뒤", "앞 *** 뒤"),
            ("Bearer abcdefgh 뒤", "Bearer *** 뒤"),
            (
                "https://user:pass@example.com/a",
                "https://***@example.com/a",
            ),
            ("password=12345678, 뒤", "password=***, 뒤"),
            (r#"token: "a \"b\" cdef", 뒤"#, r#"token: "***", 뒤"#),
            (
                r#"{\"token\":\"hunter2 it's\",\"next\":\"뒤\"}"#,
                r#"{\"token\":\"***\",\"next\":\"뒤\"}"#,
            ),
            // The closing mark of the line before does not open a code span on this line.
            (
                "`앞`\npassword:`hunter2 hunter2` 뒤",
                "`앞`\npassword:`***` 뒤",
            ),
        ] {
            assert_eq!(masked(text), copy);
        }
        let key =
            |name: &str, end: &str| format!("앞\n-----{} {name}-----\nabc\n-----{end} 뒤", "BEGIN");
        assert_eq!(
            masked(&key("PRIVATE KEY", "END PRIVATE KEY-----")),
            "앞\n*** 뒤"
        );
        assert_eq!(masked(&key("EC PRIVATE KEY", "잘린 글")), "앞\n***");
        let certificate = key("CERTIFICATE", "END CERTIFICATE-----");
        assert_eq!(masked(&certificate), certificate);
    }

    #[test]
    fn a_value_below_the_minimum_and_a_plain_address_stay_readable() {
        for text in [
            "ghp_0123456789abcde",
            "Bearer abcdefg",
            "password=1234567",
            "password 12345678",
            "https://user@example.com/a",
            "https://example.com/a:b@c",
            "https://example.com?q=a:b@c",
            "<https://example.com> a:b@c",
        ] {
            assert_eq!(masked(text), text);
        }
    }

    #[test]
    fn a_word_that_contains_a_token_prefix_stays_readable() {
        for text in [
            "desk-booking-page-for-visitors",
            "책상은desk-booking-page-for-visitors",
            r#"{"log":"ok\nrisk-assessment-for-the-release"}"#,
            r"C:\task-runner-output-directory",
            "\u{1b}[32mdesk-booking-page-for-visitors\u{1b}[0m",
            "?page=%20desk-booking-page-for-visitors",
            "[ask-the-owner-of-this-module]",
            "[msk-cluster-of-the-seoul-region]",
            "highs_and_lows_of_the_market",
            "smolensk-cluster-of-the-region",
        ] {
            assert_eq!(masked(text), text);
        }
    }

    #[test]
    fn prose_after_an_inline_code_key_stays_readable() {
        for text in [
            "`token:`을 확인하고 `other-value-here` 를 본다",
            "`password` 칸과 `other-value-here` 칸",
            "`token:**`을 확인하고 `other-value-here` 를 본다",
            "`token:`, `password:`, `api_key:` 칸을 채운다",
            "__password__ 칸과 _token_ 칸을 채운다",
            "Don`t fill in the password field, use `other-value-here`",
            "Set `token` to the value from the vault",
            "`set password:` 칸을 확인하고 `other-value-here` 를 본다",
        ] {
            assert_eq!(masked(text), text);
        }
    }
}
