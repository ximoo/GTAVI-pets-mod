//! §12.6 injectable-asset ports, canonical JSON / SHA-256 primitives and outfit view.
//!
//! Re-exports `pets_core::model::{AssetId, AssetKind, AssetEntry, NativeRefs, AssetError}` and
//! `pets_core::ports::AssetProvider` as the **single truth source**; this file adds only
//! canonical hashing, native whitelist, manifest-derived metadata and the `PetOutfitProvider`
//! view over `AssetProvider` on the `outfit` kind. No VFS / `packages\` / binary injection.
//! Integration into `pets_core::{ports, api}` is performed by (待 接线).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use crate::model::{AssetEntry, AssetError, AssetId, AssetKind, NativeRefs, OutfitEntry};
pub use crate::ports::AssetProvider;

/// Stable reason token for `assets: rejected ... reason=<r>` logs.
pub fn error_reason(err: AssetError) -> &'static str {
    err.as_str()
}

/// The 9 declarative kinds from §12.6, in canonical order.
pub fn all_kinds() -> [AssetKind; 9] {
    [
        AssetKind::Outfit, AssetKind::Portrait, AssetKind::MountTack, AssetKind::SaddleBag,
        AssetKind::Prop, AssetKind::Anim, AssetKind::Audio, AssetKind::Locale,
        AssetKind::SpeciesPatch,
    ]
}

pub fn kind_from_key(key: &str) -> Option<AssetKind> {
    all_kinds().into_iter().find(|k| k.as_str() == key)
}

/// §12.6 manifest-only metadata kept alongside `model::AssetEntry` (never a duplicate catalogue).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetEntryMeta {
    pub source: String,
    pub constraints: Json,
    pub asset_path: Option<String>,
    pub pack_id: Option<String>,
}

impl AssetEntryMeta {
    pub fn from_json(v: &Json, pack_id: Option<&str>) -> Result<Self, AssetError> {
        let obj = v.as_object().ok_or(AssetError::SchemaMismatch)?;
        let source = obj.get("source").and_then(Json::as_str).unwrap_or("native").to_string();
        let constraints = obj.get("constraints").cloned().unwrap_or(Json::Obj(BTreeMap::new()));
        if constraints.as_object().is_none() {
            return Err(AssetError::SchemaMismatch);
        }
        let asset_path = match obj.get("asset_path") {
            None | Some(Json::Null) => None,
            Some(Json::Str(s)) => Some(s.clone()),
            Some(_) => return Err(AssetError::SchemaMismatch),
        };
        Ok(Self { source, constraints, asset_path, pack_id: pack_id.map(str::to_string) })
    }
}

/// Minimal JSON value (objects are `BTreeMap`, giving canonical key order).
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

/// Structural recursion ceiling for the JSON parser (never a business limit).
pub const DEFAULT_MAX_JSON_DEPTH: u8 = 64;

impl Json {
    pub fn parse(input: &str) -> Result<Self, AssetError> {
        Self::parse_with_depth(input, DEFAULT_MAX_JSON_DEPTH)
    }

