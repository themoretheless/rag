//! Capture preparation only: never opens an application store.
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    anyhow::ensure!(
        args.len() == 3
            && matches!(
                args[1].as_str(),
                "prepare" | "prepare-tests" | "prepare-coverage"
            ),
        "usage: rag-rust-compiler prepare|prepare-tests|prepare-coverage ROOT"
    );
    let root = std::path::Path::new(&args[2]);
    let result = if args[1] == "prepare-coverage" {
        rag_mcp::code_index::runtime_coverage::prepare(root)?
    } else if args[1] == "prepare-tests" {
        rag_mcp::code_index::rust_compiler::prepare_for_view(
            root,
            rag_mcp::code_index::rust_compiler::CaptureView::Tests,
        )?
    } else {
        rag_mcp::code_index::rust_compiler::prepare(root)?
    };
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}
