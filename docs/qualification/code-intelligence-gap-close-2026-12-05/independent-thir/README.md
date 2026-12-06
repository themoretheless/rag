# Fresh independent rustc THIR correspondence

The exact historical compiler, `nightly-2026-11-29` / rustc 1.102.0-nightly
(6181cc4f0 2026-11-28), independently confirms **96 of the unchanged 100 common
callable pairs** on the restored SHA256-pinned library sources. This is source
function-item identity agreement, not a 96% precision score or runtime dispatch
proof. No expected pair was removed and no observed mapped pair disagreed with
the reference.

| Library | Reference pairs | Independently confirmed | Retained unconfirmed |
|---|---:|---:|---:|
| itoa | 5 | 5 | 0 |
| Ryu | 14 | 14 | 0 |
| memchr | 81 | 77 | 4 |
| Total | 100 | 96 | 4 |

Each library was compiled sequentially in a disposable copy, with an isolated
Cargo target directory and one build job. The original 74-file inventory stayed
unchanged. Actual `cargo rustc --offline --lib ... -- --print cfg` output had to
equal the captured compiler cfg, verified build-script cfg and manifest-derived
feature closure before a fresh `-Zunpretty=thir-tree` dump was accepted. This
includes Ryu's `check_cfg` and memchr's `default`, `std` and `alloc` features.
The exact rustc executable SHA256 is checked before and after capture.

The audit maps a rustc DefId to a source definition only when its root body span
exactly equals a unique Tree-sitter function body span. It maps an admitted call
anchor using the smallest containing original-hygiene THIR call span. It does
not use a symbol-name guess or a rust-analyzer answer to select a target.
Unicode scalar columns are converted to UTF8 byte columns. Ambiguous spans,
non-original hygiene, missing bodies and indirect calls fail closed. Unit
coverage checks Unicode positions, hygiene exclusion and equal-span ambiguity.

All 314 admitted source call anchors remain in the report: 120 map to local
source definitions, 189 observe external function items, 3 lack an exact local
body mapping and 2 lack a usable source call span. External DefIds are not proof
that no local runtime implementation can execute.

The four retained unconfirmed pairs are in memchr:

- `src/arch/all/memchr.rs:877` to `src/arch/all/memchr.rs:892`.
- `src/arch/generic/packedpair.rs:312` to `src/ext.rs:21`.
- `src/ext.rs:32` to `src/ext.rs:21`.
- `src/ext.rs:36` to `src/ext.rs:26`.

These lines are one-based; JSON anchor positions are zero-based. Each unresolved
call has an explicit status in `memchr/audit.json`. Trait declarations without
an exact body span and unavailable spans are not silently accepted or counted
as errors. The original **570 positive SCIP sites and 18 disabled positive
labels remain unchanged**. This additional 100-pair cohort audit does not
replace that larger denominator or supply an independent oracle for every site,
configuration, generated definition or runtime dispatch.

`summary.json` and per-library `audit.json` retain every confirmed/unconfirmed
pair, every admitted call status, cfg context and compiler identity. Compressed
fresh dumps and command logs are included. `provenance.json` pins the capture
inputs, source manifest and all persisted artifacts; `harness/` contains the
frozen executable Python source. `preflight-path-failure.log` preserves the
initial canonical `/tmp` mirror guard failure, fixed before any compilation by
resolving the disposable mirror path. No production database was opened. Wall
times are functional-run diagnostics under heavy host load, not performance
measurements.
