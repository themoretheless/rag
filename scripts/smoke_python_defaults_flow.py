#!/usr/bin/env python3
"""Definition defaults, aggregate packs and bounded literal spreads via real MCP."""
import json
from pathlib import Path
import sys
import tempfile
from smoke_file_imports import StartupClient


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else "target/debug/rag-mcp"
    with tempfile.TemporaryDirectory(prefix="rag-defaults-flow-") as tmp:
        root = Path(tmp).resolve()
        source = root / "sources"
        library = (
            'def choose(value=-17):\n    "documentation"\n    return value\n'
            'def head(left, right=19):\n    return left\n'
            'def positional(*args):\n    return args\n'
            'def keywords(**kwargs):\n    return kwargs\n'
            'def policy(head, /, *args, flag=23, **kwargs):\n    return flag\n'
            'def shadow(head=31, /, **kwargs):\n    return head\n'
            'def kwargs_shadow(head=31, /, **kwargs):\n    return kwargs\n'
            'def requiredkw(*, required):\n    return required\n'
        )
        app = (
            'from lib import choose, head, positional, keywords, policy, shadow, kwargs_shadow, requiredkw\n'
            'def omitted():\n    return choose()\n'
            'def empty_spreads():\n    return choose(*(), **{})\n'
            'def explicit_none():\n    return choose(None)\n'
            'def explicit(wanted):\n    return choose(wanted)\n'
            'def named_explicit(wanted):\n    return choose(value=wanted)\n'
            'def unused(wanted):\n    return head(wanted)\n'
            'def collect(first, second):\n    return positional(first, second)\n'
            'def named(first, second):\n    return keywords(a=first, b=second)\n'
            'def packed_expansion(first, second):\n    return positional(*(first, second))\n'
            'def kw_expansion(first, second):\n    return keywords(**{"a": first, "b": second})\n'
            'def empty_pos():\n    return positional()\n'
            'def empty_kw():\n    return keywords()\n'
            'def expanded(wanted, ignored):\n    return head(*[wanted], **{"right": ignored})\n'
            'def tuple_expanded(wanted, ignored):\n    return head(*(wanted, ignored))\n'
            'def policy_default(ignored):\n    return policy(ignored)\n'
            'def policy_explicit(wanted, ignored):\n    return policy(ignored, wanted, flag=wanted, extra=ignored)\n'
            'def posonly_shadow(ignored):\n    return shadow(head=ignored)\n'
            'def kwargs_shadowed(wanted):\n    return kwargs_shadow(head=wanted)\n'
            'def keyword_required(wanted):\n    return requiredkw(required=wanted)\n'
            'def missing():\n    return head()\n'
            'def too_many(wanted):\n    return head(wanted, wanted, wanted)\n'
            'def missing_keyword():\n    return requiredkw()\n'
            'def invalid_keyword_pos(wanted):\n    return requiredkw(wanted)\n'
            'def collision(wanted):\n    return head(wanted, left=wanted)\n'
            'def dynamic_pos(values):\n    return head(*values)\n'
            'def dynamic_kw(values):\n    return head(**values)\n'
            'def duplicate_literal(value):\n    return head(**{"left": value, "left": 0})\n'
            'def unicode_dict(value):\n    return head(**{"𝒍eft": value})\n'
            'def reordered_star(value):\n    return head(left=value, *())\n'
        )
        fixtures = {"alpha/lib.py": library, "alpha/app.py": app,
                    "alpha/unsafe.py": 'def mutable(value=[]):\n    return value\ndef effectful(value=build()):\n    return value\n',
                    "beta/lib.py": 'def choose(foreign=-99):\n    return foreign\n'}
        for name, body in fixtures.items():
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

            def values(r):
                return {Path(i["source"]["path"]).read_bytes()[i["node"]["start_byte"]:i["node"]["end_byte"]].decode()
                        for i in r["items"] if i["node"]["kind"] in ("literal", "expression")}

            inputs = {"call_argument", "default_argument", "variadic_argument", "empty_variadic_argument"}

            def validate(r):
                assert r["status"] == "data_slice" and r["capture_format"] == 10, r
                assert r["default_argument_binding"] and r["spread_argument_binding"] and r["variadic_parameter_binding"], r
                assert not r["variadic_element_selection_proven"] and not r["runtime_path_proven"] and not r["full_program_slice"], r
                assert "foreign" not in names(r), r
                for item in r["items"]:
                    node = item["node"]
                    assert item["source"]["project"] == "alpha", item
                    raw = Path(item["source"]["path"]).read_bytes()
                    if node["name"]:
                        assert raw[node["start_byte"]:node["end_byte"]].decode() == node["name"], item
                    witness = item["witness"]
                    assert witness["complete_to_seed"] and witness["call_contexts_matched"], item
                    stack = []
                    at = witness["seed_node_id"]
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

            omitted = flow("omitted")
            validate(omitted)
            assert "-17" in values(omitted) and any(e["relation"] == "default_argument" for e in omitted["edges"]), omitted
            empty_spreads = flow("empty_spreads")
            validate(empty_spreads)
            assert "-17" in values(empty_spreads), empty_spreads
            explicit_none = flow("explicit_none")
            validate(explicit_none)
            assert "None" in values(explicit_none) and "-17" not in values(explicit_none), explicit_none
            for name in ("explicit", "named_explicit", "unused", "expanded", "tuple_expanded", "policy_explicit", "kwargs_shadowed", "keyword_required"):
                r = flow(name)
                validate(r)
                assert "wanted" in names(r) and "ignored" not in names(r), r
                assert not any(e["relation"] == "default_argument" for e in r["edges"]), r
            for name in ("collect", "named", "packed_expansion", "kw_expansion"):
                r = flow(name)
                validate(r)
                assert {"first", "second"} <= names(r) and any(e["relation"] == "variadic_argument" for e in r["edges"]), r
            for name in ("empty_pos", "empty_kw"):
                r = flow(name)
                validate(r)
                assert any(i["node"]["kind"] == "empty_variadic" for i in r["items"]), r
            for name, literal in (("policy_default", "23"), ("posonly_shadow", "31")):
                r = flow(name)
                validate(r)
                assert literal in values(r) and "ignored" not in names(r), r
            for name in ("missing", "too_many", "missing_keyword", "invalid_keyword_pos", "collision", "dynamic_pos", "dynamic_kw"):
                r = flow(name)
                validate(r)
                assert r["call_boundary_diagnostics_total"] > 0 and not any(e["relation"] in inputs | {"return_to_call"} for e in r["edges"]), r
            for name in ("duplicate_literal", "unicode_dict", "reordered_star", "mutable", "effectful"):
                assert flow(name)["status"] != "data_slice", (name, flow(name))
            for budget in (1, 8, 32, 256):
                r = flow("omitted", max_work=budget)
                assert r["work"] <= budget, r
            forward = flow("collect", variable="first", direction="forward")
            validate(forward)
            assert "args" in names(forward) and "second" not in names(forward), forward
            old_rev = mcp.call("index_status", {})["index_rev"]
            path = source/"alpha/lib.py"
            path.write_text(library.replace("=-17", "=-29"))
            mcp.call("ingest_file", dict(path=str(path), wing="alpha"))
            stale = flow("omitted")
            assert stale["stale_documents"] and not any(e["relation"] == "default_argument" for e in stale["edges"]), stale
            mcp.call("sync_sources", dict(path=str(source/"alpha"), wing="alpha"))
            refreshed = flow("omitted")
            validate(refreshed)
            assert "-29" in values(refreshed) and "-17" not in values(refreshed), refreshed
            status = mcp.call("index_status", {})
            frozen = mcp.call("diff", dict(before=old_rev, after=status["index_rev"], project="alpha", limit=200))["data_flow_comparison"]
            assert frozen["available"] and frozen["capture_format"] == 10 and frozen["nodes_changed_total"] > 0, frozen
            checks = ["definition_literal_default", "empty_static_spreads", "explicit_none_override", "explicit_override", "named_override", "unused_default_independence", "aggregate_args", "aggregate_kwargs", "spread_into_args", "spread_into_kwargs", "empty_args", "empty_kwargs", "list_and_dict_spreads", "tuple_spread", "keyword_only_default", "keyword_only_override", "positional_only_shadow", "kwargs_posonly_key", "required_keyword", "invalid_binding_guards", "dynamic_spread_guards", "mutable_default_guard", "effectful_default_guard", "dictionary_key_scope", "star_evaluation_order_guard", "source_anchors", "matched_default_pack_frames", "forward_variadic_frames", "project_isolation", "work_budgets", "stale_default_exclusion", "sync_default_refresh", "frozen_default_change"]
            report = dict(status="passed", checks=checks, index_status=status, production_database_touched=False, analyzed_python_executed=False)
            if len(sys.argv) > 2:
                Path(sys.argv[2]).write_text(json.dumps(report, indent=2)+"\n")
            print(json.dumps(report))


if __name__ == "__main__":
    main()
