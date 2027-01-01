//! Build-time codegen of the authoritative native hash table.
//!
//! Single source of truth: `profiles/natives.1.0.2.1.json` (or `PETS_NATIVES_PROFILE`)
//! (`schema=vise.native_map.v1`, `build=1.0.2.1`, 6,829 named entries, fields `hash/name/rva`
//! only — no parameter slots). Business code must reference `pets_abi::natives::<NAME>` and
//! never write raw `0x...` native hashes.
//!
//! Offline reproducible with zero external crates (a minimal strict JSON reader below).
//! Fails loudly when the profile is absent or malformed; never silently skips codegen.
//! `PETS_NATIVES_PROFILE` may redirect to a local mirror of the same 1.0.2.1 profile.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_PROFILE: &str = r"profiles\natives.1.0.2.1.json";
const EXPECTED_SCHEMA: &str = "vise.native_map.v1";
const EXPECTED_BUILD: &str = "1.0.2.1";
const GENERATED_FILE: &str = "src/natives.rs";

#[derive(Debug, Clone)]
struct Native {
    name: String,
    namespace: String,
    symbol: String,
    hash: u64,
    rva: u64,
}

fn fail(message: &str) -> ! {
    panic!("pets-abi codegen: {message}");
}

// ------------------------------------------------------------------ minimal strict JSON reader

