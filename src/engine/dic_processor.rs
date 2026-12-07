use std::cmp::Reverse;
use std::sync::atomic::AtomicBool;

use rayon::prelude::*;
use regex::RegexBuilder;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::domain::{DictionaryKind, ProcessOutput, ReplacementEvent};
use crate::engine::common::{
    is_lower_cyrillic, is_upper_cyrillic_vowel, push_warning, strip_bom, trim_rule_line,
};
use crate::engine::rex_processor::CompiledRexRule;
use crate::ports::{TextProcessor, is_cancelled};

const LARGE_DIC_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
struct ExactPhraseRule {
    lhs: String,
    lhs_lower: String,
    rhs: String,
    case_sensitive: bool,
    word_boundaries_start: bool,
    word_boundaries_end: bool,
    required_words: Vec<String>,
}

#[derive(Debug, Clone)]
struct AnchoredWildcardRule {
    required_words: Vec<String>,
    compiled: CompiledRexRule,
}

#[derive(Debug, Clone)]
struct SubstringWildcardRule {
    required_sub: String,
    compiled: CompiledRexRule,
}

struct PendingWildcardRule {
    lhs: String,
    rhs: String,
    case_sensitive: bool,
}

pub struct DicProcessor {
    name: String,
    kind: DictionaryKind,
    rule_count: usize,
    is_stress_converter: bool,
    exact_cs: FxHashMap<String, String>,
    exact_ci: FxHashMap<String, String>,
    prefix_cs: FxHashMap<String, String>,
    prefix_ci: FxHashMap<String, String>,
    min_prefix_chars: usize,
    max_prefix_chars: usize,
    phrase_index: FxHashMap<String, Vec<ExactPhraseRule>>,
    unanchored_phrases: Vec<ExactPhraseRule>,
    wildcard_index: FxHashMap<String, Vec<AnchoredWildcardRule>>,
    unanchored_wildcards: Vec<SubstringWildcardRule>,
    compile_warnings: Vec<String>,
}

impl DicProcessor {
    pub fn compile(name: String, content: &str, _encoding: &'static str) -> Self {
        let is_stress_converter = name.contains("69_TTS_Offline+УДАРЕНИЯ");
        if is_stress_converter {
            let rule_count = content
                .lines()
                .filter(|l| {
                    let t = l.trim().trim_start_matches('\u{feff}');
                    !t.is_empty() && !t.starts_with('#') && t.contains('=')
                })
                .count();
            return Self {
                name,
                kind: DictionaryKind::DicStressConverter,
                rule_count,
                is_stress_converter: true,
                exact_cs: FxHashMap::default(),
                exact_ci: FxHashMap::default(),
                prefix_cs: FxHashMap::default(),
                prefix_ci: FxHashMap::default(),
                min_prefix_chars: usize::MAX,
                max_prefix_chars: 0,
                phrase_index: FxHashMap::default(),
                unanchored_phrases: Vec::new(),
                wildcard_index: FxHashMap::default(),
                unanchored_wildcards: Vec::new(),
                compile_warnings: Vec::new(),
            };
        }

        if content.len() >= LARGE_DIC_BYTES {
            return Self::compile_chunked(name, content);
        }

        Self::compile_sequential(name, content)
    }

