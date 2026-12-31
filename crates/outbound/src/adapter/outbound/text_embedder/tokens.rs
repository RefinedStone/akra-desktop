//! The tokenizer of the search model: a unigram model with the spelling rules of XLM-RoBERTa. It has only the rules that
//! the `tokenizer.json` of this one model uses. The general crate needs 25 more crates, 400 MB and half a second for the
//! same numbers (#4664).
use std::collections::HashMap;

use anyhow::{Context, Result, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use unicode_segmentation::UnicodeSegmentation;

const START: i32 = 0;
const END: i32 = 2;
const UNKNOWN: i32 = 3;
/// The model reads this many tokens, with the start and the end.
pub(super) const MOST: usize = 512;
/// An unknown letter is worse than every known piece by this much.
const UNKNOWN_PENALTY: f64 = 10.0;
/// The mark before each word.
const SPACE: char = '\u{2581}';

#[derive(Deserialize)]
struct File {
    normalizer: Normalizer,
    model: Unigram,
}
#[derive(Deserialize)]
struct Normalizer {
    normalizers: Vec<Rule>,
}
#[derive(Deserialize)]
struct Rule {
    precompiled_charsmap: Option<String>,
}
#[derive(Deserialize)]
struct Unigram {
    vocab: Vec<(Box<str>, f64)>,
}

pub(super) struct Tokenizer {
    spelling: Spelling,
    /// The number and the score of each piece.
    pieces: HashMap<Box<str>, (i32, f64)>,
    /// The most letters in one piece.
    longest: usize,
    unknown: f64,
}

/// The best way to cut the letters before one place.
#[derive(Clone, Copy)]
struct Cut {
    score: f64,
    from: usize,
    id: i32,
}

impl Tokenizer {
    pub(super) fn read(json: &[u8]) -> Result<Self> {
        let file: File = serde_json::from_slice(json)?;
        let mut rules = file.normalizer.normalizers.into_iter();
        let map = rules.find_map(|rule| rule.precompiled_charsmap);
        let vocab = file.model.vocab;
        ensure!(vocab.len() > UNKNOWN as usize, "no words in the tokenizer");
        let least = vocab.iter().map(|(_, score)| *score);
        Ok(Self {
            spelling: Spelling::read(&map.context("no spelling rules in the tokenizer")?)?,
            longest: vocab
                .iter()
                .map(|(it, _)| it.chars().count())
                .max()
                .unwrap_or(0),
            unknown: least.fold(f64::INFINITY, f64::min) - UNKNOWN_PENALTY,
            pieces: (vocab.into_iter().zip(0..))
                .map(|((piece, score), id)| (piece, (id, score)))
                .collect(),
        })
    }

    pub(super) fn tokens(&self, text: &str) -> Vec<i32> {
        let mut text = self.spelling.normal(text);
        if !text.is_empty() && !text.starts_with(SPACE) {
            text.insert(0, SPACE);
        }
        let mut tokens = vec![START];
        let starts = text.match_indices(SPACE).map(|(at, _)| at).skip(1);
        let mut from = 0;
        for to in starts.chain([text.len()]) {
            self.cut(&text[from..to], &mut tokens);
            from = to;
            if tokens.len() >= MOST {
                break;
            }
        }
        tokens.truncate(MOST - 1);
        tokens.push(END);
        tokens
    }

    /// Cuts one word into the pieces with the highest sum of scores.
    fn cut(&self, word: &str, tokens: &mut Vec<i32>) {
        let mut best: Vec<Option<Cut>> = vec![None; word.len() + 1];
        let better = |old: Option<Cut>, score: f64| old.is_none_or(|old| score > old.score);
        for (from, letter) in word.char_indices() {
            let before = best[from].map_or(0.0, |cut| cut.score);
            let mut alone = false;
            let ends = word[from..]
                .char_indices()
                .map(|(at, it)| from + at + it.len_utf8());
            for to in ends.take(self.longest) {
                let Some((id, score)) = self.pieces.get(&word[from..to]) else {
                    continue;
                };
                alone |= to == from + letter.len_utf8();
                let score = before + score;
                if better(best[to], score) {
                    best[to] = Some(Cut {
                        score,
                        from,
                        id: *id,
                    });
                }
            }
            let (to, score) = (from + letter.len_utf8(), before + self.unknown);
            if !alone && better(best[to], score) {
                best[to] = Some(Cut {
                    score,
                    from,
                    id: UNKNOWN,
                });
            }
        }
        let first = tokens.len();
        let mut to = word.len();
        while let Some(cut) = best[to].filter(|_| to > 0) {
            // Unknown letters next to each other are one unknown token.
            if cut.id != UNKNOWN || tokens[first..].last() != Some(&UNKNOWN) {
                tokens.push(cut.id);
            }
            to = cut.from;
        }
        tokens[first..].reverse();
    }
}

/// The spelling rules of SentencePiece: a trie in one array, and the new spellings after it with a zero byte after each.
struct Spelling {
    trie: Vec<u32>,
    spellings: String,
}

impl Spelling {
    fn read(map: &str) -> Result<Self> {
        let map = STANDARD.decode(map)?;
        let (size, rest) = map.split_first_chunk().context("empty spelling rules")?;
        let size = u32::from_le_bytes(*size) as usize;
        let (trie, spellings) = rest
            .split_at_checked(size)
            .context("short spelling rules")?;
        let trie = trie.as_chunks().0.iter().map(|it| u32::from_le_bytes(*it));
        Ok(Self {
            trie: trie.collect(),
            spellings: String::from_utf8(spellings.to_vec())?,
        })
    }

    /// The new spelling of the shortest known start of these letters.
    fn new_spelling(&self, letters: &str) -> Option<&str> {
        let offset = |unit: u32| ((unit >> 10) << ((unit & (1 << 9)) >> 6)) as usize;
        let mut node = offset(*self.trie.first()?);
        for byte in letters.bytes().take_while(|it| *it != 0) {
            node ^= usize::from(byte);
            let unit = *self.trie.get(node)?;
            if unit & (1 << 31 | 0xFF) != u32::from(byte) {
                return None;
            }
            node ^= offset(unit);
            if unit >> 8 & 1 == 1 {
                let start = *self.trie.get(node)? & !(1 << 31);
                return self.spellings.get(start as usize..)?.split('\0').next();
            }
        }
        None
    }

    /// Letters that people see as one are looked up together only if they are short, as in the original.
    fn normal(&self, text: &str) -> String {
        let mut result = String::with_capacity(text.len() + SPACE.len_utf8());
        let mut add = |part: &str| {
            for letter in part.chars() {
                match letter {
                    ' ' if result.ends_with(SPACE) => {}
                    ' ' => result.push(SPACE),
                    _ => result.push(letter),
                }
            }
        };
        for seen in text.graphemes(true) {
            if let Some(new) = self.new_spelling(seen).filter(|_| seen.len() < 6) {
                add(new);
                continue;
            }
            for part in seen.split_inclusive(|_| true) {
                add(self.new_spelling(part).unwrap_or(part));
            }
        }
        result
    }
}
