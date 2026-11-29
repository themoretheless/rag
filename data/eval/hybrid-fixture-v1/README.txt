Frozen corpus for the CI hybrid retrieval gate (data/eval/hybrid-fixture-v1.json).

Do not edit these files: the mock embedder hashes the whole text of a chunk, so
any change re-rolls the vector ranks and the gate thresholds stop meaning
anything. Four queries repeat a document verbatim (the vector leg finds it with
cosine 1.0); six are keyword queries. To change the gate, add a new
hybrid-fixture-v2 next to this one.
