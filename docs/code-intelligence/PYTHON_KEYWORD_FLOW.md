# Python named-argument value candidates

Extraction format 92 extends `data_slice` call boundaries to complete explicit
positional/keyword bindings of captured plain Python functions. Source values
are captured in their original evaluation order. Keyword identifiers and
parameter names share NFKC binding identity; occurrence spans retain source
spelling. Reordered keywords map to declared names, not to source positions.

The same binder supplies current graph queries and immutable value-history
comparison. Call-site frames still match argument and return transitions, so
shared callees do not mix values from different calls. Unused parameters do not
become dependencies of a constant return. A positional argument followed by
keywords is supported if each parameter is assigned exactly once. Missing or
unknown names and positional/keyword collisions leave the call boundary
unverified and produce no argument or return edges. Duplicate keyword syntax
and positional-after-keyword forms make function capture unavailable.

Defaults, typed/positional-only/keyword-only/variadic declarations, spread
arguments, methods/closures and dynamic targets remain unsupported. This is
static candidate binding, not compiler or runtime invocation proof. Analyzed
source is never executed. Full CFG/CPG, heap/alias flow and predicate feasibility
remain open.

Named lookup charges the existing graph work budget for scanned target nodes,
parameters and supplied arguments before constructing bindings; edge work is
charged separately. Captured argument/parameter counts remain bounded at 256.
Current query and index capabilities expose `named_argument_binding=true`,
`default_argument_binding=false` and `spread_argument_binding=false`.

The additive `argument_names` call field is present in new captures, including
an empty list for calls containing only positional arguments. Missing fields require current-cache repair.
Legacy frozen positional captures (5/6/7) may omit it and still compare without
fabricated changes. Current capture 8 requires the field; older readers explicitly
refuse capture 8. A legacy capture claiming keyword syntax is rejected. Value capture format 8 and normalization format 3 are current;
the extraction-version change forces old syntax caches to refresh.

Frozen normalization additionally reparses the retained source and validates
each call's argument count, name sequence, value byte spans and completion
context. Missing or corrupted keyword metadata cannot silently become positional
bindings. Source order/name edits remain visible in captured syntax and call
edges; changes in parameter declaration order preserve named call bindings.
Unsupported/legacy coverage exclusions remain explicit.

`scripts/smoke_python_keyword_flow.py` tests the real stdio MCP pipeline in
temporary databases with mock embeddings and disabled LLMs. It covers named and
mixed bindings, normalized names, nested frames, unused inputs, invalid bindings,
budgets, source anchors, project isolation, stale exclusion, sync and frozen diff.

[Qualification and retained evidence](../qualification/python-keyword-flow-2026-11-29/README.md).
