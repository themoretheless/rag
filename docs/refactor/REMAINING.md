# What is left after the refactor

Saved on 2026-11-29. The refactor itself is merged. Since then `main` moved on:
storage was ported from DuckDB to lin DiskEngineV2.

## Open items

1. **Audit follow-ups.** All findings in `AUDIT_2026-11-29.md` are closed.
   Deferred from it:
   - A-14 and the A-13 residue need changes in lin (streaming backup reader).
   - A-30: a sync-only role, so replicas stop needing the primary's admin token.
   - A-29: a CI job for the ignored external-DB test.
   - A-18: the eval `--settings-a/-b` compare path still builds its legs by hand.
   - Without a reranker, fused rewrite/HyDE legs are packed to the token budget
     separately, so their union can exceed `max_context_tokens`.
   - A-02 was not run against a real DuckDB v26 file.
   - **chrono** is flagged unmaintained (RUSTSEC-2026-0543, ignored in
     `deny.toml`). It is used in 68 source files; moving to `jiff` or `time`
     is its own change.
2. **Stage 9 leftovers.** Re-ingest the edited docs with `ingest_file` and
   update the wiki page with CAS, as `CLAUDE.md` describes. This needs a
   running `rag-mcp` server.
3. **Forma migration** (see `FORMA_MIGRATION.md`).
   - Done in Forma: A10 state push, A3 application host, A7 canvas, A5 text
     styling, A4 popups, A8 SVG path.
   - Left in Forma: A4b (popups in the `.ui` compiler, toast queue), A1
     multi-pane layout and A2 large lists (both need changes in
     `themoretheless/tokenizer`), A6 markdown, A12 large text input, A13
     release tag and dependency pins, A14 packaged web host.
   - Left in rag: the UI-free client crate, Forma islands inside the egui app,
     the host flip, then the web client.
