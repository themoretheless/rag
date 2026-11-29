#!/usr/bin/env python3
"""Verify a pre-format-8 executable refuses new immutable value histories."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile

from smoke_file_imports import StartupClient


def main():
    new_binary, old_binary = sys.argv[1:3]
    with tempfile.TemporaryDirectory(prefix="rag-keyword-reader-") as tmp:
        root = Path(tmp).resolve()
        source = root / "sources"
        source.mkdir()
        path = source / "app.py"
        app = "def first(left, right):\n    return left\ndef entry(a, b):\n    return first(right=b, left=a)\n"
        path.write_text(app)
        with StartupClient(new_binary, root, source) as mcp:
            mcp.call("sync_sources", dict(path=str(source), wing="alpha"))
            before = mcp.call("index_status", {})["index_rev"]
            path.write_text(app.replace("first(right=b, left=a)", "first(left=b, right=a)"))
            mcp.call("ingest_file", dict(path=str(path), wing="alpha"))
            mcp.call("sync_sources", dict(path=str(source), wing="alpha"))
            after = mcp.call("index_status", {})["index_rev"]
            current = mcp.call("diff", dict(before=before, after=after, project="alpha"))["data_flow_comparison"]
            assert current["capture_format"] == 8 and current["available"] and current["complete_for_captured_scope"], current
            assert current["edges_added_total"] > 0 and current["edges_removed_total"] > 0, current
        # One writer process at a time; both versions use this temporary store.
        with StartupClient(old_binary, root, source) as mcp:
            caps = mcp.call("index_status", {})["capabilities"]["frozen_value_diff"]
            assert 8 not in caps["supported_capture_formats"], caps
            legacy = mcp.call("diff", dict(before=before, after=after, project="alpha"))["data_flow_comparison"]
            assert not legacy["available"] and legacy["reason"] == "incompatible_or_legacy_value_capture", legacy
            assert legacy["before_capture_format"] == 8 and legacy["after_capture_format"] == 8, legacy
            assert not legacy["source_semantic_change_proven"] and not legacy["runtime_path_proven"], legacy
        report = dict(status="passed", checks=["format8_histories_persisted", "new_reader_binding_diff", "legacy_reader_explicit_refusal", "no_legacy_semantic_claim"],
                      new_binary_sha256=hashlib.sha256(Path(new_binary).read_bytes()).hexdigest(),
                      old_binary_sha256=hashlib.sha256(Path(old_binary).read_bytes()).hexdigest(),
                      legacy_comparison=legacy, production_database_touched=False, analyzed_python_executed=False)
        if len(sys.argv) > 3:
            Path(sys.argv[3]).write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps(report))


if __name__ == "__main__":
    main()
