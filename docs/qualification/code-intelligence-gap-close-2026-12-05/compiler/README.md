# Compiler gap close — 2026-12-05

G-C01: capture benchmark now forwards explicitly supplied --allow-build-scripts;
no opt-in is granted by default. G-C02: source coordinates use LF boundaries,
so U+2028/U+2029/NEL inside Rust literals and CRLF files retain exact columns.
Both had failing regression tests before their fixes.

G-C03: reporter audits actual final capture bytes/hashes and timed-reference
identity, recomputes final native scores from labels, and compares actual per-site
MCP rows. Boolean receipts alone no longer close a control gate. Current qualifier
retains ast/compiler-parity.json. Legacy evidence without these rows requires a
new qualification; historical reports are unchanged. A reusable final-control CLI
is available as scripts/qualify_rust_compiler_determinism.py.

G-C04: report context derives observed index formats and recorded host metadata,
rejects missing/conflicting format evidence, and labels report generation time
as UTC. Historical package versions are labelled baseline-versions.json rather
than current runtime provenance. Metadata falsification guards cover these paths.

Actual integration: six captures run through the real native prepare binary,
Cargo, and rust-analyzer on three minimal library fixtures. Ryu executes its
reviewed boolean-cfg build script only with explicit opt-in. All calls after
Unicode separators resolve to the exact target anchor. Real stdio MCP plus a
native exporter pass one independently handwritten positive call in both AST and
compiler modes. The reusable final-control driver performs two more real captures
with identical bytes and another native/MCP gate; the strict audit passes.

These fixtures are functional regressions, not the upstream itoa/ryu/memchr
repositories and not new comparative accuracy/speed evidence. The old real-repo
1183-label/552-positive results remain historical. No production store is opened.
All stdlib Python CI scripts pass; four optional CST tests skip without their
optional parser dependency and all pass in the recorded isolated dependency env.

G-C05: format95 optional normal/tests artifact views preserve legacy normal
admission. Test capture uses the actual Cargo root test cfg and no-run compile,
then a single-root rust-project provider model: no global cfg(test), normal
sysroot, no dependencies. Unsupported scopes reject capture; build.rs requires
explicit opt-in. Normal/test roots coexist only across views. The actual frozen95
helper/server pass all ten checks in test-view-smoke/result.json, including real
MCP affected_tests compiler admission/provenance, normal isolation, warm no-op,
stale exclusion and restored admission. An independent fixture copy executes one
unit test. Test capture itself executes no tests. Binary hashes are retained in
test-view-smoke/binary-receipt.json. No comparative performance claim is made.

Raw capture evidence copied into this documentation directory is gzip-compressed
to avoid treating qualification payloads as active compiler artifacts on ingest.
checkpoint-c01-c04.json records the earlier phase94 checkpoint; it is historical
within this run and does not claim hashes for the later C05 source.