    fn compile_sequential(name: String, content: &str) -> Self {
        let mut exact_cs = FxHashMap::default();
        let mut exact_ci = FxHashMap::default();
        let mut prefix_cs = FxHashMap::default();
        let mut prefix_ci = FxHashMap::default();
        let mut min_prefix_chars = usize::MAX;
        let mut max_prefix_chars = 0usize;
        let mut phrase_index: FxHashMap<String, Vec<ExactPhraseRule>> = FxHashMap::default();
        let mut unanchored_phrases = Vec::new();
        let mut wildcard_index: FxHashMap<String, Vec<AnchoredWildcardRule>> = FxHashMap::default();
        let mut unanchored_wildcards = Vec::new();
        let mut wildcard_pending = Vec::new();
        let mut rule_count = 0usize;
        let mut compile_warnings = Vec::new();

        for raw_line in content.lines() {
            let trimmed = trim_rule_line(raw_line);
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with('#') && !trimmed.starts_with("##") {
                continue;
            }

            let Some((raw_lhs, raw_rhs)) = split_dic_rule(strip_bom(raw_line)) else {
                continue;
            };

            let (lhs, case_sensitive) = if let Some(rest) = raw_lhs.strip_prefix("$$") {
                (format!("${rest}"), false)
            } else if let Some(rest) = raw_lhs.strip_prefix("##") {
                (format!("#{rest}"), false)
            } else if let Some(rest) = raw_lhs.strip_prefix('$') {
                (rest.to_string(), true)
            } else {
                (raw_lhs.to_string(), false)
            };

            let lhs = lhs.trim();
            if lhs.is_empty() {
                continue;
            }

            let mut rhs =
                if !raw_lhs.ends_with(' ') && raw_rhs.ends_with(' ') && raw_rhs.trim().len() > 1 {
                    raw_rhs.trim_end().to_string()
                } else {
                    raw_rhs.to_string()
                };

            // Normalize case-insensitive rule where author capitalized first letter on both sides (e.g. `Ещё=Ещ+о`)
            if !case_sensitive {
                normalize_ci_rhs_initial_case(lhs, &mut rhs);
            }

            rule_count += 1;

            if !lhs.contains('*') {
                if is_single_word_token(lhs) {
                    if case_sensitive {
                        exact_cs.insert(lhs.to_string(), rhs);
                    } else {
                        exact_ci.insert(lhs.to_lowercase(), rhs);
                    }
                } else {
                    let words: Vec<String> = extract_alpha_words(lhs);
                    let first_char_word =
                        lhs.chars().next().is_some_and(is_word_boundary_char);
                    let last_char_word =
                        lhs.chars().last().is_some_and(is_word_boundary_char);
                    let rule = ExactPhraseRule {
                        lhs: lhs.to_string(),
                        lhs_lower: lhs.to_lowercase(),
                        rhs,
                        case_sensitive,
                        word_boundaries_start: first_char_word,
                        word_boundaries_end: last_char_word,
                        required_words: words.clone(),
                    };
                    if let Some(first_word) = words.first() {
                        phrase_index
                            .entry(first_word.clone())
                            .or_default()
                            .push(rule);
                    } else {
                        unanchored_phrases.push(rule);
                    }
                }
            } else {
                if let Some(stem) = lhs.strip_suffix('*')
                    && !stem.is_empty()
                    && !stem.contains('*')
                    && is_single_word_token(stem)
                    && !rhs.contains(' ')
                {
                    let char_len = stem.chars().count();
                    if char_len >= 2 {
                        min_prefix_chars = min_prefix_chars.min(char_len);
                        max_prefix_chars = max_prefix_chars.max(char_len);
                        if case_sensitive {
                            prefix_cs.insert(stem.to_string(), rhs);
                        } else {
                            prefix_ci.insert(stem.to_lowercase(), rhs);
                        }
                        continue;
                    }
                }

                wildcard_pending.push(PendingWildcardRule {
                    lhs: lhs.to_string(),
                    rhs,
                    case_sensitive,
                });
            }
        }

        let compiled_wildcards: Vec<_> = wildcard_pending
            .into_par_iter()
            .map(|pending| {
                let mut warnings = Vec::new();
                let compiled = compile_dic_wildcard_rule(
                    &pending.lhs,
                    &pending.rhs,
                    pending.case_sensitive,
                    &mut warnings,
                );
                (compiled, warnings)
            })
            .collect();

        for (compiled, warnings) in compiled_wildcards {
            for warning in warnings {
                push_warning(&mut compile_warnings, warning);
            }
            if let Some((compiled, required_words, sub_filter)) = compiled {
                if let Some(anchor) = required_words.iter().max_by_key(|w| w.len()).cloned() {
                    wildcard_index
                        .entry(anchor)
                        .or_default()
                        .push(AnchoredWildcardRule {
                            required_words,
                            compiled,
                        });
                } else {
                    unanchored_wildcards.push(SubstringWildcardRule {
                        required_sub: sub_filter,
                        compiled,
                    });
                }
            }
        }

        let mut compiled = Self {
            name,
            kind: DictionaryKind::DicStandard,
            rule_count,
            is_stress_converter: false,
            exact_cs,
            exact_ci,
            prefix_cs,
            prefix_ci,
            min_prefix_chars,
            max_prefix_chars,
            phrase_index,
            unanchored_phrases,
            wildcard_index,
            unanchored_wildcards,
            compile_warnings,
        };
        compiled.sort_phrases();
        compiled
    }

    fn sort_phrases(&mut self) {
        for list in self.phrase_index.values_mut() {
            list.sort_by_key(|rule| Reverse(rule.lhs.len()));
        }
        self.unanchored_phrases
            .sort_by_key(|rule| Reverse(rule.lhs.len()));
    }

    fn compile_chunked(name: String, content: &str) -> Self {
        let chunks = line_chunks(content, rayon::current_num_threads().max(1) * 2);
        let mut parts: Vec<Self> = chunks
            .par_iter()
            .map(|chunk| Self::compile_sequential("chunk".to_string(), chunk))
            .collect();
        if parts.is_empty() {
            return Self::compile_sequential(name, content);
        }
        let mut merged = parts.remove(0);
        merged.name = name;
        for part in parts {
            merged.merge_parallel_chunk(part);
        }
        merged
    }

    fn merge_parallel_chunk(&mut self, part: Self) {
        self.exact_cs.reserve(part.exact_cs.len());
        self.exact_cs.extend(part.exact_cs);
        self.exact_ci.reserve(part.exact_ci.len());
        self.exact_ci.extend(part.exact_ci);
        self.prefix_cs.extend(part.prefix_cs);
        self.prefix_ci.extend(part.prefix_ci);
        self.min_prefix_chars = self.min_prefix_chars.min(part.min_prefix_chars);
        self.max_prefix_chars = self.max_prefix_chars.max(part.max_prefix_chars);
        for (key, mut rules) in part.phrase_index {
            self.phrase_index.entry(key).or_default().append(&mut rules);
        }
        self.unanchored_phrases.extend(part.unanchored_phrases);
        for (key, mut rules) in part.wildcard_index {
            self.wildcard_index
                .entry(key)
                .or_default()
                .append(&mut rules);
        }
        self.unanchored_wildcards.extend(part.unanchored_wildcards);
        self.sort_phrases();
        self.rule_count += part.rule_count;
        for warning in part.compile_warnings {
            push_warning(&mut self.compile_warnings, warning);
        }
    }

