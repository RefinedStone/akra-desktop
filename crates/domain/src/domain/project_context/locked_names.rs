//! 잠긴 프로젝트의 이름과 폴더를 가린다 (#4692). 잠기지 않은 프로젝트의 말에도 그 글자가 적혀 있다. 말을 빼지 않고 글자만
//! 바꾼다: 빼면 열려 있는 프로젝트의 답까지 잃는다. 장부와 색인의 원문은 그대로이므로 잠금을 풀면 다시 보인다.
use super::rules::is_denied;
use super::{Piece, Project, ProjectPlace, ReadPiece, SourceKind};
use std::collections::BTreeSet;
use std::ops::Range;

pub const LOCKED_NAME: &str = "(잠긴 프로젝트)";

/// 이번 요청에서 보일 수 없는 이름과 폴더이다. 견줄 모양 (`fold`) 이다.
#[derive(Clone, Debug, Default)]
pub struct LockedNames(BTreeSet<Vec<char>>);

/// 견줄 글자와 원문의 자리이다.
type Folded = Vec<(char, Range<usize>)>;

impl LockedNames {
    /// `current` 와 `granted` 는 `may_lend` 와 같다. 그 프로젝트의 글을 주는 요청에서는 이름도 가리지 않는다.
    pub fn new<'a>(
        projects: impl IntoIterator<Item = &'a Project>,
        current: Option<&str>,
        granted: &[String],
    ) -> Self {
        let mut names = BTreeSet::new();
        for project in projects {
            if !is_denied(project, current, granted) {
                continue;
            }
            let called = std::iter::once(&project.name).chain(&project.aliases);
            names.extend(called.map(|name| plain(name)));
            for place in &project.places {
                let (ProjectPlace::Repository {
                    workspace: path, ..
                }
                | ProjectPlace::Folder { path }) = place;
                names.extend(folders(path));
            }
        }
        // 드라이브 전체 (`C:\`) 는 이름이 아니다.
        names.retain(|name| !name.is_empty() && !name.ends_with(':'));
        let names = names.iter().map(|name| name.chars().collect());
        Self(names.collect())
    }

    pub fn mask(&self, text: &str) -> String {
        self.masked(text, false)
    }

    /// 긴 말에서 잘라 낸 토막이다. 처음과 끝에서 이름이 잘렸으면 반이 넘게 남은 것도 가린다.
    pub fn mask_cut(&self, text: &str) -> String {
        self.masked(text, true)
    }

    /// 봇이나 화면에 주는 조각이다. 대화와 말의 주소는 글이 아니라 여는 데 쓰는 번호이다.
    pub fn hide(&self, piece: &mut ReadPiece) {
        piece.ask = piece.ask.as_ref().map(|ask| self.mask(ask));
        piece.text = self.mask(&piece.text);
        if !matches!(piece.source_kind, SourceKind::Talk | SourceKind::Said) {
            piece.source_ref = self.mask(&piece.source_ref);
        }
    }

    /// 사람이 보는 조각이다. 사람이 한 말은 화면에 그대로 있으므로 가리지 않는다.
    pub fn hide_quote(&self, piece: &mut Piece) {
        if piece.source_kind != SourceKind::Said {
            piece.ask = piece.ask.as_ref().map(|ask| self.mask(ask));
            piece.text = self.mask(&piece.text);
        }
    }

    /// 사람은 가린 글을 보고 고친다. 앞의 이름을 차례로 되돌린다. 가린 자리의 수가 다르면 없다: 그 사이에 잠금이 바뀌었거나
    /// 하나만 지웠고, 어느 이름인지 모른다. 그대로 적으면 장부에서 이름을 잃는다.
    pub fn restored(&self, before: &str, edited: &str) -> Option<String> {
        let names = self.marks(before, false);
        let mut parts = edited.split(LOCKED_NAME);
        let mut text = parts.next().unwrap_or_default().to_owned();
        let parts: Vec<_> = parts.collect();
        if parts.is_empty() {
            return Some(text);
        }
        if parts.len() != names.len() {
            return None;
        }
        for (name, part) in names.into_iter().zip(parts) {
            text += &before[name];
            text += part;
        }
        Some(text)
    }

    /// 봇은 가린 글을 인용한다. 원문에서 그 자리를 찾는다.
    pub fn quoted<'a>(&self, source: &'a str, quote: &str) -> Option<&'a str> {
        let marks = self.marks(source, false);
        let (first, rest) = match quote.split_once(LOCKED_NAME) {
            None => (quote, Vec::new()),
            Some((first, rest)) => (first, rest.split(LOCKED_NAME).collect()),
        };
        source.match_indices(first).find_map(|(start, _)| {
            let mut end = start + first.len();
            for part in &rest {
                end = marks.iter().find(|mark| mark.start == end)?.end;
                end += source[end..].starts_with(part).then_some(part.len())?;
            }
            Some(&source[start..end])
        })
    }

    fn masked(&self, text: &str, cut: bool) -> String {
        let (mut shown, mut end) = (String::new(), 0);
        for mark in self.marks(text, cut) {
            shown += &text[end..mark.start];
            shown += LOCKED_NAME;
            end = mark.end;
        }
        shown + &text[end..]
    }

    /// 가린 글에서 `LOCKED_NAME` 이 되는 자리이다. 원문에 이미 그렇게 적힌 자리도 든다. 그 안의 `프로젝트` 도 이름일 수 있으므로
    /// 나누어 보아야 다시 가려도 같다.
    fn marks(&self, text: &str, cut: bool) -> Vec<Range<usize>> {
        let (mut marks, mut start) = (Vec::new(), 0);
        for part in text.split(LOCKED_NAME) {
            let spans = self.spans(part, cut).into_iter();
            marks.extend(spans.map(|span| start + span.start..start + span.end));
            start += part.len();
            let end = start + LOCKED_NAME.len();
            if start < text.len() {
                marks.push(start..end);
            }
            start = end;
        }
        marks
    }

    /// 겹친 것은 하나로 합친다.
    fn spans(&self, text: &str, cut: bool) -> Vec<Range<usize>> {
        let mut spans: Vec<Range<usize>> = Vec::new();
        if self.0.is_empty() {
            return spans;
        }
        let text_chars = fold(text);
        for (at, (first, from)) in text_chars.iter().enumerate() {
            let before = at.checked_sub(1).map(|at| text_chars[at].0);
            let is_first =
                !before.is_some_and(|it| joined(it, *first)) || after_escape(&text[..from.start]);
            let rest = &text_chars[at..];
            let ends = self.0.iter().filter_map(|name| {
                let whole = starts(rest, name).then_some(name.len());
                let part = || cut.then(|| cut_name(rest, name, at == 0)).flatten();
                let end = whole.or_else(part)?;
                let next = rest.get(end).map(|it| it.0);
                let is_last = !next.is_some_and(|it| joined(rest[end - 1].0, it));
                // 한글은 앞뒤에 무엇이든 붙는다 (`새비밀가게용`). 붙는 말을 목록으로 정하면 빠진 말마다 이름이 샌다.
                let anywhere = name.iter().any(|it| !it.is_ascii());
                (anywhere || is_first && is_last).then_some(end)
            });
            let Some(end) = ends.max().map(|end| rest[end - 1].1.end) else {
                continue;
            };
            match spans.last_mut().filter(|last| last.end > from.start) {
                Some(last) => last.end = last.end.max(end),
                None => spans.push(from.start..end),
            }
        }
        spans
    }
}

