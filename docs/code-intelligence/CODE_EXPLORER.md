# Captured code explorer

Open **Код** (`/code`) in the Svelte web client connected to the HTTP gateway.
The explorer uses the gateway's existing reader authentication and shared Store;
it never opens a second database or executes source programs.

1. Select a project/wing, optionally an exact symbol name/ID or stored-path prefix,
   then load the map. Empty project means all projects; symbol IDs and native edge
   scoping keep cross-project definitions separate.
2. Choose **Компоненты связей** for structural connected components or **Вызовы**
   for directed static call relationships. Ambiguous symbol names require choosing
   an exact source definition. These maps do not prove architecture or execution.
3. Select a symbol in the list or graph to read its captured source. Long source
   uses the native optimistic cursor, with explicit next-page controls. Source HTML
   is rendered as escaped text. No live filesystem reads occur.
4. **Что зависит от символа** traverses incoming captured references with location
   and relation evidence. Select a returned symbol to continue exploration.
5. Enter a target name/ID and use **Найти путь** to navigate bounded static paths.
   Ambiguous targets are listed for explicit selection. Each step retains its
   source evidence; no result is proof that a runtime path exists or is absent.

6. **Изменения Git → влияние → тесты** is a separate investigation of an explicit
   allowlisted repository. Select index/working-tree, staged, all or two pinned
   commits. Declaration signatures and before/after impact witnesses are shown
   with related test candidates and broader fallback argv. No command is executed.
   Transient Git symbol IDs are not sent to stored-source reads: their before/after
   signatures and evidence belong to the corresponding captured Git side.
   Signature text changes do not prove public-API or breaking compatibility.

The screen shows index revision and incomplete/stale/parse-error/budget states.
A changed index revision while reading source prompts reloading the map. Delayed
responses from an older map, source selection or path target cannot overwrite the
current selection. A missing result is not a claim of absence.

## Read-only HTTP API

All five routes accept `GET`/`HEAD` with the existing `Read` role. No indexing,
source ingestion, mutation or compiler execution is exposed. The four index
routes use captured source; `/changes` explicitly reads allowlisted Git/working
inputs with the native source revalidation and no-checkout contract.

| Route | Native operation | Main query parameters |
|---|---|---|
| `/v1/code/map` | `CodeSnapshot::repo_map` | `project`, `view=outline/execution/subsystems`, `symbol`, `path`, `path_prefix`, `limit`, `max_depth`, `max_work`, `include_ambiguous` |
| `/v1/code/source` | `CodeIndex::code_read` | `project`, `symbol`/`path`/`document_id`, `max_chars`, `cursor`, line/byte windows |
| `/v1/code/impact` | `CodeSnapshot::query("impact")` | `project` (alias of `impact_project`), `symbol`, `path`, `depth`, `limit`, `impact_relations` |
| `/v1/code/changes` | `git_diff_impact` | `repository`, `scope=working_tree/staged/all/commits`, `before`/`after`, `include_tests`, source/impact/test budgets |
| `/v1/code/path` | `CodeSnapshot::trace_path` | `project`, `from`, `to`, `from_path`, `to_path`, `relations`, `direction`, `max_depth`, `max_paths`, `max_work` |

URL scalars are converted to native JSON scalar types before deserializing the
flattened native query types. Invalid integer/bool/enum values return 400. Explicit
conflicting `project`/`impact_project` filters return 400. Native ambiguity and
incomplete-coverage reports remain successful, inspectable analysis responses.
Source `source=disk` is refused by the native source-read contract.

The UI requests 80 graph nodes, source pages up to 12,000 characters, incoming
reference depth 5 and paths up to 8 edges/3 results. Native caps and omissions
remain visible. These response bounds do not qualify whole-repository loading
cost or general performance. Existing framework/runtime/heap and compiler limits
continue to apply.

## Verification

- `cargo +stable test --locked -p rag-mcp http_api::code_intelligence --lib`:
  real temporary Store -> indexed Rust -> four captured-index HTTP endpoints, source content,
  directed graph, numeric/bool parameters, impact/path witnesses, project isolation,
  stale-input exclusion, and invalid-source/filter rejection. A separate temporary
  Git fixture checks declaration classification, two-sided tests/fallback, source
  nonmutation, allowed-root enforcement and invalid commit selection.
- `cargo +stable test --locked -p rag-mcp code_navigation_policy --lib`: explicit
  reader classification for GET/HEAD and no write method classified as Read.
- `npm run check`, `npm run build`, frontend endpoint/component/navigation tests:
  selection, real request identities, late-response isolation, null project scope,
  escaped source, continuation, impact and path navigation.
- On Node26, run tests with `NODE_OPTIONS=--no-experimental-webstorage` to avoid
  Node's experimental global storage replacing JSDOM storage. CI uses its pinned
  supported Node version; this is a test-host compatibility switch.
