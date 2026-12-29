use super::{database::Persistence, protection::DataProtector};
use crate::{
    error::{AppErrorDto, AppResult, ResultExt},
    modules::ai::team::TeamState,
};
use std::sync::{Arc, OnceLock};
const ARCHIVE: &[u8; 8] = b"TEAM-V2\0";
fn split_archive(bytes: &[u8]) -> AppResult<(&[u8], &[u8])> {
    if !bytes.starts_with(ARCHIVE) {
        return Ok((&[], bytes));
    }
    let len = u64::from_le_bytes(
        bytes
            .get(8..16)
            .ok_or_else(storage)?
            .try_into()
            .map_err(|_| storage())?,
    );
    let plain = bytes.get(16..).ok_or_else(storage)?;
    plain
        .split_at_checked(usize::try_from(len).map_err(|_| storage())?)
        .ok_or_else(storage)
}
fn pack_archive(old: &[u8], current: Vec<u8>) -> Vec<u8> {
    if old.is_empty() {
        return current;
    }
    let mut bytes = Vec::with_capacity(16 + old.len() + current.len());
    bytes.extend(ARCHIVE);
    bytes.extend((old.len() as u64).to_le_bytes());
    bytes.extend(old);
    bytes.extend(current);
    bytes
}
use tokio::sync::Semaphore;

pub(crate) struct TeamRepository {
    pool: Option<sqlx::SqlitePool>,
    protector: Arc<dyn DataProtector>,
    slots: Arc<Semaphore>,
    original: Arc<OnceLock<Vec<u8>>>,
}
fn storage() -> AppErrorDto {
    AppErrorDto::new("ai.team_storage", "无法读取团队数据，原记录已保留")
}
impl TeamRepository {
    pub fn new(db: &Persistence, slots: Arc<Semaphore>) -> Self {
        Self {
            pool: db.pool_handle(),
            protector: db.data_protector(),
            slots,
            original: Arc::default(),
        }
    }
    async fn protected<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dyn DataProtector) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let slot = self
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| storage())?;
        let p = self.protector.clone();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            f(p.as_ref())
        })
        .await
        .map_err(|_| storage())?
    }
    pub async fn read(&self) -> AppResult<TeamState> {
        let bytes: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT payload FROM ai_team_state WHERE id=1")
                .fetch_optional(self.pool.as_ref().ok_or_else(storage)?)
                .await
                .map_err(|_| storage())?;
        match bytes {
            None => Ok(TeamState::default()),
            Some(bytes) => {
                let original = self.original.clone();
                self.protected(move |p| {
                    let (archive, sealed) = split_archive(&bytes)?;
                    let clear = zeroize::Zeroizing::new(p.unprotect(sealed)?);
                    let data = TeamState::decode(&clear).map_err(|_| storage())?;
                    if !archive.is_empty() {
                        original.get_or_init(|| archive.to_vec());
                    } else if data.turns.iter().any(|t| t.legacy)
                        || !serde_json::from_slice::<serde_json::Value>(&clear)
                            .is_ok_and(|v| v.get("schemaVersion").is_some())
                    {
                        original.get_or_init(|| sealed.to_vec());
                    }
                    Ok(data)
                })
                .await
            }
        }
    }
    pub async fn write(&self, state: &TeamState, previous: u32) -> AppResult<()> {
        let mut compact = state.clone();
        compact.schema_version = 2;
        for turn in &mut compact.turns {
            turn.history.clear();
            for job in &mut turn.jobs {
                job.attempts.clear();
                job.question = None;
            }
        }
        let original = self.original.clone();
        let bytes = self
            .protected(move |p| {
                let sealed = p.protect(&zeroize::Zeroizing::new(
                    serde_json::to_vec(&compact).map_err(|_| storage())?,
                ))?;
                Ok(pack_archive(
                    original.get().map_or(&[], Vec::as_slice),
                    sealed,
                ))
            })
            .await?;
        let result=sqlx::query("INSERT INTO ai_team_state(id,revision,payload) VALUES(1,?,?) ON CONFLICT(id) DO UPDATE SET revision=excluded.revision,payload=excluded.payload WHERE revision=?")
 .bind(state.revision).bind(bytes).bind(previous).execute(self.pool.as_ref().ok_or_else(storage)?).await.app_error("ai.team_write","团队数据未保存")?;
        if result.rows_affected() != 1 {
            return Err(AppErrorDto::new(
                "ai.team_changed",
                "团队数据已在其他窗口更新，请重新加载",
            ));
        }
        Ok(())
    }
}

