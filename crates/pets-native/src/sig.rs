//! Byte-signature patterns, address parsing and an ordered signature table (pure logic).
//!
//! A pattern is written as space-separated hexadecimal bytes, e.g.
//! `"48 8B 05 ?? ?? ?? ?? E8"`. Each token is exactly two characters; each character is a hex
//! digit or `?`. Full wildcards are `??`; half-byte wildcards are also supported (`?A` matches
//! any byte whose low nibble is `A`, `A?` matches any byte whose high nibble is `A`).
//!
//! Patterns longer than [`MAX_PATTERN_LEN`] bytes, empty patterns and all-wildcard patterns are
//! rejected at parse time. Matching allows overlapping hits and reports ascending offsets.

use std::fmt;
use std::str::FromStr;

/// Maximum supported pattern length, in bytes.
pub const MAX_PATTERN_LEN: usize = 4096;

/// Error returned when parsing a signature pattern fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternError {
    /// The input contained no tokens (empty or whitespace only).
    Empty,
    /// A token was not two characters long or contained a character other than hex/`?`.
    InvalidByte(String),
    /// Every byte in the pattern was a wildcard (`mask == 0`), which would match everywhere.
    AllWildcard,
    /// The pattern has more than [`MAX_PATTERN_LEN`] bytes.
    TooLong(usize),
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatternError::Empty => f.write_str("empty pattern"),
            PatternError::InvalidByte(tok) => write!(f, "invalid pattern token: {tok:?}"),
            PatternError::AllWildcard => f.write_str("pattern consists only of wildcards"),
            PatternError::TooLong(n) => write!(f, "pattern too long: {n} bytes (max {MAX_PATTERN_LEN})"),
        }
    }
}

impl std::error::Error for PatternError {}

/// A compiled byte pattern: one `(value, mask)` pair per byte, where `mask` selects the bits
/// that must equal `value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    bytes: Vec<u8>,
    masks: Vec<u8>,
}

impl Pattern {
    /// Parse a pattern from a hex string (see the module docs for the grammar).
    pub fn parse(s: &str) -> Result<Self, PatternError> {
        let mut bytes = Vec::new();
        let mut masks = Vec::new();
        for tok in s.split_whitespace() {
            if bytes.len() >= MAX_PATTERN_LEN {
                return Err(PatternError::TooLong(bytes.len() + 1));
            }
            let t = tok.as_bytes();
            if t.len() != 2 {
                return Err(PatternError::InvalidByte(tok.to_string()));
            }
            let (hi_v, hi_m) = parse_nibble(t[0], tok)?;
            let (lo_v, lo_m) = parse_nibble(t[1], tok)?;
            // Both nibbles were wildcards: `??` -> mask 0x00.
            // Upper nibble wildcard (`?A`): mask 0x0F. Lower nibble wildcard (`A?`): mask 0xF0.
            let (value, mask) = match (hi_m, lo_m) {
                (0xFF, 0xFF) => ((hi_v << 4) | lo_v, 0xFF),
                (0xF0, 0xF0) => ((hi_v << 4) | lo_v, 0xFF),
                (0x00, 0xF0) => (lo_v, 0x0F),
                (0xF0, 0x00) => (hi_v << 4, 0xF0),
                _ => (0, 0),
            };
            bytes.push(value);
            masks.push(mask);
        }
        if bytes.is_empty() {
            return Err(PatternError::Empty);
        }
        if masks.iter().all(|&m| m == 0) {
            return Err(PatternError::AllWildcard);
        }
        Ok(Self { bytes, masks })
    }

    /// Length of the pattern in bytes.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Always `false`; a parsed pattern has at least one constrained byte.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Whether the pattern matches `haystack` starting at `offset` (no bounds check beyond
    /// returning `false` when the window does not fit).
    pub fn matches_at(&self, haystack: &[u8], offset: usize) -> bool {
        let Some(end) = offset.checked_add(self.bytes.len()) else {
            return false;
        };
        if end > haystack.len() || self.bytes.is_empty() {
            return false;
        }
        let window = &haystack[offset..end];
        self.bytes
            .iter()
            .zip(self.masks.iter())
            .zip(window.iter())
            .all(|((v, m), &b)| (b & m) == *v)
    }

