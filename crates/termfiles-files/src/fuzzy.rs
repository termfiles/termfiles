//! Fuzzy matching of a typed query against a name, the way a file pane's
//! filter matches.
//!
//! A name matches when it holds the query's characters in order, anywhere
//! (`rdm` matches `README.md`). Of the ways it can, the best is scored:
//! characters that run on from each other, and ones that start the name or
//! a word in it (after `.`, `_`, `-`, a space, or a lowercase-to-uppercase
//! step), count for more; characters skipped between count against. Case
//! is ignored unless the query has an uppercase letter in it.

/// A name matched: how well, and which of its characters matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Higher is better; comparable only between names matched against the
    /// same query.
    pub score: i32,
    /// Byte offsets into the name of the characters that matched, one per
    /// character of the query, in order.
    pub positions: Vec<usize>,
}

const MATCHED: i32 = 16;
const RUN: i32 = 12;
const WORD_START: i32 = 10;
const NAME_START: i32 = 6;
const SKIPPED: i32 = 1;

/// How `name` matches `query`, or `None` when it does not hold the query's
/// characters in order. An empty query matches every name, with nothing
/// marked.
pub fn fuzzy_match(query: &str, name: &str) -> Option<Match> {
    let exact_case = query.chars().any(char::is_uppercase);
    let fold = |c: char| {
        if exact_case {
            c
        } else {
            c.to_lowercase().next().unwrap_or(c)
        }
    };
    let query: Vec<char> = query.chars().map(fold).collect();
    if query.is_empty() {
        return Some(Match {
            score: 0,
            positions: Vec::new(),
        });
    }
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    let folded: Vec<char> = chars.iter().map(|&(_, c)| fold(c)).collect();
    let (m, n) = (query.len(), chars.len());
    if m > n {
        return None;
    }
    let start_bonus: Vec<i32> = (0..n)
        .map(|j| {
            let c = chars[j].1;
            match j.checked_sub(1).map(|k| chars[k].1) {
                None => WORD_START + NAME_START,
                Some('.' | '_' | '-' | ' ') => WORD_START,
                Some(prev) if prev.is_lowercase() && c.is_uppercase() => WORD_START,
                Some(_) => 0,
            }
        })
        .collect();

    // best[i][j]: the best score with query[..=i] matched and query[i] at
    // name[j]; from[i][j] where query[i - 1] was then.
    const NONE: i32 = i32::MIN / 2;
    let mut best = vec![vec![NONE; n]; m];
    let mut from = vec![vec![usize::MAX; n]; m];
    for j in 0..n {
        if folded[j] == query[0] {
            best[0][j] = MATCHED + start_bonus[j];
        }
    }
    for i in 1..m {
        // The best place for query[i - 1] before j, with what skipping to
        // j costs counted in: `score + SKIPPED * k`, less `SKIPPED * j` at j.
        let mut ahead: Option<(i32, usize)> = None;
        for j in i..n {
            // Leave query[i - 1] at j - 2 or earlier to the running best:
            // one at j - 1 runs on, and is counted apart.
            if j >= 2 {
                let k = j - 2;
                if best[i - 1][k] > NONE {
                    let value = best[i - 1][k] + SKIPPED * k as i32;
                    if ahead.is_none_or(|(v, _)| value > v) {
                        ahead = Some((value, k));
                    }
                }
            }
            if folded[j] != query[i] {
                continue;
            }
            let run = (best[i - 1][j - 1] > NONE).then(|| (best[i - 1][j - 1] + RUN, j - 1));
            // Skipping the characters between costs SKIPPED each.
            let skip = ahead.map(|(v, k)| (v - SKIPPED * (j as i32 - 1), k));
            let Some((score, k)) = [run, skip].into_iter().flatten().max_by_key(|&(s, _)| s) else {
                continue;
            };
            best[i][j] = score + MATCHED + start_bonus[j];
            from[i][j] = k;
        }
    }

    let (end, &score) = best[m - 1]
        .iter()
        .enumerate()
        .filter(|&(_, &s)| s > NONE)
        .max_by_key(|&(j, &s)| (s, std::cmp::Reverse(j)))?;
    let mut positions = vec![0; m];
    let mut j = end;
    for i in (0..m).rev() {
        positions[i] = chars[j].0;
        j = from[i][j];
    }
    Some(Match { score, positions })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(query: &str, name: &str) -> i32 {
        fuzzy_match(query, name).expect("a match").score
    }

    #[test]
    fn the_characters_are_needed_in_order() {
        assert!(fuzzy_match("rdm", "README.md").is_some());
        assert!(fuzzy_match("mdr", "README.md").is_none());
        assert!(fuzzy_match("xyz", "README.md").is_none());
        assert!(fuzzy_match("toolong", "tool").is_none());
    }

    #[test]
    fn case_is_ignored_unless_the_query_has_an_uppercase_letter() {
        assert!(fuzzy_match("readme", "README.md").is_some());
        assert!(fuzzy_match("README", "readme.md").is_none());
        assert!(fuzzy_match("Cargo", "Cargo.toml").is_some());
    }

    #[test]
    fn an_empty_query_matches_everything() {
        assert!(fuzzy_match("", "anything").unwrap().positions.is_empty());
    }

    #[test]
    fn the_positions_are_byte_offsets_of_the_best_match() {
        // `src` as a run at the start, not s…r…c spread over the name.
        assert_eq!(
            fuzzy_match("src", "src-records").unwrap().positions,
            [0, 1, 2]
        );
        // After a word boundary rather than in the middle of a word.
        assert_eq!(fuzzy_match("t", "lists.txt").unwrap().positions, [6]);
        // Multibyte names count in bytes.
        assert_eq!(
            fuzzy_match("メモ", "日本語メモ.txt").unwrap().positions,
            [9, 12]
        );
    }

    #[test]
    fn a_run_beats_characters_spread_out() {
        assert!(score("car", "Cargo.toml") > score("car", "crates-archive"));
    }

    #[test]
    fn a_word_start_beats_the_middle_of_a_word() {
        assert!(score("lock", "Cargo.lock") > score("lock", "unlocked"));
        assert!(score("fp", "FilesPane.rs") > score("fp", "flip.rs"));
    }

    #[test]
    fn fewer_characters_skipped_is_better() {
        assert!(score("ab", "a-b") > score("ab", "a---b"));
    }
}
