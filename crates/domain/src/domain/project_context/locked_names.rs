//! 잠긴 프로젝트의 이름과 폴더를 가린다 (#4692). 잠기지 않은 프로젝트의 말에도 그 글자가 적혀 있다. 말을 빼지 않고 글자만
//! 바꾼다: 빼면 열려 있는 프로젝트의 답까지 잃는다. 장부와 색인의 원문은 그대로이므로 잠금을 풀면 다시 보인다.
use super::rules::{MAX_PIECE_CHARS, PARTICLES, is_denied};
use super::{Piece, Project, ProjectPlace, ReadPiece, SourceKind};
use std::collections::BTreeSet;
use std::ops::Range;

pub const LOCKED_NAME: &str = "(잠긴 프로젝트)";

/// 한글 이름 바로 뒤에 붙는 말의 첫 글자이다. 조사는 `PARTICLES` 에 있다.
const ENDINGS: &[&str] = &[
    "입", "라", "인", "였", "예", "하고", "나", "께", "한테", "마다", "조차", "마저", "밖",
];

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

    /// 사람은 가린 글을 보고 고친다. 가린 자리의 수가 그대로면 앞의 이름을 차례로 되돌린다. 장부에서 이름을 잃지 않는다.
    pub fn restored(&self, before: &str, edited: &str) -> String {
        if edited == self.mask(before) {
            return before.to_owned();
        }
        let names = self.spans(before, false);
        let mut parts = edited.split(LOCKED_NAME);
        let mut text = parts.next().unwrap_or_default().to_owned();
        let parts: Vec<_> = parts.collect();
        if parts.len() != names.len() {
            return edited.to_owned();
        }
        for (name, part) in names.into_iter().zip(parts) {
            text += &before[name];
            text += part;
        }
        // 가린 글은 상한 안이어도 이름을 되돌리면 넘을 수 있다.
        if text.chars().count() > MAX_PIECE_CHARS {
            return edited.to_owned();
        }
        text
    }

    /// 봇은 가린 글을 인용한다. 원문에서 그 자리를 찾는다.
    pub fn quoted<'a>(&self, source: &'a str, quote: &str) -> Option<&'a str> {
        let spans = self.spans(source, false);
        let (first, rest) = match quote.split_once(LOCKED_NAME) {
            None => (quote, Vec::new()),
            Some((first, rest)) => (first, rest.split(LOCKED_NAME).collect()),
        };
        source.match_indices(first).find_map(|(start, _)| {
            let mut end = start + first.len();
            for part in &rest {
                end = spans.iter().find(|span| span.start == end)?.end;
                end += source[end..].starts_with(part).then_some(part.len())?;
            }
            Some(&source[start..end])
        })
    }

    fn masked(&self, text: &str, cut: bool) -> String {
        // 이미 가린 글을 다시 가려도 같다: `프로젝트` 도 이름일 수 있다.
        let mut masked = Vec::new();
        for text in text.split(LOCKED_NAME) {
            let (mut shown, mut end) = (String::new(), 0);
            for span in self.spans(text, cut) {
                shown += &text[end..span.start];
                shown += LOCKED_NAME;
                end = span.end;
            }
            masked.push(shown + &text[end..]);
        }
        masked.join(LOCKED_NAME)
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
            if before.is_some_and(|it| joined(it, *first)) && !after_escape(&text[..from.start]) {
                continue;
            }
            let rest = &text_chars[at..];
            let ends = self.0.iter().filter_map(|name| {
                let whole = starts(rest, name).then_some(name.len());
                let whole = whole.filter(|end| is_end(name, &rest[*end..]));
                whole.or_else(|| cut.then(|| cut_name(rest, name, at == 0)).flatten())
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

/// 한 낱말이 이어진다. `-`, `_`, `/`, `.` 는 낱말의 끝이고, 영문 이름에 바로 붙은 한글은 조사이다.
fn joined(one: char, next: char) -> bool {
    one.is_alphanumeric() && next.is_alphanumeric() && one.is_ascii() == next.is_ascii()
}

/// JSON 안의 `\n` 은 두 글자이다. 그 뒤의 이름은 새 낱말이다.
fn after_escape(before: &str) -> bool {
    ["\\n", "\\r", "\\t"].iter().any(|it| before.ends_with(it))
}

fn is_end(name: &[char], after: &[(char, Range<usize>)]) -> bool {
    let (Some(last), Some((next, _))) = (name.last(), after.first()) else {
        return true;
    };
    if !joined(*last, *next) {
        return true;
    }
    let word = after.iter().map(|(it, _)| *it);
    let word: String = word.take_while(|it| it.is_alphanumeric()).collect();
    let mut endings = PARTICLES.iter().chain(ENDINGS);
    !last.is_ascii() && endings.any(|it| word.starts_with(it))
}

/// 토막의 끝에 남은 이름의 앞부분이나, 처음에 남은 뒷부분의 길이이다.
fn cut_name(text: &[(char, Range<usize>)], name: &[char], is_first: bool) -> Option<usize> {
    // 두 글자로는 이름을 알 수 없다.
    let half = name.len().div_ceil(2).max(3);
    if (half..name.len()).contains(&text.len()) && starts(text, &name[..text.len()]) {
        return Some(text.len());
    }
    let mut tails = (1..=name.len().saturating_sub(half)).map(|at| &name[at..]);
    let tail = tails.find(|tail| starts(text, tail) && is_end(tail, &text[tail.len()..]));
    tail.filter(|_| is_first).map(<[char]>::len)
}

#[cfg(test)]
mod tests;
