//! Text frontend: the robust TTS normalizer and the voice-clone chunker.
//!
//! Faithful port of upstream `tts_robust_normalizer_single_script.py`
//! (normalize_tts_text) and `onnx_tts_runtime.py` (_prepare_text_for_sentence_chunking,
//! _split_text_by_punctuation, split_voice_clone_text, pause estimation).
//! The upstream WeTextProcessing semantic TN (numbers/units/dates) is a Python
//! OpenFst stack and is intentionally replaced by this documented subset.

use fancy_regex::Regex;

use crate::error::{Code, Error};
use crate::tokenizer::Tokenizer;

// ---------------------------------------------------------------------------
// Character classes
// ---------------------------------------------------------------------------

fn is_cjk_char(character: char) -> bool {
    matches!(character,
        '\u{4e00}'..='\u{9fff}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{3040}'..='\u{30ff}'
        | '\u{ac00}'..='\u{d7af}')
}

/// CJK used by the normalizer's space rules: han + kana only (no hangul).
const CJK_CLASS: &str = r#"[\u{3400}-\u{4dbf}\u{4e00}-\u{9fff}\u{3040}-\u{30ff}]"#;
const CJK_CLASS_NO_BRACES: &str = r#"[\u3400-\u4dbf\u4e00-\u9fff\u3040-\u30ff]"#;

const PROTECTED_PATTERN: &str = r#"___PROT\d+___"#;

const SENTENCE_END_PUNCTUATION: &str = ".!?。！？；;";
const CLAUSE_SPLIT_PUNCTUATION: &str = ",，、；;：:";
const CLOSING_PUNCTUATION: &str = "\"'”’)]}）】》」』";

fn is_sentence_end(character: char) -> bool {
    SENTENCE_END_PUNCTUATION.contains(character)
}

fn is_clause_split(character: char) -> bool {
    CLAUSE_SPLIT_PUNCTUATION.contains(character)
}

fn is_closing_punctuation(character: char) -> bool {
    CLOSING_PUNCTUATION.contains(character)
}

fn contains_cjk(text: &str) -> bool {
    text.chars().any(is_cjk_char)
}

fn is_trailing_closer(character: char) -> bool {
    matches!(
        character,
        '"' | '\'' | ')' | ']' | '}' | '）' | '】' | '》' | '〉' | '」' | '』' | '”' | '’'
    )
}

/// Python `unicodedata.category(ch).startswith("P")`.
fn is_punctuation_category(character: char) -> bool {
    use unicode_general_category::{get_general_category, GeneralCategory};
    matches!(
        get_general_category(character),
        GeneralCategory::ConnectorPunctuation
            | GeneralCategory::DashPunctuation
            | GeneralCategory::ClosePunctuation
            | GeneralCategory::FinalPunctuation
            | GeneralCategory::InitialPunctuation
            | GeneralCategory::OtherPunctuation
            | GeneralCategory::OpenPunctuation
    )
}

/// Python `unicodedata.category(ch).startswith("C")`.
fn is_control_category(character: char) -> bool {
    use unicode_general_category::{get_general_category, GeneralCategory};
    matches!(
        get_general_category(character),
        GeneralCategory::Control
            | GeneralCategory::Format
            | GeneralCategory::Unassigned
            | GeneralCategory::PrivateUse
            | GeneralCategory::Surrogate
    )
}

// ---------------------------------------------------------------------------
// Normalizer
// ---------------------------------------------------------------------------

struct NormalizerRegexes {
    url: Regex,
    email: Regex,
    mention: Regex,
    reddit: Regex,
    hashtag: Regex,
    dot_token: Regex,
    filelike: Regex,
    zero_width: Regex,
    markdown_link: Regex,
    heading: Regex,
    blockquote: Regex,
    bullet: Regex,
    numbered: Regex,
    protected_split: Regex,
    flow_arrow: Regex,
    bracket_square: Regex,
    bracket_curly: Regex,
    bracket_cjk: Regex,
    standalone_title: Regex,
    long_dash: Regex,
    space_run: Regex,
    cjk_inner_space: Regex,
    cjk_digit_space_left: Regex,
    cjk_digit_space_right: Regex,
    cjk_latin_space_left: Regex,
    cjk_latin_space_right: Regex,
    double_space: Regex,
    cjk_punct_space_after: Regex,
    cjk_punct_space_before: Regex,
    cjk_mid_punct_space: Regex,
    ascii_punct_space_before: Regex,
    ellipsis: Regex,
    cn_period_repeat: Regex,
    comma_repeat: Regex,
    bang_repeat: Regex,
    question_repeat: Regex,
    mixed_qe: Regex,
}

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static normalizer regex compiles")
}