    /// Parse with an explicit depth ceiling so hostile nested JSON is rejected before
    /// recursing deep enough to exhaust the stack (or reaching `max_constraints_depth`).
    pub fn parse_with_depth(input: &str, max_depth: u8) -> Result<Self, AssetError> {
        let mut p = JsonParser { b: input.as_bytes(), i: 0, max_depth };
        p.skip_ws();
        let v = p.value(0)?;
        p.skip_ws();
        if p.i != p.b.len() {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(v)
    }

    /// Canonical form used for `content_hash`: sorted keys, no whitespace, minimal escaping.
    pub fn canonical(&self) -> String {
        let mut out = String::new();
        self.write_canonical(&mut out);
        out
    }

    pub fn canonical_digest(&self) -> String {
        canonical_digest_bytes(self.canonical().as_bytes())
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        self.as_object()?.get(key)
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, Json>> {
        match self { Json::Obj(m) => Some(m), _ => None }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self { Json::Arr(a) => Some(a), _ => None }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self { Json::Str(s) => Some(s), _ => None }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self { Json::Num(n) => Some(*n), _ => None }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self { Json::Bool(b) => Some(*b), _ => None }
    }

    pub fn string(&self, key: &str) -> Option<&str> { self.get(key)?.as_str() }
    pub fn integer(&self, key: &str) -> Option<i64> { self.get(key)?.as_i64() }
    pub fn boolean(&self, key: &str) -> Option<bool> { self.get(key)?.as_bool() }
    pub fn array(&self, key: &str) -> Option<&[Json]> { self.get(key)?.as_array() }

    fn write_canonical(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(true) => out.push_str("true"),
            Json::Bool(false) => out.push_str("false"),
            Json::Num(n) => out.push_str(&n.to_string()),
            Json::Str(s) => write_json_string(s, out),
            Json::Arr(items) => {
                out.push('[');
                for (i, it) in items.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    it.write_canonical(out);
                }
                out.push(']');
            }
            Json::Obj(map) => {
                out.push('{');
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    write_json_string(k, out);
                    out.push(':');
                    v.write_canonical(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

struct JsonParser<'a> { b: &'a [u8], i: usize, max_depth: u8 }

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn take(&mut self, expected: u8) -> Result<(), AssetError> {
        if self.b.get(self.i) == Some(&expected) {
            self.i += 1;
            Ok(())
        } else {
            Err(AssetError::SchemaMismatch)
        }
    }

    fn value(&mut self, depth: u8) -> Result<Json, AssetError> {
        if depth > self.max_depth {
            return Err(AssetError::SchemaMismatch);
        }
        let next = depth.saturating_add(1);
        self.skip_ws();
        match self.b.get(self.i).copied().ok_or(AssetError::SchemaMismatch)? {
            b'n' => { self.lit(b"null")?; Ok(Json::Null) }
            b't' => { self.lit(b"true")?; Ok(Json::Bool(true)) }
            b'f' => { self.lit(b"false")?; Ok(Json::Bool(false)) }
            b'"' => Ok(Json::Str(self.string()?)),
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                self.skip_ws();
                if self.b.get(self.i) == Some(&b']') { self.i += 1; return Ok(Json::Arr(items)); }
                loop {
                    items.push(self.value(next)?);
                    self.skip_ws();
                    match self.b.get(self.i).copied() {
                        Some(b',') => self.i += 1,
                        Some(b']') => { self.i += 1; return Ok(Json::Arr(items)); }
                        _ => return Err(AssetError::SchemaMismatch),
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut map = BTreeMap::new();
                self.skip_ws();
                if self.b.get(self.i) == Some(&b'}') { self.i += 1; return Ok(Json::Obj(map)); }
                loop {
                    self.skip_ws();
                    let k = self.string()?;
                    self.skip_ws();
                    self.take(b':')?;
                    let v = self.value(next)?;
                    if map.insert(k, v).is_some() { return Err(AssetError::SchemaMismatch); }
                    self.skip_ws();
                    match self.b.get(self.i).copied() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => { self.i += 1; return Ok(Json::Obj(map)); }
                        _ => return Err(AssetError::SchemaMismatch),
                    }
                }
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err(AssetError::SchemaMismatch),
        }
    }

    fn lit(&mut self, lit: &[u8]) -> Result<(), AssetError> {
        if self.b[self.i..].starts_with(lit) {
            self.i += lit.len();
            Ok(())
        } else { Err(AssetError::SchemaMismatch) }
    }

    fn string(&mut self) -> Result<String, AssetError> {
        self.take(b'"')?;
        let mut out = String::new();
        while self.i < self.b.len() {
            let c = self.b[self.i];
            self.i += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let esc = *self.b.get(self.i).ok_or(AssetError::SchemaMismatch)?;
                    self.i += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let ch = if (0xD800..=0xDBFF).contains(&hi) {
                                if self.b.get(self.i) != Some(&b'\\') || self.b.get(self.i + 1) != Some(&b'u') {
                                    return Err(AssetError::SchemaMismatch);
                                }
                                self.i += 2;
                                let lo = self.hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&lo) { return Err(AssetError::SchemaMismatch); }
                                let cp = 0x10000 + ((hi as u32 - 0xD800) << 10) + (lo as u32 - 0xDC00);
                                char::from_u32(cp).ok_or(AssetError::SchemaMismatch)?
                            } else {
                                char::from_u32(hi as u32).ok_or(AssetError::SchemaMismatch)?
                            };
                            out.push(ch);
                        }
                        _ => return Err(AssetError::SchemaMismatch),
                    }
                }
                c if c < 0x20 => return Err(AssetError::SchemaMismatch),
                c if c < 0x80 => out.push(c as char),
                _ => {
                    let start = self.i - 1;
                    while self.i < self.b.len() && self.b[self.i] & 0xC0 == 0x80 { self.i += 1; }
                    let s = std::str::from_utf8(&self.b[start..self.i])
                        .map_err(|_| AssetError::SchemaMismatch)?;
                    out.push_str(s);
                }
            }
        }
        Err(AssetError::SchemaMismatch)
    }

    fn hex4(&mut self) -> Result<u16, AssetError> {
        if self.i + 4 > self.b.len() { return Err(AssetError::SchemaMismatch); }
        let mut v = 0u16;
        for &c in &self.b[self.i..self.i + 4] {
            let d = match c {
                b'0'..=b'9' => (c - b'0') as u16,
                b'a'..=b'f' => (c - b'a' + 10) as u16,
                b'A'..=b'F' => (c - b'A' + 10) as u16,
                _ => return Err(AssetError::SchemaMismatch),
            };
            v = (v << 4) | d;
        }
        self.i += 4;
        Ok(v)
    }

    fn number(&mut self) -> Result<Json, AssetError> {
        let start = self.i;
        if self.b.get(self.i) == Some(&b'-') { self.i += 1; }
        while self.i < self.b.len() && self.b[self.i].is_ascii_digit() { self.i += 1; }
        let s = std::str::from_utf8(&self.b[start..self.i])
            .map_err(|_| AssetError::SchemaMismatch)?;
        let n = s.parse::<i64>().map_err(|_| AssetError::SchemaMismatch)?;
        Ok(Json::Num(n))
    }
}