    pub fn compile_warnings(&self) -> &[String] {
        &self.compile_warnings
    }

    fn process_stress_converter(&self, text: &str, capture_diff: bool) -> ProcessOutput {
        let mut out = String::with_capacity(text.len() + 256);
        let mut replacements_count = 0usize;
        let mut events = Vec::new();

        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if i + 1 < chars.len() && is_lower_cyrillic(c) && is_upper_cyrillic_vowel(chars[i + 1])
            {
                let lower_v = chars[i + 1].to_lowercase().next().unwrap_or(chars[i + 1]);
                out.push(c);
                out.push('+');
                out.push(lower_v);
                replacements_count += 1;

                if capture_diff && events.len() < 150 {
                    let w_start = (0..=i)
                        .rev()
                        .take_while(|&idx| chars[idx].is_alphabetic() || chars[idx] == '+')
                        .last()
                        .unwrap_or(i);
                    let w_end = (i + 2..chars.len())
                        .take_while(|&idx| chars[idx].is_alphabetic() || chars[idx] == '+')
                        .last()
                        .map(|idx| idx + 1)
                        .unwrap_or(i + 2);
                    let before_w: String = chars[w_start..w_end].iter().collect();
                    let after_w = format!(
                        "{}{}+{}{}",
                        chars[w_start..i].iter().collect::<String>(),
                        c,
                        lower_v,
                        chars[i + 2..w_end].iter().collect::<String>()
                    );
                    events.push(ReplacementEvent {
                        dictionary_name: self.name.clone(),
                        rule_summary: format!("$*{}{}*={}+{}", c, chars[i + 1], c, lower_v),
                        before_snippet: before_w,
                        after_snippet: after_w,
                    });
                }

                i += 2;
            } else {
                out.push(c);
                i += 1;
            }
        }

