//! One-shot DB rebuild for `lin` databases: portable snapshot -> fresh `.lin` directory + verification.
//!
//! ```bash
//! cargo run --release --bin db_repair -- --db ./rag.lin --out ./rag-rebuilt.lin
//! ```

use anyhow::{Context, Result, bail};
use rag_mcp::Store;
use rag_mcp::db::lin_engine::{LinReader, clean_db_path, req_str, restore_portable_backup_to_dir};
use std::collections::HashSet;
use std::path::PathBuf;

/// Rebuild a `lin` database through a portable logical snapshot and verify integrity.
#[derive(clap::Parser)]
#[command(name = "db_repair")]
struct Args {
    /// Source database (left untouched).
    #[arg(long)]
    db: PathBuf,
    /// Rebuilt database to create (must not exist).
    #[arg(long)]
    out: PathBuf,
}

fn main() -> Result<()> {
    let Args { db, out } = <Args as clap::Parser>::parse();
    let db = clean_db_path(&db);
    let out = clean_db_path(&out);
    if out.exists() {
        bail!("--out already exists: {}", out.display());
    }

    let out_parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    std::fs::create_dir_all(out_parent).context("create parent directory for --out")?;
    // Keep both the snapshot and the staged rebuilt store in a private RAII
    // temp dir on the same filesystem so crashes leave neither /tmp files nor
    // partial `--out` directories behind.
    let work_dir = tempfile::Builder::new()
        .prefix(".rag-db-repair-")
        .tempdir_in(out_parent)
        .context("create private repair workspace")?;
    let snap_file = work_dir.path().join("snapshot.linbak");
    let staging_dir = work_dir.path().join("rebuilt.lin");

    eprintln!("export {} -> {}", db.display(), snap_file.display());
    {
        // Note: `export_portable_backup` requires a writable `Store` lock (`Store::open_read_only`
        // refuses `export_backup` per A-35 fail-closed read-only invariant).
        let src = Store::open(&db).context("open source db")?;
        src.export_portable_backup(&snap_file)
            .context("export portable snapshot")?;
    }

    eprintln!("import -> staging {}", staging_dir.display());
    restore_portable_backup_to_dir(&snap_file, &staging_dir)
        .context("restore portable snapshot")?;
    let _ = std::fs::remove_file(&snap_file);

    {
        let dst = Store::open_read_only(&staging_dir).context("open rebuilt db read-only")?;
        let r = dst.read().context("acquire read handle")?;
        let documents = r.count_all("documents")? as i64;
        let chunks = r.count_all("chunks")? as i64;
        let nodes = r.count_all("graph_nodes")? as i64;
        let edges = r.count_all("graph_edges")? as i64;

        let mut doc_ids = HashSet::new();
        r.scan_each("documents", |rec| {
            let did = req_str(rec, "id")?.to_string();
            doc_ids.insert(did);
            Ok(true)
        })?;
        let mut orphan_chunks = 0i64;
        r.scan_each("chunks", |rec| {
            let did = req_str(rec, "document_id")?;
            if !doc_ids.contains(did) {
                orphan_chunks += 1;
            }
            Ok(true)
        })?;

        let mut node_ids = HashSet::new();
        r.scan_each("graph_nodes", |rec| {
            let nid = req_str(rec, "id")?.to_string();
            node_ids.insert(nid);
            Ok(true)
        })?;
        let mut orphan_edges = 0i64;
        r.scan_each("graph_edges", |rec| {
            let sid = req_str(rec, "source_id")?;
            let tid = req_str(rec, "target_id")?;
            if !node_ids.contains(sid) || !node_ids.contains(tid) {
                orphan_edges += 1;
            }
            Ok(true)
        })?;

        if orphan_chunks != 0 || orphan_edges != 0 {
            bail!(
                "rebuilt database failed integrity verification: orphan_chunks={orphan_chunks}, orphan_edges={orphan_edges}"
            );
        }
        eprintln!(
            "verified: documents={documents} chunks={chunks} nodes={nodes} edges={edges} orphan_chunks=0 orphan_edges=0"
        );
    }

    std::fs::rename(&staging_dir, &out).context("publish rebuilt db to --out")?;
    eprintln!("done: rebuilt store at {}", out.display());
    Ok(())
}