/// Canonical JSON of `value` with top-level `drop_key` removed, hashed as `sha256:<hex>`.
pub fn canonical_digest_without_key(value: &Json, drop_key: &str) -> String {
    let mut copy = value.clone();
    if let Json::Obj(map) = &mut copy { map.remove(drop_key); }
    canonical_digest_bytes(copy.canonical().as_bytes())
}

/// FIPS 180-4 SHA-256 over arbitrary bytes, returned as `sha256:<lowercase hex>`.
pub fn canonical_digest_bytes(input: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
        0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
    ];
    let k: [u32; 64] = [
        0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1,
        0x923f_82a4, 0xab1c_5ed5, 0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3,
        0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174, 0xe49b_69c1, 0xefbe_4786,
        0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
        0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7, 0xc6e0_0bf3,
        0xd5a7_9147, 0x06ca_6351, 0x1429_2967, 0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc,
        0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85, 0xa2bf_e8a1,
        0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585,
        0x106a_a070, 0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3,
        0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3, 0x748f_82ee, 0x78a5_636f, 0x84c8_7814,
        0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
    ];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0); }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1);
            d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e); h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g); h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::from("sha256:");
    for x in h { out.push_str(&format!("{x:08x}")); }
    out
}

pub fn parse_hex_u64(s: &str) -> Option<u64> {
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if s.is_empty() || s.len() > 16 || !s.bytes().all(|c| c.is_ascii_hexdigit()) { return None; }
    u64::from_str_radix(s, 16).ok()
}

pub fn parse_hex_u32(s: &str) -> Option<u32> {
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if s.is_empty() || s.len() > 8 || !s.bytes().all(|c| c.is_ascii_hexdigit()) { return None; }
    u32::from_str_radix(s, 16).ok()
}

/// Build-time whitelist: 6,829 native hashes from `natives.1.0.2.1.json`, 162 look hashes from
/// `looks.rs`, 97 model hashes from `breeds.rs`, plus canonical native names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeWhitelist {
    pub hashes64: BTreeSet<u64>,
    pub looks32: BTreeSet<u32>,
    pub models64: BTreeSet<u64>,
    pub names: BTreeSet<String>,
}

impl NativeWhitelist {
    pub fn empty() -> Self { Self::default() }
    pub fn contains_hash64(&self, h: u64) -> bool { self.hashes64.contains(&h) }
    pub fn contains_look32(&self, h: u32) -> bool { self.looks32.contains(&h) }
    pub fn contains_model64(&self, h: u64) -> bool { self.models64.contains(&h) }
    pub fn contains_name(&self, name: &str) -> bool { self.names.contains(name) }

    pub fn add_profile(&mut self, profile_json: &str) -> Result<(), AssetError> {
        let root = Json::parse(profile_json)?;
        let natives = root.array("natives").ok_or(AssetError::SchemaMismatch)?;
        for row in natives {
            let hash = row.string("hash").and_then(parse_hex_u64).ok_or(AssetError::SchemaMismatch)?;
            let name = row.string("name").ok_or(AssetError::SchemaMismatch)?;
            self.hashes64.insert(hash);
            self.names.insert(name.to_string());
        }
        Ok(())
    }
}