        ProcessOutput {
            text: out,
            replacements_count,
            events,
        }
    }

    fn process_paragraph(
        &self,
        paragraph: &str,
        mut events: Option<&mut Vec<ReplacementEvent>>,
    ) -> (String, usize) {
        let mut current = paragraph.to_string();
        let mut count = 0usize;

        for rule in &self.unanchored_phrases {
            let matched = if rule.case_sensitive {
                current.contains(&rule.lhs)
            } else {
                current.to_lowercase().contains(&rule.lhs_lower)
            };
            if matched && let Some(replaced) = apply_exact_phrase(&current, rule) {
                count += 1;
                if let Some(ev) = events.as_deref_mut()
                    && ev.len() < 200
                {
                    ev.push(ReplacementEvent {
                        dictionary_name: self.name.clone(),
                        rule_summary: format!("{}={}", rule.lhs, rule.rhs),
                        before_snippet: rule.lhs.clone(),
                        after_snippet: rule.rhs.clone(),
                    });
                }
                current = replaced;
            }
        }

        if !self.phrase_index.is_empty() || !self.wildcard_index.is_empty() {
            let mut word_set = FxHashSet::default();
            let mut word_list = Vec::new();
            for w in current.split(|c: char| !c.is_alphabetic() && c != '+') {
                if !w.is_empty() {
                    let clean_w = if w.contains('+') {
                        w.replace('+', "").to_lowercase()
                    } else {
                        w.to_lowercase()
                    };
                    if word_set.insert(clean_w.clone()) {
                        word_list.push(clean_w);
                    }
                }
            }

            if !self.phrase_index.is_empty() {
                let mut current_lower = String::new();
                for w in &word_list {
                    if let Some(rules) = self.phrase_index.get(w) {
                        for rule in rules {
                            if rule.required_words.iter().all(|rw| word_set.contains(rw)) {
                                if current_lower.is_empty() {
                                    current_lower = current.to_lowercase();
                                }
                                if current_lower.contains(&rule.lhs_lower)
                                    && let Some(replaced) = apply_exact_phrase(&current, rule)
                                {
                                    count += 1;
                                    if let Some(ev) = events.as_deref_mut()
                                        && ev.len() < 200
                                    {
                                        ev.push(ReplacementEvent {
                                            dictionary_name: self.name.clone(),
                                            rule_summary: format!("{}={}", rule.lhs, rule.rhs),
                                            before_snippet: rule.lhs.clone(),
                                            after_snippet: rule.rhs.clone(),
                                        });
                                    }
                                    current = replaced;
                                    current_lower = current.to_lowercase();
                                }
                            }
                        }
                    }
                }
            }

            if !self.wildcard_index.is_empty() {
                for w in &word_list {
                    if let Some(w_rules) = self.wildcard_index.get(w) {
                        for ar in w_rules {
                            if ar.required_words.iter().all(|rw| word_set.contains(rw))
                                && ar.compiled.regex.is_match(&current)
                            {
                                let next = ar
                                    .compiled
                                    .regex
                                    .replace_all(&current, ar.compiled.replacement.as_str());
                                if next != current {
                                    count += 1;
                                    if let Some(ev) = events.as_deref_mut()
                                        && ev.len() < 200
                                    {
                                        ev.push(ReplacementEvent {
                                            dictionary_name: self.name.clone(),
                                            rule_summary: ar.compiled.raw_rule.clone(),
                                            before_snippet: ar.compiled.raw_rule.clone(),
                                            after_snippet: ar.compiled.replacement.clone(),
                                        });
                                    }
                                    current = next.into_owned();
                                }
                            }
                        }
                    }
                }
            }
        }

        if !self.unanchored_wildcards.is_empty() {
            let mut current_lower = current.to_lowercase();
            for sw in &self.unanchored_wildcards {
                if !sw.required_sub.is_empty() && !current_lower.contains(&sw.required_sub) {
                    continue;
                }
                if sw.compiled.regex.is_match(&current) {
                    let next = sw
                        .compiled
                        .regex
                        .replace_all(&current, sw.compiled.replacement.as_str());
                    if next != current {
                        count += 1;
                        if let Some(ev) = events.as_deref_mut()
                            && ev.len() < 200
                        {
                            ev.push(ReplacementEvent {
                                dictionary_name: self.name.clone(),
                                rule_summary: sw.compiled.raw_rule.clone(),
                                before_snippet: sw.compiled.raw_rule.clone(),
                                after_snippet: sw.compiled.replacement.clone(),
                            });
                        }
                        current = next.into_owned();
                        current_lower = current.to_lowercase();
                    }
                }
            }
        }

        if !self.exact_cs.is_empty()
            || !self.exact_ci.is_empty()
            || !self.prefix_cs.is_empty()
            || !self.prefix_ci.is_empty()
        {
            let mut out = String::with_capacity(current.len() + 64);
            let mut idx = 0;
            let bytes = current.as_bytes();

            while idx < bytes.len() {
                let Some(ch) = current[idx..].chars().next() else {
                    break;
                };
                if is_word_token_char(ch) {
                    let start = idx;
                    idx += ch.len_utf8();
                    while idx < bytes.len() {
                        let Some(nc) = current[idx..].chars().next() else {
                            break;
                        };
                        if is_word_token_char(nc) {
                            idx += nc.len_utf8();
                        } else {
                            break;
                        }
                    }
                    let word = &current[start..idx];
                    if let Some((repl, rule_repr)) = self.lookup_single_word(word) {
                        if repl != word {
                            count += 1;
                            if let Some(ev) = events.as_deref_mut()
                                && ev.len() < 200
                            {
                                ev.push(ReplacementEvent {
                                    dictionary_name: self.name.clone(),
                                    rule_summary: rule_repr,
                                    before_snippet: word.to_string(),
                                    after_snippet: repl.clone(),
                                });
                            }
                            out.push_str(&repl);
                        } else {
                            out.push_str(word);
                        }
                    } else {
                        out.push_str(word);
                    }
                } else {
                    out.push(ch);
                    idx += ch.len_utf8();
                }
            }
            current = out;
        }

        (current, count)
    }

    #[inline]
    fn lookup_single_word(&self, word: &str) -> Option<(String, String)> {
        let already_stressed = word.contains('+');

        if let Some(rhs) = self.exact_cs.get(word) {
            return Some((rhs.clone(), format!("${word}={rhs}")));
        }

        let lower = word.to_lowercase();
        if let Some(rhs) = self.exact_ci.get(&lower) {
            let adapted = preserve_initial_capital(word, rhs);
            return Some((adapted, format!("{lower}={rhs}")));
        }

        if !self.prefix_cs.is_empty() || !self.prefix_ci.is_empty() {
            let char_indices: Vec<(usize, char)> = word.char_indices().collect();
            let total_chars = char_indices.len();
            if total_chars >= self.min_prefix_chars {
                let max_c = total_chars.min(self.max_prefix_chars);
                for c_len in (self.min_prefix_chars..=max_c).rev() {
                    let byte_end = if c_len == total_chars {
                        word.len()
                    } else {
                        char_indices[c_len].0
                    };
                    let stem = &word[..byte_end];
                    let suffix = &word[byte_end..];

                    if let Some(rhs_stem) = self.prefix_cs.get(stem)
                        && (!already_stressed || stem.contains('+'))
                    {
                        let full = format!("{rhs_stem}{suffix}");
                        return Some((full, format!("${stem}*={rhs_stem}")));
                    }
                    let stem_lower = stem.to_lowercase();
                    if let Some(rhs_stem) = self.prefix_ci.get(&stem_lower)
                        && (!already_stressed || stem_lower.contains('+'))
                    {
                        let adapted_stem = preserve_initial_capital(stem, rhs_stem);
                        let full = format!("{adapted_stem}{suffix}");
                        return Some((full, format!("{stem_lower}*={rhs_stem}")));
                    }
                }
            }
        }

        None
    }
}

impl TextProcessor for DicProcessor {
    fn name(&self) -> &str {
        &self.name
    }

    fn kind(&self) -> DictionaryKind {
        self.kind
    }

    fn rule_count(&self) -> usize {
        self.rule_count
    }

    fn process(&self, text: &str, capture_diff: bool) -> ProcessOutput {
        self.process_with_cancel(text, capture_diff, None)
    }

