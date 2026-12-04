//! Append-only operations log.

use super::*;
use crate::db::lin_engine::{cell_i64, cell_str};

/// Recent ops_log rows returned when no id, seq or limit is given.
const DEFAULT_RECENT_OPS: usize = 50;

/// `meta` record of the highest `seq`: `"<max seq>:<ops_log row count>"`. It
/// counts only while the row count still matches, so rows written or removed
/// without going through [`append_ops_log_locked`] (migration, an older build)
/// make the next reader recompute it.
const META_OPS_LOG_HEAD: &str = "ops_log_head";

/// Sequence numbers probed below the newest one beyond the requested page before
/// [`recent_ops_locked`] falls back to a scan (covers gaps in `seq`).
const SEQ_PROBE_SLACK: i64 = 64;

/// Columns read to rank ops_log rows without decoding messages and payloads.
const OPS_RANK_COLS: &[&str] = &["id", "seq", "ts", "op", "prefix", "agent_name"];

#[cfg(any(test, feature = "testkit"))]
thread_local! {
    #[doc(hidden)]
    pub static TEST_FAIL_OPS_LOG_APPEND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Store {
    /// Next ops_log sequence number (max+1, starting at 1).
    pub fn next_ops_seq(&self) -> Result<i64> {
        let r = self.read()?;
        next_ops_seq_locked(&r)
    }

    /// Append an ops_log row (append-only). Fills `id`, `seq`, `ts`, and
    /// `payload_json` defaults when missing. Requires non-empty `op`.
    pub fn append_ops_log(&self, entry: &OpsLogEntry) -> Result<OpsLogEntry> {
        let mut w = self.write()?;
        append_ops_log_locked(&mut w, entry)
    }

    /// Whether the `ops_log` table exists (false on pre-migration / partial DBs).
    pub fn ops_log_exists(&self) -> Result<bool> {
        let r = self.read()?;
        Ok(table_exists_locked(&r, "ops_log"))
    }

    /// Recent ops_log rows, newest first (`seq` DESC, then `ts` DESC).
    pub fn list_ops_log(&self, limit: usize) -> Result<Vec<OpsLogEntry>> {
        self.list_recent_ops(limit)
    }

    /// Recent ops_log rows, newest first. Alias of [`Self::list_ops_log`].
    pub fn list_recent_ops(&self, limit: usize) -> Result<Vec<OpsLogEntry>> {
        let limit = limit.clamp(1, MAX_OPS_LOG_PAGE);
        let r = self.read()?;
        if !table_exists_locked(&r, "ops_log") {
            return Ok(Vec::new());
        }
        recent_ops_locked(&r, limit)
    }

    /// Recent ops_log rows, newest first, with optional case-insensitive
    /// `agent` and `prefix` filters applied before `truncate(limit)`.
    pub fn list_recent_ops_filtered(
        &self,
        limit: usize,
        agent: Option<&str>,
        prefix: Option<&str>,
    ) -> Result<Vec<OpsLogEntry>> {
        let agent = agent.map(str::trim).filter(|s| !s.is_empty());
        let prefix = prefix.map(str::trim).filter(|s| !s.is_empty());
        if agent.is_none() && prefix.is_none() {
            return self.list_recent_ops(limit);
        }
        let limit = limit.clamp(1, MAX_OPS_LOG_PAGE);
        let r = self.read()?;
        if !table_exists_locked(&r, "ops_log") {
            return Ok(Vec::new());
        }
        newest_ops_by_scan(&r, limit, |row| {
            agent.is_none_or(|a| {
                cell_str(row, "agent_name").is_some_and(|name| name.eq_ignore_ascii_case(a))
            }) && prefix.is_none_or(|p| {
                cell_str(row, "prefix").is_some_and(|val| val.eq_ignore_ascii_case(p))
            })
        })
    }

    /// Recent memory-filing ops (ingest / drawer / wiki / diary / checkpoint).
    pub fn memories_filed_away(&self, limit: usize) -> Result<Vec<OpsLogEntry>> {
        let limit = limit.clamp(1, MAX_OPS_LOG_PAGE);
        let r = self.read()?;
        if !table_exists_locked(&r, "ops_log") {
            return Ok(Vec::new());
        }
        newest_ops_by_scan(&r, limit, |row| {
            let op_lc = cell_str(row, "op").unwrap_or("").to_ascii_lowercase();
            let prefix_lc = cell_str(row, "prefix").unwrap_or("").to_ascii_lowercase();
            let matches_op = matches!(
                op_lc.as_str(),
                "ingest"
                    | "ingest_text"
                    | "ingest_file"
                    | "ingest_raw"
                    | "add_drawer"
                    | "file_answer"
                    | "wiki_write"
                    | "write_wiki_page"
                    | "update_wiki_page"
                    | "diary_write"
                    | "checkpoint"
                    | "compile_source"
            );
            let matches_prefix = matches!(
                prefix_lc.as_str(),
                "ingest" | "drawer" | "wiki" | "diary" | "checkpoint" | "raw"
            );
            matches_op || matches_prefix
        })
    }

    /// Read one ops_log row by primary key `id`.
    pub fn get_ops_log(&self, id: &str) -> Result<Option<OpsLogEntry>> {
        let r = self.read()?;
        if !table_exists_locked(&r, "ops_log") {
            return Ok(None);
        }
        r.get_by_id("ops_log", id)?
            .as_ref()
            .map(rows::ops_log_entry)
            .transpose()
    }

    /// Read one ops_log row by monotonic `seq`.
    pub fn get_ops_log_by_seq(&self, seq: i64) -> Result<Option<OpsLogEntry>> {
        let r = self.read()?;
        if !table_exists_locked(&r, "ops_log") {
            return Ok(None);
        }
        r.find_by_eq("ops_log", "seq", seq)?
            .first()
            .map(rows::ops_log_entry)
            .transpose()
    }

    /// Read ops_log: by `id`, by `seq`, or recent list when both absent.
    pub fn read_ops_log(
        &self,
        id: Option<&str>,
        seq: Option<i64>,
        limit: Option<usize>,
    ) -> Result<Vec<OpsLogEntry>> {
        if let Some(id) = id.map(str::trim).filter(|s| !s.is_empty()) {
            return Ok(self.get_ops_log(id)?.into_iter().collect());
        }
        if let Some(seq) = seq {
            return Ok(self.get_ops_log_by_seq(seq)?.into_iter().collect());
        }
        self.list_recent_ops(limit.unwrap_or(DEFAULT_RECENT_OPS))
    }
}

pub(super) fn append_ops_log_locked(
    w: &mut impl LinWriter,
    entry: &OpsLogEntry,
) -> Result<OpsLogEntry> {
    let op = entry.op.trim();
    if op.is_empty() {
        return Err(AppError::config("ops_log op must be non-empty"));
    }
    let mut out = entry.clone();
    out.op = op.to_string();
    if out.id.is_empty() {
        out.id = uuid::Uuid::new_v4().to_string();
    }
    if out.ts.timestamp() == 0 {
        out.ts = Utc::now();
    }
    if out.payload_json.trim().is_empty() {
        out.payload_json = "{}".into();
    }
    if let Some(ref prefix) = out.prefix {
        let prefix = prefix.trim();
        out.prefix = if prefix.is_empty() {
            None
        } else {
            Some(prefix.to_string())
        };
    }
    let head = next_ops_seq_locked(w)? - 1;
    if out.seq <= 0 {
        out.seq = head + 1;
    }
    #[cfg(any(test, feature = "testkit"))]
    if TEST_FAIL_OPS_LOG_APPEND.with(|f| f.get()) {
        return Err(AppError::db("ops_log table unavailable (injected fault)"));
    }
    w.insert_one(
        "ops_log",
        RecBuilder::new()
            .str("id", &out.id)
            .i64("seq", out.seq)
            .str("ts", format_ts(out.ts))
            .str("op", &out.op)
            .opt_string("prefix", &out.prefix)
            .str("message", &out.message)
            .opt_string("entity_id", &out.entity_id)
            .opt_string("entity_kind", &out.entity_kind)
            .str("payload_json", &out.payload_json)
            .opt_string("agent_name", &out.agent_name)
            .build(),
    )?;
    let rows = w.count_all("ops_log")?;
    crate::db::schema::upsert_meta(
        w,
        META_OPS_LOG_HEAD,
        &format!("{}:{rows}", head.max(out.seq)),
    )?;
    Ok(out)
}

pub(super) fn next_ops_seq_locked(r: &impl LinReader) -> Result<i64> {
    if !table_exists_locked(r, "ops_log") {
        return Ok(1);
    }
    Ok(max_ops_seq_locked(r)? + 1)
}

/// Highest `seq` in ops_log (0 when empty): the `meta` record when it is
/// current, otherwise one scan of the `seq` column.
fn max_ops_seq_locked(r: &impl LinReader) -> Result<i64> {
    if let Some(raw) = crate::db::schema::get_meta(r, META_OPS_LOG_HEAD)?
        && let Some((max_seq, rows)) = raw.split_once(':')
        && let (Ok(max_seq), Ok(rows)) = (max_seq.parse::<i64>(), rows.parse::<usize>())
        && rows == r.count_all("ops_log")?
    {
        return Ok(max_seq);
    }
    let mut max_seq = 0i64;
    r.scan_each_projected("ops_log", &["seq"], |row| {
        max_seq = max_seq.max(cell_i64(row, "seq", 0));
        Ok(true)
    })?;
    Ok(max_seq)
}

/// Newest `limit` rows, `seq` DESC then `ts` DESC.
fn recent_ops_locked(r: &impl LinReader, limit: usize) -> Result<Vec<OpsLogEntry>> {
    // `seq` is indexed on disk stores: walk down from the newest number instead
    // of reading the table. An in-memory store has no such index.
    if r.disk_v2().is_some() {
        let wanted = limit.min(r.count_all("ops_log")?);
        let newest = max_ops_seq_locked(r)?;
        let floor = newest
            .saturating_sub(limit as i64)
            .saturating_sub(SEQ_PROBE_SLACK)
            .max(0);
        let mut out = Vec::with_capacity(wanted);
        let mut seq = newest;
        while seq > floor && out.len() < wanted {
            let mut same_seq = r
                .find_by_eq("ops_log", "seq", seq)?
                .iter()
                .map(rows::ops_log_entry)
                .collect::<Result<Vec<_>>>()?;
            same_seq.sort_by_key(|entry| std::cmp::Reverse(entry.ts));
            out.extend(same_seq);
            seq -= 1;
        }
        if out.len() >= wanted {
            out.truncate(limit);
            return Ok(out);
        }
    }
    newest_ops_by_scan(r, limit, |_| true)
}

/// Newest `limit` rows that pass `keep`, `seq` DESC then `ts` DESC. Scans only
/// [`OPS_RANK_COLS`] and loads full rows for the page it returns.
fn newest_ops_by_scan(
    r: &impl LinReader,
    limit: usize,
    mut keep: impl FnMut(&lin::Row) -> bool,
) -> Result<Vec<OpsLogEntry>> {
    let mut ranked: Vec<(i64, DateTime<Utc>, String)> = Vec::new();
    r.scan_each_projected("ops_log", OPS_RANK_COLS, |row| {
        if keep(row)
            && let Some(id) = cell_str(row, "id")
        {
            let ts = crate::db::lin_engine::cell_ts(row, "ts")?;
            ranked.push((cell_i64(row, "seq", 0), ts, id.to_string()));
        }
        Ok(true)
    })?;
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    ranked.truncate(limit);
    let mut out = Vec::with_capacity(ranked.len());
    for (_, _, id) in ranked {
        if let Some(row) = r.get_by_id("ops_log", &id)? {
            out.push(rows::ops_log_entry(&row)?);
        }
    }
    Ok(out)
}
