# Third-Party Notices

`GTA-VI-PETs` 是独立社区 MOD，不包含任何第三方二进制、游戏资源或闭源库源码。

## MIT

### Companion Pets: K9 (`alborlin/gta6-companion-pets`)
- Version: 1.3.0, commit `73a0749f`
- Upstream: https://github.com/alborlin/gta6-companion-pets
- License: MIT
- Usage: K9 领域核心经 Rust 重写与 VISE 宿主适配；`looks.rs` 中 49 品种 / 162 个原生 look hash 源自 `companion-pets-k9/dll/src/looks.cpp:5`。

```
MIT License
Copyright (c) alborlin and Companion Pets: K9 contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## External runtime dependencies (not bundled)

| Component | Purpose | License |
|---|---|---|
| VISE 1.2.5 (`vise_core.dll`, `vise-menu.asi`, SDK headers) | Host ABI and HUD/menu backend | See upstream VISE distribution `licenses\` |
| ViceHook (`ViceHook.dll`) | Non-gated `getGameBase` import only | See upstream ViceHook distribution |
| Rust toolchain | Build only (std only, no external crates) | Rust / Apache-2.0 WITH LLVM-exception |

## Trademark disclaimer

GTA / Vice City / Rockstar Games / Take-Two Interactive are trademarks of their respective owners. This is an unofficial community mod with no affiliation or endorsement; for offline story mode on legally owned copies only.
