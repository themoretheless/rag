//! Explicit, offline library-test execution with one isolated LLVM profile per test.
use anyhow::{Context, bail, ensure};
use clap::Parser;
use rag_mcp::code_index::{
    runtime_coverage::{self, Artifact, TestRun},
    rust_compiler,
};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Parser)]
struct Args {
    root: PathBuf,
    /// New output directory outside the source root. Existing output is never overwritten.
    output: PathBuf,
    #[arg(long)]
    llvm_profdata: PathBuf,
    #[arg(long)]
    llvm_cov: PathBuf,
    #[arg(long, default_value = "stable")]
    toolchain: String,
    #[arg(long, default_value_t = 100)]
    max_tests: usize,
    /// Ceiling for each instrumented subprocess. A cold Cargo build is slow, so the
    /// default is generous; the point is that a wedged `cargo` cannot hang the collector.
    #[arg(long, default_value_t = 1800)]
    command_timeout_secs: u64,
    #[arg(long)]
    include_ignored: bool,
}
fn run(
    command: &[String],
    cwd: &Path,
    args: &Args,
    profile: Option<&Path>,
) -> anyhow::Result<Output> {
    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..]).current_dir(cwd);
    #[cfg(unix)]
    cmd.process_group(0);
    for name in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_TARGET_DIR",
        "CARGO_BUILD_TARGET",
        "LLVM_PROFILE_FILE",
    ] {
        cmd.env_remove(name);
    }
    cmd.env("RUSTUP_TOOLCHAIN", &args.toolchain)
        .env("CARGO_NET_OFFLINE", "true")
        .env("RUSTFLAGS", "-Cinstrument-coverage");
    if let Some(path) = profile {
        cmd.env("LLVM_PROFILE_FILE", path);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("coverage subprocess {command:?}"))?;
    fn drain(
        mut pipe: impl std::io::Read + Send + 'static,
    ) -> mpsc::Receiver<std::io::Result<Vec<u8>>> {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = pipe.read_to_end(&mut bytes).map(|_| bytes);
            let _ = sender.send(result);
        });
        receiver
    }
    let stdout = drain(child.stdout.take().context("coverage stdout pipe")?);
    let stderr = drain(child.stderr.take().context("coverage stderr pipe")?);
    let deadline = Duration::from_secs(args.command_timeout_secs.max(1));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > deadline {
            kill_process_group(child.id());
            let _ = child.kill();
            let _ = child.wait();
            bail!("coverage subprocess exceeded {deadline:?} deadline: {command:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    kill_process_group(child.id());
    let remaining = deadline.saturating_sub(start.elapsed());
    let output = Output {
        status,
        stdout: stdout
            .recv_timeout(remaining)
            .context("coverage stdout pipe did not close before deadline")??,
        stderr: stderr
            .recv_timeout(deadline.saturating_sub(start.elapsed()))
            .context("coverage stderr pipe did not close before deadline")??,
    };
    ensure!(
        output.status.success(),
        "command failed {:?}: {}",
        command,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output)
}

#[cfg(unix)]
fn kill_process_group(pid: u32) {
    // The collector owns this process group and kills it to close inherited output pipes.
    unsafe {
        libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_process_group(_: u32) {}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let root = args.root.canonicalize()?;
    ensure!(!args.output.exists(), "output directory must be new");
    let parent = args
        .output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let output = parent
        .canonicalize()?
        .join(args.output.file_name().context("output name")?);
    ensure!(
        !output.starts_with(&root),
        "output must be outside source root"
    );
    ensure!(
        (1..=1000).contains(&args.max_tests),
        "max-tests must be 1..1000"
    );
    let before = runtime_coverage::prepare(&root)?;
    ensure!(
        before["configuration"].is_null() || before["configuration"]["target_kind"] == "lib",
        "library target only"
    );
    let files: BTreeMap<String, String> = serde_json::from_value(before["files"].clone())?;
    ensure!(
        !files
            .keys()
            .any(|p| p.ends_with(".cargo/config.toml") || p.ends_with("rust-toolchain.toml")),
        "collector does not reproduce Cargo config/toolchain file effects"
    );
    std::fs::create_dir(&output)?;
    let mirror = output.join("mirror");
    std::fs::create_dir(&mirror)?;
    for (path, text) in before["texts"].as_object().context("source inventory")? {
        let target = mirror.join(path);
        std::fs::create_dir_all(target.parent().unwrap())?;
        std::fs::write(target, text.as_str().context("source text")?)?;
    }
    let mut command = vec![
        "cargo".into(),
        "test".into(),
        "--offline".into(),
        "--lib".into(),
        "--no-run".into(),
        "--message-format=json".into(),
        "--target-dir".into(),
        output.join("target").to_string_lossy().into_owned(),
    ];
    command.extend(serde_json::from_value::<Vec<String>>(
        before["cargo_options"].clone(),
    )?);
    let built = run(&command, &mirror, &args, None)?;
    std::fs::write(output.join("build.jsonl"), &built.stdout)?;
    std::fs::write(output.join("build.stderr"), &built.stderr)?;
    let messages: Vec<Value> = String::from_utf8(built.stdout)?
        .lines()
        .filter(|l| l.starts_with('{'))
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let binaries: Vec<_> = messages
        .iter()
        .filter(|m| {
            m["reason"] == "compiler-artifact"
                && m["profile"]["test"] == true
                && m["manifest_path"]
                    .as_str()
                    .is_some_and(|p| Path::new(p) == mirror.join("Cargo.toml"))
        })
        .filter_map(|m| m["executable"].as_str())
        .collect();
    ensure!(
        binaries.len() == 1,
        "expected one root library test executable"
    );
    let binary = binaries[0];
    let listed = run(&[binary.into(), "--list".into()], &mirror, &args, None)?;
    std::fs::write(output.join("test-list.stdout"), &listed.stdout)?;
    let names: Vec<String> = String::from_utf8(listed.stdout)?
        .lines()
        .filter_map(|l| l.strip_suffix(": test").map(str::to_owned))
        .collect();
    ensure!(
        !names.is_empty() && names.len() <= args.max_tests,
        "test inventory missing or exceeds max-tests; no partial artifact"
    );
    let candidates = before["tests"]
        .as_array()
        .context("native test inventory")?;
    let mut tests = Vec::new();
    let mut skipped = Vec::new();
    for (number, name) in names.iter().enumerate() {
        let exact: Vec<_> = candidates
            .iter()
            .filter(|c| c["qualified_name"] == *name)
            .collect();
        let matches = if exact.len() == 1 {
            exact
        } else {
            candidates
                .iter()
                .filter(|c| c["name"].as_str() == name.rsplit("::").next())
                .collect()
        };
        ensure!(
            matches.len() == 1,
            "test identity missing or ambiguous: {name}"
        );
        let test = matches[0];
        let directory = output.join(format!("test-{number}"));
        std::fs::create_dir(&directory)?;
        let raw = directory.join("isolated.profraw");
        let mut argv = vec![
            binary.into(),
            "--exact".into(),
            name.clone(),
            "--test-threads=1".into(),
        ];
        if args.include_ignored {
            argv.push("--include-ignored".into());
        }
        let executed = run(&argv, &mirror, &args, Some(&raw))?;
        std::fs::write(directory.join("stdout"), &executed.stdout)?;
        std::fs::write(directory.join("stderr"), &executed.stderr)?;
        if String::from_utf8_lossy(&executed.stdout).contains("0 passed; 0 failed; 1 ignored") {
            skipped.push(name.clone());
            continue;
        }
        ensure!(
            String::from_utf8_lossy(&executed.stdout).contains("test result: ok. 1 passed"),
            "test did not execute exactly one passing test: {name}"
        );
        let profdata = directory.join("isolated.profdata");
        run(
            &[
                args.llvm_profdata.to_string_lossy().into_owned(),
                "merge".into(),
                "-sparse".into(),
                raw.to_string_lossy().into_owned(),
                "-o".into(),
                profdata.to_string_lossy().into_owned(),
            ],
            &mirror,
            &args,
            None,
        )?;
        let exported = run(
            &[
                args.llvm_cov.to_string_lossy().into_owned(),
                "export".into(),
                binary.into(),
                format!("-instr-profile={}", profdata.display()),
            ],
            &mirror,
            &args,
            None,
        )?;
        std::fs::write(directory.join("llvm-export.json"), &exported.stdout)?;
        let lines = runtime_coverage::llvm_lines(
            &serde_json::from_slice(&exported.stdout)?,
            &mirror,
            &files,
        )?;
        tests.push(TestRun {
            path: test["path"].as_str().context("test path")?.into(),
            name: test["name"].as_str().context("test name")?.into(),
            line: test["line"].as_u64().context("test line")? as usize,
            harness_name: name.clone(),
            command: argv,
            exit_code: 0,
            covered_lines: lines,
        });
    }
    let after = rust_compiler::prepare(&root)?;
    ensure!(
        before["files"] == after["files"] && before["configuration"] == after["configuration"],
        "source/configuration changed during coverage collection"
    );
    let provider = run(
        &[
            args.llvm_cov.to_string_lossy().into_owned(),
            "--version".into(),
        ],
        &mirror,
        &args,
        None,
    )?;
    let compiler = run(
        &["rustc".into(), "--version".into(), "--verbose".into()],
        &mirror,
        &args,
        None,
    )?;
    ensure!(
        !tests.is_empty(),
        "no completed tests; no coverage artifact published"
    );
    let artifact = Artifact {
        kind: "rag.rust.coverage.v1".into(),
        root: root.to_string_lossy().into_owned(),
        files,
        configuration: before["configuration"].clone(),
        provider: "llvm-cov".into(),
        provider_version: String::from_utf8(provider.stdout)?,
        compiler_version: String::from_utf8(compiler.stdout)?,
        tests,
    };
    let text = serde_json::to_string_pretty(&artifact)?;
    runtime_coverage::decode(&text)?;
    let path = output.join("coverage.rust-coverage.json");
    std::fs::write(&path, text)?;
    std::fs::write(
        output.join("receipt.json"),
        serde_json::to_vec_pretty(
            &json!({"artifact":path,"tests":artifact.tests.len(),"skipped_ignored_tests":skipped,"build_command":command,"safe_to_skip_unlisted_tests":false,"external_dependencies_verified":false}),
        )?,
    )?;
    println!("{}", json!({"artifact":path,"tests":artifact.tests.len()}));
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn command_completion_does_not_wait_for_descendants_holding_pipes() {
        let args = Args {
            root: PathBuf::new(),
            output: PathBuf::new(),
            llvm_profdata: PathBuf::new(),
            llvm_cov: PathBuf::new(),
            toolchain: "stable".into(),
            max_tests: 1,
            command_timeout_secs: 1,
            include_ignored: false,
        };
        let started = Instant::now();
        let result = run(
            &[
                "python3".into(),
                "-c".into(),
                "import subprocess; subprocess.Popen(['python3','-c','import time;time.sleep(10)'])"
                    .into(),
            ],
            Path::new("."),
            &args,
            None,
        );
        assert!(result.unwrap().status.success());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn timeout_kills_the_whole_subprocess_group() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("grandchild.pid");
        let args = Args {
            root: dir.path().to_path_buf(),
            output: dir.path().join("out"),
            llvm_profdata: PathBuf::from("llvm-profdata"),
            llvm_cov: PathBuf::from("llvm-cov"),
            toolchain: "stable".into(),
            max_tests: 1,
            command_timeout_secs: 1,
            include_ignored: false,
        };
        let script = format!(
            "sh -c 'echo $$ > \"{}\"; sleep 30' & wait",
            pidfile.display()
        );
        let command = vec!["sh".to_string(), "-c".to_string(), script];
        let err = run(&command, dir.path(), &args, None).unwrap_err();
        assert!(err.to_string().contains("deadline"), "{err}");
        let pid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                Instant::now() < deadline,
                "grandchild {pid} survived the timeout kill"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
