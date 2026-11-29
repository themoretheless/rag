#!/usr/bin/env python3
"""Aggregate dynamic identifier spread transfers through a real isolated MCP server."""
import json
from pathlib import Path
import sys
import tempfile
from smoke_file_imports import StartupClient


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else "target/debug/rag-mcp"
    with tempfile.TemporaryDirectory(prefix="rag-dynamic-spreads-") as tmp:
        root = Path(tmp).resolve()
        source = root / "sources"
        lib = (
            'def sink(*values):\n    return values\n'
            'def mapping(**values):\n    return values\n'
            'def constant(*values, **options):\n    return 7\n'
            'def relay(*items):\n    return sink(*items)\n'
            'def chain(*items):\n    forwarded = items\n    return relay(*forwarded)\n'
            'def named_relay(**options):\n    return mapping(**options)\n'
            'def prefixed(head, *tail):\n    return tail\n'
            'def fixed(value=17, *tail, **options):\n    return value\n'
            'def named(flag=23, **options):\n    return flag\n'
        )
        app = (
            'from lib import sink, mapping, constant, chain, named_relay, prefixed, fixed, named\n'
            'def entry(wanted, ignored):\n    return chain(wanted)\n'
            'def other(foreign):\n    return chain(foreign)\n'
            'def keyword_entry(wanted, ignored):\n    return named_relay(key=wanted)\n'
            'def alias(value):\n    forwarded = value\n    return sink(*forwarded)\n'
            'def branch(flag, left, right):\n    if flag:\n        pack = left\n    else:\n        pack = right\n    return sink(*pack)\n'
            'def multiple(left, right):\n    return sink(*left, *right)\n'
            'def multiple_keywords(left, right):\n    return mapping(**left, **right)\n'
            'def mixed(left, right):\n    return constant(*left, **right)\n'
            'def empty():\n    return chain()\n'
            'def known_prefix(wanted, ignored):\n    return prefixed(ignored, *wanted)\n'
            'def known_head(wanted, ignored):\n    return fixed(wanted, *ignored)\n'
            'def known_named(wanted, ignored):\n    return named(flag=wanted, **ignored)\n'
            'def after_named(wanted, ignored):\n    return named(**ignored, flag=wanted)\n'
            'def unknown_fixed_star(items):\n    return fixed(*items)\n'
            'def unknown_fixed_keyword(options):\n    return fixed(**options)\n'
            'def unknown_named(options):\n    return named(**options)\n'
            'def unknown_producer():\n    return sink(*producer())\n'
            'def mutation(values):\n    values.append(0)\n    return sink(*values)\n'
        )
        for name, body in {"alpha/lib.py": lib, "alpha/app.py": app, "beta/lib.py": 'def sink(*external):\n    return external\n'}.items():
            path = source / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body)
        with StartupClient(binary, root, source) as mcp:
            for project in ("alpha", "beta"):
                result = mcp.call("sync_sources", dict(path=str(source/project), wing=project))
                assert not result.get("errors"), result

            def flow(name, **extra):
                return mcp.call("data_slice", dict(symbol=name, project="alpha", depth=30, **extra))

            def names(r):
                return {i["node"]["name"] for i in r["items"] if i["node"]["name"]}

            inputs = {"call_argument", "default_argument", "variadic_argument", "empty_variadic_argument", "dynamic_variadic_argument"}

            def validate(r):
                assert r["status"] == "data_slice" and r["capture_format"] == 10, r
                assert r["dynamic_spread_binding"] and not r["dynamic_spread_shape_proven"], r
                assert not r["qualified_subset_traversal_complete"] and not r["runtime_path_proven"] and not r["absence_proven"], r
                assert "external" not in names(r), r
                for item in r["items"]:
                    node = item["node"]
                    assert item["source"]["project"] == "alpha", item
                    raw = Path(item["source"]["path"]).read_bytes()
                    if node["name"]:
                        assert raw[node["start_byte"]:node["end_byte"]].decode() == node["name"], item
                    witness = item["witness"]
                    assert witness["complete_to_seed"] and witness["call_contexts_matched"], item
                    at, stack = witness["seed_node_id"], []
                    for step in witness["steps"]:
                        start, end = (step["target"], step["source"]) if step["reversed"] else (step["source"], step["target"])
                        assert at == start and stack == step["from_stack"], item
                        frame = step["call_context"]
                        if frame:
                            enter = step["relation"] in inputs and not step["reversed"] or step["relation"] == "return_to_call" and step["reversed"]
                            if enter:
                                stack.append(frame)
                            elif stack:
                                assert stack[-1] == frame, item
                                stack.pop()
                        assert stack == step["to_stack"], item
                        at = end
                    assert at == node["id"] and stack == item["call_stack"], item

            for name in ("entry", "keyword_entry", "known_prefix", "known_head", "known_named", "after_named"):
                r = flow(name)
                validate(r)
                assert "wanted" in names(r) and "ignored" not in names(r) and "foreign" not in names(r), r
            entry = flow("entry")
            assert any(e["relation"] == "dynamic_variadic_argument" for e in entry["edges"]), entry
            assert any(d["kind"] == "dynamic_spread_feasibility_unproven" for d in entry["call_boundary_diagnostics"]), entry
            for name in ("multiple", "multiple_keywords"):
                r = flow(name)
                validate(r)
                assert {"left", "right"} <= names(r), r
            branch = flow("branch")
            validate(branch)
            assert {"flag", "left", "right"} <= names(branch), branch
            alias = flow("alias")
            validate(alias)
            assert "value" in names(alias), alias
            mixed = flow("mixed")
            validate(mixed)
            assert "left" not in names(mixed) and "right" not in names(mixed), mixed
            empty = flow("empty")
            validate(empty)
            assert any(i["node"]["kind"] == "empty_variadic" for i in empty["items"]), empty
            for name in ("unknown_fixed_star", "unknown_fixed_keyword", "unknown_named"):
                r = flow(name)
                validate(r)
                assert r["call_boundary_diagnostics_total"] > 0 and not any(e["relation"] in inputs | {"return_to_call"} for e in r["edges"]), r
            for name in ("unknown_producer", "mutation"):
                assert flow(name)["status"] != "data_slice", name
            forward = flow("entry", variable="wanted", direction="forward")
            validate(forward)
            assert "foreign" not in names(forward), forward
            for budget in (1, 8, 32, 256):
                r = flow("entry", max_work=budget)
                assert r["work"] <= budget, r
            before = mcp.call("index_status", {})["index_rev"]
            path = source/"alpha/lib.py"
            path.write_text(lib.replace('return sink(*items)', 'return sink()'))
            mcp.call("ingest_file", dict(path=str(path), wing="alpha"))
            stale = flow("entry")
            assert stale["stale_documents"] and not any(e["relation"] == "dynamic_variadic_argument" for e in stale["edges"]), stale
            mcp.call("sync_sources", dict(path=str(source/"alpha"), wing="alpha"))
            changed = flow("entry")
            validate(changed)
            assert "wanted" not in names(changed), changed
            status = mcp.call("index_status", {})
            frozen = mcp.call("diff", dict(before=before, after=status["index_rev"], project="alpha", limit=200))["data_flow_comparison"]
            assert frozen["available"] and frozen["capture_format"] == 10 and frozen["edges_removed_total"] > 0 and not frozen["complete_for_captured_scope"], frozen
            checks = ["positional_wrapper_chain", "keyword_wrapper", "local_alias", "branch_merge", "multiple_star_packs", "multiple_keyword_packs", "mixed_packs_constant_independence", "empty_forwarded_pack", "known_prefix", "explicit_head_independence", "explicit_named_before_pack", "explicit_named_after_pack", "unknown_fixed_slot_guard", "unknown_default_guard", "producer_expression_guard", "mutation_guard", "aggregate_mode_diagnostic", "incomplete_feasibility_contract", "matched_nested_frames", "forward_contexts", "source_anchors", "project_isolation", "work_budgets", "stale_transfer_exclusion", "sync_transfer_removal", "frozen_dynamic_transfer_diff"]
            report = dict(status="passed", checks=checks, index_status=status, production_database_touched=False, analyzed_python_executed=False)
            if len(sys.argv) > 2:
                Path(sys.argv[2]).write_text(json.dumps(report, indent=2)+"\n")
            print(json.dumps(report))


if __name__ == "__main__":
    main()