#[derive(Debug, Clone)]
enum Json {
    Str(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
    Other,
}

impl Json {
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(m) => m.get(key),
            _ => None,
        }
    }
    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(v) => Some(v),
            _ => None,
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0 }
    }
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\r' | b'\n') {
            self.i += 1;
        }
    }
    fn peek(&self) -> u8 {
        self.b.get(self.i).copied().unwrap_or(0)
    }
    fn take(&mut self, c: u8, what: &str) {
        if self.peek() != c {
            fail(&format!("expected '{c}' at byte {} while reading {what}", self.i));
        }
        self.i += 1;
    }
    fn string(&mut self) -> String {
        self.take(b'"', "string");
        let mut out = String::new();
        loop {
            let c = self.peek();
            if c == 0 {
                fail("unterminated JSON string");
            }
            if c == b'"' {
                self.i += 1;
                return out;
            }
            if c == b'\\' {
                self.i += 1;
                let esc = self.peek();
                self.i += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        if self.i + 4 > self.b.len() {
                            fail("truncated \\u escape");
                        }
                        let hex = std::str::from_utf8(&self.b[self.i..self.i + 4])
                            .unwrap_or_else(|_| fail("invalid \\u escape"));
                        let cp = u32::from_str_radix(hex, 16)
                            .unwrap_or_else(|_| fail("invalid \\u hex"));
                        out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                        self.i += 4;
                    }
                    _ => fail("invalid JSON escape"),
                }
            } else {
                let start = self.i;
                while self.i < self.b.len()
                    && self.b[self.i] != b'"'
                    && self.b[self.i] != b'\\'
                    && self.b[self.i] >= 0x20
                {
                    self.i += 1;
                }
                let chunk = std::str::from_utf8(&self.b[start..self.i])
                    .unwrap_or_else(|_| fail("invalid UTF-8 in JSON string"));
                out.push_str(chunk);
            }
        }
    }
    fn value(&mut self) -> Json {
        self.ws();
        match self.peek() {
            b'"' => Json::Str(self.string()),
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.peek() == b']' {
                    self.i += 1;
                    return Json::Array(items);
                }
                loop {
                    items.push(self.value());
                    self.ws();
                    match self.peek() {
                        b',' => self.i += 1,
                        b']' => {
                            self.i += 1;
                            return Json::Array(items);
                        }
                        _ => fail("expected ',' or ']' in JSON array"),
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut map = BTreeMap::new();
                self.ws();
                if self.peek() == b'}' {
                    self.i += 1;
                    return Json::Object(map);
                }
                loop {
                    self.ws();
                    let key = self.string();
                    self.ws();
                    self.take(b':', "object key separator");
                    let val = self.value();
                    map.insert(key, val);
                    self.ws();
                    match self.peek() {
                        b',' => self.i += 1,
                        b'}' => {
                            self.i += 1;
                            return Json::Object(map);
                        }
                        _ => fail("expected ',' or '}' in JSON object"),
                    }
                }
            }
            b't' => {
                self.i += 4;
                Json::Other
            }
            b'f' => {
                self.i += 5;
                Json::Other
            }
            b'n' => {
                self.i += 4;
                Json::Other
            }
            b'-' | b'0'..=b'9' => {
                while self.i < self.b.len()
                    && matches!(self.b[self.i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    self.i += 1;
                }
                Json::Other
            }
            _ => fail(&format!("unexpected byte at {} in JSON", self.i)),
        }
    }
}

// ------------------------------------------------------------------ profile validation

fn parse_hex(raw: &str, digits: usize, field: &str, name: &str) -> u64 {
    let body = raw.strip_prefix("0x").unwrap_or(raw);
    if body.len() != digits || !body.bytes().all(|b| b.is_ascii_hexdigit()) {
        fail(&format!("{name}: {field} is not a {digits}-digit hex value: {raw}"));
    }
    u64::from_str_radix(body, 16).unwrap_or_else(|e| fail(&format!("{name}: {field}: {e}")))
}

fn is_ident_part(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && !s.bytes().next().unwrap().is_ascii_digit()
}

fn load_profile(path: &Path) -> Vec<Native> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => fail(&format!(
            "authoritative profile unavailable at {} ({e}); refusing to skip codegen",
            path.display()
        )),
    };
    let mut reader = Reader::new(text.as_bytes());
    let json = reader.value();
    reader.ws();
    if reader.i != reader.b.len() {
        fail("trailing data in profile JSON");
    }
    if json.get("schema").and_then(Json::as_str) != Some(EXPECTED_SCHEMA) {
        fail(&format!("unexpected schema, expected {EXPECTED_SCHEMA}"));
    }
    if json.get("build").and_then(Json::as_str) != Some(EXPECTED_BUILD) {
        fail(&format!("unexpected build, expected {EXPECTED_BUILD}"));
    }
    let list = json
        .get("natives")
        .and_then(Json::as_array)
        .unwrap_or_else(|| fail("missing 'natives' array"));
    if list.is_empty() {
        fail("'natives' array is empty");
    }

    let mut names = BTreeSet::new();
    let mut hashes = BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let name = item
            .get("name")
            .and_then(Json::as_str)
            .unwrap_or_else(|| fail(&format!("entry {i}: missing name")));
        let hash_raw = item
            .get("hash")
            .and_then(Json::as_str)
            .unwrap_or_else(|| fail(&format!("{name}: missing hash")));
        let rva_raw = item
            .get("rva")
            .and_then(Json::as_str)
            .unwrap_or_else(|| fail(&format!("{name}: missing rva")));
        let (namespace, symbol) = name
            .split_once("::")
            .unwrap_or_else(|| fail(&format!("{name}: expected NAMESPACE::SYMBOL")));
        if !is_ident_part(namespace) || !is_ident_part(symbol) {
            fail(&format!("{name}: name is not a valid const path"));
        }
        if !names.insert(name) {
            fail(&format!("{name}: duplicate native name"));
        }
        let hash = parse_hex(hash_raw, 16, "hash", name);
        if !hashes.insert(hash) {
            fail(&format!("{name}: duplicate native hash {hash_raw}"));
        }
        let rva = parse_hex(rva_raw, 8, "rva", name);
        out.push(Native {
            name: name.to_string(),
            namespace: namespace.to_string(),
            symbol: symbol.to_string(),
            hash,
            rva,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn render(natives: &[Native], profile: &Path) -> String {
    let mut s = String::with_capacity(natives.len() * 96 + 4096);
    s.push_str("//! GENERATED by `crates/pets-abi/build.rs` — DO NOT EDIT BY HAND.\n");
    s.push_str("//! Authoritative source: `");
    s.push_str(&profile.display().to_string().replace('\\', "/"));
    s.push_str("`\n");
    s.push_str("//! Schema `vise.native_map.v1`, build `1.0.2.1`. The profile carries `hash/name/rva`\n");
    s.push_str("//! only; it has NO parameter-slot signatures. Business code must reference\n");
    s.push_str("//! `pets_abi::natives::<NAMESPACE>::<SYMBOL>` instead of raw `0x...` hashes.\n");
    s.push_str("//!\n");
    s.push_str("//! VISE built-in pseudo-natives (`VISE::_REQUEST_MODEL_OUTFIT`, `VISE::_CREATE_PED`)\n");
    s.push_str("//! are SDK-side authorities absent from this profile; see `crate::vise_sdk`.\n\n");
    s.push_str("#![allow(non_snake_case)]\n\n");
    s.push_str("pub use crate::natives_meta::{all, by_hash, by_name, NativeEntry};\n\n");
    s.push_str("pub const PROFILE_SCHEMA: &str = \"vise.native_map.v1\";\n");
    s.push_str("pub const PROFILE_BUILD: &str = \"1.0.2.1\";\n");
    let _ = writeln!(s, "pub const NATIVE_COUNT: usize = {};", natives.len());
    s.push_str("pub const NATIVES: &[NativeEntry] = &[\n");
    for n in natives {
        let _ = writeln!(
            s,
            "    NativeEntry {{ name: \"{}\", hash: 0x{:016X}, rva: 0x{:08X} }},",
            n.name, n.hash, n.rva
        );
    }
    s.push_str("];\n\n");

    let mut by_ns: BTreeMap<&str, Vec<&Native>> = BTreeMap::new();
    for n in natives {
        by_ns.entry(&n.namespace).or_default().push(n);
    }
    for (ns, entries) in by_ns {
        let _ = writeln!(s, "/// `{}::*` native hashes (build 1.0.2.1).", ns);
        let _ = writeln!(s, "pub mod {} {{", ns);
        for n in entries {
            let _ = writeln!(s, "    pub const {}: u64 = 0x{:016X};", n.symbol, n.hash);
        }
        s.push_str("}\n\n");
    }

    s.push_str("// VISE built-in pseudo-natives: SDK-side authority, NOT part of the 1.0.2.1 profile.\n");
    s.push_str("pub use crate::vise_sdk::VISE;\n");
    s
}

fn main() {
    let manifest_dir = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| fail("CARGO_MANIFEST_DIR missing")),
    );
    let profile = match std::env::var("PETS_NATIVES_PROFILE") {
        Ok(p) => PathBuf::from(p),
        Err(_) => PathBuf::from(DEFAULT_PROFILE),
    };
    println!("cargo:rerun-if-env-changed=PETS_NATIVES_PROFILE");
    println!("cargo:rerun-if-changed={}", profile.display());
    println!("cargo:rerun-if-changed=build.rs");

    let natives = load_profile(&profile);
    let generated = render(&natives, &profile);
    let out_path = manifest_dir.join(GENERATED_FILE);
    match fs::read_to_string(&out_path) {
        Ok(existing) if existing == generated => {}
        _ => {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).unwrap_or_else(|e| fail(&format!("create dir: {e}")));
            }
            fs::write(&out_path, generated)
                .unwrap_or_else(|e| fail(&format!("write {}: {e}", out_path.display())));
        }
    }
    println!(
        "cargo:warning=pets-abi codegen: {} natives from {}",
        natives.len(),
        profile.display()
    );
}
