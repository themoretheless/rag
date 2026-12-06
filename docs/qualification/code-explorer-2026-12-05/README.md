# CodeExplorer native HTTP/browser qualification

2026-12-05, local Chrome Dev via Playwright, actual rag-mcp HTTP service on 127.0.0.1:17432, own temporary Lin database. Production database was not accessed.

`browser-checks.json` records nine passing checks and no page errors: native map, captured source, incoming caller impact, cross-file static path, Git declaration signature delta, related tests, broader fallback, bounded before/after layout for long argv, and directed arrow endpoints outside node bodies. Screenshots were inspected; browser rendering exposed horizontal overflow, corrected with bounded grid columns and verified again.

Fixture has checkout → charge → validate/save → audit and a test caller. Git baseline `charge()` changed to `charge() -> bool`. Native map returned 12 nodes and eight edges. The Git report uses separate captured Git snapshots; its symbols are not used as IDs for stored-source navigation. These are bounded static relationships, not runtime or breaking-compatibility proof.

## Frontend checks

Svelte check: zero errors and warnings. Production build passed. Focused API/view/Git tests: 11/11 passed with unchanged assertions and default timeouts. Serial full frontend run: 264 passed, one five-second workflow timeout on the heavily overloaded host; the unchanged focused rerun passed. This does not qualify the whole frontend suite as green. Node 26 requires NODE_OPTIONS=--no-experimental-webstorage for the existing JSDOM environment.

## Reproduction

Drivers preserve the exact local experiment, including temporary absolute paths. `fixture/` contains the input repository source, and native response JSON preserves the actual output. Start an isolated HTTP service with an allowed ingest root, run the dev proxy against that service, then adapt browser-driver.cjs constants to the fixture root. Do not point the fixture driver at a production database. No browser action executes the displayed test argv.

## Directed-edge regression follow-up

Arrow paths now clip to the node rectangle boundary with tip clearance. Self calls use a distinct curved loop above the node. Seven geometry regressions cover horizontal, vertical, diagonal and self edges; these and the five existing view tests passed (12/12). Real native browser rerender passed 9/9, and the inspected map screenshot visibly shows diagnostics → report. Svelte check and scoped ESLint passed.

## Final unchanged full frontend gate

Final serial run completed successfully: **38/38 files, 272/272 tests**, 131.26 seconds. Command: `NODE_OPTIONS=--no-experimental-webstorage npm test -- --reporter=dot --maxWorkers=1 --minWorkers=1`. Assertions and default timeouts remained unchanged. This successful final run supersedes the earlier host-load timeout; its log is preserved as `frontend-full-tests.log`.
