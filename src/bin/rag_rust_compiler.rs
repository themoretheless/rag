//! Capture preparation only: never opens an application store.
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    anyhow::ensure!(
        args.len() == 3 && args[1] == "prepare",
        "usage: rag-rust-compiler prepare ROOT"
    );
    let result = rag_mcp::code_index::rust_compiler::prepare(std::path::Path::new(&args[2]))?;
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}