    /// Offset of the first match in `haystack`, if any. An empty pattern never matches.
    pub fn find_first(&self, haystack: &[u8]) -> Option<usize> {
        if self.is_empty() || haystack.len() < self.len() {
            return None;
        }
        let last = haystack.len() - self.len();
        (0..=last).find(|&i| self.matches_at(haystack, i))
    }

    /// All match offsets in ascending order, allowing overlapping hits, capped at `limit`
    /// (`limit == 0` yields an empty vector). An empty pattern never matches.
    pub fn find_all(&self, haystack: &[u8], limit: usize) -> Vec<usize> {
        let mut hits = Vec::new();
        if limit == 0 || self.is_empty() || haystack.len() < self.len() {
            return hits;
        }
        let last = haystack.len() - self.len();
        for i in 0..=last {
            if self.matches_at(haystack, i) {
                hits.push(i);
                if hits.len() >= limit {
                    break;
                }
            }
        }
        hits
    }
}

impl FromStr for Pattern {
    type Err = PatternError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Pattern::parse(s)
    }
}

/// Returns `(nibble_value, nibble_mask)` for one token character.
fn parse_nibble(c: u8, tok: &str) -> Result<(u8, u8), PatternError> {
    match c {
        b'?' => Ok((0, 0)),
        b'0'..=b'9' => Ok((c - b'0', 0xF0)),
        b'a'..=b'f' => Ok((c - b'a' + 10, 0xF0)),
        b'A'..=b'F' => Ok((c - b'A' + 10, 0xF0)),
        _ => Err(PatternError::InvalidByte(tok.to_string())),
    }
}

/// Error returned by [`parse_addr`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddrError {
    /// Empty (or whitespace-only) input.
    Empty,
    /// Input was not a valid decimal or `0x`-prefixed hexadecimal 64-bit address.
    Invalid(String),
}

impl fmt::Display for AddrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddrError::Empty => f.write_str("empty address"),
            AddrError::Invalid(s) => write!(f, "invalid address: {s:?}"),
        }
    }
}

impl std::error::Error for AddrError {}

/// Parse an address written in decimal (`"83139344"`) or `0x`/`0X` hexadecimal
/// (`"0x04F95310"`). Surrounding whitespace is ignored.
pub fn parse_addr(s: &str) -> Result<u64, AddrError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(AddrError::Empty);
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AddrError::Invalid(s.to_string()));
        }
        u64::from_str_radix(hex, 16).map_err(|_| AddrError::Invalid(s.to_string()))
    } else {
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AddrError::Invalid(s.to_string()));
        }
        s.parse::<u64>().map_err(|_| AddrError::Invalid(s.to_string()))
    }
}

/// Ordered `name -> Pattern` table that preserves insertion order for deterministic iteration.
#[derive(Clone, Debug, Default)]
pub struct SigTable {
    entries: Vec<(String, Pattern)>,
}

impl SigTable {
    /// Empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace `name`. On replacement the original position is kept and the previous
    /// pattern is returned; `None` means the name was new and appended.
    pub fn insert(&mut self, name: impl Into<String>, pattern: Pattern) -> Option<Pattern> {
        let name = name.into();
        if let Some(slot) = self.entries.iter_mut().find(|(n, _)| *n == name) {
            return Some(std::mem::replace(&mut slot.1, pattern));
        }
        self.entries.push((name, pattern));
        None
    }

    /// Look up a pattern by name.
    pub fn get(&self, name: &str) -> Option<&Pattern> {
        self.entries.iter().find(|(n, _)| n == name).map(|(_, p)| p)
    }