/// Parse `model::AssetEntry` from one §12.6 entry object; unknown keys are rejected.
pub fn parse_asset_entry(v: &Json, pack_id: Option<&str>) -> Result<(AssetEntry, AssetEntryMeta), AssetError> {
    let obj = v.as_object().ok_or(AssetError::SchemaMismatch)?;
    const KEYS: [&str; 9] = [
        "id", "kind", "species", "display_key", "source", "native_refs",
        "constraints", "asset_path", "enabled",
    ];
    for k in obj.keys() {
        if !KEYS.contains(&k.as_str()) { return Err(AssetError::SchemaMismatch); }
    }
    let meta = AssetEntryMeta::from_json(v, pack_id)?;
    if meta.asset_path.is_some() {
        // Reserved field; binary injection is always disabled (§12.6 red line).
        return Err(AssetError::BinaryInjectionDisabled);
    }
    let id = obj.get("id").and_then(Json::as_str).ok_or(AssetError::SchemaMismatch)?;
    let kind = obj.get("kind").and_then(Json::as_str).and_then(kind_from_key)
        .ok_or(AssetError::SchemaMismatch)?;
    let species = obj.get("species").and_then(Json::as_array)
        .ok_or(AssetError::SchemaMismatch)?
        .iter().map(|x| x.as_str().map(str::to_string).ok_or(AssetError::SchemaMismatch))
        .collect::<Result<Vec<_>, _>>()?;
    let display_key = obj.get("display_key").and_then(Json::as_str)
        .ok_or(AssetError::SchemaMismatch)?;
    let enabled = obj.get("enabled").and_then(Json::as_bool).unwrap_or(true);
    let nr = obj.get("native_refs").cloned().unwrap_or(Json::Obj(BTreeMap::new()));
    let nobj = nr.as_object().ok_or(AssetError::SchemaMismatch)?;
    const NR_KEYS: [&str; 6] = ["model_hash64", "look_hash32", "collection", "bone", "anim_hash", "audio_hash"];
    for k in nobj.keys() {
        if !NR_KEYS.contains(&k.as_str()) { return Err(AssetError::SchemaMismatch); }
    }
    let hex64 = |k: &str| -> Result<Option<u64>, AssetError> {
        match nobj.get(k) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Str(s)) => parse_hex_u64(s).map(Some).ok_or(AssetError::SchemaMismatch),
            Some(_) => Err(AssetError::SchemaMismatch),
        }
    };
    let hex32 = |k: &str| -> Result<Option<u32>, AssetError> {
        match nobj.get(k) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Str(s)) => parse_hex_u32(s).map(Some).ok_or(AssetError::SchemaMismatch),
            Some(_) => Err(AssetError::SchemaMismatch),
        }
    };
    let text = |k: &str| -> Result<Option<String>, AssetError> {
        match nobj.get(k) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Str(s)) if !s.is_empty() => Ok(Some(s.clone())),
            _ => Err(AssetError::SchemaMismatch),
        }
    };
    let native_refs = NativeRefs {
        model_hash64: hex64("model_hash64")?,
        look_hash32: hex32("look_hash32")?,
        anim_hash: hex64("anim_hash")?,
        audio_hash: hex64("audio_hash")?,
        collection: text("collection")?,
        bone: text("bone")?,
    };
    Ok((AssetEntry {
        id: id.to_string(),
        kind,
        species,
        display_key: display_key.to_string(),
        native_refs,
        enabled,
    }, meta))
}

/// §5.5 outfit view types; derived on demand from `AssetProvider` — never a second catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutfitCategory { Harness, Collar, Vest, Pattern, Custom }

