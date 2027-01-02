#!/usr/bin/env python3
"""Verify `crates/pets-abi/src/natives.rs` matches the authoritative 1.0.2.1 profile exactly.

Single source of truth: `profiles/natives.1.0.2.1.json` (or `--profile PATH`)
(`schema=vise.native_map.v1`, `build=1.0.2.1`, 6,829 entries, fields `hash/name/rva` only).
Any drift (missing / extra / mismatched constant, NativeEntry row, metadata, or SDK
pseudo-native) fails with a non-zero exit code.

Usage: python tools/check_native_codegen.py [--profile PATH] [--generated PATH]
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_PROFILE = Path("profiles/natives.1.0.2.1.json")
DEFAULT_GENERATED = ROOT / "crates" / "pets-abi" / "src" / "natives.rs"
DEFAULT_SDK = ROOT / "crates" / "pets-abi" / "src" / "vise_sdk.rs"
EXPECTED_SCHEMA = "vise.native_map.v1"
EXPECTED_BUILD = "1.0.2.1"
EXPECTED_SDK = {
    "VISE::_REQUEST_MODEL_OUTFIT": 0x564953454D4F5231,
    "VISE::_CREATE_PED": 0x5649534550454431,
    "VISE::_SET_TEXT_LABEL": 0x5649534554584C31,
    "VISE::_CLEAR_TEXT_LABEL": 0x5649534554584C30,
}

RE_MODULE = re.compile(r"^pub mod ([A-Z0-9_]+) \{")
RE_CONST = re.compile(r"^\s*pub const ([A-Z0-9_]+): u64 = (0x[0-9A-F]{16});")
RE_ENTRY = re.compile(
    r'NativeEntry \{ name: "([^"]+)", hash: (0x[0-9A-F]{16}), rva: (0x[0-9A-F]{8}) \}'
)
RE_META_STR = re.compile(r'^pub const (PROFILE_SCHEMA|PROFILE_BUILD): &str = "([^"]+)";')
RE_META_COUNT = re.compile(r"^pub const NATIVE_COUNT: usize = (\d+);")


def parse_generated(text: str) -> tuple[dict, list[str]]:
    meta: dict[str, object] = {}
    consts: dict[str, int] = {}
    entries: dict[str, tuple[int, int]] = {}
    errors: list[str] = []
    dup_consts: list[str] = []
    dup_entries: list[str] = []
    stack: list[str] = []

    for lineno, line in enumerate(text.splitlines(), 1):
        m = RE_META_STR.match(line)
        if m:
            meta[m.group(1)] = m.group(2)
            continue
        m = RE_META_COUNT.match(line)
        if m:
            meta["NATIVE_COUNT"] = int(m.group(1))
            continue
        for m in RE_ENTRY.finditer(line):
            name, h, rva = m.group(1), int(m.group(2), 16), int(m.group(3), 16)
            if name in entries:
                dup_entries.append(f"line {lineno}: duplicate NativeEntry {name}")
            entries[name] = (h, rva)
        m = RE_MODULE.match(line)
        if m:
            stack = [m.group(1)]
            continue
        if stack and line == "}":
            stack.pop()
            continue
        m = RE_CONST.match(line)
        if m and stack:
            full = f"{stack[-1]}::{m.group(1)}"
            h = int(m.group(2), 16)
            if full in consts:
                dup_consts.append(f"line {lineno}: duplicate const {full}")
            consts[full] = h

    errors.extend(dup_consts)
    errors.extend(dup_entries)
    if "pub use crate::vise_sdk::VISE;" not in text:
        errors.append("missing SDK pseudo-native re-export `pub use crate::vise_sdk::VISE;`")
    return {"meta": meta, "consts": consts, "entries": entries}, errors


def parse_sdk(text: str) -> dict[str, int]:
    out: dict[str, int] = {}
    in_vise = False
    for line in text.splitlines():
        if re.match(r"^pub mod VISE \{", line):
            in_vise = True
            continue
        if in_vise and line == "}":
            in_vise = False
            continue
        if in_vise:
            m = re.match(r"^\s*pub const (_[A-Z0-9_]+): u64 = (0x[0-9A-F]{16});", line)
            if m:
                out[f"VISE::{m.group(1)}"] = int(m.group(2), 16)
    return out


def diff_dict(label: str, expected: dict, actual: dict, limit: int = 30) -> list[str]:
    out: list[str] = []
    for key in sorted(expected.keys() - actual.keys()):
        out.append(f"{label} MISSING {key}")
    for key in sorted(actual.keys() - expected.keys()):
        out.append(f"{label} EXTRA {key}")
    for key in sorted(expected.keys() & actual.keys()):
        if expected[key] != actual[key]:
            out.append(f"{label} MISMATCH {key}: expected {expected[key]}, got {actual[key]}")
    return out[:limit] + ([f"... ({len(out) - limit} more)"] if len(out) > limit else [])


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--profile", type=Path, default=Path(os.environ.get("PETS_NATIVES_PROFILE", DEFAULT_PROFILE)))
    ap.add_argument("--generated", type=Path, default=DEFAULT_GENERATED)
    ap.add_argument("--sdk", type=Path, default=DEFAULT_SDK)
    args = ap.parse_args()

    if not args.profile.is_file():
        print(
            f"FAIL: authoritative profile unavailable ({args.profile.name}); check PETS_NATIVES_PROFILE",
            file=sys.stderr,
        )
        return 1
    profile = json.loads(args.profile.read_text(encoding="utf-8"))
    if profile.get("schema") != EXPECTED_SCHEMA or profile.get("build") != EXPECTED_BUILD:
        print(
            f"FAIL: unexpected profile schema/build: {profile.get('schema')}/{profile.get('build')}",
            file=sys.stderr,
        )
        return 1
    natives = profile["natives"]
    expected_consts = {n["name"]: int(n["hash"], 16) for n in natives}
    expected_entries = {n["name"]: (int(n["hash"], 16), int(n["rva"], 16)) for n in natives}

    if not args.generated.is_file() or not args.sdk.is_file():
        print("FAIL: generated table or SDK pseudo-native file missing; run cargo check first", file=sys.stderr)
        return 1
    gen, errors = parse_generated(args.generated.read_text(encoding="utf-8"))
    sdk = parse_sdk(args.sdk.read_text(encoding="utf-8"))

    meta = gen["meta"]
    if meta.get("PROFILE_SCHEMA") != EXPECTED_SCHEMA:
        errors.append(f"PROFILE_SCHEMA mismatch: {meta.get('PROFILE_SCHEMA')}")
    if meta.get("PROFILE_BUILD") != EXPECTED_BUILD:
        errors.append(f"PROFILE_BUILD mismatch: {meta.get('PROFILE_BUILD')}")
    if meta.get("NATIVE_COUNT") != len(natives):
        errors.append(f"NATIVE_COUNT mismatch: {meta.get('NATIVE_COUNT')} != {len(natives)}")

    errors.extend(diff_dict("CONST", expected_consts, gen["consts"]))
    errors.extend(diff_dict("ENTRY", expected_entries, gen["entries"]))
    errors.extend(diff_dict("SDK", EXPECTED_SDK, sdk))
    for name in EXPECTED_SDK:
        if name in expected_consts or name in expected_entries:
            errors.append(f"SDK pseudo-native {name} unexpectedly present in 1.0.2.1 profile")

    if errors:
        print(f"FAIL: native codegen drift ({len(errors)} issues):", file=sys.stderr)
        for e in errors:
            print(f"  {e}", file=sys.stderr)
        return 1

    print(
        f"OK: codegen matches {EXPECTED_SCHEMA} build {EXPECTED_BUILD} "
        f"({len(expected_consts)} constants, {len(expected_entries)} NativeEntry rows, "
        f"{len(sdk)} SDK pseudo-natives, 0 drift)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