    /// Iterate `(name, pattern)` pairs in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Pattern)> {
        self.entries.iter().map(|(n, p)| (n.as_str(), p))
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_simple() {
        let p = Pattern::parse("48 8B 05 ?? ?? ?? ?? E8").unwrap();
        assert_eq!(p.len(), 8);
        assert_eq!(p, "48 8b 05 ?? ?? ?? ?? e8".parse::<Pattern>().unwrap());
        assert_eq!(p.find_first(&[0, 0x48, 0x8B, 0x05, 1, 2, 3, 4, 0xE8, 0]), Some(1));
    }

    #[test]
    fn parse_lower_and_upper_hex() {
        let a = Pattern::parse("0f 1a FF").unwrap();
        let b = Pattern::parse("0F 1A ff").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn reject_empty() {
        assert_eq!(Pattern::parse(""), Err(PatternError::Empty));
        assert_eq!(Pattern::parse("   \t "), Err(PatternError::Empty));
    }

    #[test]
    fn reject_invalid_tokens() {
        assert!(matches!(Pattern::parse("4 8b"), Err(PatternError::InvalidByte(_))));
        assert!(matches!(Pattern::parse("4G"), Err(PatternError::InvalidByte(_))));
        assert!(matches!(Pattern::parse("488B"), Err(PatternError::InvalidByte(_))));
        assert!(matches!(Pattern::parse("48 ZZ"), Err(PatternError::InvalidByte(_))));
        assert!(matches!(Pattern::parse("48 0x8B"), Err(PatternError::InvalidByte(_))));
    }

    #[test]
    fn reject_all_wildcard() {
        assert_eq!(Pattern::parse("?? ??"), Err(PatternError::AllWildcard));
        assert_eq!(Pattern::parse("?"), Err(PatternError::InvalidByte("?".to_string())));
        assert_eq!(Pattern::parse("?A ??"), Ok(Pattern::parse("?A ??").unwrap()));
    }

    #[test]
    fn reject_too_long() {
        let s = vec!["00"; MAX_PATTERN_LEN + 1].join(" ");
        assert_eq!(Pattern::parse(&s), Err(PatternError::TooLong(MAX_PATTERN_LEN + 1)));
        let ok = vec!["00"; MAX_PATTERN_LEN].join(" ");
        assert_eq!(Pattern::parse(&ok).unwrap().len(), MAX_PATTERN_LEN);
    }

    #[test]
    fn wildcard_prefix() {
        let p = Pattern::parse("?? 8B 05").unwrap();
        let hay = [0x48, 0x8B, 0x05, 0x99, 0x00, 0x8B, 0x05];
        assert_eq!(p.find_all(&hay, 10), vec![0, 4]);
    }

    #[test]
    fn wildcard_suffix() {
        let p = Pattern::parse("48 8B ??").unwrap();
        let hay = [0x48, 0x8B, 0xAA, 0x48, 0x8B, 0xBB, 0x48, 0x00];
        assert_eq!(p.find_all(&hay, 10), vec![0, 3]);
    }

    #[test]
    fn wildcard_middle() {
        let p = Pattern::parse("AA ?? BB").unwrap();
        let hay = [0xAA, 0x00, 0xBB, 0xAA, 0x11, 0xBB, 0xAA, 0x22, 0xCC];
        assert_eq!(p.find_all(&hay, 10), vec![0, 3]);
    }

    #[test]
    fn consecutive_wildcards() {
        let p = Pattern::parse("11 ?? ?? ?? 22").unwrap();
        let hay = [0x11, 9, 9, 9, 0x22, 0x11, 9, 9, 0x22];
        assert_eq!(p.find_all(&hay, 10), vec![0]);
        assert_eq!(p.find_first(&hay), Some(0));
    }

    #[test]
    fn nibble_wildcards() {
        let hi = Pattern::parse("A?").unwrap();
        assert_eq!(hi.find_all(&[0xA0, 0xAF, 0xB4, 0x0A, 0xA1], 10), vec![0, 1, 4]);
        let lo = Pattern::parse("?A").unwrap();
        assert_eq!(lo.find_all(&[0x0A, 0xAA, 0x1A, 0x0B, 0xBA], 10), vec![0, 1, 2, 4]);
        let mixed = Pattern::parse("?A B?").unwrap();
        assert_eq!(mixed.find_all(&[0x3A, 0xB1, 0x3A, 0xC0], 10), vec![0]);
    }

    #[test]
    fn cross_boundary_no_match() {
        let p = Pattern::parse("AA BB CC DD").unwrap();
        assert_eq!(p.find_first(&[0xAA, 0xBB, 0xCC]), None);
        assert_eq!(p.find_first(&[]), None);
        assert_eq!(p.find_all(&[0xAA, 0xBB, 0xCC], 10), Vec::<usize>::new());
    }

    #[test]
    fn overlapping_matches() {
        let p = Pattern::parse("AA AA").unwrap();
        assert_eq!(p.find_all(&[0xAA, 0xAA, 0xAA], 10), vec![0, 1]);
        assert_eq!(p.find_first(&[0xAA, 0xAA, 0xAA]), Some(0));
    }

    #[test]
    fn find_all_limit() {
        let p = Pattern::parse("00").unwrap();
        let hay = [0u8; 10];
        assert_eq!(p.find_all(&hay, 0), Vec::<usize>::new());
        assert_eq!(p.find_all(&hay, 3), vec![0, 1, 2]);
        assert_eq!(p.find_all(&hay, 100), (0..10).collect::<Vec<_>>());
    }

    #[test]
    fn exact_end_position() {
        let p = Pattern::parse("DE AD").unwrap();
        let hay = [1, 2, 3, 0xDE, 0xAD];
        assert_eq!(p.find_first(&hay), Some(3));
        assert_eq!(p.find_all(&hay, 10), vec![3]);
        assert!(!p.matches_at(&hay, 4));
    }

    #[test]
    fn parse_addr_values() {
        assert_eq!(parse_addr("0x04F95310"), Ok(0x04F9_5310));
        assert_eq!(parse_addr("0X10"), Ok(16));
        assert_eq!(parse_addr(" 83139344 "), Ok(83_139_344));
        assert_eq!(parse_addr("0"), Ok(0));
        assert_eq!(parse_addr("0xFFFFFFFFFFFFFFFF"), Ok(u64::MAX));
    }

    #[test]
    fn parse_addr_errors() {
        assert_eq!(parse_addr(""), Err(AddrError::Empty));
        assert_eq!(parse_addr("   "), Err(AddrError::Empty));
        assert!(matches!(parse_addr("0x"), Err(AddrError::Invalid(_))));
        assert!(matches!(parse_addr("0xGG"), Err(AddrError::Invalid(_))));
        assert!(matches!(parse_addr("-1"), Err(AddrError::Invalid(_))));
        assert!(matches!(parse_addr("12ab"), Err(AddrError::Invalid(_))));
        assert!(matches!(parse_addr("0x10000000000000000"), Err(AddrError::Invalid(_))));
    }

    #[test]
    fn sig_table_order_and_replace() {
        let mut t = SigTable::new();
        assert!(t.is_empty());
        let a = Pattern::parse("AA").unwrap();
        let b = Pattern::parse("BB").unwrap();
        let c = Pattern::parse("CC").unwrap();
        assert_eq!(t.insert("a", a.clone()), None);
        assert_eq!(t.insert("b", b.clone()), None);
        assert_eq!(t.insert("c", c.clone()), None);
        let new_a = Pattern::parse("DD").unwrap();
        assert_eq!(t.insert("a", new_a.clone()), Some(a));
        assert_eq!(t.len(), 3);
        let order: Vec<&str> = t.iter().map(|(n, _)| n).collect();
        assert_eq!(order, vec!["a", "b", "c"]);
        assert_eq!(t.get("a"), Some(&new_a));
        assert_eq!(t.get("b"), Some(&b));
        assert_eq!(t.get("missing"), None);
    }
}