impl NormalizerRegexes {
    fn new() -> Self {
        let cjk = CJK_CLASS_NO_BRACES;
        let latinish = format!(r#"(?:{PROTECTED_PATTERN}|(?=[A-Za-z0-9._/+:-]*[A-Za-z])[A-Za-z0-9][A-Za-z0-9._/+:-]*)"#);
        NormalizerRegexes {
            url: compile(r#"https?://[^\s\u3000，。！？；、）】》〉」』]+"#),
            email: compile(r#"(?<![\w.+-])[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}(?![\w.-])"#),
            mention: compile(r#"(?<![A-Za-z0-9_])@[A-Za-z0-9_]{1,32}"#),
            reddit: compile(r#"(?<![A-Za-z0-9_])(?:u|r)/[A-Za-z0-9_]+"#),
            hashtag: compile(r#"(?<![A-Za-z0-9_])#(?!\s)[^\s#]+"#),
            dot_token: compile(r#"(?<![A-Za-z0-9_])\.(?=[A-Za-z0-9._-]*[A-Za-z0-9])[A-Za-z0-9._-]+"#),
            filelike: compile(
                r#"(?<![A-Za-z0-9_])(?=[A-Za-z0-9._/+:-]*[A-Za-z])(?=[A-Za-z0-9._/+:-]*[./+:-])[A-Za-z0-9][A-Za-z0-9._/+:-]*(?![A-Za-z0-9_])"#,
            ),
            zero_width: compile(r#"[\u{200b}-\u{200d}\u{feff}]"#),
            markdown_link: compile(r#"\[([^\[\]]+?)\]\((https?://[^)\s]+)\)"#),
            heading: compile(r#"^#{1,6}\s+"#),
            blockquote: compile(r#"^>\s+"#),
            bullet: compile(r#"^[-*+]\s+"#),
            numbered: compile(r#"^\d+[.)]\s+"#),
            protected_split: compile(&format!(r#"({PROTECTED_PATTERN})"#)),
            flow_arrow: compile(
                r#"\s*(?:<[-=]+>|[-=]+>|<[-=]+|[→←↔⇒⇐⇔⟶⟵⟷⟹⟸⟺↦↤↪↩])\s*"#,
            ),
            bracket_square: compile(r#"\[\s*([^\[\]]+?)\s*\]"#),
            bracket_curly: compile(r#"\{\s*([^{}]+?)\s*\}"#),
            bracket_cjk: compile(r#"[【〖『「]\s*([^】〗』」]+?)\s*[】〗』」]"#),
            standalone_title: compile(&format!(
                r#"(^|[。！？!?；;]\s*)《([^》]+)》(?=\s*(?:{PROTECTED_PATTERN}|[—–―-]{{2,}}|$|[。！？!?；;，,]))"#,
            )),
            long_dash: compile(r#"\s*(?:—|–|―|-){2,}\s*"#),
            space_run: compile(r#"[ \t\r\f\v]+"#),
            cjk_inner_space: compile(&format!(r#"({cjk})\s+(?={cjk})"#)),
            cjk_digit_space_left: compile(&format!(r#"({cjk})\s+(?=\d)"#)),
            cjk_digit_space_right: compile(&format!(r#"(\d)\s+(?={cjk})"#)),
            cjk_latin_space_left: compile(&format!(r#"({cjk})(?=({latinish}))"#)),
            cjk_latin_space_right: compile(&format!(r#"(({latinish}))(?={cjk})"#)),
            double_space: compile(r#" {2,}"#),
            cjk_punct_space_after: compile(r#"\s+([，。！？；：、”’」』】）》])"#),
            cjk_punct_space_before: compile(r#"([（【「『《“‘])\s+"#),
            cjk_mid_punct_space: compile(r#"([，。！？；：、])\s*"#),
            ascii_punct_space_before: compile(r#"\s+([,.;!?])"#),
            ellipsis: compile(r#"(?:\.{3,}|…{2,}|……+)"#),
            cn_period_repeat: compile(r#"[。．]{2,}"#),
            comma_repeat: compile(r#"[，,]{2,}"#),
            bang_repeat: compile(r#"[!！]{2,}"#),
            question_repeat: compile(r#"[?？]{2,}"#),
            mixed_qe: compile(r#"[!?！？]{2,}"#),
        }
    }
}

fn base_cleanup(text: &str) -> String {
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\u{3000}', " ");
    let zero_width = NormalizerRegexes::new().zero_width;
    let text = zero_width.replace_all(&text, "").into_owned();
    let mut cleaned = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '\n' | '\t' | ' ') || !is_control_category(character) {
            cleaned.push(character);
        }
    }
    cleaned
}

fn ensure_terminal_punctuation(text: &str) -> String {
    if text.is_empty() {
        return text.to_string();
    }
    let mut index = text.len();
    let mut chars = text.char_indices().rev();
    // Walk backwards skipping whitespace.
    let mut last_content: Option<(usize, char)> = None;
    for (offset, character) in chars.by_ref() {
        if character.is_whitespace() {
            continue;
        }
        last_content = Some((offset, character));
        index = offset;
        break;
    }
    let _ = index;
    let mut check = last_content;
    // Skip trailing closers.
    while let Some((offset, character)) = check {
        if is_trailing_closer(character) {
            let previous = text[..offset].char_indices().rev().find(|(_, c)| !c.is_whitespace());
            check = previous;
        } else {
            break;
        }
    }
    if let Some((_, character)) = check {
        if is_punctuation_category(character) {
            return text.to_string();
        }
    }
    format!("{text}。")
}

fn normalize_markdown_and_lines(text: &str, re: &NormalizerRegexes) -> String {
    let text = re
        .markdown_link
        .replace_all(text, "$1 $2")
        .into_owned();
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let mut line = raw.trim().to_string();
        if line.is_empty() {
            continue;
        }
        line = re.heading.replace(&line, "").into_owned();
        line = re.blockquote.replace(&line, "").into_owned();
        line = re.bullet.replace(&line, "").into_owned();
        line = re.numbered.replace(&line, "").into_owned();
        lines.push(line);
    }
    if lines.is_empty() {
        return String::new();
    }
    let mut merged: Vec<String> = vec![lines[0].clone()];
    for line in lines.iter().skip(1) {
        let previous = merged.last().unwrap().clone();
        let previous_length = merged.len();
        merged[previous_length - 1] = ensure_terminal_punctuation(&previous);
        merged.push(line.clone());
    }
    merged.join("")
}

fn protect_spans(text: &str, re: &NormalizerRegexes) -> (String, Vec<String>) {
    let mut protected: Vec<String> = Vec::new();
    let mut current = text.to_string();
    for pattern in [
        &re.url,
        &re.email,
        &re.mention,
        &re.reddit,
        &re.hashtag,
        &re.dot_token,
        &re.filelike,
    ] {
        let mut next = String::new();
        let mut last = 0;
        // fancy-regex find_iter over the current string.
        let mut positions: Vec<(usize, usize)> = Vec::new();
        {
            let mut scan = 0usize;
            while let Ok(Some(m)) = pattern.find_from_pos(&current, scan) {
                positions.push((m.start(), m.end()));
                scan = if m.end() > m.start() { m.end() } else { m.end() + 1 };
                if scan > current.len() {
                    break;
                }
            }
        }
        for (start, end) in positions {
            next.push_str(&current[last..start]);
            let index = protected.len();
            protected.push(current[start..end].to_string());
            next.push_str(&format!("___PROT{index}___"));
            last = end;
        }
        next.push_str(&current[last..]);
        current = next;
    }
    (current, protected)
}

fn restore_spans(text: &str, protected: &[String]) -> String {
    let mut restored = text.to_string();
    for (index, original) in protected.iter().enumerate() {
        restored = restored.replace(&format!("___PROT{index}___"), original);
    }
    restored
}

fn normalize_visible_underscores(text: &str, re: &NormalizerRegexes) -> String {
    let mut result = String::with_capacity(text.len());
    let mut last = 0;
    let mut scan = 0usize;
    while let Ok(Some(m)) = re.protected_split.find_from_pos(text, scan) {
        result.push_str(&text[last..m.start()].replace('_', " "));
        result.push_str(&text[m.start()..m.end()]);
        last = m.end();
        scan = m.end();
        if scan >= text.len() {
            break;
        }
    }
    result.push_str(&text[last..].replace('_', " "));
    result
}

fn normalize_flow_arrows(text: &str, re: &NormalizerRegexes) -> String {
    re.flow_arrow.replace_all(text, "，").into_owned()
}

fn mixed_qe_replace(captures: &fancy_regex::Captures) -> String {
    let matched = captures.get(0).map(|m| m.as_str()).unwrap_or("");
    let has_q = matched.chars().any(|c| c == '?' || c == '？');
    let has_e = matched.chars().any(|c| c == '!' || c == '！');
    if has_q && has_e {
        "？！".to_string()
    } else if has_q {
        "？".to_string()
    } else {
        "！".to_string()
    }
}

fn normalize_spaces(text: &str, re: &NormalizerRegexes) -> String {
    let mut text = re.space_run.replace_all(text, " ").into_owned();
    text = re.cjk_inner_space.replace_all(&text, "$1").into_owned();
    text = re.cjk_digit_space_left.replace_all(&text, "$1").into_owned();
    text = re.cjk_digit_space_right.replace_all(&text, "$1").into_owned();
    text = re.cjk_latin_space_left.replace_all(&text, "$1 ").into_owned();
    text = re.cjk_latin_space_right.replace_all(&text, "$1 ").into_owned();
    text = re.double_space.replace_all(&text, " ").into_owned();
    text = re.cjk_punct_space_after.replace_all(&text, "$1").into_owned();
    text = re.cjk_punct_space_before.replace_all(&text, "$1").into_owned();
    text = re.cjk_mid_punct_space.replace_all(&text, "$1").into_owned();
    text = re.ascii_punct_space_before.replace_all(&text, "$1").into_owned();
    text = re.double_space.replace_all(&text, " ").into_owned();
    text.trim().to_string()
}

fn normalize_structural_punctuation(text: &str, re: &NormalizerRegexes) -> String {
    let mut text = re.bracket_square.replace_all(text, "\"$1\"").into_owned();
    text = re.bracket_curly.replace_all(&text, "\"$1\"").into_owned();
    text = re.bracket_cjk.replace_all(&text, "\"$1\"").into_owned();
    text = re.standalone_title.replace_all(&text, "$1$2").into_owned();
    text = normalize_flow_arrows(&text, re);
    text = re.long_dash.replace_all(&text, "。").into_owned();
    text
}

fn normalize_repeated_punctuation(text: &str, re: &NormalizerRegexes) -> String {
    let mut text = re.ellipsis.replace_all(text, "。").into_owned();
    text = re.cn_period_repeat.replace_all(&text, "。").into_owned();
    text = re.comma_repeat.replace_all(&text, "，").into_owned();
    text = re.bang_repeat.replace_all(&text, "！").into_owned();
    text = re.question_repeat.replace_all(&text, "？").into_owned();
    text = re
        .mixed_qe
        .replace_all(&text, mixed_qe_replace)
        .into_owned();
    text
}

fn ensure_terminal_punctuation_by_line(text: &str) -> String {
    if text.is_empty() {
        return text.to_string();
    }
    text.split('\n')
        .map(|line| {
            let stripped = line.trim();
            if stripped.is_empty() {
                String::new()
            } else {
                ensure_terminal_punctuation(stripped)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Robust TTS input normalizer (upstream `normalize_tts_text`).
pub fn normalize_tts_text(text: &str) -> String {
    let re = NormalizerRegexes::new();
    let text = base_cleanup(text);
    let text = normalize_markdown_and_lines(&text, &re);
    let text = normalize_flow_arrows(&text, &re);
    let (text, protected) = protect_spans(&text, &re);
    let text = normalize_visible_underscores(&text, &re);

    let text = normalize_spaces(&text, &re);
    let text = normalize_structural_punctuation(&text, &re);
    let text = normalize_repeated_punctuation(&text, &re);
    let text = normalize_spaces(&text, &re);

    let text = restore_spans(&text, &protected);
    ensure_terminal_punctuation_by_line(text.trim())
}

// ---------------------------------------------------------------------------
// Chunking (upstream OnnxTtsRuntime)
// ---------------------------------------------------------------------------

fn prepare_text_for_sentence_chunking(text: &str) -> Result<String, Error> {
    let mut normalized = text.trim().to_string();
    if normalized.is_empty() {
        return Err(Error::new(Code::EmptyText, "text prompt cannot be empty"));
    }
    normalized = normalized.replace('\r', " ").replace('\n', " ");
    while normalized.contains("  ") {
        normalized = normalized.replace("  ", " ");
    }
    if contains_cjk(&normalized) {
        let last = normalized.chars().last().unwrap();
        if !is_sentence_end(last) {
            normalized.push('。');
        }
        return Ok(normalized);
    }
    let first = normalized.chars().next().unwrap();
    if first.is_lowercase() {
        let upper = first.to_uppercase().next().unwrap_or(first);
        normalized = format!("{upper}{}", &normalized[first.len_utf8()..]);
    }
    if normalized.chars().last().unwrap().is_alphanumeric() {
        normalized.push('.');
    }
    let word_count = normalized.split_whitespace().count();
    if word_count < 5 {
        normalized = format!("        {normalized}");
    }
    Ok(normalized)
}

fn split_text_by_punctuation(text: &str, predicate: fn(char) -> bool) -> Vec<String> {
    let mut sentences: Vec<String> = Vec::new();
    let mut current = String::new();
    let characters: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while index < characters.len() {
        let character = characters[index];
        current.push(character);
        if predicate(character) {
            let mut lookahead = index + 1;
            while lookahead < characters.len() && is_closing_punctuation(characters[lookahead]) {
                current.push(characters[lookahead]);
                lookahead += 1;
            }
            let sentence = current.trim().to_string();
            if !sentence.is_empty() {
                sentences.push(sentence);
            }
            current.clear();
            while lookahead < characters.len() && characters[lookahead].is_whitespace() {
                lookahead += 1;
            }
            index = lookahead;
            continue;
        }
        index += 1;
    }
    let tail = current.trim().to_string();
    if !tail.is_empty() {
        sentences.push(tail);
    }
    sentences
}

fn join_sentence_parts(left: &str, right: &str) -> String {
    if left.is_empty() {
        return right.to_string();
    }
    if right.is_empty() {
        return left.to_string();
    }
    if contains_cjk(left) || contains_cjk(right) {
        return format!("{left}{right}");
    }
    format!("{left} {right}")
}

pub struct Frontend<'a> {
    tokenizer: &'a Tokenizer,
}

impl<'a> Frontend<'a> {
    pub fn new(tokenizer: &'a Tokenizer) -> Self {
        Frontend { tokenizer }
    }

    pub fn count_text_tokens(&self, text: &str) -> usize {
        self.tokenizer.encode(text).len()
    }

    /// Binary-search prefix cut under a token budget with punctuation backscan.
    fn split_text_by_token_budget(&self, text: &str, max_tokens: usize) -> Vec<String> {
        let mut remaining = text.trim().to_string();
        if remaining.is_empty() {
            return Vec::new();
        }
        let mut pieces: Vec<String> = Vec::new();
        while !remaining.is_empty() {
            if self.count_text_tokens(&remaining) <= max_tokens {
                pieces.push(remaining);
                break;
            }
            let characters: Vec<char> = remaining.chars().collect();
            let mut low = 1usize;
            let mut high = characters.len();
            let mut best_prefix_length = 1usize;
            while low <= high {
                let middle = (low + high) / 2;
                let candidate: String = characters[..middle].iter().collect();
                let candidate = candidate.trim();
                if candidate.is_empty() {
                    low = middle + 1;
                    continue;
                }
                if self.count_text_tokens(candidate) <= max_tokens {
                    best_prefix_length = middle;
                    low = middle + 1;
                } else {
                    high = middle - 1;
                }
            }
            let mut cut_index = best_prefix_length;
            let prefix: String = characters[..best_prefix_length].iter().collect();
            let prefix_chars: Vec<char> = prefix.chars().collect();
            let mut preferred_index: Option<usize> = None;
            let scan_start = prefix_chars.len().saturating_sub(1);
            let scan_min = prefix_chars.len().saturating_sub(25);
            let mut scan = scan_start;
            while scan > scan_min {
                if is_clause_split(prefix_chars[scan])
                    || is_sentence_end(prefix_chars[scan])
                    || prefix_chars[scan] == ' '
                {
                    preferred_index = Some(scan + 1);
                    break;
                }
                scan -= 1;
            }
            if let Some(preferred) = preferred_index {
                if preferred > 0 {
                    cut_index = preferred;
                }
            }
            let mut piece: String = characters[..cut_index].iter().collect();
            piece = piece.trim().to_string();
            if piece.is_empty() {
                piece = characters[..best_prefix_length].iter().collect::<String>().trim().to_string();
                cut_index = best_prefix_length;
            }
            pieces.push(piece);
            let rest: String = characters[cut_index..].iter().collect();
            remaining = rest.trim().to_string();
        }
        pieces
    }

    /// Upstream `split_voice_clone_text`.
    pub fn split_voice_clone_text(&self, text: &str, max_tokens: usize) -> Result<Vec<String>, Error> {
        let normalized_text = text.trim().to_string();
        if normalized_text.is_empty() {
            return Ok(Vec::new());
        }
        let safe_max_tokens = max_tokens.max(1);
        let prepared_text = prepare_text_for_sentence_chunking(&normalized_text)?;
        let mut sentence_candidates =
            split_text_by_punctuation(&prepared_text, is_sentence_end);
        if sentence_candidates.is_empty() {
            sentence_candidates = vec![prepared_text.trim().to_string()];
        }
        let mut sentence_slices: Vec<(usize, String)> = Vec::new();
        for sentence_text in sentence_candidates {
            let normalized_sentence = sentence_text.trim().to_string();
            if normalized_sentence.is_empty() {
                continue;
            }
            let sentence_token_count = self.count_text_tokens(&normalized_sentence);
            if sentence_token_count <= safe_max_tokens {
                sentence_slices.push((sentence_token_count, normalized_sentence));
                continue;
            }
            let mut clause_candidates = split_text_by_punctuation(&normalized_sentence, is_clause_split);
            if clause_candidates.len() <= 1 {
                clause_candidates = vec![normalized_sentence.clone()];
            }
            for clause_text in clause_candidates {
                let normalized_clause = clause_text.trim().to_string();
                if normalized_clause.is_empty() {
                    continue;
                }
                let clause_token_count = self.count_text_tokens(&normalized_clause);
                if clause_token_count <= safe_max_tokens {
                    sentence_slices.push((clause_token_count, normalized_clause));
                    continue;
                }
                for piece in self.split_text_by_token_budget(&normalized_clause, safe_max_tokens) {
                    let normalized_piece = piece.trim().to_string();
                    if !normalized_piece.is_empty() {
                        let count = self.count_text_tokens(&normalized_piece);
                        sentence_slices.push((count, normalized_piece));
                    }
                }
            }
        }
        let mut chunks: Vec<String> = Vec::new();
        let mut current_chunk = String::new();
        let mut current_chunk_token_count = 0usize;
        for (sentence_token_count, sentence_text) in sentence_slices {
            if current_chunk.is_empty() {
                current_chunk = sentence_text;
                current_chunk_token_count = sentence_token_count;
                continue;
            }
            if current_chunk_token_count + sentence_token_count > safe_max_tokens {
                chunks.push(current_chunk.trim().to_string());
                current_chunk = sentence_text;
                current_chunk_token_count = sentence_token_count;
            } else {
                current_chunk = join_sentence_parts(&current_chunk, &sentence_text);
                current_chunk_token_count = self.count_text_tokens(&current_chunk);
            }
        }
        if !current_chunk.is_empty() {
            chunks.push(current_chunk.trim().to_string());
        }
        if chunks.len() > 1 {
            Ok(chunks)
        } else {
            Ok(vec![normalized_text])
        }
    }

    /// Upstream pause rule: ≤4 words → 0.40 s, else 0.24 s.
    pub fn estimate_inter_chunk_pause_seconds(&self, text_chunk: &str) -> f64 {
        let word_count = text_chunk.trim().split_whitespace().count();
        if word_count <= 4 {
            0.40
        } else {
            0.24
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_case(input: &str) -> String {
        normalize_tts_text(input)
    }

    #[test]
    fn english_spaces() {
        assert_eq!(run_case("This   is   a   test."), "This is a test.");
    }

    #[test]
    fn chinese_spaces() {
        assert_eq!(run_case("这 是　一 段  含有多种空白的文本。"), "这是一段含有多种空白的文本。");
    }

    #[test]
    fn mixed_spaces() {
        assert_eq!(run_case("这是Anthropic的npm包"), "这是 Anthropic 的 npm 包。");
        assert_eq!(run_case("今天update到v2.3.1了"), "今天 update 到 v2.3.1 了。");
        assert_eq!(run_case("处理app.js.map文件"), "处理 app.js.map 文件。");
    }

    #[test]
    fn protects_tokens() {
        assert_eq!(run_case("别把 .env、.npmrc、.gitignore 提交上去。"), "别把 .env、.npmrc、.gitignore 提交上去。");
        assert_eq!(run_case("index.d.ts 里也有同样的问题。"), "index.d.ts 里也有同样的问题。");
        assert_eq!(run_case("3.0.0-rc.1 还不能上生产。"), "3.0.0-rc.1 还不能上生产。");
        assert_eq!(
            run_case("仓库地址是 https://github.com/instructkr/claude-code"),
            "仓库地址是 https://github.com/instructkr/claude-code。"
        );
        assert_eq!(run_case("联系邮箱：ops+tts@example.ai"), "联系邮箱：ops+tts@example.ai。");
        assert_eq!(run_case("@Fried_rice 说这是 source map 暴露。"), "@Fried_rice 说这是 source map 暴露。");
        assert_eq!(run_case("去 r/singularity 看讨论。"), "去 r/singularity 看讨论。");
    }

    #[test]
    fn brackets_to_quotes() {
        assert_eq!(run_case("[S1]你好。[S2]收到。"), "\"S1\"你好。\"S2\"收到。");
        assert_eq!(run_case("请模仿 {whisper} 的语气说“别出声”。"), "请模仿 \"whisper\" 的语气说“别出声”。");
        assert_eq!(run_case("订单号：[AB-1234-XYZ]"), "订单号：\"AB-1234-XYZ\"。");
        assert_eq!(run_case("〖重磅〗《新品发布》——现在开始！"), "\"重磅\"《新品发布》。现在开始！");
        assert_eq!(run_case("【公告】今天 20:00 维护——预计 30 分钟。"), "\"公告\"今天20:00维护。预计30分钟。");
        assert_eq!(run_case("『特别提醒』「不要外传」"), "\"特别提醒\"\"不要外传\"。");
        assert_eq!(run_case("他说【重要通知】明天发布。"), "他说\"重要通知\"明天发布。");
    }

    #[test]
    fn flow_arrows_and_dashes() {
        assert_eq!(run_case("请求接入 -> 身份与策略判定 -> 域服务处理"), "请求接入，身份与策略判定，域服务处理。");
        assert_eq!(run_case("A->B"), "A，B。");
        assert_eq!(run_case("配置中心→推理编排→运行时执行"), "配置中心，推理编排，运行时执行。");
    }

    #[test]
    fn repeated_punctuation() {
        assert_eq!(run_case("真的假的？？？！！！"), "真的假的？！");
        assert_eq!(run_case("这个包把 app.js.map 也发上去了......太离谱了！！！"), "这个包把 app.js.map 也发上去了。太离谱了！");
        assert_eq!(
            run_case("【系统提示】请模仿{sad}低沉语气，说“今天下雨了……”"),
            "\"系统提示\"请模仿\"sad\"低沉语气，说“今天下雨了。”"
        );
    }

    #[test]
    fn markdown_and_lines() {
        assert_eq!(
            run_case("详情见 [release note](https://github.com/example/release)"),
            "详情见 release note https://github.com/example/release。"
        );
        assert_eq!(
            run_case("# I made a free open source app to help with markdown files"),
            "I made a free open source app to help with markdown files。"
        );
        assert_eq!(run_case("- 修复 .map 泄露\n- 发布 v2.3.1"), "修复 .map 泄露。发布 v2.3.1。");
        assert_eq!(run_case("第一行\n第二行\n第三行"), "第一行。第二行。第三行。");
        assert_eq!(run_case("1. 安装依赖\n2. 运行测试\n3. 发布 v2.3.1"), "安装依赖。运行测试。发布 v2.3.1。");
    }

    #[test]
    fn terminal_punctuation() {
        assert_eq!(run_case("今天发布"), "今天发布。");
        assert_eq!(run_case("他说\"你好\""), "他说\"你好\"。");
        assert_eq!(run_case("今天发布。"), "今天发布。");
        assert_eq!(run_case("第一行\n\n第二行"), "第一行。第二行。");
    }

    #[test]
    fn underscores() {
        assert_eq!(run_case("foo_bar"), "foo bar。");
        assert_eq!(run_case("中文_ABC"), "中文 ABC。");
        assert_eq!(run_case("关注@foo_bar"), "关注 @foo_bar。");
    }

    #[test]
    fn zero_width_url() {
        assert_eq!(run_case("详见 https://x.com/\u{200b}Safety"), "详见 https://x.com/Safety。");
    }

    #[test]
    fn idempotence() {
        for input in [
            "这是Anthropic的npm包",
            "【公告】今天 20:00 维护——预计 30 分钟。",
            "真的假的？？？！！！",
        ] {
            let once = run_case(input);
            let twice = run_case(&once);
            assert_eq!(once, twice, "not idempotent for {input:?}");
        }
    }

    #[test]
    fn upstream_full_golden_table() {
        // All 46 cases from upstream tts_robust_normalizer_single_script.py
        let vectors: &[(&str, &str)] = &[
        ("2026 年 3 月 31 日，安全研究员 Chaofan Shou (@Fried_rice) 发现 Anthropic 的 npm 包中暴露了 .map 文件，", "2026年3月31日，安全研究员 Chaofan Shou (@Fried_rice) 发现 Anthropic 的 npm 包中暴露了 .map 文件，"), // dot_map_sentence
        ("别把 .env、.npmrc、.gitignore 提交上去。", "别把 .env、.npmrc、.gitignore 提交上去。"), // dot_tokens
        ("请检查 bundle.min.js、package.json 和 processing_moss_tts.py。", "请检查 bundle.min.js、package.json 和 processing_moss_tts.py。"), // file_names
        ("index.d.ts 里也有同样的问题。", "index.d.ts 里也有同样的问题。"), // index_d_ts
        ("Bug 的讨论可以精确到 v2.3.1 (Build 15)。", "Bug 的讨论可以精确到 v2.3.1 (Build 15)。"), // version_build
        ("3.0.0-rc.1 还不能上生产。", "3.0.0-rc.1 还不能上生产。"), // version_rc
        ("fabric-api-0.91.3+1.20.2.jar 需要单独下载。", "fabric-api-0.91.3+1.20.2.jar 需要单独下载。"), // jar_name
        ("仓库地址是 https://github.com/instructkr/claude-code", "仓库地址是 https://github.com/instructkr/claude-code。"), // url
        ("联系邮箱：ops+tts@example.ai", "联系邮箱：ops+tts@example.ai。"), // email
        ("@Fried_rice 说这是 source map 暴露。", "@Fried_rice 说这是 source map 暴露。"), // mention
        ("去 r/singularity 看讨论。", "去 r/singularity 看讨论。"), // reddit
        ("#张雪峰#张雪峰[话题]#张雪峰事件", "#张雪峰#张雪峰[话题]#张雪峰事件。"), // hashtag_chain
        ("关注@biscuit0228_并转发#thetime_tbs", "关注 @biscuit0228_ 并转发 #thetime_tbs。"), // mention_hashtag_boundary
        ("[S1]你好。[S2]收到。", "\"S1\"你好。\"S2\"收到。"), // speaker_bracket
        ("请模仿 {whisper} 的语气说“别出声”。", "请模仿 \"whisper\" 的语气说“别出声”。"), // event_bracket
        ("订单号：[AB-1234-XYZ]", "订单号：\"AB-1234-XYZ\"。"), // order_bracket
        ("〖重磅〗《新品发布》——现在开始！", "\"重磅\"《新品发布》。现在开始！"), // struct_headline
        ("【公告】今天 20:00 维护——预计 30 分钟。", "\"公告\"今天20:00维护。预计30分钟。"), // struct_notice
        ("『特别提醒』「不要外传」", "\"特别提醒\"\"不要外传\"。"), // struct_quote_chain
        ("他说【重要通知】明天发布。", "他说\"重要通知\"明天发布。"), // struct_embedded_quote
        ("请求接入 -> 身份与策略判定 -> 域服务处理", "请求接入，身份与策略判定，域服务处理。"), // flow_arrow_chain
        ("A->B", "A，B。"), // flow_arrow_no_space
        ("配置中心→推理编排→运行时执行", "配置中心，推理编排，运行时执行。"), // flow_arrow_unicode
        ("我喜欢《哈姆雷特》这本书。", "我喜欢《哈姆雷特》这本书。"), // embedded_title
        ("真的假的？？？！！！", "真的假的？！"), // noise_qe
        ("这个包把 app.js.map 也发上去了......太离谱了！！！", "这个包把 app.js.map 也发上去了。太离谱了！"), // noise_ellipsis
        ("【系统提示】请模仿{sad}低沉语气，说“今天下雨了……”", "\"系统提示\"请模仿\"sad\"低沉语气，说“今天下雨了。”"), // noise_ellipsis_cn
        ("This   is   a   test.", "This is a test."), // english_spaces
        ("这 是　一 段  含有多种空白的文本。", "这是一段含有多种空白的文本。"), // chinese_spaces
        ("这是Anthropic的npm包", "这是 Anthropic 的 npm 包。"), // mixed_spaces_1
        ("今天update到v2.3.1了", "今天 update 到 v2.3.1 了。"), // mixed_spaces_2
        ("处理app.js.map文件", "处理 app.js.map 文件。"), // mixed_spaces_3
        ("foo_bar", "foo bar。"), // underscore_plain_1
        ("中文_ABC", "中文 ABC。"), // underscore_plain_2
        ("关注@foo_bar", "关注 @foo_bar。"), // underscore_protected_mention
        ("详情见 [release note](https://github.com/example/release)", "详情见 release note https://github.com/example/release。"), // markdown_link
        ("# I made a free open source app to help with markdown files", "I made a free open source app to help with markdown files。"), // markdown_heading
        ("- 修复 .map 泄露\n- 发布 v2.3.1", "修复 .map 泄露。发布 v2.3.1。"), // list_lines
        ("1. 安装依赖\n2. 运行测试\n3. 发布 v2.3.1", "安装依赖。运行测试。发布 v2.3.1。"), // numbered_lines
        ("第一行\n第二行\n第三行", "第一行。第二行。第三行。"), // newlines
        ("今天发布", "今天发布。"), // terminal_punct_plain
        ("他说\"你好\"", "他说\"你好\"。"), // terminal_punct_quoted
        ("今天发布。", "今天发布。"), // terminal_punct_existing
        ("第一行\n第二行。", "第一行。第二行。"), // terminal_punct_newlines
        ("第一行\n\n第二行", "第一行。第二行。"), // terminal_punct_blank_lines
        ("详见 https://x.com/​Safety", "详见 https://x.com/Safety。"), // zero_width_url
        ];
        for (input, expected) in vectors {
            let got = normalize_tts_text(input);
            assert_eq!(got.as_str(), *expected, "case input {input:?}");
            let twice = normalize_tts_text(&got);
            assert_eq!(twice, got, "idempotence for {input:?}");
        }
    }
}
