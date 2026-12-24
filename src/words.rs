use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_foundation::{NSRange, NSString, NSStringEnumerationOptions};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, cmp::Reverse, ops::Range, ptr::NonNull, rc::Rc};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub from: String,
    pub to: String,
}

pub fn parse(lines: &str) -> Result<Vec<Entry>, usize> {
    let entry = |line: &str| {
        let (from, to) = line.split_once('=')?;
        let (from, to) = (from.trim(), to.trim());
        (!from.is_empty() && !to.is_empty()).then(|| Entry {
            from: from.into(),
            to: to.into(),
        })
    };
    lines
        .lines()
        .zip(1..)
        .filter(|(line, _)| !line.trim().is_empty())
        .map(|(line, number)| entry(line).ok_or(number))
        .collect()
}

pub fn show(entries: &[Entry]) -> String {
    let lines: Vec<_> = entries
        .iter()
        .map(|e| format!("{} = {}", e.from, e.to))
        .collect();
    lines.join("\n")
}

pub fn fix_names(text: &str, dictionary: &[Entry]) -> String {
    let names: Vec<Entry> = dictionary
        .iter()
        .map(|e| Entry {
            from: e.to.clone(),
            to: e.to.clone(),
        })
        .collect();
    let written = matches(text, &names);
    let mut fixed = String::new();
    let mut done = 0;
    for (range, entry) in matches(text, dictionary) {
        let part_of_a_name = written.iter().any(|(name, _)| {
            name.len() > range.len() && name.start <= range.start && range.end <= name.end
        });
        let part_of_a_marker =
            markers(text).any(|marker| marker.start <= range.start && range.end <= marker.end);
        if part_of_a_name || part_of_a_marker {
            continue;
        }
        fixed.push_str(&text[done..range.start]);
        fixed.push_str(&entry.to);
        done = range.end;
    }
    fixed + &text[done..]
}

pub struct Hidden {
    pub text: String,
    saved: Vec<(String, String)>,
}

pub fn hide_snippets(text: &str, snippets: &[Entry]) -> Hidden {
    let found = matches(text, snippets);
    let alone = matches!(&found[..], [(range, _)]
        if text[..range.start].trim().is_empty()
            && text[range.end..].trim().chars().all(|c| ".!?。！？".contains(c)));
    let mut hidden = String::new();
    let mut saved = Vec::new();
    let mut done = 0;
    let mut number = 0;
    for (range, entry) in found {
        let marker = loop {
            number += 1;
            let marker = format!("[[{number}]]");
            if !text.contains(&marker) {
                break marker;
            }
        };
        hidden.push_str(&text[done..range.start]);
        hidden.push_str(&marker);
        saved.push((marker, entry.to.clone()));
        done = range.end;
    }
    hidden.push_str(&text[done..]);
    if alone {
        hidden = saved[0].0.clone();
    }
    Hidden {
        text: hidden,
        saved,
    }
}

impl Hidden {
    pub fn words_left(&self) -> usize {
        let left = self
            .saved
            .iter()
            .fold(self.text.clone(), |text, (marker, _)| {
                text.replace(marker, " ")
            });
        let left = NSString::from_str(&left);
        let count = Rc::new(Cell::new(0));
        let counter = count.clone();
        let add = RcBlock::new(
            move |_: *mut NSString, _: NSRange, _: NSRange, _: NonNull<Bool>| {
                counter.set(counter.get() + 1);
            },
        );
        left.enumerateSubstringsInRange_options_usingBlock(
            NSRange::new(0, left.length()),
            NSStringEnumerationOptions::ByWords | NSStringEnumerationOptions::SubstringNotRequired,
            &add,
        );
        count.get()
    }

