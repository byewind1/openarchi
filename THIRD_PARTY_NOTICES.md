# Third-party notices

OpenArchi source is licensed under Apache-2.0. Dependencies retain their own licenses.

- Noto Sans SC: SIL Open Font License 1.1; the license is in `assets/fonts/OFL.txt`. The egui default font bundle also embeds Hack, Noto Emoji, Ubuntu and an emoji icon font; their MIT, OFL and Ubuntu font licenses are included under Licenses/dependencies/epaint_default_fonts-0.36.2.
- AccessKit macOS (including the local teardown fix): MIT OR Apache-2.0; both licenses are in `vendor/accesskit_macos/`.
- Rust dependencies, including egui/eframe, wgpu, serde, geo and image, are pinned in Cargo.lock. Distribution includes the dependency license texts in Licenses/dependencies.
- Geometry and publication additions use manifold-rust, svg2pdf, pdf-writer and resvg; their licenses and transitive dependency notices are included in Licenses/dependencies. The publication font is the existing OFL-licensed Noto Sans SC.
- The optional MCP adapter uses the external Python MCP SDK environment declared in tools/mcp-adapter/pyproject.toml and uv.lock. That environment is not bundled.
- DWG conversion programs, vendor CAD libraries and system fonts are not bundled. Users obtain and license any external converter themselves.
- Optional IFC import uses the external `openbim-ifc` executable as a separate process. `openbim-ifc` is licensed under AGPL-3.0-or-later OR Commercial. OpenArchi does not link against it, copy its source code, bundle its binary, or download it automatically; users install it themselves and point `OPENARCHI_IFC_CLI` at it or put it on PATH. Download page: https://github.com/openbimrs/ifc/releases
- Project storage uses zstd (zstd, zstd-safe and zstd-sys crates), whose license texts are collected from the current lockfile under `assets/licenses/dependencies/`.

The icon, synthetic sample constructors and application code are original OpenArchi material. No branded CAD application assets are distributed.

## Dependency license inventory (generated)

This section is derived from the actual `assets/licenses/dependencies/index.json`
produced by `scripts/collect-licenses.py` for the current lockfile. Counts are a
snapshot and must be regenerated at release time with `scripts/collect-licenses.py`.
Total recorded dependency entries: 541. Every entry carries a non-empty SPDX
`license` string and at least one bundled license text file; none is null in this
snapshot.

| Declared license (SPDX expression) | Count |
| --- | --- |
| MIT OR Apache-2.0 | 241 |
| MIT | 121 |
| Apache-2.0 OR MIT | 52 |
| Unicode-3.0 | 18 |
| MIT/Apache-2.0 | 16 |
| Zlib OR Apache-2.0 OR MIT | 16 |
| Apache-2.0 | 15 |
| Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 6 |
| MIT OR Apache-2.0 OR Zlib | 6 |
| Unlicense OR MIT | 5 |
| BSD-3-Clause | 4 |
| ISC | 4 |
| MPL-2.0 | 4 |
| Unlicense/MIT | 4 |
| Apache-2.0/MIT | 3 |
| BSL-1.0 | 3 |
| Zlib | 3 |
| (MIT OR Apache-2.0) AND Unicode-3.0 | 2 |
| BSD-2-Clause OR Apache-2.0 OR MIT | 2 |
| BSD-3-Clause OR Apache-2.0 | 2 |
| BSD-3-Clause OR MIT OR Apache-2.0 | 2 |
| MIT OR Apache-2.0 OR LGPL-2.1-or-later | 2 |
| MIT OR Zlib OR Apache-2.0 | 2 |
| (Apache-2.0 OR MIT) AND BSD-3-Clause | 1 |
| (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 | 1 |
| 0BSD OR MIT OR Apache-2.0 | 1 |
| Apache-2.0 AND MIT | 1 |
| Apache-2.0 OR BSL-1.0 | 1 |
| Apache-2.0 OR GPL-2.0-only | 1 |
| BSD-2-Clause | 1 |
| BSD-3-Clause AND BSD-2-Clause | 1 |

## Items not automatically confirmed (unknown)

The following are **not** enumerated by `scripts/collect-licenses.py` and are
marked unknown rather than asserted:

- Optional MCP adapter Python environment (`tools/mcp-adapter/`, depends on the
  external `mcp==2.3.0`): unknown — not bundled with the desktop package, and its
  transitive Python licenses are not collected by the cargo-based script.
- External DWG/CAD converters and system fonts supplied by the user: unknown —
  obtained and licensed by the user, never distributed by OpenArchi.
- The application icon, synthetic sample constructors and first-party code are
  original OpenArchi material, so they are not third-party and are intentionally
  not listed above.
