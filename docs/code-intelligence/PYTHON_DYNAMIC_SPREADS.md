# Dynamic identifier spreads into known variadic slots

Extraction 94 / value capture 10 extends the native graph from literal expansion
to local identifier `*items` and `**options` transfers. Values remain aggregate
may-dependencies. The graph does not pretend an unknown tuple is one positional
element, or an unknown mapping is one keyword value.

Each call retains a source-ordered `argument_modes` inventory: `value`, `star` or
`kw_star`. Literal expansions still lower to individual `value` slots. A dynamic
identifier is captured as its actual local read, so aliases, branch merges and
forwarding through several wrapper functions retain ordinary source evidence.
`dynamic_variadic_argument` connects the aggregate input to the known variadic
parameter and uses the exact argument/return call frame. Distinct invocations
must not mix their inputs. Unused packs do not influence a constant return.

Binding is deliberately bounded:

- `*items` requires a declared variadic positional slot, after all ordinary
  positional slots have already been supplied explicitly.
- `**options` requires a declared variadic keyword slot. Every matchable named
  parameter must be supplied explicitly; an unknown mapping cannot decide which
  required/default parameter was filled.
- Missing fixed slots, ambiguous default selection, non-variadic destinations,
  unknown producers and unsupported mutations remain unverified/unavailable.
- Only local identifier expressions are admitted dynamically. General producer
  calls, attributes, generators, element/key projections and heap effects remain
  open. Existing literal-spread key and evaluation-order restrictions remain.

Every admitted dynamic boundary reports `dynamic_spread_feasibility_unproven`.
Iteration/type validity, cardinality, string-key validity and key collisions are
not established. These boundaries prevent a qualified-complete traversal claim.
The source-dependent edges are candidates; successful runtime invocation and a
single coherent executable path remain unproven. Mapping transfer does not
normalize or invent its unknown keys.

Current and frozen queries share binding rules. Frozen normalization 3 supports
captures 5..10 and validates each mode against retained AST syntax. Older captures
cannot claim identifier-spread semantics; readers limited to capture 9 explicitly
refuse capture 10. Missing or wrong-length mode inventories require live cache
repair. Legacy literal/default/variadic snapshots retain their original behavior
without the new inventory. Completion contexts are unchanged from captures 7..9.

Existing 256 argument/parameter, source capture, graph work, node/edge and frame
bounds apply. A dynamic identifier is one aggregate input, not an unbounded scan
of a runtime iterable. Capture and queries never execute analyzed Python.

Capabilities expose `dynamic_spread_binding=true`, the local-identifier variadic
transfer scope, and `dynamic_spread_shape_proven=false`. Full CFG/CPG, heap/alias
analysis, element/key precision, arbitrary fixed-parameter shape specialization
and representative corpus/performance qualification remain open.

The real stdio runners are `scripts/smoke_python_dynamic_spreads.py` and
`scripts/smoke_python_dynamic_legacy_reader.py`. They use temporary stores, mock
embeddings and disabled LLMs; the legacy reader runs after the new writer exits.

[Qualification and retained evidence](../qualification/python-dynamic-spreads-2026-11-29/README.md).