impl TeamRepository {
    pub(crate) async fn usage(
        pool: &sqlx::SqlitePool,
        run_id: &str,
        member_id: &str,
        phase: &str,
    ) -> AppResult<Vec<crate::modules::ai::team::TeamRequestUsage>> {
        use sha2::{Digest, Sha256};
        use sqlx::Row;
        let rows=sqlx::query("SELECT id, model_name, provider_name, source, api_format, input_tokens, output_tokens, total_duration_ms, outcome, created_at,
            cache_creation_tokens,cache_read_tokens,
            CASE WHEN json_valid(response_body) THEN json_extract(response_body,'$.parentCallId') END AS parent_call_id,
            CASE WHEN json_valid(response_body) THEN json_extract(response_body,'$.teamSourceProof') END AS team_source_proof
            FROM ai_model_call_logs WHERE conversation_id=? ORDER BY created_at, rowid")
            .bind(run_id).fetch_all(pool).await.app_error("ai.team_usage","无法读取团队模型用量")?;
        rows.into_iter()
            .map(|row| -> AppResult<_> {
                let format: Option<String> = row.try_get("api_format").map_err(|_| storage())?;
                let model: String = row.try_get("model_name").map_err(|_| storage())?;
                let provider: String = row.try_get("provider_name").map_err(|_| storage())?;
                let key = format
                    .as_ref()
                    .filter(|_| !provider.trim().is_empty() && !model.trim().is_empty())
                    .map(|api| {
                        format!(
                            "{:x}",
                            Sha256::digest(
                                serde_json::json!([provider, api, model])
                                    .to_string()
                                    .as_bytes()
                            )
                        )
                    });
                let source: String = row.try_get("source").map_err(|_| storage())?;
                let parent: Option<String> =
                    row.try_get("parent_call_id").map_err(|_| storage())?;
                let counter = |field: &str| {
                    row.try_get::<Option<i64>, _>(field)
                        .map_err(|_| storage())
                        .map(|value| value.filter(|x| *x >= 0).map(|x| x as f64))
                };
                let read = counter("cache_read_tokens")?;
                let creation = counter("cache_creation_tokens")?;
                let input = counter("input_tokens")?.map(|n| {
                    if format.as_deref() == Some("anthropicMessages") {
                        n + read.unwrap_or_default() + creation.unwrap_or_default()
                    } else {
                        n
                    }
                });
                Ok(crate::modules::ai::team::TeamRequestUsage {
                    price_key: key,
                    provider: Some(provider),
                    api_format: format,
                    price_version: None,
                    price_basis: None,
                    cache_creation_tokens: creation,
                    cache_read_tokens: read,
                    parent_call_id: parent.clone(),
                    request_id: row.try_get("id").map_err(|_| storage())?,
                    source_proof: row.try_get("team_source_proof").map_err(|_| storage())?,
                    run_id: run_id.to_owned(),
                    member_id: member_id.to_owned(),
                    phase: if source == "summary" {
                        "compression"
                    } else if parent.is_some() {
                        "subagent"
                    } else {
                        phase
                    }
                    .to_owned(),
                    model,
                    input_tokens: input,
                    output_tokens: counter("output_tokens")?,
                    cost: None,
                    currency: None,
                    created_at: row.try_get("created_at").map_err(|_| storage())?,
                    elapsed_ms: row.try_get("total_duration_ms").map_err(|_| storage())?,
                    status: row.try_get("outcome").map_err(|_| storage())?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn team_protected_v1_is_retained_verbatim_after_two_v2_reopens() {
        use crate::infrastructure::protection::TestDataProtector;
        use sha2::{Digest, Sha256};
        let raw = include_bytes!("../../../test/fixtures/ai-team/legacy.json");
        let protected = TestDataProtector.protect(raw).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let db = Persistence::for_test(
            &temp.path().join("catalog.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let make = || TeamRepository::new(&db, Arc::new(Semaphore::new(4)));
        let repo = make();
        let pool = repo.pool.as_ref().unwrap();
        let version = TeamState::decode(raw).unwrap().revision;
        sqlx::query("INSERT INTO ai_team_state(id,revision,payload) VALUES(1,?,?)")
            .bind(version)
            .bind(&protected)
            .execute(pool)
            .await
            .unwrap();
        let first = repo.read().await.unwrap();
        let count = first.messages.len();
        let ids: Vec<_> = first.messages.iter().map(|m| m.id.clone()).collect();
        for i in 0..2 {
            let next = make();
            let mut state = next.read().await.unwrap();
            assert_eq!(state.revision, version + i);
            assert_eq!(state.messages.len(), count);
            assert_eq!(
                state
                    .messages
                    .iter()
                    .map(|m| m.id.clone())
                    .collect::<Vec<_>>(),
                ids
            );
            assert!(
                state
                    .messages
                    .iter()
                    .all(|m| m.receipts.is_empty() && m.legacy)
            );
            state.revision += 1;
            state.categories.push(format!("独立验证{i}"));
            next.write(&state, state.revision - 1).await.unwrap();
            let bytes: Vec<u8> = sqlx::query_scalar("SELECT payload FROM ai_team_state WHERE id=1")
                .fetch_one(pool)
                .await
                .unwrap();
            let (backup, sealed) = split_archive(&bytes).unwrap();
            assert_eq!(backup, protected);
            assert_eq!(TestDataProtector.unprotect(backup).unwrap(), raw);
            let latest = TeamState::decode(&TestDataProtector.unprotect(sealed).unwrap()).unwrap();
            assert_eq!(latest.categories, state.categories);
            assert_eq!(latest.schema_version, 2);
            assert_eq!(latest.turns.len(), first.turns.len());
            eprintln!(
                "legacy pass={} turns={} messages={} rollbackSha256={:x} bytes={}",
                i + 1,
                latest.turns.len(),
                count,
                Sha256::digest(backup),
                backup.len()
            );
        }
        assert!(split_archive(ARCHIVE).is_err());
        let mut corrupt = ARCHIVE.to_vec();
        corrupt.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(split_archive(&corrupt).is_err());
    }

    #[tokio::test]
    async fn team_usage_counts_cached_input_once_and_keeps_child_request_ownership() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE ai_model_call_logs(id TEXT, model_name TEXT, provider_name TEXT, source TEXT, api_format TEXT, input_tokens INTEGER, output_tokens INTEGER, total_duration_ms INTEGER, outcome TEXT, created_at TEXT, cache_creation_tokens INTEGER, cache_read_tokens INTEGER, response_body TEXT,conversation_id TEXT)")
            .execute(&pool).await.unwrap();
        for (id, api, input, run, raw) in [
            (
                "r1",
                "anthropicMessages",
                Some(70),
                "test",
                r#"{"teamSourceProof":"p"}"#,
            ),
            (
                "r2",
                "responses",
                Some(100),
                "test",
                r#"{"parentCallId":"subagent:abc"}"#,
            ),
            ("r3", "responses", None, "test", ""),
            ("r4", "responses", Some(900), "other", ""),
        ] {
            sqlx::query("INSERT INTO ai_model_call_logs VALUES (?, 'example', 'provider', 'agent', ?, ?, 0, 22, 'completed', '2026-11-04T08:10:00Z', 10,20,?,?)")
                .bind(id).bind(api).bind(input).bind(raw).bind(run).execute(&pool).await.unwrap();
        }
        let entries = TeamRepository::usage(&pool, "test", "owner", "work")
            .await
            .unwrap();
        assert_eq!(entries.len(), 3);
        for row in &entries[..2] {
            assert_eq!(row.input_tokens, Some(100.0));
            assert_eq!(row.output_tokens, Some(0.0));
            assert_eq!(row.cache_read_tokens, Some(20.0));
            assert_eq!(row.cache_creation_tokens, Some(10.0));
            assert_eq!(row.member_id, "owner");
        }
        assert_ne!(entries[0].price_key, entries[1].price_key);
        assert_eq!(entries[1].price_key, entries[2].price_key);
        assert_eq!(entries[0].source_proof.as_deref(), Some("p"));
        assert_eq!(entries[1].parent_call_id.as_deref(), Some("subagent:abc"));
        assert_eq!(entries[1].phase, "subagent");
        assert_eq!(entries[2].input_tokens, None);
        assert_eq!(entries[2].cost, None);
        pool.close().await;
    }
}
