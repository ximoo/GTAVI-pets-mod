#!/usr/bin/env python3
"""Verify the built .asi actually loads on Windows (all PE imports resolve).

Catches raw-dylib link-name typos (e.g. declaring a Win32 export that does not
exist) that `cargo test` cannot detect because they only fail at LoadLibrary
with ERROR_PROC_NOT_FOUND (Windows error 127).

Usage:
    python tools/check_pe_imports.py [path/to/gta_vi_pets.dll] [path/to/ViceHook.dll]
"""

from __future__ import annotations

import ctypes
import os
import sys
from pathlib import Path


def main() -> int:
    if sys.platform != "win32":
        print("PE IMPORT CHECK SKIP: Windows required")
        return 0
    root = Path(__file__).resolve().parent.parent
    target = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "target/release/gta_vi_pets.dll"
    hook = Path(sys.argv[2]) if len(sys.argv) > 2 else None
    if not target.is_file():
        print(f"PE IMPORT CHECK FAIL: missing build artifact {target}")
        return 1
    if hook and hook.parent.is_dir():
        os.add_dll_directory(str(hook.parent.resolve()))
    os.add_dll_directory(str(target.parent.resolve()))
    try:
        lib = ctypes.WinDLL(str(target))
    except OSError as exc:
        print(f"PE IMPORT CHECK FAIL: LoadLibrary failed: {exc}")
        return 1
    missing = [sym for sym in ("vise_plugin_init", "vise_plugin_shutdown") if not hasattr(lib, sym)]
    if missing:
        print(f"PE IMPORT CHECK FAIL: missing exports {', '.join(missing)}")
        return 1
    print(f"PE IMPORT CHECK OK: {target.name} loads and exports both VISE entry points")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
