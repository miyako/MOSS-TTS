//! SentencePiece BPE tokenizer — a faithful port of sentencepiece v0.2.1
//! inference (`bpe_model.cc`, `normalizer.cc`, darts-clone double-array
//! lookup). Apache-2.0 upstream; this port keeps the exact algorithm.
//!
//! Semantics preserved:
//! - `Encode = SampleEncode(normalized, 0.0)` (deterministic greedy merging)
//! - user-defined symbols are frozen (never merged) and copied verbatim by
//!   the normalizer (PrefixMatcher wins over the charsmap trie)
//! - unknown characters map to `<unk>` (no byte fallback at inference)
//! - whitespace handling per NormalizerSpec (nmt_nfkc defaults)

use std::collections::BinaryHeap;
use std::collections::HashMap;

use crate::error::{Code, Error};

// ---------------------------------------------------------------------------
// Minimal protobuf wire reader (enough for ModelProto)
// ---------------------------------------------------------------------------

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn done(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn varint(&mut self) -> Result<u64, Error> {
        let mut value: u64 = 0;
        let mut shift = 0;
        loop {
            let byte = *self
                .data
                .get(self.pos)
                .ok_or_else(|| Error::new(Code::ModelLoadFailed, "truncated protobuf varint"))?;
            self.pos += 1;
            value |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
            if shift >= 64 {
                return Err(Error::new(Code::ModelLoadFailed, "malformed protobuf varint"));
            }
        }
    }

    fn bytes(&mut self) -> Result<&'a [u8], Error> {
        let length = self.varint()? as usize;
        if self.pos + length > self.data.len() {
            return Err(Error::new(Code::ModelLoadFailed, "truncated protobuf bytes"));
        }
        let slice = &self.data[self.pos..self.pos + length];
        self.pos += length;
        Ok(slice)
    }

    fn fixed32(&mut self) -> Result<f32, Error> {
        if self.pos + 4 > self.data.len() {
            return Err(Error::new(Code::ModelLoadFailed, "truncated protobuf fixed32"));
        }
        let value = f32::from_le_bytes(self.data[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceType {
    Normal,
    Unknown,
    Control,
    UserDefined,
    Unused,
    Byte,
}

impl PieceType {
    fn from_i32(value: i32) -> PieceType {
        match value {
            2 => PieceType::Unknown,
            3 => PieceType::Control,
            4 => PieceType::UserDefined,
            5 => PieceType::Unused,
            6 => PieceType::Byte,
            _ => PieceType::Normal,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Piece {
    pub piece: Vec<u8>,
    pub score: f32,
    pub kind: PieceType,
}

struct NormalizerSpec {
    add_dummy_prefix: bool,
    remove_extra_whitespaces: bool,
    escape_whitespaces: bool,
    charsmap: CharsMap,
}

// ---------------------------------------------------------------------------
// Precompiled charsmap: darts-clone trie + NUL-delimited replacement blob
// ---------------------------------------------------------------------------

struct CharsMap {
    trie: Vec<u32>,
    normalized: Vec<u8>,
}

impl CharsMap {
    fn decode(blob: &[u8]) -> Result<CharsMap, Error> {
        if blob.len() <= 4 {
            return Err(Error::new(Code::ModelLoadFailed, "normalization rule blob is broken"));
        }
        let trie_size = u32::from_le_bytes(blob[0..4].try_into().unwrap()) as usize;
        if trie_size >= blob.len() || trie_size < 1024 || trie_size & 0x3ff != 0 {
            return Err(Error::new(Code::ModelLoadFailed, "trie data size is invalid"));
        }
        let trie_bytes = &blob[4..4 + trie_size];
        if trie_bytes.len() % 4 != 0 {
            return Err(Error::new(Code::ModelLoadFailed, "trie data is not a multiple of 4"));
        }
        let trie = trie_bytes
            .chunks_exact(4)
            .map(|unit| u32::from_le_bytes(unit.try_into().unwrap()))
            .collect();
        let normalized = blob[4 + trie_size..].to_vec();
        if normalized.is_empty() || *normalized.last().unwrap() != 0 {
            return Err(Error::new(Code::ModelLoadFailed, "normalized block must be null terminated"));
        }
        Ok(CharsMap { trie, normalized })
    }

    #[inline]
    fn unit_has_leaf(unit: u32) -> bool {
        (unit >> 8) & 1 == 1
    }

    #[inline]
    fn unit_value(unit: u32) -> u32 {
        unit & ((1u32 << 31) - 1)
    }

    #[inline]
    fn unit_label(unit: u32) -> u32 {
        unit & ((1u32 << 31) | 0xff)
    }

    #[inline]
    fn unit_offset(unit: u32) -> u32 {
        (unit >> 10) << ((unit & (1u32 << 9)) >> 6)
    }

    /// darts-clone `commonPrefixSearch`: all (length, value) pairs for keys
    /// that are prefixes of `input`.
    fn common_prefix_search(&self, input: &[u8]) -> Vec<(usize, u32)> {
        let mut results = Vec::new();
        if self.trie.is_empty() {
            return results;
        }
        let mut node_pos: usize = 0;
        let mut unit = self.trie[0];
        node_pos ^= CharsMap::unit_offset(unit) as usize;
        for (index, byte) in input.iter().enumerate() {
            node_pos ^= *byte as usize;
            if node_pos >= self.trie.len() {
                return results;
            }
            unit = self.trie[node_pos];
            if CharsMap::unit_label(unit) != *byte as u32 {
                return results;
            }
            node_pos ^= CharsMap::unit_offset(unit) as usize;
            if CharsMap::unit_has_leaf(unit) {
                if node_pos >= self.trie.len() {
                    return results;
                }
                let value = CharsMap::unit_value(self.trie[node_pos]);
                results.push((index + 1, value));
            }
        }
        results
    }

    /// Longest match at the start of `input`: (replacement bytes, consumed).
    fn longest_match<'b>(&'b self, input: &[u8]) -> Option<(&'b [u8], usize)> {
        let mut longest_length = 0usize;
        let mut longest_value = 0u32;
        for (length, value) in self.common_prefix_search(input) {
            if longest_length == 0 || length > longest_length {
                longest_length = length;
                longest_value = value;
            }
        }
        if longest_length == 0 || longest_length > input.len() || longest_value as usize >= self.normalized.len() {
            return None;
        }
        let start = longest_value as usize;
        let end = self.normalized[start..]
            .iter()
            .position(|&byte| byte == 0)
            .map(|offset| start + offset)
            .unwrap_or(self.normalized.len());
        Some((&self.normalized[start..end], longest_length))
    }
}

// ---------------------------------------------------------------------------
// Normalizer (normalizer.cc Normalize + NormalizePrefix)
// ---------------------------------------------------------------------------

/// Decode one UTF-8 character strictly. Returns (char_bytes, char_len) on
/// success, None when malformed (caller consumes 1 byte, emits U+FFFD).
fn decode_utf8(input: &[u8]) -> Option<(&[u8], usize)> {
    if input.is_empty() {
        return None;
    }
    let first = input[0];
    let (len, min, mut cp): (usize, u32, u32) = match first {
        0x00..=0x7f => (1, 0, first as u32),
        0xc2..=0xdf => (2, 0x80, (first & 0x1f) as u32),
        0xe0..=0xef => (3, 0x800, (first & 0x0f) as u32),
        0xf0..=0xf4 => (4, 0x10000, (first & 0x07) as u32),
        _ => return None,
    };
    if input.len() < len {
        return None;
    }
    for &continuation in &input[1..len] {
        if continuation & 0xc0 != 0x80 {
            return None;
        }
        cp = (cp << 6) | (continuation & 0x3f) as u32;
    }
    if cp < min || (0xd800..=0xdfff).contains(&cp) || cp > 0x10_ffff {
        return None;
    }
    Some((&input[..len], len))
}

pub struct Tokenizer {
    pieces: Vec<Piece>,
    piece_to_id: HashMap<Vec<u8>, u32>,
    unk_id: u32,
    /// ids of the 256 `<0xNN>` byte pieces, empty when the model has no
    /// byte fallback (valid models have either none or all 256).
    byte_piece_ids: Vec<u32>,
    user_defined: Vec<Vec<u8>>,
    spec: NormalizerSpec,
}

const SPACE_SYMBOL: &[u8] = "\u{2581}".as_bytes(); // ▁
const REPLACEMENT_CHAR: &[u8] = "\u{fffd}".as_bytes();

impl Tokenizer {
    pub fn load(model_bytes: &[u8]) -> Result<Tokenizer, Error> {
        let mut reader = Reader::new(model_bytes);
        let mut pieces: Vec<Piece> = Vec::new();
        let mut charsmap_blob: Option<&[u8]> = None;
        let mut spec_flags = (true, true, true); // add_dummy, remove_extra, escape
        let mut seen_flags = (false, false, false);
        while !reader.done() {
            let tag = reader.varint()?;
            let (field, wire) = (tag >> 3, tag & 7);
            match (field, wire) {
                (1, 2) => {
                    let message = reader.bytes()?;
                    let mut inner = Reader::new(message);
                    let mut piece = Vec::new();
                    let mut score = 0.0f32;
                    let mut kind = PieceType::Normal;
                    while !inner.done() {
                        let inner_tag = inner.varint()?;
                        match ((inner_tag >> 3), inner_tag & 7) {
                            (1, 2) => piece = inner.bytes()?.to_vec(),
                            (2, 5) => score = inner.fixed32()?,
                            (3, 0) => kind = PieceType::from_i32(inner.varint()? as i32),
                            (_, 0) => {
                                inner.varint()?;
                            }
                            (_, 1) => {
                                inner.pos += 8;
                            }
                            (_, 2) => {
                                inner.bytes()?;
                            }
                            (_, 5) => {
                                inner.pos += 4;
                            }
                            _ => return Err(Error::new(Code::ModelLoadFailed, "unsupported wire type in piece")),
                        }
                    }
                    if piece.is_empty() {
                        return Err(Error::new(Code::ModelLoadFailed, "empty piece in model"));
                    }
                    pieces.push(Piece { piece, score, kind });
                }
                (3, 2) => {
                    let message = reader.bytes()?;
                    let mut inner = Reader::new(message);
                    while !inner.done() {
                        let inner_tag = inner.varint()?;
                        match ((inner_tag >> 3), inner_tag & 7) {
                            (2, 2) => charsmap_blob = Some(inner.bytes()?),
                            (3, 0) => {
                                spec_flags.0 = inner.varint()? != 0;
                                seen_flags.0 = true;
                            }
                            (4, 0) => {
                                spec_flags.1 = inner.varint()? != 0;
                                seen_flags.1 = true;
                            }
                            (5, 0) => {
                                spec_flags.2 = inner.varint()? != 0;
                                seen_flags.2 = true;
                            }
                            (_, 0) => {
                                inner.varint()?;
                            }
                            (_, 2) => {
                                inner.bytes()?;
                            }
                            (_, 5) => {
                                inner.pos += 4;
                            }
                            (_, 1) => {
                                inner.pos += 8;
                            }
                            _ => return Err(Error::new(Code::ModelLoadFailed, "unsupported wire type in normalizer spec")),
                        }
                    }
                }
                (2, 2) => {
                    reader.bytes()?; // trainer_spec: ignored at inference
                }
                (_, 0) => {
                    reader.varint()?;
                }
                (_, 2) => {
                    reader.bytes()?;
                }
                (_, 5) => {
                    reader.pos += 4;
                }
                (_, 1) => {
                    reader.pos += 8;
                }
                _ => return Err(Error::new(Code::ModelLoadFailed, "unsupported wire type in model proto")),
            }
        }
        if pieces.is_empty() {
            return Err(Error::new(Code::ModelLoadFailed, "model has no pieces"));
        }
        let charsmap = CharsMap::decode(charsmap_blob.ok_or_else(|| {
            Error::new(Code::ModelLoadFailed, "model is missing precompiled charsmap")
        })?)?;
        let mut piece_to_id = HashMap::with_capacity(pieces.len());
        let mut user_defined = Vec::new();
        let mut unk_id = u32::MAX;
        for (index, entry) in pieces.iter().enumerate() {
            let index = index as u32;
            match entry.kind {
                PieceType::Unknown => {
                    if unk_id != u32::MAX {
                        return Err(Error::new(Code::ModelLoadFailed, "multiple unknown pieces"));
                    }
                    unk_id = index;
                }
                PieceType::Control => {}
                PieceType::Normal | PieceType::UserDefined | PieceType::Unused | PieceType::Byte => {
                    piece_to_id.entry(entry.piece.clone()).or_insert(index);
                }
            }
            if entry.kind == PieceType::UserDefined {
                user_defined.push(entry.piece.clone());
            }
        }
        if unk_id == u32::MAX {
            return Err(Error::new(Code::ModelLoadFailed, "model has no unknown piece"));
        }
        // Byte pieces (<0x00>..<0xFF>): a valid model has either none or all
        // 256 (enforced by SP's InitializePieces for byte_fallback models).
        let byte_piece_ids: Vec<u32> = (0..256u32)
            .map(|byte| {
                let text = format!("<0x{byte:02X}>");
                piece_to_id.get(text.as_bytes()).copied().unwrap_or(u32::MAX)
            })
            .collect();
        let byte_fallback = byte_piece_ids.iter().all(|&id| id != u32::MAX);
        let byte_piece_ids = if byte_fallback { byte_piece_ids } else { Vec::new() };
        Ok(Tokenizer {
            pieces,
            piece_to_id,
            unk_id,
            byte_piece_ids,
            user_defined,
            spec: NormalizerSpec {
                add_dummy_prefix: spec_flags.0,
                remove_extra_whitespaces: spec_flags.1,
                escape_whitespaces: spec_flags.2,
                charsmap,
            },
        })
    }

    pub fn unk_id(&self) -> u32 {
        self.unk_id
    }

    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// PrefixMatcher over user-defined symbols: longest symbol that is a
    /// prefix of `input`; None consumes one UTF-8 character.
    fn match_user_defined<'b>(&'b self, input: &[u8]) -> Option<(usize, &'b [u8])> {
        let mut best: Option<(usize, &'b [u8])> = None;
        for symbol in &self.user_defined {
            if input.len() >= symbol.len() && &input[..symbol.len()] == symbol.as_slice() {
                if best.map_or(true, |(length, _)| symbol.len() > length) {
                    best = Some((symbol.len(), symbol.as_slice()));
                }
            }
        }
        best
    }

    /// Normalizer::NormalizePrefix: (replacement, consumed_bytes).
    fn normalize_prefix<'b>(&'b self, input: &'b [u8]) -> (&'b [u8], usize) {
        if input.is_empty() {
            return (&[], 0);
        }
        if let Some((matched_len, matched)) = self.match_user_defined(input) {
            return (matched, matched_len);
        }
        if let Some((replacement, consumed)) = self.spec.charsmap.longest_match(input) {
            return (replacement, consumed);
        }
        match decode_utf8(input) {
            Some((bytes, len)) => (bytes, len),
            None => (REPLACEMENT_CHAR, 1),
        }
    }

    /// SentencePieceProcessor::Encode normalization stage.
    pub fn normalize(&self, input: &str) -> Vec<u8> {
        let mut input = input.as_bytes();
        let mut normalized: Vec<u8> = Vec::with_capacity(input.len() * 3);
        let mut consumed_total = 0usize;

        // Ignores heading space (via prefix normalization producing " ").
        if self.spec.remove_extra_whitespaces {
            while !input.is_empty() {
                let (replacement, consumed) = self.normalize_prefix(input);
                if replacement != b" " {
                    break;
                }
                input = &input[consumed..];
                consumed_total += consumed;
            }
        }
        if input.is_empty() {
            return normalized;
        }

        let escape = self.spec.escape_whitespaces;
        let push_space = |normalized: &mut Vec<u8>| {
            if escape {
                normalized.extend_from_slice(SPACE_SYMBOL);
            } else {
                normalized.push(b' ');
            }
        };

        if self.spec.add_dummy_prefix {
            push_space(&mut normalized);
        }

        let mut is_prev_space = self.spec.remove_extra_whitespaces;
        while !input.is_empty() {
            let (replacement, consumed) = self.normalize_prefix(input);
            let mut sp = replacement;
            // Removes heading spaces if the previous piece ended with whitespace.
            while is_prev_space && sp.first() == Some(&b' ') {
                sp = &sp[1..];
            }
            if !sp.is_empty() {
                for &byte in sp {
                    if escape && byte == b' ' {
                        normalized.extend_from_slice(SPACE_SYMBOL);
                    } else {
                        normalized.push(byte);
                    }
                }
                is_prev_space = sp.last() == Some(&b' ');
            }
            input = &input[consumed..];
            let _ = consumed_total;
            if !self.spec.remove_extra_whitespaces {
                is_prev_space = false;
            }
        }

        // Ignores trailing space.
        if self.spec.remove_extra_whitespaces {
            let space = if escape { SPACE_SYMBOL } else { b" " };
            while normalized.len() >= space.len() && &normalized[normalized.len() - space.len()..] == space {
                let new_length = normalized.len() - space.len();
                normalized.truncate(new_length);
            }
        }
        normalized
    }

    /// Lookup including reserved pieces: unknown piece maps to unk_id.
    pub fn piece_to_id(&self, piece: &[u8]) -> u32 {
        self.piece_to_id.get(piece).copied().unwrap_or(self.unk_id)
    }

    fn is_reserved_id(&self, id: u32) -> bool {
        matches!(self.pieces[id as usize].kind, PieceType::Unknown | PieceType::Control)
    }

    fn get_score(&self, id: u32) -> f32 {
        self.pieces[id as usize].score
    }

    /// bpe::Model::SampleEncode(normalized, 0.0) — deterministic merges.
    fn sample_encode(&self, normalized: &[u8]) -> Vec<(Vec<u8>, u32)> {
        if normalized.is_empty() {
            return Vec::new();
        }
        // Initial symbols: longest user-defined prefix match, else one char.
        #[derive(Clone)]
        struct Symbol {
            prev: i32,
            next: i32,
            freeze: bool,
            piece: (usize, usize), // (start, len) into the normalized buffer
        }
        let mut symbols: Vec<Symbol> = Vec::with_capacity(normalized.len());
        let mut rest = normalized;
        let mut offset = 0usize;
        while !rest.is_empty() {
            let (matched_len, freeze) = match self.match_user_defined(rest) {
                Some((length, _)) => (length, true),
                None => match decode_utf8(rest) {
                    Some((_, len)) => (len, false),
                    None => (1, false), // malformed byte consumed one at a time
                },
            };
            symbols.push(Symbol {
                prev: if symbols.is_empty() { -1 } else { (symbols.len() - 1) as i32 },
                next: 0, // fixed below
                freeze,
                piece: (offset, matched_len),
            });
            let last = symbols.len() - 1;
            if last > 0 {
                symbols[last - 1].next = last as i32;
            }
            offset += matched_len;
            rest = &rest[matched_len..];
        }
        if symbols.is_empty() {
            return Vec::new();
        }
        let last_index = symbols.len() - 1;
        symbols[last_index].next = -1;

        #[derive(Clone)]
        struct MergeCandidate {
            score: f32,
            left: u32,
            right: i32,
            size: usize,
        }
        impl PartialEq for MergeCandidate {
            fn eq(&self, other: &Self) -> bool {
                self.cmp(other) == std::cmp::Ordering::Equal
            }
        }
        impl Eq for MergeCandidate {}
        impl PartialOrd for MergeCandidate {
            fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }
        impl Ord for MergeCandidate {
            fn cmp(&self, other: &Self) -> std::cmp::Ordering {
                use std::cmp::Ordering;
                // Max-heap: higher score first; tie -> smaller left index.
                self.score
                    .partial_cmp(&other.score)
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| other.left.cmp(&self.left))
            }
        }

        let mut agenda: BinaryHeap<MergeCandidate> = BinaryHeap::new();
        let piece_bytes = |symbols: &[Symbol], index: i32| -> Vec<u8> {
            let symbol = &symbols[index as usize];
            normalized[symbol.piece.0..symbol.piece.0 + symbol.piece.1].to_vec()
        };

        // Lookup all bigrams.
        if symbols.len() > 1 {
            for left in 0..symbols.len() - 1 {
                let right = left + 1;
                if symbols[left].freeze || symbols[right].freeze {
                    continue;
                }
                let mut piece = piece_bytes(&symbols, left as i32);
                let right_piece = piece_bytes(&symbols, right as i32);
                piece.extend_from_slice(&right_piece);
                let id = self.piece_to_id(&piece);
                if id == self.unk_id || self.is_reserved_id(id) {
                    continue;
                }
                agenda.push(MergeCandidate {
                    score: self.get_score(id),
                    left: left as u32,
                    right: right as i32,
                    size: piece.len(),
                });
            }
        }

        // Main merge loop (alpha == 0, no dropout).
        while let Some(top) = agenda.pop() {
            let left = top.left as usize;
            let right = top.right as usize;
            if left >= symbols.len() || right >= symbols.len() {
                continue;
            }
            // Pop stale entries.
            if symbols[left].piece.1 == 0 || symbols[right].piece.1 == 0 {
                continue;
            }
            if symbols[left].piece.1 + symbols[right].piece.1 != top.size {
                continue;
            }
            // Merge: extend left piece over right.
            symbols[left].piece.1 += symbols[right].piece.1;
            let right_next = symbols[right].next;
            symbols[left].next = right_next;
            if right_next >= 0 {
                symbols[right_next as usize].prev = left as i32;
            }
            symbols[right].piece.1 = 0;
            symbols[right].piece.0 = 0;

            // New pairs around the merged symbol.
            let mut maybe_add = |left_index: i32, right_index: i32| {
                if left_index == -1 || right_index == -1 {
                    return;
                }
                let left_symbol = &symbols[left_index as usize];
                let right_symbol = &symbols[right_index as usize];
                if left_symbol.freeze || right_symbol.freeze {
                    return;
                }
                if left_symbol.piece.1 == 0 || right_symbol.piece.1 == 0 {
                    return;
                }
                let mut piece = Vec::with_capacity(left_symbol.piece.1 + right_symbol.piece.1);
                piece.extend_from_slice(
                    &normalized[left_symbol.piece.0..left_symbol.piece.0 + left_symbol.piece.1],
                );
                piece.extend_from_slice(
                    &normalized[right_symbol.piece.0..right_symbol.piece.0 + right_symbol.piece.1],
                );
                let id = self.piece_to_id(&piece);
                if id == self.unk_id || self.is_reserved_id(id) {
                    return;
                }
                agenda.push(MergeCandidate {
                    score: self.get_score(id),
                    left: left_index as u32,
                    right: right_index,
                    size: piece.len(),
                });
            };
            let prev = symbols[left].prev;
            let next = symbols[left].next;
            maybe_add(prev, left as i32);
            maybe_add(left as i32, next);
        }

        // Walk the merged symbol list and emit ids.
        let mut output: Vec<(Vec<u8>, u32)> = Vec::new();
        let mut index: i32 = 0;
        while index != -1 {
            let symbol = &symbols[index as usize];
            if symbol.piece.1 > 0 {
                let piece = normalized[symbol.piece.0..symbol.piece.0 + symbol.piece.1].to_vec();
                let id = self.piece_to_id(&piece);
                output.push((piece, id));
            }
            index = symbols[index as usize].next;
        }
        output
    }

    /// Full encode: normalize then BPE, returning token ids. Unknown pieces
    /// decompose into `<0xNN>` byte pieces when the model enables fallback.
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let normalized = self.normalize(text);
        self.sample_encode(&normalized)
            .into_iter()
            .flat_map(|(piece, id)| {
                if id == self.unk_id && !self.byte_piece_ids.is_empty() {
                    piece.iter().map(|&byte| self.byte_piece_ids[byte as usize]).collect::<Vec<_>>()
                } else {
                    vec![id]
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn tokenizer() -> Tokenizer {
        // Committed fixture; resolved relative to the crate for any host OS.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("test-assets/tokenizer.model");
        let bytes = std::fs::read(&path).expect("tokenizer model present");
        Tokenizer::load(&bytes).expect("tokenizer loads")
    }

    #[test]
    fn basic_encode() {
        let tokenizer = tokenizer();
        // ▁Hello → "▁Hello" should be a single frequent piece or split;
        // assert determinism and unk-free behavior for plain ASCII.
        let ids = tokenizer.encode("Hello, world!");
        assert!(!ids.is_empty());
        assert!(ids.iter().all(|&id| id != tokenizer.unk_id()), "plain ASCII should not produce unk");
    }

    #[test]
    fn whitespace_handling() {
        let tokenizer = tokenizer();
        let ids_a = tokenizer.encode("hello world");
        let ids_b = tokenizer.encode("  hello   world  ");
        assert_eq!(ids_a, ids_b, "extra whitespace is collapsed");
        let ids_c = tokenizer.encode("helloworld");
        assert_ne!(ids_a, ids_c);
    }

    #[test]
    fn cjk_encode() {
        let tokenizer = tokenizer();
        let ids = tokenizer.encode("你好，世界。");
        assert!(!ids.is_empty());
        assert!(ids.iter().all(|&id| id != tokenizer.unk_id()), "common CJK should be covered");
    }

    #[test]
    fn unknown_falls_back_to_byte_pieces() {
        let tokenizer = tokenizer();
        assert!(!tokenizer.byte_piece_ids.is_empty(), "model has byte fallback");
        // A private-use rune is not in the vocabulary; it must decompose into
        // its UTF-8 bytes as <0xNN> pieces (U+E0030 → F3 A0 80 B0), preceded
        // by the escaped dummy prefix ▁.
        let ids = tokenizer.encode("\u{e0030}");
        let mut expected = vec![tokenizer.piece_to_id(SPACE_SYMBOL)];
        expected.extend(
            "\u{e0030}".as_bytes().iter().map(|&byte| tokenizer.byte_piece_ids[byte as usize]),
        );
        assert_eq!(ids, expected);
    }

    #[test]
    fn golden_vectors_match_sentencepiece() {
        let tokenizer = tokenizer();
        // Generated by python3 sentencepiece 0.2.1 with this exact model.
        let vectors: &[(&str, &[u32])] = &[
        ("Hello, world!", &[7026, 10364, 1177, 11449]),
        ("hello world", &[341, 4005, 1177]),
        ("  hello   world  ", &[341, 4005, 1177]),
        ("你好，世界。", &[3985, 10445, 10364, 1260, 10382]),
        ("The quick brown fox jumps over the lazy dog.", &[453, 2234, 824, 732, 860, 10403, 4301, 10363, 722, 280, 765, 2440, 4538, 10380]),
        ("Text with 123 numbers and symbols @#$%!", &[2427, 980, 404, 3433, 10386, 4366, 311, 6514, 9862, 10363, 10356, 12704, 14068, 11252, 10903, 11449]),
        (" Mixed CASE Text WiTh  spaces ", &[435, 4363, 316, 434, 8075, 10529, 2427, 980, 400, 10362, 10415, 10365, 716, 2644]),
        ("日本語のテキストです。これはテストです。", &[10356, 2307, 15401, 12321, 15115, 15225, 13938, 14110, 12574, 12874, 10382, 13051, 13299, 12962, 15115, 13938, 14110, 12574, 12874, 10382]),
        ("line1\nline2\ttabbed", &[2144, 10385, 2144, 10384, 471, 10379, 3919]),
        ("emoji 🎉👍 test", &[1393, 10360, 766, 10356, 255, 174, 157, 152, 255, 174, 160, 156, 2422]),
        ("café naïve résumé", &[3420, 10375, 10615, 813, 14592, 323, 354, 3815, 544, 10615]),
        ("quote \"quoted\" and 'single'", &[3481, 846, 975, 335, 316, 10584, 311, 4797, 10363, 287, 331, 10388]),
        ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", &[273, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359, 10359]),
        ("Hello.", &[7026, 10380]),
        ("举头望明月，低头思故乡。", &[10356, 11155, 10554, 10798, 10563, 10672, 10364, 9979, 10670, 10980, 11686, 10382]),
        ("ţø耂測試", &[10356, 212, 178, 11776, 247, 143, 145, 245, 199, 187, 16116]),
        ];
        for (text, expected) in vectors {
            let got = tokenizer.encode(text);
            assert_eq!(
                got.len(),
                expected.len(),
                "length mismatch for {text:?}: got {got:?}, want {expected:?}"
            );
            for (index, (g, e)) in got.iter().zip(expected.iter()).enumerate() {
                assert_eq!(g, e, "id mismatch at {index} for {text:?}");
            }
        }
    }
}