/// 대소문자, `\` 와 `/`, JSON 안에서 겹쳐 적은 `\\` 를 같게 본다.
fn fold(text: &str) -> Folded {
    let mut folded: Folded = Vec::new();
    for (at, each) in text.char_indices() {
        let range = at..at + each.len_utf8();
        if !matches!(each, '/' | '\\') {
            folded.extend(each.to_lowercase().map(|it| (it, range.clone())));
        } else if let Some(('/', last)) = folded.last_mut() {
            last.end = range.end;
        } else {
            folded.push(('/', range));
        }
    }
    folded
}

fn plain(name: &str) -> String {
    let folded: String = fold(name.trim()).into_iter().map(|(it, _)| it).collect();
    folded.trim_end_matches('/').to_owned()
}

/// 한 폴더를 적는 법이다. Git Bash 는 `/c/`, WSL 은 `/mnt/c/` 로 적는다. `file:///` 는 앞에 남아도 된다.
fn folders(path: &str) -> Vec<String> {
    let path = plain(path);
    let path = path.trim_start_matches("/?/");
    let parts = match path.strip_prefix("/mnt/") {
        Some(rest) => rest.split_once('/'),
        None => path.split_once(":/"),
    };
    match parts {
        Some((drive, rest)) if drive.len() == 1 => ["", "/", "/mnt/"]
            .map(|before| {
                let colon = if before.is_empty() { ":" } else { "" };
                format!("{before}{drive}{colon}/{rest}")
            })
            .into(),
        _ => vec![path.to_owned()],
    }
}

fn starts(text: &[(char, Range<usize>)], name: &[char]) -> bool {
    text.len() >= name.len() && text.iter().zip(name).all(|((one, _), other)| one == other)
}

/// 영문과 숫자의 한 낱말이 이어진다. `-`, `_`, `/`, `.` 와 한글은 낱말의 끝이다.
fn joined(one: char, next: char) -> bool {
    one.is_ascii_alphanumeric() && next.is_ascii_alphanumeric()
}

/// JSON 안의 `\n` 은 두 글자이다. 그 뒤의 이름은 새 낱말이다.
fn after_escape(before: &str) -> bool {
    ["\\n", "\\r", "\\t"].iter().any(|it| before.ends_with(it))
}

/// 토막의 끝에 남은 이름의 앞부분이나, 처음에 남은 뒷부분의 길이이다.
fn cut_name(text: &[(char, Range<usize>)], name: &[char], is_first: bool) -> Option<usize> {
    // 두 글자로는 이름을 알 수 없다.
    let half = name.len().div_ceil(2).max(3);
    if (half..name.len()).contains(&text.len()) && starts(text, &name[..text.len()]) {
        return Some(text.len());
    }
    let mut tails = (1..=name.len().saturating_sub(half)).map(|at| &name[at..]);
    let tail = tails.find(|tail| is_first && starts(text, tail));
    tail.map(<[char]>::len)
}

#[cfg(test)]
mod tests;