    fn process_with_cancel(
        &self,
        text: &str,
        capture_diff: bool,
        cancel: Option<&AtomicBool>,
    ) -> ProcessOutput {
        if is_cancelled(cancel) {
            return ProcessOutput {
                text: text.to_string(),
                replacements_count: 0,
                events: Vec::new(),
            };
        }
        if self.is_stress_converter {
            return self.process_stress_converter(text, capture_diff);
        }

        if !capture_diff && text.len() > 2048 {
            let lines: Vec<&str> = text.split('\n').collect();
            let results: Vec<(String, usize)> = lines
                .par_iter()
                .map(|line| {
                    if is_cancelled(cancel) || line.trim().is_empty() {
                        (line.to_string(), 0)
                    } else {
                        self.process_paragraph(line, None)
                    }
                })
                .collect();

            let mut out = String::with_capacity(text.len() + 256);
            let mut total_repl = 0usize;
            for (i, (line_out, c)) in results.into_iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                out.push_str(&line_out);
                total_repl += c;
            }
            return ProcessOutput {
                text: out,
                replacements_count: total_repl,
                events: Vec::new(),
            };
        }

        let mut out = String::with_capacity(text.len() + 256);
        let mut total_repl = 0usize;
        let mut events = Vec::new();

        for (i, line) in text.split('\n').enumerate() {
            if is_cancelled(cancel) {
                break;
            }
            if i > 0 {
                out.push('\n');
            }
            if line.trim().is_empty() {
                out.push_str(line);
                continue;
            }

            let line_events = if capture_diff {
                Some(&mut events)
            } else {
                None
            };
            let (line_out, count) = self.process_paragraph(line, line_events);
            out.push_str(&line_out);
            total_repl += count;
        }

        ProcessOutput {
            text: out,
            replacements_count: total_repl,
            events,
        }
    }
}

/// Literal `$` in a dictionary RHS must not be interpreted as a regex
/// capture reference; only the `${n}` placeholders we insert ourselves expand.
fn escape_replacement_dollars(rhs: &str) -> String {
    rhs.replace('$', "$$")
}

/// `*` in an RHS token is the mask placeholder paired with an LHS mask, not a
/// literal asterisk: the captured stem/suffix is appended separately. Strip it
/// only when the aligned LHS token uses a mask, so a censoring rule like
/// `секс=сек*` keeps its literal star.
fn rhs_mask_text(token: &str, lhs_has_mask: bool) -> String {
    if lhs_has_mask {
        token.replace('*', "")
    } else {
        token.to_string()
    }
}

/// Разбор правила на LHS/RHS по первому встретившемуся разделителю
/// (`\x06`, `::`, `=`). Единый источник правды для компилятора и аудита.
pub(crate) fn split_dic_rule(line: &str) -> Option<(&str, &str)> {
    let mut best: Option<(usize, usize)> = None;
    for (separator, width) in [("\x06", 1usize), ("::", 2), ("=", 1)] {
        if let Some(pos) = line.find(separator)
            && best.is_none_or(|(best_pos, _)| pos < best_pos)
        {
            best = Some((pos, width));
        }
    }
    let (pos, width) = best?;
    Some((&line[..pos], &line[pos + width..]))
}

fn line_chunks(content: &str, count: usize) -> Vec<&str> {
    let bytes = content.as_bytes();
    let count = count.max(1);
    let mut starts = vec![0usize];
    for i in 1..count {
        let mut pos = bytes.len() * i / count;
        while pos < bytes.len() && bytes[pos] != b'\n' {
            pos += 1;
        }
        if pos < bytes.len() {
            starts.push(pos + 1);
        }
    }
    starts.push(bytes.len());
    starts
        .windows(2)
        .filter_map(|window| content.get(window[0]..window[1]))
        .filter(|chunk| !chunk.is_empty())
        .collect()
}
#[inline]
fn is_word_token_char(c: char) -> bool {
    c.is_alphabetic() || c == '+' || c == '\''
}

#[inline]
fn is_single_word_token(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphabetic() || c == '+')
}

/// A char that makes an adjacent match part of a larger token. Digits count so
/// numeric rules like `2=два` do not rewrite `2024` or `02.02`.
#[inline]
fn is_word_boundary_char(c: char) -> bool {
    c.is_alphanumeric() || c == '+' || c == '\''
}

fn extract_alpha_words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphabetic() && c != '+')
        .filter_map(|word| {
            // Text words are compared with '+' stripped, so dictionary words
            // must be normalized the same way or `н+ачала` never prefilters.
            let cleaned = word.replace('+', "").to_lowercase();
            (cleaned.chars().count() >= 2).then_some(cleaned)
        })
        .collect()
}

/// When a case-insensitive rule has an uppercase initial on both sides and
/// the RHS contains `+` (e.g. `Ещё=Ещ+о` in 67_TTS_Offline), lowercase the
/// initial letter of the RHS so lowercase text (`ещё`) stays lowercase (`ещ+о`).
fn normalize_ci_rhs_initial_case(lhs: &str, rhs: &mut String) {
    let Some(first_l) = lhs.chars().next() else {
        return;
    };
    let mut rhs_chars = rhs.chars();
    let Some(first_r) = rhs_chars.next() else {
        return;
    };
    if first_l.is_uppercase() && first_r.is_uppercase() && rhs.contains('+') {
        let lower: String = first_r.to_lowercase().collect();
        *rhs = format!("{lower}{}", rhs_chars.as_str());
    }
}

