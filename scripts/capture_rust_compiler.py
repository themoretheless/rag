#!/usr/bin/env python3
"""Capture rust-analyzer source definitions in a disposable source mirror."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import queue
import signal
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
from urllib.parse import unquote, urlparse


class Lsp:
    def __init__(self, executable, root, settings, log, timeout, env):
        self.deadline = time.monotonic() + timeout
        self.responses = queue.Queue()
        self.settings = settings
        self.sequence = 0
        self.process = subprocess.Popen([str(executable)], cwd=root, env=env, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=log, start_new_session=True)
        def read():
            try:
                while True:
                    headers = {}
                    while True:
                        line = self.process.stdout.readline()
                        if not line:
                            raise EOFError("rust-analyzer exited")
                        if line in (b"\r\n", b"\n"):
                            break
                        name, value = line.decode().split(":", 1)
                        headers[name.lower()] = value.strip()
                    count = int(headers["content-length"])
                    if not 0 < count <= 16 * 1024 * 1024:
                        raise ValueError("LSP response size limit")
                    body = bytearray()
                    while len(body) < count:
                        chunk = self.process.stdout.read(count - len(body))
                        if not chunk:
                            raise EOFError("truncated LSP response")
                        body.extend(chunk)
                    self.responses.put(json.loads(body))
            except BaseException as error:
                self.responses.put(error)
        threading.Thread(target=read, daemon=True).start()

    def send(self, value):
        data = json.dumps(value).encode()
        self.process.stdin.write(f"Content-Length: {len(data)}\r\n\r\n".encode() + data)
        self.process.stdin.flush()

    def receive(self):
        remaining = self.deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("compiler capture deadline")
        value = self.responses.get(timeout=remaining)
        if isinstance(value, BaseException):
            raise value
        if "method" in value and "id" in value:
            method = value["method"]
            result = ([self.settings for _ in value.get("params", {}).get("items", [])]
                      if method == "workspace/configuration" else None)
            self.send(dict(jsonrpc="2.0", id=value["id"], result=result))
        return value

    def request_many(self, method, parameters):
        numbers = []
        for params in parameters:
            self.sequence += 1
            numbers.append(self.sequence)
            self.send(dict(jsonrpc="2.0", id=self.sequence, method=method, params=params))
        pending = set(numbers)
        answers = {}
        while pending:
            value = self.receive()
            number = value.get("id")
            if number in pending and "method" not in value:
                if "error" in value:
                    raise RuntimeError(json.dumps(value["error"]))
                answers[number] = value.get("result")
                pending.remove(number)
        return [answers[number] for number in numbers]

    def request(self, method, params):
        return self.request_many(method, [params])[0]

    def ready(self):
        while True:
            value = self.receive()
            if value.get("method") == "experimental/serverStatus" and value.get("params", {}).get("quiescent"):
                if value["params"].get("health") != "ok":
                    raise RuntimeError("rust-analyzer workspace health: " + json.dumps(value["params"]))
                return value["params"]

    def close(self):
        try:
            os.killpg(self.process.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            os.killpg(self.process.pid, signal.SIGKILL)
            self.process.wait(timeout=5)
        self.process.stdin.close()


def byte_to_lsp(text, line, column, encoding):
    if line < 0 or column < 0:
        raise ValueError("negative source position")
    data = text.splitlines()[line].encode()
    prefix = data[:column].decode()
    if len(prefix.encode()) != column:
        raise ValueError("invalid UTF-8 source column")
    return column if encoding == "utf-8" else len(prefix.encode("utf-16-le")) // 2


def lsp_to_byte(text, line, column, encoding):
    if line < 0 or column < 0:
        raise ValueError("negative target position")
    data = text.splitlines()[line]
    if encoding == "utf-8":
        data.encode()[:column].decode()
        if column > len(data.encode()):
            raise ValueError("target column outside source")
        return column
    raw = data.encode("utf-16-le")
    if column * 2 > len(raw):
        raise ValueError("target column outside source")
    return len(raw[:column * 2].decode("utf-16-le").encode())


def validate_configuration(configuration, cfg):
    """Reject captured views that this bounded producer cannot reproduce."""
    if not configuration:
        return
    if configuration['target_kind'] != 'lib':
        raise ValueError('compiler capture currently qualifies library targets only')
    flags = {item for item in cfg if '=' not in item} - {'test', 'miri'}
    if set(configuration['flags']) != flags:
        raise ValueError('captured flags disagree with compiler; build/custom cfg unsupported')
    values = {}
    for item in cfg:
        if '=' in item:
            key, raw = item.split('=', 1)
            values.setdefault(key, set()).add(json.loads(raw))
    if any(set(asserted) != values.get(key, set()) for key, asserted in configuration['values'].items()):
        raise ValueError('captured cfg values disagree with compiler')


def checked_build_cfgs(messages, package):
    outputs = [m for m in messages if m.get("reason") == "build-script-executed"
               and m.get("package_id") == package]
    if len(outputs) != 1:
        raise ValueError("custom cfg requires exactly one root build-script output")
    output = outputs[0]
    if any(output.get(key) for key in ("env", "linked_libs", "linked_paths")):
        raise ValueError("build-script environment/link effects unsupported")
    out_dir = output.get("out_dir")
    if out_dir and any(Path(out_dir).iterdir()):
        raise ValueError("build-script generated files unsupported")
    cfgs = sorted(set(output.get("cfgs", [])))
    if any("=" in value for value in cfgs):
        raise ValueError("build-script cfg values unsupported; boolean flags only")
    return cfgs


def is_excluded_mirror_config(path):
    normalized = path.replace('\\', '/')
    return (
        normalized == '.cargo/config.toml'
        or normalized.endswith('/.cargo/config.toml')
        or Path(normalized).name == 'rust-toolchain.toml'
    )


def populate_mirror(mirror, texts):
    mirror = mirror.resolve()
    skipped = []
    for path, text in texts.items():
        if is_excluded_mirror_config(path):
            skipped.append(path)
            continue
        target = (mirror / path).resolve()
        if not target.is_relative_to(mirror):
            raise ValueError(f'capture input escaped mirror: {path}')
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
    return skipped


def require_build_scripts_opt_in(custom, allow_build_scripts):
    if custom and not allow_build_scripts:
        raise ValueError(
            "custom cfg flags require --allow-build-scripts to execute build.rs in the disposable mirror"
        )


def run_build_check(command, cwd, env, timeout):
    popen_kwargs = dict(cwd=cwd, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if os.name == 'posix':
        popen_kwargs['start_new_session'] = True
    proc = subprocess.Popen(command, **popen_kwargs)
    try:
        stdout, stderr = proc.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        if os.name == 'posix' and hasattr(os, 'killpg'):
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        else:
            proc.kill()
        proc.communicate()
        raise
    return subprocess.CompletedProcess(command, proc.returncode, stdout, stderr)


def prepare_excluded_targets(mirror):
    """Satisfy Cargo target existence validation without compiling absent non-libs."""
    placeholders = []
    manifest = tomllib.loads((mirror / "Cargo.toml").read_text())
    for kind, directory in (("bench", "benches"), ("test", "tests"), ("example", "examples"), ("bin", "src/bin")):
        for target in manifest.get(kind, []):
            path = (mirror / target.get("path", f"{directory}/{target['name']}.rs")).resolve()
            if not path.is_relative_to(mirror):
                raise ValueError("non-library target escaped mirror")
            alternate = path.with_suffix('') / 'main.rs'
            if not path.exists() and not alternate.exists():
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("// excluded non-library target\n")
                placeholders.append(str(path.relative_to(mirror)))
    return placeholders


def main():
    started = time.monotonic()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--prepare-binary", type=Path, required=True)
    parser.add_argument("--rust-analyzer", type=Path, required=True)
    parser.add_argument("--toolchain", default="stable")
    parser.add_argument("--timeout", type=float, default=180)
    parser.add_argument("--prepare-timeout", type=float, default=60, help="deadline for each native source preparation")
    parser.add_argument("--syntax-cache", type=int, default=128, choices=(128, 256, 512, 1024), help="rust-analyzer syntax-tree LRU capacity")
    parser.add_argument("--request-window", type=int, default=1, choices=range(1, 65), help="maximum outstanding definition requests")
    parser.add_argument("--allow-build-scripts", action="store_true", help="allow running cargo check build.rs inside the disposable mirror when custom cfg flags are declared")
    parser.add_argument("--progress", action="store_true", help="report LSP progress on stderr")
    args = parser.parse_args()
    if args.output.exists() or not str(args.output).endswith(".rust-semantics.json"):
        raise ValueError("output must be a new .rust-semantics.json file")
    executable = args.rust_analyzer.resolve()
    prepare = [str(args.prepare_binary.resolve()), "prepare", str(args.root.resolve())]
    prepare_started = time.monotonic()
    before = json.loads(subprocess.check_output(prepare, timeout=args.prepare_timeout))
    prepare_seconds = time.monotonic() - prepare_started
    env = {k: v for k, v in os.environ.items() if k not in
           ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET", "CARGO_TARGET_DIR")}
    env["RUSTUP_TOOLCHAIN"] = args.toolchain
    env["CARGO_NET_OFFLINE"] = "true"
    version = subprocess.check_output([str(executable), "--version"], env=env, text=True, timeout=10).strip()
    options = before["cargo_options"]
    features = options[options.index("--features") + 1].split(",") if "--features" in options else []
    cargo = dict(allTargets=False, buildScripts=dict(enable=False), features=features,
                 noDefaultFeatures="--no-default-features" in options, extraArgs=["--offline"])
    if "--target" in options:
        cargo["target"] = options[options.index("--target") + 1]
    cfg_command = ["rustup", "run", args.toolchain, "rustc", "--print", "cfg"]
    if "target" in cargo:
        cfg_command += ["--target", cargo["target"]]
    cfg = subprocess.check_output(cfg_command, env=env, text=True, timeout=30).splitlines()
    configuration = before["configuration"]
    cargo['cfgs'] = ['!test', '!miri']
    settings = dict(cargo=cargo, procMacro=dict(enable=False), checkOnSave=False,
                    diagnostics=dict(enable=False), cachePriming=dict(enable=False), lru=dict(capacity=args.syntax_cache))
    sites = []
    with tempfile.TemporaryDirectory(prefix="rag-rust-compiler-") as temporary:
        mirror = Path(temporary).resolve()
        populate_mirror(mirror, before["texts"])
        build_evidence = None
        build_seconds = 0.0
        # Verify custom cfg against Cargo's actual build-script output, never
        # accept metadata assertions alone. Execute only in the disposable mirror.
        custom = set(configuration.get("flags", [])) - {x for x in cfg if '=' not in x} if configuration else set()
        effective_cfg = list(cfg)
        if custom:
            require_build_scripts_opt_in(custom, args.allow_build_scripts)
            build_started = time.monotonic()
            placeholders = prepare_excluded_targets(mirror)
            metadata = json.loads(subprocess.check_output(
                ["cargo", "metadata", "--offline", "--no-deps", "--format-version=1"],
                cwd=mirror, env=env, timeout=args.prepare_timeout))
            root_package = next(p for p in metadata["packages"]
                                if Path(p["manifest_path"]).resolve() == mirror / "Cargo.toml")
            package = root_package["id"]
            command = ["cargo", "check", "--offline", "--lib", "--message-format=json"] + options
            built = run_build_check(command, mirror, env, args.prepare_timeout)
            if built.returncode:
                raise ValueError("build-script configuration check failed: " + built.stderr[-4000:])
            messages = [json.loads(line) for line in built.stdout.splitlines() if line.startswith('{')]
            emitted = checked_build_cfgs(messages, package)
            effective_cfg.extend(emitted)
            # Cargo's package_id embeds the random mirror path. Keep root
            # matching strict above, but persist stable manifest identity only.
            build_evidence = dict(command=command,
                                  root_package=dict(name=root_package["name"], version=root_package["version"], manifest="Cargo.toml"),
                                  cfgs=emitted, excluded_target_placeholders=placeholders)
            build_seconds = time.monotonic() - build_started
        validate_configuration(configuration, effective_cfg)
        cargo['cfgs'] += sorted(set(effective_cfg) - set(cfg))
        with args.output.with_suffix(".stderr.log").open("xb") as log:
            initialization_started = time.monotonic()
            lsp = Lsp(executable, mirror, settings, log, args.timeout, env)
            try:
                init = lsp.request("initialize", dict(processId=os.getpid(), rootUri=mirror.as_uri(),
                    workspaceFolders=[dict(uri=mirror.as_uri(), name="compiler-capture")],
                    capabilities=dict(general=dict(positionEncodings=["utf-8", "utf-16"]),
                                      textDocument=dict(definition=dict(linkSupport=True)),
                                      experimental=dict(serverStatusNotification=True)), initializationOptions=settings))
                encoding = init.get("capabilities", {}).get("positionEncoding", "utf-16")
                if encoding not in ("utf-8", "utf-16"):
                    raise ValueError("unsupported LSP position encoding")
                lsp.send(dict(jsonrpc="2.0", method="initialized", params={}))
                health = lsp.ready()
                ready_seconds = time.monotonic() - initialization_started
                query_started = time.monotonic()
                if args.progress:
                    print(json.dumps(dict(phase="ready", seconds=ready_seconds, sites=len(before["sites"]))), file=sys.stderr, flush=True)
                def definitions():
                    for offset in range(0, len(before["sites"]), args.request_window):
                        batch = before["sites"][offset:offset + args.request_window]
                        parameters = [dict(textDocument=dict(uri=(mirror / site["path"]).as_uri()),
                            position=dict(line=site["line"], character=byte_to_lsp(
                                before["texts"][site["path"]], site["line"], site["column"], encoding))) for site in batch]
                        yield from zip(batch, lsp.request_many("textDocument/definition", parameters))
                for site, locations in definitions():
                    if isinstance(locations, dict):
                        locations = [locations]
                    definitions = []
                    external = False
                    for location in locations or []:
                        uri = location.get("targetUri", location.get("uri"))
                        parsed = urlparse(uri)
                        if parsed.scheme != "file" or parsed.netloc:
                            external = True
                            continue
                        target = Path(unquote(parsed.path))
                        if not target.is_relative_to(mirror):
                            external = True
                            continue
                        path = target.relative_to(mirror).as_posix()
                        if path not in before["texts"]:
                            external = True
                            continue
                        position = location.get("targetSelectionRange", location.get("range"))["start"]
                        column = lsp_to_byte(before["texts"][path], position["line"], position["character"], encoding)
                        definitions.append(dict(path=path, line=position["line"], column=column))
                    definitions = list({(d["path"], d["line"], d["column"]): d for d in definitions}.values())
                    sites.append(dict(**{k: site[k] for k in ("path", "line", "column")}, definitions=definitions,
                                      state="resolved" if definitions and not external else "external" if external else "unresolved"))
                    if args.progress and len(sites) % 250 == 0:
                        print(json.dumps(dict(phase="definitions", completed=len(sites), total=len(before["sites"]))), file=sys.stderr, flush=True)
                query_seconds = time.monotonic() - query_started
            finally:
                lsp.close()
    after = json.loads(subprocess.check_output(prepare, timeout=args.prepare_timeout))
    if before["files"] != after["files"] or before["cargo_options"] != after["cargo_options"] or before["configuration"] != after["configuration"]:
        raise ValueError("source/configuration changed during compiler capture")
    artifact = dict(kind="rag.rust.compiler.v1", root=before["root"], provider="rust-analyzer", provider_version=version,
                    provider_sha256=hashlib.sha256(executable.read_bytes()).hexdigest(), files=before["files"],
                    cargo_options=options, configuration=configuration, sites=sites,
                    capture=dict(position_encoding=encoding, workspace_health=health, settings=settings,
                                 toolchain=args.toolchain, compiler_cfg=cfg, build_script=build_evidence, source_mirror=True, external_dependencies_complete=False))
    with args.output.open("x") as output:
        json.dump(artifact, output, indent=2)
        output.write("\n")
    print(json.dumps(dict(sites=len(sites), resolved=sum(s["state"] == "resolved" for s in sites),
                          wall_seconds=time.monotonic()-started, input_prepare_seconds=prepare_seconds,
                          build_script_seconds=build_seconds, request_window=args.request_window, syntax_cache=args.syntax_cache, lsp_ready_seconds=ready_seconds, definition_query_seconds=query_seconds)))


if __name__ == "__main__":
    main()
