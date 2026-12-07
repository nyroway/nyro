//! Completed gateway requests and their retention policy.
use super::Store;
use crate::Error;
use serde::{Deserialize, Serialize};
use sqlx::{Connection, QueryBuilder, Row, Sqlite, SqliteConnection, sqlite::SqliteRow};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogKind {
    Llm,
    Mcp,
}

impl LogKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Llm => "llm",
            Self::Mcp => "mcp",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct LogEntry {
    pub kind: LogKind,
    /// Request completion time in milliseconds since the Unix epoch.
    pub timestamp_ms: i64,
    pub duration_ms: i64,
    /// Zero when the request ended before response headers were available.
    pub status: u16,
    pub outcome: String,
    pub model: Option<String>,
    pub protocol: Option<String>,
    pub usage_state: Option<String>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub service: Option<String>,
    pub method: Option<String>,
    pub tool: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct Log {
    pub id: i64,
    #[serde(flatten)]
    pub entry: LogEntry,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct LogSummary {
    pub requests: i64,
    /// Requests with a recorded total, including confirmed zero-token usage.
    pub requests_with_usage: i64,
    /// Sum of known totals, or `None` when none are known or the sum exceeds i64.
    pub total_tokens: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub log_retention_days: u32,
}

impl Store {
    pub async fn append_log(&mut self, entry: &LogEntry) -> Result<(), Error> {
        self.ensure_ready()?;
        sqlx::query(
            "INSERT INTO logs (kind, timestamp_ms, duration_ms, status, outcome, model, protocol,
                usage_state, input_tokens, output_tokens, total_tokens, service, method, tool)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(entry.kind.as_str())
        .bind(entry.timestamp_ms)
        .bind(entry.duration_ms)
        .bind(entry.status)
        .bind(&entry.outcome)
        .bind(&entry.model)
        .bind(&entry.protocol)
        .bind(&entry.usage_state)
        .bind(entry.input_tokens)
        .bind(entry.output_tokens)
        .bind(entry.total_tokens)
        .bind(&entry.service)
        .bind(&entry.method)
        .bind(&entry.tool)
        .execute(&mut self.db)
        .await
        .map_err(|_| Error::Storage)?;
        Ok(())
    }

    pub async fn logs(
        &mut self,
        kind: Option<LogKind>,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Log>, Error> {
        self.ensure_ready()?;
        if !(1..=200).contains(&limit) {
            return Err(Error::InvalidResource("limit must be between 1 and 200"));
        }
        if before.is_some_and(|id| id <= 0) {
            return Err(Error::InvalidResource("before must be a positive log ID"));
        }
        let (_, cutoff) = retention(&mut self.db).await?;
        let mut query = retained("SELECT *", kind, cutoff);
        if let Some(id) = before {
            query.push(" AND id < ").push_bind(id);
        }
        query.push(" ORDER BY id DESC LIMIT ").push_bind(limit);
        query
            .build()
            .try_map(decode_log)
            .fetch_all(&mut self.db)
            .await
            .map_err(|_| Error::Storage)
    }

    pub async fn log_summary(&mut self, kind: Option<LogKind>) -> Result<LogSummary, Error> {
        self.ensure_ready()?;
        let (_, cutoff) = retention(&mut self.db).await?;
        let mut query = retained(
            "SELECT count(*), count(total_tokens), sum(total_tokens)",
            kind,
            cutoff,
        );
        let totals: Result<(i64, i64, Option<i64>), _> =
            query.build_query_as().fetch_one(&mut self.db).await;
        let (requests, requests_with_usage, total_tokens) = match totals {
            Ok(row) => row,
            // SQLite's integer SUM is exact through i64::MAX. Counts still apply beyond it.
            Err(sqlx::Error::Database(error)) if error.message() == "integer overflow" => {
                retained("SELECT count(*), count(total_tokens), NULL", kind, cutoff)
                    .build_query_as()
                    .fetch_one(&mut self.db)
                    .await
                    .map_err(|_| Error::Storage)?
            }
            Err(_) => return Err(Error::Storage),
        };
        Ok(LogSummary {
            requests,
            requests_with_usage,
            total_tokens,
        })
    }

    pub async fn settings(&mut self) -> Result<Settings, Error> {
        self.ensure_ready()?;
        let (settings, _) = retention(&mut self.db).await?;
        Ok(settings)
    }

    pub async fn set_settings(&mut self, settings: Settings) -> Result<Settings, Error> {
        self.ensure_ready()?;
        if settings.log_retention_days == 0 {
            return Err(Error::InvalidResource(
                "log_retention_days must be positive",
            ));
        }
        let mut tx = self.db.begin().await.map_err(|_| Error::Storage)?;
        let (_, previous_cutoff) = retention(&mut tx).await?;
        sqlx::query("UPDATE settings SET log_retention_days = ? WHERE id = 1")
            .bind(settings.log_retention_days)
            .execute(&mut *tx)
            .await
            .map_err(|_| Error::Storage)?;
        let (_, cutoff) = retention(&mut tx).await?;
        // Extending retention must keep previously expired rows out of history.
        delete_before(&mut tx, previous_cutoff.max(cutoff)).await?;
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        Ok(settings)
    }

    pub async fn prune_logs(&mut self) -> Result<(), Error> {
        self.ensure_ready()?;
        prune(&mut self.db).await
    }
}

fn retained(
    select: &'static str,
    kind: Option<LogKind>,
    cutoff: i64,
) -> QueryBuilder<'static, Sqlite> {
    let mut query = QueryBuilder::new(select);
    query
        .push(" FROM logs WHERE timestamp_ms >= ")
        .push_bind(cutoff);
    if let Some(kind) = kind {
        query.push(" AND kind = ").push_bind(kind.as_str());
    }
    query
}

fn decode_log(row: SqliteRow) -> Result<Log, sqlx::Error> {
    let kind = match row.try_get("kind")? {
        "llm" => LogKind::Llm,
        "mcp" => LogKind::Mcp,
        _ => return Err(sqlx::Error::Decode("invalid log kind".into())),
    };
    Ok(Log {
        id: row.try_get("id")?,
        entry: LogEntry {
            kind,
            timestamp_ms: row.try_get("timestamp_ms")?,
            duration_ms: row.try_get("duration_ms")?,
            status: row.try_get("status")?,
            outcome: row.try_get("outcome")?,
            model: row.try_get("model")?,
            protocol: row.try_get("protocol")?,
            usage_state: row.try_get("usage_state")?,
            input_tokens: row.try_get("input_tokens")?,
            output_tokens: row.try_get("output_tokens")?,
            total_tokens: row.try_get("total_tokens")?,
            service: row.try_get("service")?,
            method: row.try_get("method")?,
            tool: row.try_get("tool")?,
        },
    })
}

pub(super) async fn retention(db: &mut SqliteConnection) -> Result<(Settings, i64), Error> {
    let rows: Vec<(i64, u32, i64)> = sqlx::query_as(
        "SELECT id, log_retention_days,
                CAST(unixepoch('subsec') * 1000 AS INTEGER) - log_retention_days * 86400000
         FROM settings LIMIT 2",
    )
    .fetch_all(db)
    .await
    .map_err(|_| Error::Schema)?;
    match rows.as_slice() {
        [(1, days @ 1.., cutoff)] => Ok((
            Settings {
                log_retention_days: *days,
            },
            *cutoff,
        )),
        _ => Err(Error::Schema),
    }
}

pub(super) async fn prune(db: &mut SqliteConnection) -> Result<(), Error> {
    let (_, cutoff) = retention(db).await?;
    delete_before(db, cutoff).await
}

async fn delete_before(db: &mut SqliteConnection, cutoff: i64) -> Result<(), Error> {
    sqlx::query("DELETE FROM logs WHERE timestamp_ms < ?")
        .bind(cutoff)
        .execute(db)
        .await
        .map_err(|_| Error::Storage)?;
    Ok(())
}
