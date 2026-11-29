# Defaults, variadic parameters and static literal expansion

Extraction 93 / value capture 9 extends the bounded native Python graph. Defaults
and variadic contracts are source facts, not guesses from call arity. Captured
functions now retain a parameter inventory with positional-only,
positional-or-keyword, keyword-only, `*args` and `**kwargs` roles. The shared binder
serves current `data_slice` queries and immutable graph comparison.

Only immutable definition literals are supported as defaults: numeric, boolean,
None, non-interpolated strings, and signed numeric literals. Defaults retain
their declaration spans. A matched `default_argument` input is added only when a
captured qualified call omits the parameter. An explicit argument, including
None, overrides it. No unconditional default-to-parameter edge contaminates
explicit calls. Unused defaults do not influence a constant or independent
return. This models definition-time source values; it never evaluates a default
at call time or executes analyzed Python. Mutable containers, name lookups,
factories, annotations and other effectful/default syntax remain unavailable.

Variadic parameters are aggregate may-dependencies. Every supplied excess
positional/named value contributes a `variadic_argument` input to the respective
pack. Empty packs use a generated `empty_variadic` fact anchored to the parameter
declaration, with `empty_variadic_argument` provenance. That range identifies
declaration evidence, not a fabricated empty-tuple/dictionary token. An unused
pack contributes no dependency to the returned slice. Element/key selection,
cardinality, heap identity, mutations, aliasing and runtime feasibility are not
proved. Direct aggregate parameter reads are supported; indexing/get/mutation and
dynamic forwarding remain separate open work.

All four argument-input relations (`call_argument`, `default_argument`,
`variadic_argument`, `empty_variadic_argument`) match the exact call frame when
crossing a `return_to_call` boundary. Explicit calls cannot acquire another
invocation's default. A function chosen as an unbound root may include captured
callers; hypothetical uncaptured invocations are not synthesized.

Calls can expand direct tuple/list literals with `*` and direct dictionary
literals with `**`. Values retain their actual expression spans and supported
source evaluation order. Dictionary keys are restricted to plain quoted ASCII
identifier strings, without escape decoding or NFKC guesses. Repeated keys,
nested/dynamic expansions, generators and starred expressions after keyword
arguments are rejected. The latter avoids pretending source order equals Python
evaluation order for mixed forms. Expansion, header capture and named binding
remain bounded at 256 parameters/arguments, with structural visits charged to
capture/normalization work. Existing graph traversal/node/context limits remain.

Missing required arguments, duplicate ordinary bindings, excess positional
arguments and invalid keyword-only/positional-only bindings produce unverified
call boundaries rather than result edges. Positional-only names may separately
become keys in `**kwargs` when the declaration permits it.

Capture 9 requires `parameter_bindings`; missing inventories require current
cache repair. Frozen normalization 3 supports captures 5..9, reparses declaration
roles/default spans and call expansion, and checks referenced default/empty-pack
facts. Older captures cannot claim new default/variadic/spread semantics. Legacy
plain positional/keyword captures use their original binder. Completion-context
identity is unchanged from captures 7/8. Old capture-8 readers explicitly refuse
capture 9, preventing silent arity-based reinterpretation.

Capabilities expose `default_argument_binding=true` with the immutable-literal
scope, `variadic_parameter_binding=true` and `spread_argument_binding=true` with
the static-literal scope. `variadic_element_selection_proven=false`, runtime,
alias and full-program proof flags remain false. This does not supply a complete
CFG/CPG, other-language flow or compiler/runtime qualification.

The real MCP runner is `scripts/smoke_python_defaults_flow.py`; the separate
`smoke_python_defaults_legacy_reader.py` checks two executable versions reading
the same temporary immutable history sequentially. Embeddings are mocked, LLMs
disabled, and fixture Python is never executed.

[Qualification and retained evidence](../qualification/python-defaults-flow-2026-11-29/README.md).