    pub fn fill(&self, text: &str) -> Option<String> {
        let mut spoken: Vec<&str> = markers(&self.text)
            .map(|range| &self.text[range])
            .filter(|found| self.saved.iter().all(|(marker, _)| marker != found))
            .collect();
        let mut used = vec![false; self.saved.len()];
        let mut filled = String::new();
        let mut done = 0;
        for range in markers(text) {
            let found = &text[range.clone()];
            if let Some(i) = self.saved.iter().position(|(marker, _)| marker == found) {
                if std::mem::replace(&mut used[i], true) {
                    return None;
                }
                filled.push_str(&text[done..range.start]);
                filled.push_str(&self.saved[i].1);
                done = range.end;
            } else {
                spoken.swap_remove(spoken.iter().position(|s| *s == found)?);
            }
        }
        used.iter().all(|&u| u).then(|| filled + &text[done..])
    }
}

fn markers(text: &str) -> impl Iterator<Item = Range<usize>> {
    text.char_indices().filter_map(|(start, _)| {
        let inside = text[start..].strip_prefix("[[")?;
        let digits = inside.len()
            - inside
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        (digits > 0 && inside[digits..].starts_with("]]")).then(|| start..start + digits + 4)
    })
}

fn matches<'a>(text: &str, entries: &'a [Entry]) -> Vec<(Range<usize>, &'a Entry)> {
    let mut longest_first: Vec<_> = entries.iter().filter(|e| !e.from.is_empty()).collect();
    longest_first.sort_by_key(|e| Reverse(e.from.chars().count()));
    let mut found: Vec<(Range<usize>, &Entry)> = Vec::new();
    for entry in longest_first {
        for (start, _) in text.char_indices() {
            let Some(length) = prefix_length(&text[start..], &entry.from) else {
                continue;
            };
            let end = start + length;
            let taken = found.iter().any(|(r, _)| start < r.end && r.start < end);
            let inside_word = joins(text[..start].chars().next_back(), entry.from.chars().next())
                || joins(entry.from.chars().next_back(), text[end..].chars().next());
            if !taken && !inside_word {
                found.push((start..end, entry));
            }
        }
    }
    found.sort_by_key(|(range, _)| range.start);
    found
}

fn prefix_length(text: &str, phrase: &str) -> Option<usize> {
    let mut wanted = phrase.chars().flat_map(char::to_lowercase).peekable();
    for (at, c) in text.char_indices() {
        if wanted.peek().is_none() {
            return Some(at);
        }
        if !c.to_lowercase().all(|low| wanted.next() == Some(low)) {
            return None;
        }
    }
    wanted.peek().is_none().then_some(text.len())
}

