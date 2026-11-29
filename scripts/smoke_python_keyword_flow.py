#!/usr/bin/env python3
"""Real isolated MCP keyword value-flow scenarios; fixture Python is not executed."""
import json
from pathlib import Path
import sys
import tempfile

from smoke_file_imports import StartupClient


def main():
    binary = sys.argv[1] if len(sys.argv) > 1 else "target/debug/rag-mcp"
    with tempfile.TemporaryDirectory(prefix="rag-keyword-flow-") as tmp:
        root = Path(tmp).resolve()
        source = root / "sources"
        app = (
            "from lib import first, constant\n"
            "def configured(wanted, ignored):\n    return first(right=ignored, left=wanted)\n"
            "def mixed(wanted, ignored):\n    return first(wanted, right=ignored)\n"
            "def normalized(wanted, ignored):\n    return first(right=ignored, 𝒍eft=wanted)\n"
            "def fixed(secret):\n    return constant(unused=secret)\n"
            "def nested(wanted, ignored):\n    return first(right=ignored, left=first(left=wanted, right=ignored))\n"
            "def duplicate(wanted, ignored):\n    return first(wanted, left=ignored)\n"
            "def unknown(wanted, ignored):\n    return first(other=ignored, left=wanted)\n"
            "def repeated(wanted):\n    return first(left=wanted, left=wanted)\n"
            "def spread(wanted):\n    return first(**wanted)\n"
            "def missing(wanted):\n    return first(left=wanted)\n"
        )
        library = "def first(left, right):\n    return left\ndef constant(unused):\n    return 7\n"
        for name, body in {"alpha/app.py": app, "alpha/lib.py": library, "beta/lib.py": "def first(foreign, other):\n    return foreign\n"}.items():
            path = source / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body)
        with StartupClient(binary, root, source) as mcp:
            for project in ("alpha", "beta"):
                result = mcp.call("sync_sources", dict(path=str(source / project), wing=project))
                assert not result.get("errors"), result

            def flow(name, **extra):
                return mcp.call("data_slice", dict(symbol=name, project="alpha", depth=30, **extra))

            def names(result):
                return {i["node"]["name"] for i in result["items"] if i["node"]["name"]}

            def validate(result):
                assert result["status"] == "data_slice" and result["capture_format"] == 10, result
                assert result["named_argument_binding"] and result["default_argument_binding"] and result["spread_argument_binding"], result
                assert not result["runtime_path_proven"] and not result["full_program_slice"], result
                assert "foreign" not in names(result), result
                for item in result["items"]:
                    node = item["node"]
                    assert item["source"]["project"] == "alpha", item
                    if node["name"]:
                        raw = Path(item["source"]["path"]).read_bytes()
                        assert raw[node["start_byte"]:node["end_byte"]].decode() == node["name"], item
                    assert item["witness"]["complete_to_seed"] and item["witness"]["call_contexts_matched"], item

            for name in ("configured", "mixed", "normalized", "nested"):
                result = flow(name)
                validate(result)
                assert {"wanted", "left"} <= names(result), result
                assert "ignored" not in names(result) and "right" not in names(result), result
            fixed = flow("fixed")
            validate(fixed)
            assert "secret" not in names(fixed), fixed
            for name in ("duplicate", "unknown", "missing"):
                result = flow(name)
                validate(result)
                assert result["call_boundary_diagnostics_total"] > 0, result
                assert not any(e["relation"] in ("call_argument", "return_to_call") for e in result["edges"]), result
            for name in ("repeated",):
                assert flow(name)["status"] != "data_slice"
            opaque = flow("spread")
            assert opaque["call_boundary_diagnostics_total"] > 0 and not any(e["relation"] == "return_to_call" for e in opaque["edges"]), opaque
            forward = flow("configured", variable="wanted", direction="forward")
            validate(forward)
            assert "ignored" not in names(forward), forward
            for budget in (1, 8, 32, 128):
                result = flow("nested", max_work=budget)
                assert result["work"] <= budget, result
            status = mcp.call("index_status", {})
            old_rev = status["index_rev"]
            changed = app.replace("first(right=ignored, left=wanted)", "first(left=ignored, right=wanted)")
            path = source / "alpha/app.py"
            path.write_text(changed)
            mcp.call("ingest_file", dict(path=str(path), wing="alpha"))
            stale = flow("configured")
            assert stale["status"] != "data_slice" and stale["stale_documents"], stale
            mcp.call("sync_sources", dict(path=str(source / "alpha"), wing="alpha"))
            updated = flow("configured")
            validate(updated)
            assert "ignored" in names(updated) and "wanted" not in names(updated), updated
            status = mcp.call("index_status", {})
            diff = mcp.call("diff", dict(before=old_rev, after=status["index_rev"], project="alpha", limit=100))["data_flow_comparison"]
            assert diff["available"] and diff["edges_added_total"] > 0 and diff["edges_removed_total"] > 0, diff
            assert not diff["runtime_path_proven"], diff
            report = dict(status="passed", checks=["reordered_keywords", "mixed_arguments", "nfkc_names", "nested_call_frames", "unused_parameter_independence", "duplicate_parameter_guard", "unknown_name_guard", "missing_parameter_guard", "duplicate_keyword_guard", "spread_guard", "forward_contexts", "work_budgets", "source_anchors", "project_isolation", "stale_exclusion", "sync_rebind", "frozen_binding_diff"], index_status=status, production_database_touched=False, source_applications_executed=False)
            if len(sys.argv) > 2:
                Path(sys.argv[2]).write_text(json.dumps(report, indent=2) + "\n")
            print(json.dumps(report))


if __name__ == "__main__":
    main()
