//! Opt-in PreToolUse adapter. Installation/activation is deliberately external.
use rag_mcp::{
    Config,
    gate::{self, Decision, Mode},
};
use serde_json::{Value, json};
use std::io::{Read, Write};
async fn remote(config: &Config, p: &gate::Payload, mode: Mode) -> anyhow::Result<Value> {
    let mut addr: std::net::SocketAddr = config.http_bind.as_ref().unwrap().parse()?;
    if addr.ip().is_unspecified() {
        addr.set_ip(if addr.is_ipv4() {
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        } else {
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
        });
    }
    anyhow::ensure!(
        addr.ip().is_loopback(),
        "hook bridge requires a loopback address"
    );
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut request=client.post(format!("http://{addr}/mcp")).header("accept","application/json, text/event-stream").json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"gate","arguments":{"payload":p,"mode":mode}}}));
    if let Some(token) = std::env::var("RAG_HTTP_WRITE_TOKEN")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::env::var("RAG_HTTP_ADMIN_TOKEN")
                .ok()
                .filter(|s| !s.is_empty())
        })
    {
        request = request.bearer_auth(token);
    }
    let mut response = request.send().await?.error_for_status()?;
    let json_response = response
        .headers()
        .get("content-type")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|s| s.contains("application/json"));
    let mut bytes = Vec::new();
    let mut envelope = None;
    while let Some(chunk) = response.chunk().await? {
        bytes.extend_from_slice(&chunk);
        anyhow::ensure!(bytes.len() <= 262144, "gate response limit");
        if !json_response {
            for line in bytes.split(|b| *b == b'\n') {
                if let Some(data) = line.strip_prefix(b"data:") {
                    if let Ok(v) = serde_json::from_slice::<Value>(data) {
                        if v["id"] == 1 {
                            envelope = Some(v);
                            break;
                        }
                    }
                }
            }
            if envelope.is_some() {
                break;
            }
        }
    }
    let envelope = if json_response {
        serde_json::from_slice::<Value>(&bytes)?
    } else {
        envelope.ok_or_else(|| anyhow::anyhow!("missing MCP response"))?
    };
    anyhow::ensure!(envelope.get("error").is_none(), "MCP gate request failed");
    let result = &envelope["result"];
    anyhow::ensure!(result["isError"] != true, "gate operation failed");
    let text = result["content"]
        .as_array()
        .and_then(|c| c.iter().find_map(|v| v["text"].as_str()))
        .ok_or_else(|| anyhow::anyhow!("missing gate response text"))?;
    let mut report: Value = serde_json::from_str(text)?;
    report["hook_backend"] = json!("loopback_http");
    Ok(report)
}
async fn run(mode: Mode) -> anyhow::Result<Value> {
    let mut input = Vec::new();
    std::io::stdin().take(65537).read_to_end(&mut input)?;
    anyhow::ensure!(input.len() <= 65536, "payload limit");
    let raw: Value = serde_json::from_slice(&input)?;
    let mut p = gate::parse_payload(&raw)?;
    let anonymous = format!("hook-{}", uuid::Uuid::new_v4());
    if p.session_id.is_none() {
        p.session_id = Some(anonymous);
    }
    let config = Config::from_env()?;
    // DuckDB's live writer cannot be reopened from another process. Use the
    // running local server rather than inventing a separate hook state store.
    if config.http_bind.is_some() {
        return remote(&config, &p, mode).await;
    }
    if !config.db_path.exists() {
        let d = Decision {
            verdict: if mode == Mode::Off { "off" } else { "allow" }.into(),
            rule: "no_local_database".into(),
            reason: "No local index database is registered at the configured path.".into(),
            context: String::new(),
            facts: json!({"corpus":null,"database_created":false}),
        };
        return Ok(
            json!({"verdict":d.verdict,"rule":d.rule,"hook":d.hook(),"command_executed":false,"hook_backend":"direct_database"}),
        );
    }
    #[cfg(not(test))]
    probe_default_gateway(&config.db_path).await?;
    let store = rag_mcp::storage::open_store(&config.db_path)?;
    let mut report = rag_mcp::gate::Gate::new(&store).analysis_gate(
        p.session_id.as_deref().unwrap(),
        &p,
        mode,
        &config.ingest_roots,
    )?;
    report["hook_backend"] = json!("direct_database");
    Ok(report)
}

