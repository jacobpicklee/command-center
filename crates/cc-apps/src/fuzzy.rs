//! Fuzzy matching of app names: initials, whole words and scattered letters, each with a score.
//! No accent folding.

/// Anything weaker is not a match.
const PRECISION: i32 = 50;
const INLINE: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    /// Indices of the matched characters in `text`, counted in `char`s, ascending.
    pub hits: Vec<usize>,
}

/// Matches initials (`vsc`) and scattered or partial words, ignoring case.
pub fn fuzzy(query: &str, text: &str) -> Option<Match> {
    raw(query, text).filter(|m| m.score >= PRECISION)
}

/// The match before the precision cut.
fn raw(query: &str, text: &str) -> Option<Match> {
    let query = query.trim();
    // Most names fail this, and they fail it without allocating.
    if query.is_empty() || !is_subsequence(query, text) {
        return None;
    }
    let (mut query_buf, mut text_buf) = (['\0'; INLINE], ['\0'; INLINE]);
    let (mut query_heap, mut text_heap) = (Vec::new(), Vec::new());
    let q = chars_in(query.chars().map(lower), query.len(), &mut query_buf, &mut query_heap);
    let t = chars_in(text.chars(), text.len(), &mut text_buf, &mut text_heap);

    let mut words = q.split(|c| c.is_whitespace()).filter(|w| !w.is_empty());
    let mut word = words.next()?;
    let mut word_no = 0;
    let mut word_char = 0;

    let mut initials: Vec<usize> = Vec::with_capacity(q.len());
    let mut initial_count = 0;

    let mut hits: Vec<usize> = Vec::with_capacity(q.len());
    let mut first_match = None;
    let mut first_in_word = 0;
    let mut last_match_end = 0;
    let mut all_matched = false;
    let mut in_run = false;
    let mut all_contained = true;
    // Spaces up to here count against a match of the first word.
    let mut space_end = 0;

    for i in 0..t.len() {
        if initials.len() == q.len() {
            initial_count += counts_as_initial(t, i) as usize;
            continue;
        }
        let c = lower(t[i]);
        if word_no == 0 {
            space_end = i + 1;
        }
        if is_initial(t, i) && c == q[initials.len()] {
            initials.push(i);
        }
        initial_count += counts_as_initial(t, i) as usize;

        if all_matched || c != word[word_char] {
            in_run = false;
            continue;
        }
        first_match.get_or_insert(i);
        if word_char == 0 {
            in_run = true;
            first_in_word = i;
        } else if !in_run {
            // The letters just before may spell the start of the word better than the scattered ones did.
            let start = i - word_char;
            if t[start..i].iter().zip(word).all(|(&a, &b)| lower(a) == b) {
                in_run = true;
                if word_no == 0 {
                    first_match = Some(start);
                }
                hits.retain(|&x| x < first_in_word);
                hits.extend(start..i);
            }
        }
        last_match_end = i + 1;
        hits.push(i);
        word_char += 1;
        if word_char == word.len() {
            all_contained &= in_run;
            word_no += 1;
            match words.next() {
                Some(next) => (word, word_char) = (next, 0),
                None => all_matched = true,
            }
        }
    }

    if initials.len() == q.len() {
        let score = (groups(&initials, t) * 100 / initial_count.max(1)) as i32;
        if score >= PRECISION {
            return Some(Match { score, hits: initials });
        }
    }
    if !all_matched {
        return None;
    }
    let first = first_match?;
    let spaces = &t[..space_end];
    let nearest_space = spaces[..first.min(spaces.len())].iter().rposition(|&c| c == ' ').map_or(-1, |i| i as i32);
    let space_count = spaces.iter().filter(|&&c| c == ' ').count() as i32;

    let first_index = first as i32 - nearest_space - 1;
    let match_len = (last_match_end - first) as i32;
    let query_len = q.len() as i32;
    let mut score = 100 * (query_len + 1) / ((1 + first_index) + (match_len + 1));
    if first_index == 0 && all_contained {
        score -= space_count;
    }
    score += match t.len() as i32 - query_len {
        ..5 => 20,
        5..10 => 10,
        _ => 0,
    };
    if all_contained {
        let count = q.iter().filter(|c| !c.is_whitespace()).count() as i32;
        score += if count <= 4 { count * 10 } else { 40 + (count - 4) * 5 };
    }
    hits.sort_unstable();
    hits.dedup();
    Some(Match { score, hits })
}

/// Lower case, one `char` for one `char` so indices stay true.
fn lower(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
}

/// Every non-space query character appears in `text`, in order. Both ways of matching need that.
fn is_subsequence(query: &str, text: &str) -> bool {
    let mut rest = text.chars().map(lower);
    query.chars().filter(|c| !c.is_whitespace()).all(|q| {
        let q = lower(q);
        rest.any(|c| c == q)
    })
}

/// Collects into `stack` when the string is short enough, which every app name is.
fn chars_in<'a>(
    chars: impl Iterator<Item = char>,
    bytes: usize,
    stack: &'a mut [char; INLINE],
    heap: &'a mut Vec<char>,
) -> &'a [char] {
    if bytes > INLINE {
        heap.extend(chars);
        return heap;
    }
    let mut len = 0;
    for (slot, c) in stack.iter_mut().zip(chars) {
        *slot = c;
        len += 1;
    }
    &stack[..len]
}

/// An upper case letter, or the first character of the text or of a word.
fn is_capital(t: &[char], i: usize) -> bool {
    i == 0 || t[i].is_uppercase() || t[i - 1].is_whitespace()
}

fn is_initial(t: &[char], i: usize) -> bool {
    is_capital(t, i) || t[i].is_ascii_digit()
}

/// A run of digits such as `2019` is one initial, not four.
fn counts_as_initial(t: &[char], i: usize) -> bool {
    is_capital(t, i) || (t[i].is_ascii_digit() && !t[i - 1].is_ascii_digit())
}

/// How many distinct initials the ascending `hits` cover.
fn groups(hits: &[usize], t: &[char]) -> usize {
    let mut groups = 0;
    let mut covered_to = 0;
    for &i in hits {
        if i < covered_to {
            continue;
        }
        groups += 1;
        let digits = t[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        covered_to = i + digits.max(1);
    }
    groups
}

#[cfg(test)]
#[path = "fuzzy_tests.rs"]
mod tests;
