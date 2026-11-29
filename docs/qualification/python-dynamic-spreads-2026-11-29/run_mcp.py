"""Repeat isolated stdio checks against one copied executable."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

REPO = Path(__file__).resolve().parents[3]
OUT = Path(__file__).resolve().parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def sources():
    files = [REPO / "Cargo.toml", REPO / "Cargo.lock", REPO / "src/mcp/analysis.rs"]
    files += sorted((REPO / "crates/rag-code-intel/src").rglob("*.rs"))
    return {str(p.relative_to(REPO)): digest(p) for p in files}


def main():
    before = sources()
    binary_path = Path(sys.argv[1]).resolve()
    results = []
    with tempfile.TemporaryDirectory(prefix="rag-expression-qualified-") as tmp:
        binary = Path(tmp) / "rag-mcp"
        shutil.copy2(binary_path, binary)
        binary_hash = digest(binary)
        for scenario in ["python_dynamic_spreads", "python_defaults_flow", "python_keyword_flow", "python_expression_flow", "python_data_flow", "python_value_diff", "python_finally", "python_except"]:
            with (OUT / f"{scenario}.log").open("w") as log:
                result = subprocess.run(
                    [sys.executable, str(REPO / f"scripts/smoke_{scenario}.py"), str(binary), str(OUT / f"{scenario}.json")],
                    cwd=REPO, stdout=log, stderr=subprocess.STDOUT,
                )
            results.append(dict(scenario=scenario, exit_code=result.returncode))
            print(scenario, result.returncode, flush=True)
        if len(sys.argv) > 2:
            scenario = "python_dynamic_legacy_reader"
            with (OUT / f"{scenario}.log").open("w") as log:
                result = subprocess.run(
                    [sys.executable, str(REPO / f"scripts/smoke_{scenario}.py"), str(binary), str(Path(sys.argv[2]).resolve()), str(OUT / f"{scenario}.json")],
                    cwd=REPO, stdout=log, stderr=subprocess.STDOUT,
                )
            results.append(dict(scenario=scenario, exit_code=result.returncode))
            print(scenario, result.returncode, flush=True)
        after = sources()
        report = dict(binary_sha256=binary_hash, binary_unchanged=digest(binary) == binary_hash,
                      sources_before=before, sources_after=after, selected_sources_unchanged=before == after,
                      source_tree_frozen=False, scenarios=results,
                      production_database_touched=False, analyzed_python_executed=False)
        (OUT / "verification.json").write_text(json.dumps(report, indent=2) + "\n")
    return int(any(r["exit_code"] != 0 for r in results))


if __name__ == "__main__":
    sys.exit(main())
