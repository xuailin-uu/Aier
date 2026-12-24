use super::{database::Persistence, protection::DataProtector};
use crate::{
    error::{AppErrorDto, AppResult, ResultExt},
    modules::ai::team::TeamState,
};
use std::sync::Arc;
use tokio::sync::Semaphore;

pub(crate) struct TeamRepository {
    pool: Option<sqlx::SqlitePool>,
    protector: Arc<dyn DataProtector>,
    slots: Arc<Semaphore>,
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
                self.protected(move |p| {
                    serde_json::from_slice(&zeroize::Zeroizing::new(p.unprotect(&bytes)?))
                        .map_err(|_| storage())
                })
                .await
            }
        }
    }
    pub async fn write(&self, state: &TeamState, previous: u32) -> AppResult<()> {
        let mut compact = state.clone();
        for turn in &mut compact.turns {
            turn.history.clear();
            for job in &mut turn.jobs {
                job.attempts.clear();
                job.question = None;
            }
        }
        let bytes = self
            .protected(move |p| {
                p.protect(&zeroize::Zeroizing::new(
                    serde_json::to_vec(&compact).map_err(|_| storage())?,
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