/// Index-usage gate hook (reads one JSON tool-call payload on stdin).
///
/// Opens the store with `storage::open_store`, not
/// `bootstrap::open_offline`: the gate needs no embedder or manifest check and
/// must answer within a hook's time budget.
#[derive(clap::Parser)]
#[command(name = "rag_gate")]
struct Cli {
    /// warn | ask | deny | off (default from RAG_GATE_MODE, else warn).
    #[arg(long, env = "RAG_GATE_MODE", default_value = "warn")]
    mode: String,
    /// Print the full JSON report instead of the hook output.
    #[arg(long)]
    json: bool,
}

#[tokio::main]
async fn main() {
    let cli = <Cli as clap::Parser>::parse();
    let full_json = cli.json;
    let mode = cli.mode;
    let mode = match Mode::parse(&mode) {
        Ok(m) => m,
        Err(_) => {
            eprintln!("invalid gate mode");
            std::process::exit(2);
        }
    };
    let report = match run(mode).await {
        Ok(r) => r,
        Err(_) => {
            // A warn-only integration must never silently become a blocking approval flow.
            let verdict = match mode {
                Mode::Warn => "allow",
                Mode::Ask => "ask",
                Mode::Deny => "deny",
                Mode::Off => "off",
            };
            let d=Decision{verdict:verdict.into(),rule:"gate_unavailable".into(),reason:"The index-usage gate could not verify this call.".into(),context:"Gate unavailable: check its local configuration and bounded input. The proposed command was not executed.".into(),facts:json!({"fresh":null})};
            json!({"verdict":d.verdict,"rule":d.rule,"hook":d.hook(),"command_executed":false,"decision_persisted":false})
        }
    };
    if full_json {
        println!("{report}");
        return;
    }
    let hook = &report["hook"];
    print!("{}", hook["stdout"].as_str().unwrap_or(""));
    let _ = std::io::stdout().flush();
    if let Some(s) = hook["stderr"].as_str().filter(|s| !s.is_empty()) {
        eprintln!("{s}");
    }
    std::process::exit(hook["exit_code"].as_i64().unwrap_or(2) as i32);
}

#[cfg(not(test))]
async fn probe_default_gateway(db_path: &std::path::Path) -> anyhow::Result<()> {
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(2))
        .timeout(std::time::Duration::from_secs(2))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let Ok(mut resp) = client
        .get("http://127.0.0.1:7432/health?summary=true")
        .send()
        .await
    else {
        return Ok(());
    };
    let status = resp.status().as_u16();
    let mut buf = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        let remaining = 65536usize.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if buf.len() >= 65536 {
            break;
        }
    }
    let body = serde_json::from_slice::<Value>(&buf).ok();
    refuse_if_gateway_serves(db_path, Some((status, body)))
}

fn refuse_if_gateway_serves(
    db_path: &std::path::Path,
    probe: Option<(u16, Option<Value>)>,
) -> anyhow::Result<()> {
    let Some((status, body)) = probe else {
        return Ok(());
    };
    let resolved = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let served = body
        .filter(|_| (200..300).contains(&status))
        .and_then(|v| v["db_path"].as_str().map(std::path::PathBuf::from));
    if served.is_some_and(|served_path| resolved(&served_path) != resolved(db_path)) {
        return Ok(());
    }
    anyhow::bail!(
        "rag-mcp gateway at http://127.0.0.1:7432 is active and may own {}; set RAG_HTTP_BIND=127.0.0.1:7432 or stop the server",
        db_path.display()
    );
}

#[cfg(test)]
mod tests {
    use super::refuse_if_gateway_serves;
    use serde_json::json;

    #[test]
    fn gateway_probe_refuses_matching_or_unknown_db_and_allows_other_db() {
        let dir = tempfile::tempdir().unwrap();
        let db_a = dir.path().join("a.lin");
        let db_b = dir.path().join("b.lin");
        std::fs::create_dir_all(&db_a).unwrap();
        std::fs::create_dir_all(&db_b).unwrap();

        assert!(refuse_if_gateway_serves(&db_a, None).is_ok());
        assert!(refuse_if_gateway_serves(&db_a, Some((401, None))).is_err());
        assert!(refuse_if_gateway_serves(&db_a, Some((200, Some(json!({}))))).is_err());
        assert!(
            refuse_if_gateway_serves(&db_a, Some((200, Some(json!({"db_path": db_a}))))).is_err()
        );
        assert!(
            refuse_if_gateway_serves(&db_a, Some((200, Some(json!({"db_path": db_b}))))).is_ok()
        );
    }
}