fn preserve_initial_capital(original: &str, rhs: &str) -> String {
    let mut orig_chars = original.chars();
    let Some(first_orig) = orig_chars.next() else {
        return rhs.to_string();
    };
    if !first_orig.is_uppercase() {
        return rhs.to_string();
    }
    let rhs_has_internal_upper = rhs
        .chars()
        .skip(1)
        .any(|c| c.is_uppercase() && !rhs.starts_with('+'));
    if rhs_has_internal_upper {
        return rhs.to_string();
    }

    let mut rhs_chars = rhs.chars();
    let Some(first_rhs) = rhs_chars.next() else {
        return rhs.to_string();
    };
    if first_rhs == '+' {
        if let Some(second_rhs) = rhs_chars.next() {
            let upper: String = second_rhs.to_uppercase().collect();
            let rest: String = rhs_chars.collect();
            return format!("+{upper}{rest}");
        }
        return rhs.to_string();
    }
    let upper: String = first_rhs.to_uppercase().collect();
    let rest: String = rhs_chars.collect();
    format!("{upper}{rest}")
}

/// Lowercasing can change a char's UTF-8 byte length (`İ`, `ẞ`). The fast path
/// slices the original text with offsets found in the lowercased copy, which is
/// only sound when every char keeps its byte length.
fn lowercase_preserves_byte_lengths(text: &str) -> bool {
    text.chars().all(|ch| {
        ch.to_lowercase()
            .map(|lower| lower.len_utf8())
            .sum::<usize>()
            == ch.len_utf8()
    })
}

fn apply_exact_phrase(text: &str, rule: &ExactPhraseRule) -> Option<String> {
    let haystack = if rule.case_sensitive {
        text.to_string()
    } else {
        text.to_lowercase()
    };
    let needle = if rule.case_sensitive {
        &rule.lhs
    } else {
        &rule.lhs_lower
    };

    if needle.is_empty() || (!rule.case_sensitive && !lowercase_preserves_byte_lengths(text)) {
        return apply_exact_phrase_regex(text, rule);
    }

    let mut result = String::new();
    let mut last_idx = 0usize;
    let mut search_from = 0usize;
    let mut changed = false;

    while let Some(rel_pos) = haystack[search_from..].find(needle) {
        let start = search_from + rel_pos;
        let end = start + needle.len();

        let boundary_ok_start = if rule.word_boundaries_start && start > 0 {
            !text[..start]
                .chars()
                .last()
                .is_some_and(is_word_boundary_char)
        } else {
            true
        };
        let boundary_ok_end = if rule.word_boundaries_end && end < text.len() {
            !text[end..]
                .chars()
                .next()
                .is_some_and(is_word_boundary_char)
        } else {
            true
        };

        if boundary_ok_start && boundary_ok_end {
            result.push_str(&text[last_idx..start]);
            let matched_slice = &text[start..end];
            result.push_str(&preserve_initial_capital(matched_slice, &rule.rhs));
            last_idx = end;
            search_from = end;
            changed = true;
        } else {
            let step = text[start..].chars().next().map_or(1, |c| c.len_utf8());
            search_from = start + step;
        }
    }

    if changed {
        result.push_str(&text[last_idx..]);
        Some(result)
    } else {
        None
    }
}

fn apply_exact_phrase_regex(text: &str, rule: &ExactPhraseRule) -> Option<String> {
    let escaped = regex::escape(&rule.lhs);
    let pat = format!(
        "{}{}{}",
        if rule.word_boundaries_start {
            r"\b"
        } else {
            ""
        },
        escaped,
        if rule.word_boundaries_end { r"\b" } else { "" }
    );
    let re = RegexBuilder::new(&pat)
        .case_insensitive(!rule.case_sensitive)
        .unicode(true)
        .build()
        .ok()?;
    let next = re.replace_all(text, regex::NoExpand(&rule.rhs));
    if next != text {
        Some(next.into_owned())
    } else {
        None
    }
}