fn joins(left: Option<char>, right: Option<char>) -> bool {
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    letter(left) && letter(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(from: &str, to: &str) -> Entry {
        Entry {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn a_line_is_split_at_the_first_equals_sign() {
        let entries = parse("\n booking = https://x.test/?a=1 \n\n").unwrap();
        assert_eq!(entries, [entry("booking", "https://x.test/?a=1")]);
        assert_eq!(parse(&show(&entries)), Ok(entries));
    }

    #[test]
    fn a_line_that_cannot_be_used_is_named_and_not_dropped() {
        for bad in ["no sign", "= no phrase", "no text = "] {
            assert_eq!(parse(&format!("a = b\n\n{bad}\nc = d")), Err(3), "{bad}");
        }
    }

    #[test]
    fn names_are_fixed_whatever_the_case() {
        let dictionary = [entry("claude code", "Claude Code")];
        assert_eq!(
            fix_names("I use CLAUDE code, claude code.", &dictionary),
            "I use Claude Code, Claude Code."
        );
    }

    #[test]
    fn only_whole_english_words_change_but_chinese_needs_no_spaces() {
        let dictionary = [
            entry("art", "ART"),
            entry("n eight n", "n8n"),
            entry("克劳德", "Claude"),
        ];
        assert_eq!(
            fix_names("start art2 an eight nap, art", &dictionary),
            "start art2 an eight nap, ART"
        );
        assert_eq!(
            fix_names("我用克劳德写art代码", &dictionary),
            "我用Claude写ART代码"
        );
    }

    #[test]
    fn the_longer_phrase_wins_and_replacements_are_not_replaced_again() {
        let dictionary = [
            entry("code", "Code"),
            entry("claude code", "Claude Code"),
            entry("Claude", "wrong"),
        ];
        assert_eq!(fix_names("claude code", &dictionary), "Claude Code");
    }

    #[test]
    fn fixing_names_twice_changes_nothing_more() {
        let dictionary = [entry("claude", "Claude Code"), entry("code", "Code")];
        let once = fix_names("ask claude, then code", &dictionary);
        assert_eq!(once, "ask Claude Code, then Code");
        assert_eq!(fix_names(&once, &dictionary), once);
    }

    #[test]
    fn words_are_counted_without_snippets_and_in_chinese_too() {
        let snippets = [entry("my link", "https://x.test")];
        for (said, count) in [
            ("My link.", 0),
            ("Um, my link please!", 2),
            ("Don't stop now", 3),
        ] {
            assert_eq!(hide_snippets(said, &snippets).words_left(), count, "{said}");
        }
        assert!(hide_snippets("今天天气很好", &[]).words_left() >= 3);
    }

    #[test]
    fn letters_that_change_length_in_lower_case_do_not_break_matching() {
        let dictionary = [
            entry("istanbul", "Istanbul"),
            entry("İzmir", "Izmir"),
            entry("i", "I"),
        ];
        assert_eq!(
            fix_names("İ İİ İzmir ẞ istanbul", &dictionary),
            "İ İİ Izmir ẞ Istanbul"
        );
    }

    #[test]
    fn snippet_texts_never_appear_in_the_hidden_text_and_come_back_after() {
        let snippets = [
            entry("my booking link", "https://cal.test/me"),
            entry("sign off", "Best, [[2]] Sam"),
        ];
        let hidden = hide_snippets("Here is My Booking Link and sign off", &snippets);
        for secret in ["cal.test", "Sam", "booking", "sign off"] {
            assert!(!hidden.text.to_lowercase().contains(&secret.to_lowercase()));
        }
        assert_eq!(
            hidden.fill(&hidden.text).as_deref(),
            Some("Here is https://cal.test/me and Best, [[2]] Sam")
        );
    }

    #[test]
    fn a_snippet_said_alone_loses_its_punctuation() {
        let snippets = [entry("my booking link", "https://cal.test/me")];
        let hidden = hide_snippets("My booking link.", &snippets);
        assert_eq!(
            hidden.fill(&hidden.text).as_deref(),
            Some("https://cal.test/me")
        );
        let snippets = [entry("我的链接", "https://cal.test/me")];
        assert_eq!(hide_snippets("我的链接。", &snippets).text, "[[1]]");
    }

    #[test]
    fn a_lost_repeated_or_invented_marker_gives_nothing() {
        let snippets = [entry("link", "https://x.test"), entry("name", "Sam")];
        let hidden = hide_snippets("link and name", &snippets);
        assert_eq!(hidden.text, "[[1]] and [[2]]");
        assert_eq!(hidden.fill("[[1]] and"), None);
        assert_eq!(hidden.fill("[[1]] [[1]] and [[2]]"), None);
        assert_eq!(hidden.fill("[[1]] and [[2]] [[3]]"), None);
        assert_eq!(
            hidden.fill("[[2]], [[1]]").as_deref(),
            Some("Sam, https://x.test")
        );
    }

    #[test]
    fn a_marker_the_speaker_said_is_left_as_it_is() {
        let snippets = [entry("link", "https://x.test")];
        let hidden = hide_snippets("type [[1]] then link", &snippets);
        assert_eq!(
            hidden.fill(&hidden.text).as_deref(),
            Some("type [[1]] then https://x.test")
        );
    }
}
