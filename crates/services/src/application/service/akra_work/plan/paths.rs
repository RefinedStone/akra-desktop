//! Select from the adapter's already filtered paths before preparing the
//! request. The same shortlist validates the answer, including after a retry.
use crate::domain::akra_work::{DecidedBy, Work};
use std::collections::HashMap;

const MAX_LIST_BYTES: usize = 24 * 1024;
const MAX_TERMS: usize = 48;

/// Prefer named files and folders. On a tie show a sample from each folder
/// before filling the budget with siblings from the first directory in Git.
pub(super) fn shortlist(work: &Work, mut paths: Vec<String>) -> Vec<String> {
    if paths.iter().map(|p| cost(p)).sum::<usize>() <= MAX_LIST_BYTES {
        return paths;
    }
    let terms = terms(work);
    let mut counts = HashMap::new();
    let mut ranked: Vec<_> = paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            let name = name.to_lowercase();
            let folder_lower = folder.to_lowercase();
            let score: usize = terms
                .iter()
                .map(|word| {
                    if name.contains(word) {
                        3
                    } else {
                        usize::from(folder_lower.contains(word))
                    }
                })
                .sum();
            let count = counts.entry((folder, score)).or_insert(0);
            *count += 1;
            (std::cmp::Reverse(score), *count, index)
        })
        .collect();
    ranked.sort_unstable();
    let mut left = MAX_LIST_BYTES;
    let mut chosen = Vec::new();
    for (_, _, index) in ranked {
        if let Some(rest) = left.checked_sub(cost(&paths[index])) {
            left = rest;
            chosen.push(std::mem::take(&mut paths[index]));
        }
    }
    chosen
}

// In the grouped JSON a unique folder adds quotes, a colon, an array and
// separators. Charging the full path for every sibling is conservative.
fn cost(path: &str) -> usize {
    path.len() + path.bytes().filter(|b| matches!(b, b'"' | b'\\')).count() + 10
}

fn terms(work: &Work) -> Vec<String> {
    let open = work
        .decisions
        .iter()
        .filter(|d| d.answer.is_none() && d.by == DecidedBy::Research)
        .map(|d| d.research_ask.as_ref().unwrap_or(&d.ask));
    let mut words = Vec::new();
    for text in open.chain([&work.goal]).chain(work.check.iter()) {
        for word in text.split(|ch: char| !ch.is_alphanumeric()) {
            let word = word.to_lowercase();
            if (2..=40).contains(&word.chars().count()) && !words.contains(&word) {
                words.push(word);
            }
            if words.len() >= MAX_TERMS {
                return words;
            }
        }
    }
    words
}