fn compile_dic_wildcard_rule(
    lhs: &str,
    rhs: &str,
    case_sensitive: bool,
    warnings: &mut Vec<String>,
) -> Option<(CompiledRexRule, Vec<String>, String)> {
    let lhs_tokens: Vec<&str> = lhs.split_whitespace().collect();
    let rhs_tokens: Vec<&str> = rhs.split_whitespace().collect();
    if lhs_tokens.is_empty() {
        return None;
    }

    let mut required_words = Vec::new();
    let mut longest_core = String::new();

    for &lt in &lhs_tokens {
        if !lt.contains('*') {
            for w in extract_alpha_words(lt) {
                if w.chars().count() >= 2 {
                    required_words.push(w);
                }
            }
        } else {
            let core_clean = lt.trim_matches('*').trim_matches('.').to_lowercase();
            if core_clean.len() > longest_core.len() {
                longest_core = core_clean;
            }
        }
    }

    let non_standalone_count = lhs_tokens.iter().filter(|&&t| t != "*").count();
    let standalone_keeps_word =
        rhs_tokens.len() == non_standalone_count && non_standalone_count < lhs_tokens.len();

    let mut pattern = String::new();
    let mut replacement = String::new();
    let mut group_idx = 1usize;
    let mut rhs_idx = 0usize;

    for (ti, &lt) in lhs_tokens.iter().enumerate() {
        if ti > 0 {
            pattern.push_str(r"\s+");
            replacement.push(' ');
        }

        if lt == "*" {
            pattern.push_str(r"(\S+)");
            if standalone_keeps_word {
                replacement.push_str(&format!("${{{group_idx}}}"));
            } else if let Some(&rt) = rhs_tokens.get(rhs_idx) {
                replacement.push_str(&escape_replacement_dollars(&rhs_mask_text(rt, true)));
                rhs_idx += 1;
            } else {
                replacement.push_str(&format!("${{{group_idx}}}"));
            }
            group_idx += 1;
            continue;
        }

        let rt = rhs_tokens.get(rhs_idx).copied().unwrap_or("");
        rhs_idx += 1;

        let starts_star = lt.starts_with('*');
        let ends_star = lt.ends_with('*') && lt.len() > 1;
        let core = lt.trim_matches('*');

        if starts_star {
            pattern.push_str(r"([\w+\-]*)");
            replacement.push_str(&format!("${{{group_idx}}}"));
            group_idx += 1;
        } else if core.chars().next().is_some_and(|c| c.is_alphabetic()) {
            pattern.push_str(r"\b");
        }

        pattern.push_str(&regex::escape(core));
        replacement.push_str(&escape_replacement_dollars(&rhs_mask_text(
            rt,
            lt.contains('*'),
        )));

        if ends_star {
            pattern.push_str(r"([\w+\-]*)");
            replacement.push_str(&format!("${{{group_idx}}}"));
            group_idx += 1;
        } else if core.chars().last().is_some_and(|c| c.is_alphabetic()) {
            pattern.push_str(r"\b");
        }
    }

    while rhs_idx < rhs_tokens.len() {
        replacement.push(' ');
        replacement.push_str(&escape_replacement_dollars(rhs_tokens[rhs_idx]));
        rhs_idx += 1;
    }

    let regex = match RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .unicode(true)
        .build()
    {
        Ok(regex) => regex,
        Err(err) => {
            push_warning(warnings, format!("{lhs}={rhs} → {err}"));
            return None;
        }
    };

    Some((
        CompiledRexRule {
            regex,
            replacement,
            raw_rule: format!("{lhs}={rhs}").chars().take(90).collect(),
            needs_digit: false,
            required_sub: None,
        },
        required_words,
        longest_core,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::TextProcessor;

    #[test]
    fn dic_processing_honors_cancel_between_lines() {
        let processor = DicProcessor::compile("t.dic".to_string(), "кот=к+от\n", "UTF-8");
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let text = "кот\n".repeat(5000);
        let out = processor.process_with_cancel(&text, false, Some(&cancel));
        assert_eq!(out.replacements_count, 0);
        assert_eq!(out.text, text);
    }

    #[test]
    fn stress_converter_honors_cancel() {
        let processor =
            DicProcessor::compile("69_TTS_Offline+УДАРЕНИЯ.dic".to_string(), "", "UTF-8");
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let out = processor.process_with_cancel("замОк", false, Some(&cancel));
        assert_eq!(out.text, "замОк");
    }

    #[test]
    fn double_colon_in_rhs_does_not_break_equals_rule() {
        let processor = DicProcessor::compile("t.dic".to_string(), "ссылка=а::б\n", "UTF-8");
        assert_eq!(processor.process("ссылка", false).text, "а::б");
    }

    #[test]
    fn double_colon_separator_still_works() {
        let processor = DicProcessor::compile("t.dic".to_string(), "слово::замена\n", "UTF-8");
        assert_eq!(processor.process("слово", false).text, "замена");
    }

    #[test]
    fn ci_rhs_initial_is_lowercased_even_for_different_letters() {
        let processor = DicProcessor::compile("t.dic".to_string(), "Ёж=Й+ож\n", "UTF-8");
        assert_eq!(processor.process("ёж", false).text, "й+ож");
        assert_eq!(processor.process("Ёж", false).text, "Й+ож");
    }

    #[test]
    fn diff_and_fast_paths_produce_same_text() {
        let processor = DicProcessor::compile("test.dic".to_string(), "з+амок=замок\n", "UTF-8");
        let text = format!("{}\nз+амок", "з+амок ".repeat(400));
        assert!(text.len() > 2048);

        let fast = processor.process(&text, false);
        let diff = processor.process(&text, true);

        assert_eq!(fast.text, diff.text);
        assert_eq!(fast.replacements_count, diff.replacements_count);
    }

    #[test]
    fn wildcard_rules_still_apply_after_parallel_compile() {
        let processor = DicProcessor::compile(
            "test.dic".to_string(),
            "стоящих на стол*=стоЯщих на стол\n",
            "UTF-8",
        );

        let output = processor.process("стоящих на столе", false);
        assert_eq!(output.text, "стоЯщих на столе");
        assert_eq!(output.replacements_count, 1);
    }

    #[test]
    fn parallel_wildcard_compile_keeps_source_order() {
        let processor =
            DicProcessor::compile("test.dic".to_string(), "*во=ПЕРВОЕ\n*во=ВТОРОЕ\n", "UTF-8");

        assert_eq!(processor.unanchored_wildcards.len(), 2);
        assert!(
            processor.unanchored_wildcards[0]
                .compiled
                .replacement
                .ends_with("ПЕРВОЕ")
        );
        assert!(
            processor.unanchored_wildcards[1]
                .compiled
                .replacement
                .ends_with("ВТОРОЕ")
        );
    }

    #[test]
    fn wildcard_rhs_keeps_literal_dollar() {
        let processor = DicProcessor::compile("t.dic".to_string(), "аб*=аб $1\n", "UTF-8");
        let output = processor.process("абв", false);
        assert_eq!(output.text, "абв $1");
    }

    #[test]
    fn unanchored_phrase_matches_case_insensitively() {
        let processor = DicProcessor::compile("t.dic".to_string(), "т.д.=ТАК ДАЛЕЕ\n", "UTF-8");
        let output = processor.process("И Т.Д. тут", false);
        assert_eq!(output.text, "И ТАК ДАЛЕЕ тут");
    }

    #[test]
    fn unanchored_phrase_respects_word_boundary_before_period() {
        // Регрессия: `$с.=эс` раскрывает аббревиатуру «с.», но не должно
        // портить слово, оканчивающееся на «с» перед точкой (вопрос. -> вопроэс).
        let processor = DicProcessor::compile("t.dic".to_string(), "$с.=эс\n", "UTF-8");
        let output = processor.process("Он задал вопрос.", false);
        assert_eq!(output.text, "Он задал вопрос.");
        assert_eq!(output.replacements_count, 0);
    }

    #[test]
    fn unanchored_phrase_still_expands_standalone_abbreviation() {
        let processor = DicProcessor::compile("t.dic".to_string(), "$с.=эс\n", "UTF-8");
        let output = processor.process("с. это буква", false);
        assert_eq!(output.text, "эс это буква");
        assert_eq!(output.replacements_count, 1);
    }

    #[test]
    fn merged_chunks_keep_longest_phrase_priority() {
        let mut merged = DicProcessor::compile_sequential("a".to_string(), "аб вг=КРАТКО\n");
        let later = DicProcessor::compile_sequential("b".to_string(), "аб вг де=ДЛИННО\n");
        merged.merge_parallel_chunk(later);

        let output = merged.process("аб вг де", false);
        assert_eq!(output.text, "ДЛИННО");
    }

    #[test]
    fn chunked_compile_matches_the_sequential_compiler() {
        let content = concat!(
            "дом=д+ом\n",
            "кот=к+от\n",
            "дом=д+ОМ\n",
            "$Слово=Заглавное\n",
            "два слова=ДВА СЛОВА\n",
            "сло*во=СЛОВО\n",
            "стоящих на стол*=стоЯщих на стол\n"
        );

        let sequential = DicProcessor::compile_sequential("test.dic".to_string(), content);
        let chunked = DicProcessor::compile_chunked("test.dic".to_string(), content);

        assert_eq!(chunked.rule_count, sequential.rule_count);
        assert_eq!(chunked.exact_ci.len(), sequential.exact_ci.len());
        assert_eq!(chunked.exact_cs.len(), sequential.exact_cs.len());
        assert_eq!(chunked.prefix_ci.len(), sequential.prefix_ci.len());
        assert_eq!(chunked.min_prefix_chars, sequential.min_prefix_chars);
        assert_eq!(chunked.max_prefix_chars, sequential.max_prefix_chars);
        assert_eq!(chunked.phrase_index.len(), sequential.phrase_index.len());
        assert_eq!(
            chunked.wildcard_index.len(),
            sequential.wildcard_index.len()
        );

        let text = "дом кот два слова слово стоящих на столе";
        assert_eq!(
            chunked.process(text, false).text,
            sequential.process(text, false).text
        );
    }

    #[test]
    fn wildcard_rhs_mask_is_replaced_by_the_captured_suffix() {
        let processor = DicProcessor::compile("t.dic".to_string(), "темно-*=тёмно-*\n", "UTF-8");
        assert_eq!(processor.process("темно-синий", false).text, "тёмно-синий");
        assert_eq!(
            processor.process("темно-зелёный", false).text,
            "тёмно-зелёный"
        );
    }

    #[test]
    fn literal_asterisk_in_rhs_without_lhs_mask_is_kept() {
        let processor = DicProcessor::compile("t.dic".to_string(), "секс=сек*\n", "UTF-8");
        assert_eq!(processor.process("секс", false).text, "сек*");
    }

    #[test]
    fn case_insensitive_phrase_handles_case_changing_byte_lengths() {
        let processor = DicProcessor::compile("t.dic".to_string(), "ß ы=X\n", "UTF-8");
        assert_eq!(processor.process("İ ẞ ы", false).text, "İ X");
    }

    #[test]
    fn phrase_prefilter_normalizes_plus_in_required_words() {
        let processor =
            DicProcessor::compile("t.dic".to_string(), "н+ачала бить=начал+а бить\n", "UTF-8");
        assert_eq!(processor.process("н+ачала бить", false).text, "начал+а бить");
    }

    #[test]
    fn stressed_keys_apply_to_already_stressed_words() {
        let exact = DicProcessor::compile("t.dic".to_string(), "ар+елл=Ар+елл\n", "UTF-8");
        assert_eq!(exact.process("ар+елл", false).text, "Ар+елл");

        let prefix = DicProcessor::compile("t.dic".to_string(), "ар+*=Ар+\n", "UTF-8");
        assert_eq!(prefix.process("ар+елл", false).text, "Ар+елл");

        let unstressed = DicProcessor::compile("t.dic".to_string(), "ар*=Ар\n", "UTF-8");
        assert_eq!(unstressed.process("ар+елл", false).text, "ар+елл");
    }

    #[test]
    fn numeric_lhs_only_matches_whole_number_tokens() {
        let processor = DicProcessor::compile("t.dic".to_string(), "2=два\n", "UTF-8");
        assert_eq!(
            processor.process("2024 и 2, а также 02.02", false).text,
            "2024 и два, а также 02.02"
        );
    }
}
