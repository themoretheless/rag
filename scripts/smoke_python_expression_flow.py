#!/usr/bin/env python3
"""Exercise value candidates through real stdio MCP; never execute fixture code."""
import json
from pathlib import Path
import sys
import tempfile

from smoke_file_imports import StartupClient


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else "target/debug/rag-mcp"
    with tempfile.TemporaryDirectory(prefix="rag-expression-flow-") as tmp:
        root = Path(tmp).resolve()
        source = root / "sources"
        app = (
            "from lib import identity, constant\n"
            "def request_value(flag, primary, fallback):\n"
            "    return identity(primary) if flag else identity(fallback)\n"
            "def defaults(preferred, backup):\n    return preferred or identity(backup)\n"
            "def access(enabled, token):\n    return (not enabled) and identity(token)\n"
            "def nested(flag, left, right):\n    return (left or identity(right)) if flag else 0\n"
            "def independent(flag, secret):\n    ignored = secret if flag else 0\n    return 9\n"
            "def fixed(flag, secret):\n    return constant(secret) if flag else 0\n"
            "def protected(flag, yes, no, recovery):\n    try:\n        return yes if flag else no\n    except:\n        return recovery\n"
            "def unsupported(flag, value):\n    return (saved := value) if flag else 0\n"
        )
        fixtures = {
            "alpha/app.py": app,
            "alpha/lib.py": "def identity(value):\n    return value\ndef constant(unused):\n    return 7\n",
            "beta/lib.py": "def identity(foreign):\n    return foreign\n",
        }
        for name, body in fixtures.items():
            path = source / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body)
        with StartupClient(binary, root, source) as mcp:
            for project in ("alpha", "beta"):
                sync = mcp.call("sync_sources", dict(path=str(source / project), wing=project))
                assert not sync.get("errors"), sync

            def flow(name, **extra):
                return mcp.call("data_slice", dict(symbol=name, project="alpha", depth=30, **extra))

            def names(result):
                return {i["node"]["name"] for i in result["items"] if i["node"]["name"]}

            def validate(result):
                assert result["status"] == "data_slice", result
                assert result["conditional_expression_dependencies"] and result["short_circuit_operand_candidates"], result
                assert not result["short_circuit_selection_proven"] and not result["runtime_path_proven"], result
                assert not result["full_program_slice"] and not result["absence_proven"], result
                assert "foreign" not in names(result), result
                for item in result["items"]:
                    node = item["node"]
                    assert item["source"]["project"] == "alpha", item
                    token = Path(item["source"]["path"]).read_bytes()[node["start_byte"]:node["end_byte"]].decode()
                    if node["name"] is not None:
                        assert token == node["name"], item
                    assert item["witness"]["complete_to_seed"] and item["witness"]["call_contexts_matched"], item

            for name, expected in {
                "request_value": {"flag", "primary", "fallback", "value"},
                "defaults": {"preferred", "backup", "value"},
                "access": {"enabled", "token", "value"},
                "nested": {"flag", "left", "right", "value"},
                "protected": {"flag", "yes", "no", "recovery"},
            }.items():
                result = flow(name)
                validate(result)
                assert expected <= names(result), result
                assert any(e["relation"] == "control_dependency" for e in result["edges"]), result
            unused = flow("independent")
            validate(unused)
            assert names(unused) == set(), unused
            fixed = flow("fixed")
            validate(fixed)
            assert "flag" in names(fixed) and "secret" not in names(fixed), fixed
            forward = flow("request_value", variable="primary", direction="forward")
            validate(forward)
            assert "value" in names(forward) and "fallback" not in names(forward), forward
            for budget in (1, 8, 32):
                bounded = flow("nested", max_work=budget)
                assert bounded["work"] <= budget, bounded
            assert flow("unsupported")["status"] != "data_slice"
            old_rev = mcp.call("index_status", {})["index_rev"]
            edited = app.replace("else identity(fallback)", "else 0")
            (source / "alpha/app.py").write_text(edited)
            mcp.call("ingest_file", dict(path=str(source / "alpha/app.py"), wing="alpha"))
            stale = flow("request_value")
            assert stale["status"] != "data_slice" and stale["stale_documents"], stale
            mcp.call("sync_sources", dict(path=str(source / "alpha"), wing="alpha"))
            updated = flow("request_value")
            validate(updated)
            assert "fallback" not in names(updated) and "primary" in names(updated), updated
            status = mcp.call("index_status", {})
            diff = mcp.call("diff", dict(before=old_rev, after=status["index_rev"], project="alpha", limit=100))["data_flow_comparison"]
            assert diff["available"] and diff["nodes_changed_total"] > 0, diff
            assert not diff["runtime_path_proven"], diff
            report = dict(status="passed", checks=["conditional_values", "or_operands", "and_operands", "nested_calls", "truth_exception_handler", "unrelated_exclusion", "constant_return_independence", "matched_forward_frames", "work_budgets", "unsupported_guard", "project_isolation", "source_anchors", "stale_exclusion", "sync_refresh", "frozen_diff"], index_status=status, production_database_touched=False, source_applications_executed=False)
            if len(sys.argv) > 2:
                Path(sys.argv[2]).write_text(json.dumps(report, indent=2) + "\n")
            print(json.dumps(report))


if __name__ == "__main__":
    main()