impl OutfitCategory {
    pub fn from_key(s: &str) -> Self {
        match s {
            "Harness" => Self::Harness,
            "Collar" => Self::Collar,
            "Vest" => Self::Vest,
            "Pattern" => Self::Pattern,
            _ => Self::Custom,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Harness => "Harness", Self::Collar => "Collar", Self::Vest => "Vest",
            Self::Pattern => "Pattern", Self::Custom => "Custom",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutfitView<'a> {
    pub id: &'a str,
    pub category: OutfitCategory,
    pub display_key: &'a str,
    pub species: &'a [String],
    pub model_hash: Option<u64>,
    pub look: Option<u32>,
    pub mount_bone: Option<u32>,
    pub verified: bool,
    pub entry: &'a AssetEntry,
    pub meta: Option<&'a AssetEntryMeta>,
}

/// Outfit view over `AssetProvider` on `kind == Outfit` (never a second catalogue).
/// Method names avoid colliding with `AssetProvider::{catalog, resolve}`; adapts this
/// view to `ports::OutfitCatalogPort::{entries, find}` without duplicating `OutfitEntry` rows.
pub trait PetOutfitProvider {
    fn outfit_catalog(&self) -> Vec<OutfitView<'_>>;
    fn resolve_outfit(&self, id: &str) -> Option<OutfitView<'_>>;
}

fn view<'a>(entry: &'a AssetEntry, meta: Option<&'a AssetEntryMeta>) -> OutfitView<'a> {
    let constraints = meta.map(|m| &m.constraints);
    OutfitView {
        id: &entry.id,
        category: constraints.and_then(|c| c.string("category"))
            .map(OutfitCategory::from_key).unwrap_or(OutfitCategory::Custom),
        display_key: &entry.display_key,
        species: &entry.species,
        model_hash: entry.native_refs.model_hash64,
        look: entry.native_refs.look_hash32,
        mount_bone: constraints.and_then(|c| c.integer("mount_bone"))
            .and_then(|n| u32::try_from(n).ok())
            .or_else(|| entry.native_refs.bone.as_deref().and_then(parse_hex_u32)),
        verified: constraints.and_then(|c| c.boolean("t5_verified")).unwrap_or(false),
        entry,
        meta,
    }
}

/// Blanket view over `AssetProvider` on `outfit`: structurally impossible to keep a second truth.
impl<T: AssetProvider + ?Sized> PetOutfitProvider for T {
    fn outfit_catalog(&self) -> Vec<OutfitView<'_>> {
        AssetProvider::catalog(self).iter()
            .filter(|e| e.kind == AssetKind::Outfit && e.enabled)
            .map(|e| view(e, None))
            .collect()
    }

    fn resolve_outfit(&self, id: &str) -> Option<OutfitView<'_>> {
        let e = AssetProvider::resolve(self, id).ok()?;
        (e.kind == AssetKind::Outfit && e.enabled).then(|| view(e, None))
    }
}

/// Build `model::OutfitEntry` on demand from the single `model::AssetEntry` (no stored duplicate).
pub fn as_model_outfit(entry: &AssetEntry) -> Option<OutfitEntry> {
    (entry.kind == AssetKind::Outfit && entry.enabled).then(|| OutfitEntry {
        id: entry.id.clone(),
        species: entry.species.first().cloned().unwrap_or_default(),
        display_key: entry.display_key.clone(),
        native_refs: entry.native_refs.clone(),
        enabled: entry.enabled,
    })
}

/// Mapped by into `pets_core::api::{Command, Event}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetCommand { ReloadAssets }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetEvent {
    AssetCatalogReady { embedded: usize, injected: usize, rejected: usize },
    AssetRejected { pack: String, id: String, reason: String },
}

impl fmt::Display for OutfitCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.key()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(canonical_digest_bytes(b"abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(canonical_digest_bytes(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn canonical_json_sorts_keys_and_parses_utf8() {
        let a = Json::parse("{\"b\":1,\"a\":\"中\\n文\",\"c\":[true,null,-42]}").unwrap();
        assert_eq!(a.canonical(), "{\"a\":\"中\\n文\",\"b\":1,\"c\":[true,null,-42]}");
        assert_eq!(canonical_digest_without_key(&a, "a"),
            "sha256:".to_string() + &canonical_digest_bytes(b"{\"b\":1,\"c\":[true,null,-42]}")[7..]);
        assert_eq!(Json::parse("{\"a\":1,\"a\":2}"), Err(AssetError::SchemaMismatch));
        assert_eq!(Json::parse("{bad}"), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn all_nine_asset_kinds_roundtrip() {
        assert_eq!(all_kinds().len(), 9);
        for k in all_kinds() { assert_eq!(kind_from_key(k.as_str()), Some(k)); }
        assert_eq!(kind_from_key("unknown"), None);
    }

    #[test]
    fn hex_parsers_and_error_keys() {
        assert_eq!(parse_hex_u64("0x14A6042A"), Some(0x14A6042A));
        assert_eq!(parse_hex_u64("0x10000000000000000"), None);
        assert_eq!(parse_hex_u32("0xFFFFFFFF"), Some(u32::MAX));
        assert_eq!(parse_hex_u32("0x100000000"), None);
        assert_eq!(error_reason(AssetError::BinaryInjectionDisabled), "binary_injection_disabled");
    }

    #[test]
    fn json_parser_rejects_excessive_depth_before_stack_growth() {
        let deep = format!("{}0{}", "[".repeat(256), "]".repeat(256));
        assert_eq!(Json::parse(&deep), Err(AssetError::SchemaMismatch));
        assert_eq!(Json::parse_with_depth(&"[1]", 0), Err(AssetError::SchemaMismatch));
        assert!(Json::parse_with_depth(&"[1]", 1).is_ok());
    }
}
