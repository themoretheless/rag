# What is left after the refactor

Saved on 2026-11-29. The refactor itself is merged. Since then `main` moved on:
storage was ported from DuckDB to lin DiskEngineV2.

## Resolved since 2026-11-29

- `A-42`: multi-leg `rewrite`/`hyde` now packs to `max_context_tokens` once after `fuse_rrf_many` and runs HyDE as `SearchMode::Vec`.
- `A-30` (part 2): added dedicated `AccessRole::Sync` (`RAG_HTTP_SYNC_TOKEN`) so replicas do not need the primary's `Admin` token.
- `A-18` / `A-63`: `bin/eval` `--settings-a/-b` routes through `retrieval::execute_search_with_llm_and_reranker`, and `score_ranked_titles` supports URI/path matching.
- `A-29` (part 2) & `A-55j`: added CI `legacy-duckdb` and `external-db` jobs in `.github/workflows/checks.yml`.
- Stages 6 & 7 (egui and Svelte refactors) are merged on `main`.

## Open items

1. **External repository (`lin`) items from `AUDIT_2026-11-29.md`:**
   - A-14 and the A-13 residue need changes in `themoretheless/lin` (streaming portable backup reader and overlay rollback on commit failure).
   - A-02 was not run against a real DuckDB v26 file.
2. **Transitive `chrono` dependency (`RUSTSEC-2026-0543`):**
   - `chrono` is still pulled transitively via `rmcp 1.4.0` (`schemars/chrono04`); migrating off `chrono` requires upgrading `rmcp 1.4 -> 3.x` alongside rewriting direct workspace uses to `jiff` or `time`.
3. **Stage 9 operational step (live gateway):** re-ingest the edited docs with `ingest_file` and update compiled wiki pages with CAS, as `CLAUDE.md` describes. This needs a running `rag-mcp` server.
4. **Forma migration** (see `FORMA_MIGRATION.md`):
   - Done in Forma: A10 state push, A3 application host, A7 canvas, A5 text styling, A4 popups, A8 SVG path.
   - Left in Forma: A4b (popups in the `.ui` compiler, toast queue), A1 multi-pane layout and A2 large lists (both need changes in `themoretheless/tokenizer`), A6 markdown, A12 large text input, A13 release tag and dependency pins, A14 packaged web host.
   - Left in rag: the UI-free client crate, Forma islands inside the egui app, the host flip, then the web client.
