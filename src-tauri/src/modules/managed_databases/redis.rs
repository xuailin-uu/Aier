use super::{
    domain::{
        self, DatabaseConnectionConfig, DatabaseConnectionTestResult, DatabaseEngine,
        DatabasePasswordChange, DatabaseTlsMode, MAX_REDIS_DATABASES, RedisAuthentication,
        RedisDeployment, TestDatabaseConnectionRequest, validate_id,
    },
    service::{ManagedDatabaseService, busy, cancelled},
};
use crate::{
    error::{AppErrorDto, AppResult},
    infrastructure::ssh::{SshTcpTunnel, SshTcpTunnelListener},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use parking_lot::{Mutex, RwLock};
use redis::{
    AsyncConnectionConfig, Client, ConnectionAddr, FromRedisValue, IntoConnectionInfo,
    RedisConnectionInfo, TlsCertificates, aio::MultiplexedConnection,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

#[path = "redis_transport.rs"]
mod transport;
use transport::{RedisIo, RedisNode, cluster_nodes, sentinel_master};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REDIS_KEY_BYTES: usize = 4096;
const MAX_REDIS_VALUE_BYTES: usize = 1024 * 1024;
const MAX_REDIS_SCAN_KEYS: usize = 512;
const MAX_REDIS_SCAN_BYTES: usize = 2 * 1024 * 1024;
const MAX_REDIS_RESULT_ENTRIES: usize = 100;
const MAX_REDIS_RESULT_BYTES: usize = 1_500_000;
const MAX_REDIS_PAGE_SIZE: usize = 50;
const MAX_REDIS_MEMBER_BYTES: usize = 64 * 1024;
const MAX_REDIS_STREAM_FIELDS: usize = 64;
const MAX_REDIS_CURSORS: usize = 128;
const MAX_REDIS_TESTS: usize = 2;
const REDIS_CURSOR_TTL: Duration = Duration::from_secs(60);

type RedisHashEntry = (Vec<u8>, Vec<u8>);
type RedisHashScanResponse = (u64, Vec<RedisHashEntry>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RedisKeyType {
    String,
    Hash,
    List,
    Set,
    Zset,
    Stream,
    Other,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedisKeyPageRequest {
    pub connection_id: String,
    pub database: u32,
    pub pattern: String,
    pub cursor: Option<String>,
    pub page_size: u32,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RedisKeyPage {
    pub keys: Vec<RedisKeyView>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RedisKeyView {
    pub key_base64: String,
    pub display_name: String,
    pub key_type: RedisKeyType,
    pub ttl_millis: i64,
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedisCommandRequest {
    pub connection_id: String,
    pub database: u32,
    pub command: RedisCommand,
}

#[derive(Clone, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RedisCommand {
    Get {
        key_base64: String,
    },
    Set {
        key_base64: String,
        value_base64: String,
    },
    HScan {
        key_base64: String,
        cursor: String,
        count: u32,
    },
    HSet {
        key_base64: String,
        field_base64: String,
        value_base64: String,
    },
    HDel {
        key_base64: String,
        field_base64: String,
    },
    LRange {
        key_base64: String,
        start: i64,
        end: i64,
    },
    LSet {
        key_base64: String,
        index: i64,
        value_base64: String,
    },
    LPush {
        key_base64: String,
        value_base64: String,
    },
    RPush {
        key_base64: String,
        value_base64: String,
    },
    LRem {
        key_base64: String,
        count: i64,
        value_base64: String,
    },
    SScan {
        key_base64: String,
        cursor: String,
        count: u32,
    },
    SAdd {
        key_base64: String,
        member_base64: String,
    },
    SRem {
        key_base64: String,
        member_base64: String,
    },
    ZScan {
        key_base64: String,
        cursor: String,
        count: u32,
    },
    ZAdd {
        key_base64: String,
        member_base64: String,
        score: f64,
    },
    ZRem {
        key_base64: String,
        member_base64: String,
    },
    XRange {
        key_base64: String,
        start: String,
        end: String,
        count: u32,
    },
    XAdd {
        key_base64: String,
        id: String,
        fields: Vec<RedisStreamField>,
    },
    XDel {
        key_base64: String,
        id: String,
    },
    Pttl {
        key_base64: String,
    },
    Expire {
        key_base64: String,
        milliseconds: u64,
    },
    Persist {
        key_base64: String,
    },
}

#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedisStreamField {
    pub field_base64: String,
    pub value_base64: String,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RedisCommandResult {
    pub message: String,
    pub value_base64: Option<String>,
    pub entries: Vec<RedisValueEntry>,
    pub next_cursor: Option<String>,
    pub integer: Option<i64>,
    pub ttl_millis: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RedisValueEntry {
    pub field_base64: Option<String>,
    pub value_base64: Option<String>,
    pub score: Option<f64>,
    pub stream_id: Option<String>,
}

#[derive(Default)]
pub(super) struct RedisRuntime {
    pub(super) connections: RwLock<HashMap<String, Arc<RedisConnection>>>,
    tests: RwLock<HashMap<String, RedisTestState>>,
    cursors: Mutex<HashMap<String, RedisCursorState>>,
}

#[derive(Clone)]
struct RedisTestState {
    owner: String,
    cancellation: CancellationToken,
    finished: CancellationToken,
}

pub(super) struct RedisConnection {
    pub(super) database_latency_ms: u32,
    pub(super) owner: String,
    pub(super) cancellation: CancellationToken,
    pub(super) closed: AtomicBool,
    cluster: bool,
    io: AsyncMutex<Option<RedisIo>>,
    command_gate: Arc<Semaphore>,
    pub(super) ssh_latency_ms: Option<u32>,
    tunnel: AsyncMutex<Option<SshTcpTunnel>>,
    permits: Mutex<Option<RedisPermits>>,
}

struct RedisPermits {
    _logical: OwnedSemaphorePermit,
    _physical: Vec<OwnedSemaphorePermit>,
    _tunnel: Option<OwnedSemaphorePermit>,
}

struct RedisCursorState {
    connection_id: String,
    owner: String,
    database: u32,
    pattern: String,
    cursor: u64,
    node: usize,
    finished: bool,
    buffered: VecDeque<Vec<u8>>,
    expires_at: Instant,
}

impl RedisRuntime {
    fn clear_cursors(&self, connection_id: &str) {
        self.cursors.lock().retain(|_, state| {
            state.connection_id != connection_id && state.expires_at > Instant::now()
        });
    }
}

impl ManagedDatabaseService {
    pub(super) async fn redis_cli_endpoint(
        &self,
        owner: &str,
        id: &str,
    ) -> AppResult<(String, u16, CancellationToken)> {
        let connection = self.connected_redis(owner, id)?;
        let guard = connection.io.lock().await;
        let node = guard
            .as_ref()
            .and_then(|io| io.nodes.first())
            .ok_or_else(|| AppErrorDto::new("database.stale_connection", "Redis 连接已关闭"))?;
        Ok((
            node.host.clone(),
            node.port,
            connection.cancellation.clone(),
        ))
    }
    pub(super) fn connected_redis(&self, owner: &str, id: &str) -> AppResult<Arc<RedisConnection>> {
        validate_id(id)?;
        let connection = self
            .0
            .redis
            .connections
            .read()
            .get(id)
            .cloned()
            .ok_or_else(|| {
                AppErrorDto::new("database.stale_connection", "连接已关闭，请重新连接")
            })?;
        if connection.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接属于其他窗口",
            ));
        }
        if connection.closed.load(Ordering::Acquire) || connection.cancellation.is_cancelled() {
            return Err(AppErrorDto::new(
                "database.stale_connection",
                "连接已关闭，请重新连接",
            ));
        }
        Ok(connection)
    }

    pub(super) async fn connect_redis(&self, owner: &str, id: &str) -> AppResult<()> {
        self.accepting()?;
        validate_id(id)?;
        let _gate = self.0.mutation.try_lock().map_err(|_| busy())?;
        if let Some(connection) = self.0.redis.connections.read().get(id) {
            return if connection.owner == owner {
                Ok(())
            } else {
                Err(AppErrorDto::new(
                    "database.owner_mismatch",
                    "连接属于其他窗口",
                ))
            };
        }
        let config = self.0.repository.get(id).await?.config;
        if config.engine != DatabaseEngine::Redis {
            return Err(AppErrorDto::new(
                "database.unsupported_engine",
                "该连接不是 Redis",
            ));
        }
        let connection = self
            .open_redis(
                owner,
                &config,
                &DatabasePasswordChange::Keep,
                Some(id),
                self.0.shutdown.child_token(),
            )
            .await?;
        self.0
            .redis
            .connections
            .write()
            .insert(id.to_owned(), connection);
        self.0.errors.write().remove(id);
        Ok(())
    }

    pub(super) async fn close_redis(&self, owner: &str, id: &str) -> AppResult<()> {
        let connection = self.0.redis.connections.read().get(id).cloned();
        let Some(connection) = connection else {
            return Ok(());
        };
        if connection.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接属于其他窗口",
            ));
        }
        connection.closed.store(true, Ordering::Release);
        connection.cancellation.cancel();
        let _command =
            tokio::time::timeout(Duration::from_secs(2), connection.command_gate.acquire())
                .await
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "Redis 命令仍在结束，连接尚未释放")
                        .retryable()
                })?
                .map_err(|_| cancelled())?;
        let io = connection.io.lock().await.take();
        drop(io);
        if let Some(tunnel) = connection.tunnel.lock().await.take() {
            tokio::time::timeout(Duration::from_secs(2), tunnel.close())
                .await
                .map_err(|_| {
                    AppErrorDto::new("database.timeout", "Redis SSH 隧道释放超时").retryable()
                })??;
        }
        self.0.redis.connections.write().remove(id);
        self.0.redis.clear_cursors(id);
        connection.permits.lock().take();
        Ok(())
    }

    pub(super) async fn test_redis(
        &self,
        owner: &str,
        request: TestDatabaseConnectionRequest,
    ) -> AppResult<DatabaseConnectionTestResult> {
        validate_id(&request.operation_id)?;
        let key = format!("test:{owner}:{}", request.operation_id);
        let cancellation = self.0.shutdown.child_token();
        let connection_cancellation = cancellation.child_token();
        let finished = CancellationToken::new();
        {
            let mut tests = self.0.redis.tests.write();
            if tests.contains_key(&key) {
                return Err(busy());
            }
            if tests.len() >= MAX_REDIS_TESTS {
                return Err(AppErrorDto::new(
                    "database.limit_exceeded",
                    "Redis 连接测试并发已达到 2 个上限",
                ));
            }
            tests.insert(
                key.clone(),
                RedisTestState {
                    owner: owner.into(),
                    cancellation: cancellation.clone(),
                    finished: finished.clone(),
                },
            );
        }
        let started = Instant::now();
        let opened = self
            .open_redis(
                owner,
                &request.config,
                &request.password,
                request.saved_connection_id.as_deref(),
                connection_cancellation,
            )
            .await;
        let connection = match opened {
            Ok(connection) => connection,
            Err(error) => {
                self.0.redis.tests.write().remove(&key);
                finished.cancel();
                return Err(error);
            }
        };
        self.0
            .redis
            .connections
            .write()
            .insert(key.clone(), connection.clone());
        if cancellation.is_cancelled() {
            self.close_redis(owner, &key).await?;
            self.0.redis.tests.write().remove(&key);
            finished.cancel();
            return Err(cancelled());
        }
        let result = Ok(DatabaseConnectionTestResult {
            latency_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
            ssh_latency_ms: connection.ssh_latency_ms,
            database_latency_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
            databases: (0..if connection.cluster {
                1
            } else {
                MAX_REDIS_DATABASES
            })
                .map(|index| index.to_string())
                .collect(),
        });
        let close_result = self.close_redis(owner, &key).await;
        self.0.redis.tests.write().remove(&key);
        finished.cancel();
        close_result?;
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        result
    }

    pub(super) async fn cancel_redis_test(&self, owner: &str, id: &str) -> AppResult<bool> {
        let key = format!("test:{owner}:{id}");
        let state = self.0.redis.tests.read().get(&key).cloned();
        let Some(state) = state else {
            return Ok(false);
        };
        if state.owner != owner {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "连接测试属于其他窗口",
            ));
        }
        state.cancellation.cancel();
        self.close_redis(owner, &key).await?;
        tokio::time::timeout(Duration::from_secs(2), state.finished.cancelled())
            .await
            .map_err(|_| {
                AppErrorDto::new("database.timeout", "Redis 连接测试仍在释放").retryable()
            })?;
        Ok(true)
    }

    pub(super) fn redis_databases(&self, owner: &str, id: &str) -> AppResult<Vec<String>> {
        let connection = self.connected_redis(owner, id)?;
        Ok((0..if connection.cluster {
            1
        } else {
            MAX_REDIS_DATABASES
        })
            .map(|index| index.to_string())
            .collect())
    }

    pub async fn list_redis_keys(
        &self,
        owner: &str,
        request: RedisKeyPageRequest,
    ) -> AppResult<RedisKeyPage> {
        self.accepting()?;
        let _operation = self.0.operation_slots.try_acquire().map_err(|_| busy())?;
        validate_redis_database(request.database)?;
        if request.pattern.is_empty()
            || request.pattern.len() > 256
            || request.pattern.chars().any(char::is_control)
        {
            return Err(domain::invalid(
                "pattern",
                "Redis 键模式应为 1—256 个非控制字符",
            ));
        }
        let page_size = usize::try_from(request.page_size)
            .unwrap_or(MAX_REDIS_PAGE_SIZE)
            .clamp(1, MAX_REDIS_PAGE_SIZE);
        let connection = self.connected_redis(owner, &request.connection_id)?;
        let state = self.take_cursor(owner, &request)?;
        let _command = begin_command(&connection)?;
        let mut io_guard = connection.io.lock().await;
        let io = io_guard.as_mut().ok_or_else(|| {
            AppErrorDto::new("database.stale_connection", "连接已关闭，请重新连接")
        })?;
        select_database(io, request.database).await?;
        let mut state = state;
        // SCAN may return an empty batch with a nonzero cursor. Continue with a
        // strict work/time budget; preserve the cursor when that budget is spent.
        let scan_started = Instant::now();
        for _ in 0..32 {
            if !state.buffered.is_empty()
                || state.finished
                || scan_started.elapsed() >= Duration::from_secs(2)
            {
                break;
            }
            io.active = state.node;
            let mut command = redis::cmd("SCAN");
            command
                .arg(state.cursor)
                .arg("MATCH")
                .arg(&request.pattern)
                .arg("COUNT")
                .arg(64);
            let (cursor, keys): (u64, Vec<Vec<u8>>) = query(io, command, false).await?;
            let bytes = keys
                .iter()
                .try_fold(0_usize, |sum, key| sum.checked_add(key.len()))
                .unwrap_or(usize::MAX);
            if keys.len() > MAX_REDIS_SCAN_KEYS || bytes > MAX_REDIS_SCAN_BYTES {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "Redis SCAN 单批响应超过 512 个键或 2 MiB；请缩小键模式后重试",
                ));
            }
            state.cursor = cursor;
            if cursor == 0 {
                state.node += 1;
                state.finished = state.node >= io.nodes.len();
            }
            state.buffered.extend(keys);
        }
        let mut keys = Vec::with_capacity(page_size);
        while keys.len() < page_size {
            let Some(key) = state.buffered.pop_front() else {
                break;
            };
            let mut kind_command = redis::cmd("TYPE");
            kind_command.arg(&key);
            let kind: String = query(io, kind_command, false).await?;
            let mut ttl_command = redis::cmd("PTTL");
            ttl_command.arg(&key);
            let ttl_millis: i64 = query(io, ttl_command, false).await?;
            let display_name = String::from_utf8_lossy(&key)
                .chars()
                .map(|ch| if ch.is_control() { '�' } else { ch })
                .take(256)
                .collect();
            keys.push(RedisKeyView {
                key_base64: STANDARD.encode(key),
                display_name,
                key_type: key_type(&kind),
                ttl_millis,
            });
        }
        let has_more = !state.buffered.is_empty() || !state.finished;
        drop(io_guard);
        let next_cursor = if has_more {
            Some(self.save_cursor(owner, &request, state)?)
        } else {
            None
        };
        Ok(RedisKeyPage { keys, next_cursor })
    }

    pub async fn execute_redis_command(
        &self,
        owner: &str,
        request: RedisCommandRequest,
    ) -> AppResult<RedisCommandResult> {
        self.accepting()?;
        let _operation = self.0.operation_slots.try_acquire().map_err(|_| busy())?;
        validate_redis_database(request.database)?;
        let connection = self.connected_redis(owner, &request.connection_id)?;
        let _command = begin_command(&connection)?;
        let mut io_guard = connection.io.lock().await;
        let io = io_guard.as_mut().ok_or_else(|| {
            AppErrorDto::new("database.stale_connection", "连接已关闭，请重新连接")
        })?;
        select_database(io, request.database).await?;
        execute_command(io, request.command).await
    }

    fn take_cursor(
        &self,
        owner: &str,
        request: &RedisKeyPageRequest,
    ) -> AppResult<RedisCursorState> {
        let Some(cursor_id) = request.cursor.as_deref() else {
            return Ok(RedisCursorState {
                connection_id: request.connection_id.clone(),
                owner: owner.into(),
                database: request.database,
                pattern: request.pattern.clone(),
                cursor: 0,
                node: 0,
                finished: false,
                buffered: VecDeque::new(),
                expires_at: Instant::now() + REDIS_CURSOR_TTL,
            });
        };
        if cursor_id.len() != 36 {
            return Err(domain::invalid("cursor", "Redis SCAN 游标无效，请重新读取"));
        }
        let mut cursors = self.0.redis.cursors.lock();
        cursors.retain(|_, state| state.expires_at > Instant::now());
        let state = cursors
            .remove(cursor_id)
            .ok_or_else(|| domain::invalid("cursor", "Redis SCAN 游标已失效，请重新读取"))?;
        if state.connection_id != request.connection_id
            || state.owner != owner
            || state.database != request.database
            || state.pattern != request.pattern
        {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "Redis SCAN 游标不属于当前窗口、逻辑库或键模式",
            ));
        }
        Ok(state)
    }

    fn save_cursor(
        &self,
        owner: &str,
        request: &RedisKeyPageRequest,
        mut state: RedisCursorState,
    ) -> AppResult<String> {
        let mut cursors = self.0.redis.cursors.lock();
        cursors.retain(|_, state| state.expires_at > Instant::now());
        if cursors.len() >= MAX_REDIS_CURSORS {
            return Err(AppErrorDto::new(
                "database.limit_exceeded",
                "Redis SCAN 并发游标已达到 128 个，请关闭旧扫描后重试",
            ));
        }
        state.owner = owner.into();
        state.connection_id = request.connection_id.clone();
        state.database = request.database;
        state.pattern = request.pattern.clone();
        state.expires_at = Instant::now() + REDIS_CURSOR_TTL;
        let id = uuid::Uuid::new_v4().to_string();
        cursors.insert(id.clone(), state);
        Ok(id)
    }

    async fn open_redis(
        &self,
        owner: &str,
        config: &DatabaseConnectionConfig,
        password: &DatabasePasswordChange,
        saved_id: Option<&str>,
        cancellation: CancellationToken,
    ) -> AppResult<Arc<RedisConnection>> {
        self.accepting()?;
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        config.validate()?;
        if config.engine != DatabaseEngine::Redis {
            return Err(AppErrorDto::new(
                "database.unsupported_engine",
                "该连接不是 Redis",
            ));
        }
        if (config.ssh_asset_id.is_some() || config.ssh.is_some())
            && config.tls_mode != DatabaseTlsMode::Disabled
        {
            return Err(AppErrorDto::new(
                "database.unsupported_operation",
                "Redis 当前不支持 TLS 与 SSH 转发叠加；请单独启用 TLS 或 SSH 隧道",
            ));
        }
        let operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let logical = self
            .0
            .logical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("database.limit_exceeded", "活动连接已达到 8 个上限"))?;
        let physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到 16 个上限")
            })?;
        let tunnel_slot = if config.ssh_asset_id.is_some() || config.ssh.is_some() {
            Some(
                self.0
                    .tunnel_slots
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| {
                        AppErrorDto::new("database.limit_exceeded", "SSH 隧道已达到全局 4 条上限")
                    })?,
            )
        } else {
            None
        };
        let timeout = Duration::from_secs(u64::from(config.connect_timeout_seconds));
        let mut tunnel_listener = if config.ssh_asset_id.is_some() || config.ssh.is_some() {
            Some(tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Err(cancelled()),
                result = SshTcpTunnelListener::bind(&config.host, config.port) => result?,
            })
        } else {
            None
        };
        let (host, port) = tunnel_listener
            .as_ref()
            .map(|listener| {
                let address = listener.local_address();
                (address.ip().to_string(), address.port())
            })
            .unwrap_or_else(|| (config.host.clone(), config.port));
        let mut tunnel = None;
        let mut ssh_latency_ms = None;
        if let Some(listener) = tunnel_listener.take() {
            let started = Instant::now();
            let prepared = super::ssh_config::prepare(&self.0, config, saved_id).await?;
            if cancellation.is_cancelled() {
                return Err(cancelled());
            }
            tunnel = Some(
                listener
                    .start(prepared, cancellation.clone(), timeout)
                    .await?,
            );
            ssh_latency_ms = Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32);
        }
        let deployment = config
            .redis
            .as_ref()
            .map(|options| options.deployment)
            .unwrap_or_default();
        let database_started = Instant::now();
        let connect_result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(cancelled()),
            result = tokio::time::timeout(timeout, async {
                let secret = self.0.repository.password(saved_id, password).await?;
                let authentication = config.redis.as_ref().map(|options| options.authentication)
                    .unwrap_or(if secret.is_empty() { RedisAuthentication::None } else if config.username.is_empty() { RedisAuthentication::Password } else { RedisAuthentication::UsernamePassword });
                if authentication != RedisAuthentication::None && secret.is_empty() {
                    return Err(domain::invalid("password", "所选 Redis 验证方式需要填写密码"));
                }
                let seed_auth = if deployment == RedisDeployment::Sentinel
                    && !config.redis.as_ref().is_some_and(|options| options.sentinel_use_authentication) {
                    RedisAuthentication::None
                } else { authentication };
                let mut seed = open_node(config, &host, port, seed_auth, secret.as_str()).await?;
                let mut physical = vec![physical];
                let nodes = match deployment {
                    RedisDeployment::Standalone => vec![RedisNode::new(host.clone(), port, seed)],
                    RedisDeployment::Sentinel => {
                        let master = config.redis.as_ref().and_then(|options| options.sentinel_master.as_deref()).unwrap_or_default();
                        let (host, port) = sentinel_master(&mut seed, master).await?;
                        drop(seed);
                        let io = open_node(config, &host, port, authentication, secret.as_str()).await?;
                        vec![RedisNode::new(host, port, io)]
                    }
                    RedisDeployment::Cluster => {
                        let endpoints = cluster_nodes(&mut seed, &host).await?;
                        drop(seed);
                        let mut nodes = Vec::with_capacity(endpoints.len());
                        for endpoint in endpoints {
                            if !nodes.is_empty() {
                                physical.push(self.0.physical_slots.clone().try_acquire_owned().map_err(|_| AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到 16 个上限"))?);
                            }
                            let io = open_node(config, &endpoint.host, endpoint.port, authentication, secret.as_str()).await?;
                            nodes.push(RedisNode { host: endpoint.host, port: endpoint.port, slots: endpoint.slots, io });
                        }
                        nodes
                    }
                };
                let mut io = RedisIo { nodes, cluster: deployment == RedisDeployment::Cluster, active: 0 };
                select_database(&mut io, config.redis_database.unwrap_or_default()).await?;
                Ok::<_, AppErrorDto>((io, physical))
            }) => result.unwrap_or_else(|_| Err(AppErrorDto::new("database.timeout", "Redis 连接超时").retryable())),
        };
        let (io, physical) = match connect_result {
            Ok(io) => io,
            Err(error) => {
                close_tunnel(tunnel).await?;
                return Err(error);
            }
        };
        drop(operation);
        Ok(Arc::new(RedisConnection {
            database_latency_ms: database_started
                .elapsed()
                .as_millis()
                .min(u128::from(u32::MAX)) as u32,
            owner: owner.into(),
            cancellation,
            closed: AtomicBool::new(false),
            cluster: deployment == RedisDeployment::Cluster,
            io: AsyncMutex::new(Some(io)),
            command_gate: Arc::new(Semaphore::new(1)),
            ssh_latency_ms,
            tunnel: AsyncMutex::new(tunnel),
            permits: Mutex::new(Some(RedisPermits {
                _logical: logical,
                _physical: physical,
                _tunnel: tunnel_slot,
            })),
        }))
    }
}

async fn open_node(
    config: &DatabaseConnectionConfig,
    host: &str,
    port: u16,
    authentication: RedisAuthentication,
    secret: &str,
) -> AppResult<MultiplexedConnection> {
    let address = if config.tls_mode == DatabaseTlsMode::Disabled {
        ConnectionAddr::Tcp(host.to_owned(), port)
    } else {
        ConnectionAddr::TcpTls {
            host: host.to_owned(),
            port,
            insecure: false,
            tls_params: None,
        }
    };
    let mut settings = RedisConnectionInfo::default();
    if authentication == RedisAuthentication::UsernamePassword {
        settings = settings.set_username(&config.username);
    }
    if authentication != RedisAuthentication::None {
        settings = settings.set_password(secret);
    }
    let info = address
        .into_connection_info()
        .map_err(redis_error)?
        .set_redis_settings(settings);
    let client = if config.tls_mode == DatabaseTlsMode::Disabled {
        Client::open(info).map_err(redis_error)?
    } else {
        Client::build_with_tls(
            info,
            TlsCertificates {
                client_tls: None,
                root_cert: config
                    .tls_ca_certificate
                    .as_ref()
                    .map(|certificate| certificate.as_bytes().to_vec()),
            },
        )
        .map_err(redis_error)?
    };
    let settings = AsyncConnectionConfig::new()
        .set_connection_timeout(Some(Duration::from_secs(u64::from(
            config.connect_timeout_seconds,
        ))))
        .set_response_timeout(Some(COMMAND_TIMEOUT));
    let mut io = client
        .get_multiplexed_async_connection_with_config(&settings)
        .await
        .map_err(redis_error)?;
    let _: String = redis::cmd("PING")
        .query_async(&mut io)
        .await
        .map_err(redis_error)?;
    Ok(io)
}

fn begin_command(connection: &RedisConnection) -> AppResult<OwnedSemaphorePermit> {
    if connection.closed.load(Ordering::Acquire) || connection.cancellation.is_cancelled() {
        return Err(AppErrorDto::new(
            "database.stale_connection",
            "Redis 连接已关闭，请重新连接",
        ));
    }
    let permit = connection
        .command_gate
        .clone()
        .try_acquire_owned()
        .map_err(|_| busy())?;
    if connection.closed.load(Ordering::Acquire) || connection.cancellation.is_cancelled() {
        return Err(AppErrorDto::new(
            "database.stale_connection",
            "Redis 连接已关闭，请重新连接",
        ));
    }
    Ok(permit)
}

fn validate_redis_database(database: u32) -> AppResult<()> {
    if database >= MAX_REDIS_DATABASES {
        Err(domain::invalid("database", "Redis 逻辑库范围应为 0—15"))
    } else {
        Ok(())
    }
}

fn decode_base64(field: &str, value: &str, maximum: usize) -> AppResult<Vec<u8>> {
    let max_encoded_len = maximum.saturating_add(2) / 3 * 4;
    if value.len() > max_encoded_len {
        return Err(AppErrorDto::new(
            "database.result_too_large",
            "Redis 二进制值超过允许大小",
        ));
    }
    let bytes = STANDARD
        .decode(value)
        .map_err(|_| domain::invalid(field, "二进制值须使用有效 Base64 编码"))?;
    if bytes.len() > maximum {
        return Err(AppErrorDto::new(
            "database.result_too_large",
            "Redis 二进制值超过允许大小",
        ));
    }
    Ok(bytes)
}

fn key_bytes(value: &str) -> AppResult<Vec<u8>> {
    decode_base64("keyBase64", value, MAX_REDIS_KEY_BYTES)
}
fn member_bytes(value: &str) -> AppResult<Vec<u8>> {
    decode_base64("valueBase64", value, MAX_REDIS_MEMBER_BYTES)
}

fn key_type(value: &str) -> RedisKeyType {
    match value {
        "string" => RedisKeyType::String,
        "hash" => RedisKeyType::Hash,
        "list" => RedisKeyType::List,
        "set" => RedisKeyType::Set,
        "zset" => RedisKeyType::Zset,
        "stream" => RedisKeyType::Stream,
        _ => RedisKeyType::Other,
    }
}

fn redis_error(error: redis::RedisError) -> AppErrorDto {
    let detail = error.to_string().to_ascii_lowercase();
    if error.redirect_node().is_some() || detail.contains("readonly") {
        AppErrorDto::new(
            "database.topology_changed",
            "Redis 主节点或分片地址已变化，请重新连接",
        )
        .retryable()
    } else if detail.contains("wrongpass")
        || detail.contains("noauth")
        || detail.contains("authentication")
    {
        AppErrorDto::new("database.auth_failed", "Redis 认证失败，请检查用户名与密码")
    } else if detail.contains("noperm") || detail.contains("permission") {
        AppErrorDto::new("database.permission_denied", "Redis 账号无权执行此命令")
    } else if detail.contains("wrongtype") {
        AppErrorDto::new("database.conflict", "Redis 键类型与命令不匹配")
    } else if detail.contains("timeout") || detail.contains("timed out") {
        AppErrorDto::new("database.timeout", "Redis 命令超时").retryable()
    } else {
        AppErrorDto::new(
            "database.connection_failed",
            "Redis 连接或命令失败，请检查服务状态与命令参数",
        )
        .retryable()
    }
}

async fn close_tunnel(tunnel: Option<SshTcpTunnel>) -> AppResult<()> {
    if let Some(tunnel) = tunnel {
        tokio::time::timeout(Duration::from_secs(2), tunnel.close())
            .await
            .map_err(|_| {
                AppErrorDto::new("database.timeout", "Redis SSH 隧道释放超时").retryable()
            })??;
    }
    Ok(())
}

async fn query<T: FromRedisValue>(
    io: &mut RedisIo,
    command: redis::Cmd,
    write: bool,
) -> AppResult<T> {
    match tokio::time::timeout(COMMAND_TIMEOUT, io.request::<T>(&command)).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(redis_error(error)),
        Err(_) if write => Err(AppErrorDto::new(
            "database.execution_unknown",
            "Redis 命令超时，写入是否生效无法确认；请刷新数据核对后再操作",
        )),
        Err(_) => Err(AppErrorDto::new("database.timeout", "Redis 命令超时").retryable()),
    }
}

async fn select_database(io: &mut RedisIo, database: u32) -> AppResult<()> {
    if io.cluster {
        return if database == 0 {
            Ok(())
        } else {
            Err(domain::invalid("database", "Redis 集群只支持逻辑库 0"))
        };
    }
    let mut command = redis::cmd("SELECT");
    command.arg(database);
    let _: String = query(io, command, false).await?;
    Ok(())
}

async fn execute_command(
    io: &mut RedisIo,
    operation: RedisCommand,
) -> AppResult<RedisCommandResult> {
    let mut result = RedisCommandResult {
        message: String::new(),
        value_base64: None,
        entries: Vec::new(),
        next_cursor: None,
        integer: None,
        ttl_millis: None,
    };
    match operation {
        RedisCommand::Get { key_base64 } => {
            let key = key_bytes(&key_base64)?;
            let mut length = redis::cmd("STRLEN");
            length.arg(&key);
            let size: i64 = query(io, length, false).await?;
            if size > MAX_REDIS_VALUE_BYTES as i64 {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "Redis String 超过 1 MiB 读取上限",
                ));
            }
            let mut command = redis::cmd("GET");
            command.arg(key);
            let value: Option<Vec<u8>> = query(io, command, false).await?;
            if value
                .as_ref()
                .is_some_and(|value| value.len() > MAX_REDIS_VALUE_BYTES)
            {
                return Err(AppErrorDto::new(
                    "database.result_too_large",
                    "Redis String 在读取过程中超过 1 MiB 上限",
                ));
            }
            result.message = if value.is_some() {
                "GET 已完成".into()
            } else {
                "键不存在".into()
            };
            result.value_base64 = value.map(|value| STANDARD.encode(value));
        }
        RedisCommand::Set {
            key_base64,
            value_base64,
        } => {
            let key = key_bytes(&key_base64)?;
            let value = decode_base64("valueBase64", &value_base64, MAX_REDIS_VALUE_BYTES)?;
            let mut command = redis::cmd("SET");
            command.arg(key).arg(value);
            let reply: String = query(io, command, true).await?;
            result.message = reply;
        }
        RedisCommand::HScan {
            key_base64,
            cursor,
            count,
        } => {
            let key = key_bytes(&key_base64)?;
            let cursor = parse_cursor(&cursor)?;
            let count = safe_count(count)?;
            let mut command = redis::cmd("HSCAN");
            command.arg(key).arg(cursor).arg("COUNT").arg(count);
            let (next, entries): RedisHashScanResponse = query(io, command, false).await?;
            enforce_response_budget(
                entries.len(),
                entries
                    .iter()
                    .flat_map(|(field, value)| [field.len(), value.len()]),
            )?;
            result.entries = entries
                .into_iter()
                .map(|(field, value)| RedisValueEntry {
                    field_base64: Some(STANDARD.encode(field)),
                    value_base64: Some(STANDARD.encode(value)),
                    score: None,
                    stream_id: None,
                })
                .collect();
            result.next_cursor = (next != 0).then(|| next.to_string());
            result.message = "HSCAN 已完成".into();
        }
        RedisCommand::HSet {
            key_base64,
            field_base64,
            value_base64,
        } => {
            let key = key_bytes(&key_base64)?;
            let field = decode_base64("fieldBase64", &field_base64, MAX_REDIS_MEMBER_BYTES)?;
            let value = decode_base64("valueBase64", &value_base64, MAX_REDIS_VALUE_BYTES)?;
            let mut command = redis::cmd("HSET");
            command.arg(key).arg(field).arg(value);
            result.integer = Some(query(io, command, true).await?);
            result.message = "HSET 已完成".into();
        }
        RedisCommand::HDel {
            key_base64,
            field_base64,
        } => {
            let key = key_bytes(&key_base64)?;
            let field = decode_base64("fieldBase64", &field_base64, MAX_REDIS_MEMBER_BYTES)?;
            let mut command = redis::cmd("HDEL");
            command.arg(key).arg(field);
            result.integer = Some(query(io, command, true).await?);
            result.message = "HDEL 已完成".into();
        }
        RedisCommand::LRange {
            key_base64,
            start,
            end,
        } => {
            let key = key_bytes(&key_base64)?;
            validate_range(start, end)?;
            let mut command = redis::cmd("LRANGE");
            command.arg(key).arg(start).arg(end);
            let values: Vec<Vec<u8>> = query(io, command, false).await?;
            enforce_response_budget(values.len(), values.iter().map(Vec::len))?;
            result.entries = values
                .into_iter()
                .enumerate()
                .map(|(index, value)| RedisValueEntry {
                    field_base64: Some(STANDARD.encode(index.to_string())),
                    value_base64: Some(STANDARD.encode(value)),
                    score: None,
                    stream_id: None,
                })
                .collect();
            result.message = "LRANGE 已完成".into();
        }
        RedisCommand::LSet {
            key_base64,
            index,
            value_base64,
        } => {
            let key = key_bytes(&key_base64)?;
            let value = member_bytes(&value_base64)?;
            let mut command = redis::cmd("LSET");
            command.arg(key).arg(index).arg(value);
            let reply: String = query(io, command, true).await?;
            result.message = reply;
        }
        RedisCommand::LPush {
            key_base64,
            value_base64,
        } => {
            let name = "LPUSH";
            let key = key_bytes(&key_base64)?;
            let value = member_bytes(&value_base64)?;
            let mut command = redis::cmd(name);
            command.arg(key).arg(value);
            result.integer = Some(query(io, command, true).await?);
            result.message = format!("{name} 已完成");
        }
        RedisCommand::RPush {
            key_base64,
            value_base64,
        } => {
            let name = "RPUSH";
            let key = key_bytes(&key_base64)?;
            let value = member_bytes(&value_base64)?;
            let mut command = redis::cmd(name);
            command.arg(key).arg(value);
            result.integer = Some(query(io, command, true).await?);
            result.message = format!("{name} 已完成");
        }
        RedisCommand::LRem {
            key_base64,
            count,
            value_base64,
        } => {
            let key = key_bytes(&key_base64)?;
            let value = member_bytes(&value_base64)?;
            let mut command = redis::cmd("LREM");
            command.arg(key).arg(count).arg(value);
            result.integer = Some(query(io, command, true).await?);
            result.message = "LREM 已完成".into();
        }
        RedisCommand::SScan {
            key_base64,
            cursor,
            count,
        } => {
            let key = key_bytes(&key_base64)?;
            let cursor = parse_cursor(&cursor)?;
            let count = safe_count(count)?;
            let mut command = redis::cmd("SSCAN");
            command.arg(key).arg(cursor).arg("COUNT").arg(count);
            let (next, members): (u64, Vec<Vec<u8>>) = query(io, command, false).await?;
            enforce_response_budget(members.len(), members.iter().map(Vec::len))?;
            result.entries = members
                .into_iter()
                .map(|value| RedisValueEntry {
                    field_base64: None,
                    value_base64: Some(STANDARD.encode(value)),
                    score: None,
                    stream_id: None,
                })
                .collect();
            result.next_cursor = (next != 0).then(|| next.to_string());
            result.message = "SSCAN 已完成".into();
        }
        RedisCommand::SAdd {
            key_base64,
            member_base64,
        } => {
            let name = "SADD";
            let key = key_bytes(&key_base64)?;
            let value = member_bytes(&member_base64)?;
            let mut command = redis::cmd(name);
            command.arg(key).arg(value);
            result.integer = Some(query(io, command, true).await?);
            result.message = format!("{name} 已完成");
        }
        RedisCommand::SRem {
            key_base64,
            member_base64,
        } => {
            let name = "SREM";
            let key = key_bytes(&key_base64)?;
            let value = member_bytes(&member_base64)?;
            let mut command = redis::cmd(name);
            command.arg(key).arg(value);
            result.integer = Some(query(io, command, true).await?);
            result.message = format!("{name} 已完成");
        }
        RedisCommand::ZScan {
            key_base64,
            cursor,
            count,
        } => {
            let key = key_bytes(&key_base64)?;
            let cursor = parse_cursor(&cursor)?;
            let count = safe_count(count)?;
            let mut command = redis::cmd("ZSCAN");
            command.arg(key).arg(cursor).arg("COUNT").arg(count);
            let (next, members): (u64, Vec<(Vec<u8>, f64)>) = query(io, command, false).await?;
            enforce_response_budget(
                members.len(),
                members.iter().map(|(member, _)| member.len()),
            )?;
            result.entries = members
                .into_iter()
                .map(|(member, score)| RedisValueEntry {
                    field_base64: None,
                    value_base64: Some(STANDARD.encode(member)),
                    score: Some(score),
                    stream_id: None,
                })
                .collect();
            result.next_cursor = (next != 0).then(|| next.to_string());
            result.message = "ZSCAN 已完成".into();
        }
        RedisCommand::ZAdd {
            key_base64,
            member_base64,
            score,
        } => {
            if !score.is_finite() {
                return Err(domain::invalid("score", "ZSet score 必须为有限数字"));
            }
            let key = key_bytes(&key_base64)?;
            let member = member_bytes(&member_base64)?;
            let mut command = redis::cmd("ZADD");
            command.arg(key).arg(score).arg(member);
            result.integer = Some(query(io, command, true).await?);
            result.message = "ZADD 已完成".into();
        }
        RedisCommand::ZRem {
            key_base64,
            member_base64,
        } => {
            let key = key_bytes(&key_base64)?;
            let member = member_bytes(&member_base64)?;
            let mut command = redis::cmd("ZREM");
            command.arg(key).arg(member);
            result.integer = Some(query(io, command, true).await?);
            result.message = "ZREM 已完成".into();
        }
        RedisCommand::XRange {
            key_base64,
            start,
            end,
            count,
        } => {
            let key = key_bytes(&key_base64)?;
            validate_stream_id(&start, true)?;
            validate_stream_id(&end, true)?;
            let count = safe_count(count)?;
            let mut command = redis::cmd("XRANGE");
            command.arg(key).arg(start).arg(end).arg("COUNT").arg(count);
            let rows: Vec<(String, Vec<RedisHashEntry>)> = query(io, command, false).await?;
            let entry_count = rows.iter().fold(0_usize, |total, (_, fields)| {
                total.saturating_add(fields.len())
            });
            enforce_response_budget(
                entry_count,
                rows.iter().flat_map(|(id, fields)| {
                    std::iter::once(id.len()).chain(
                        fields
                            .iter()
                            .flat_map(|(field, value)| [field.len(), value.len()]),
                    )
                }),
            )?;
            for (id, fields) in rows {
                for (field, value) in fields {
                    result.entries.push(RedisValueEntry {
                        field_base64: Some(STANDARD.encode(field)),
                        value_base64: Some(STANDARD.encode(value)),
                        score: None,
                        stream_id: Some(id.clone()),
                    });
                }
            }
            result.message = "XRANGE 已完成".into();
        }
        RedisCommand::XAdd {
            key_base64,
            id,
            fields,
        } => {
            let key = key_bytes(&key_base64)?;
            if id != "*" {
                validate_stream_id(&id, false)?;
            }
            if fields.is_empty() || fields.len() > MAX_REDIS_STREAM_FIELDS {
                return Err(domain::invalid("fields", "Stream 一次须提供 1—64 个字段"));
            }
            let mut command = redis::cmd("XADD");
            command.arg(key).arg(id);
            for field in fields {
                command
                    .arg(decode_base64(
                        "fieldBase64",
                        &field.field_base64,
                        MAX_REDIS_MEMBER_BYTES,
                    )?)
                    .arg(decode_base64(
                        "valueBase64",
                        &field.value_base64,
                        MAX_REDIS_VALUE_BYTES,
                    )?);
            }
            let id: String = query(io, command, true).await?;
            result.message = format!("XADD 已完成：{id}");
        }
        RedisCommand::XDel { key_base64, id } => {
            let key = key_bytes(&key_base64)?;
            validate_stream_id(&id, false)?;
            let mut command = redis::cmd("XDEL");
            command.arg(key).arg(id);
            result.integer = Some(query(io, command, true).await?);
            result.message = "XDEL 已完成".into();
        }
        RedisCommand::Pttl { key_base64 } => {
            let key = key_bytes(&key_base64)?;
            let mut command = redis::cmd("PTTL");
            command.arg(key);
            let ttl: i64 = query(io, command, false).await?;
            result.ttl_millis = Some(ttl);
            result.message = "PTTL 已完成".into();
        }
        RedisCommand::Expire {
            key_base64,
            milliseconds,
        } => {
            if milliseconds == 0 || milliseconds > 31_536_000_000 {
                return Err(domain::invalid(
                    "milliseconds",
                    "过期时间须为 1 毫秒至 365 天",
                ));
            }
            let key = key_bytes(&key_base64)?;
            let mut command = redis::cmd("PEXPIRE");
            command.arg(key).arg(milliseconds);
            result.integer = Some(query(io, command, true).await?);
            result.message = "PEXPIRE 已完成".into();
        }
        RedisCommand::Persist { key_base64 } => {
            let key = key_bytes(&key_base64)?;
            let mut command = redis::cmd("PERSIST");
            command.arg(key);
            result.integer = Some(query(io, command, true).await?);
            result.message = "PERSIST 已完成".into();
        }
    }
    Ok(result)
}

fn parse_cursor(cursor: &str) -> AppResult<u64> {
    if cursor.len() > 20 || !cursor.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(domain::invalid("cursor", "Redis 命令游标无效"));
    }
    cursor
        .parse()
        .map_err(|_| domain::invalid("cursor", "Redis 命令游标无效"))
}

fn safe_count(count: u32) -> AppResult<u32> {
    if !(1..=100).contains(&count) {
        return Err(domain::invalid("count", "Redis 增量读取数量应为 1—100"));
    }
    Ok(count)
}

fn enforce_response_budget(
    entries: usize,
    mut byte_lengths: impl Iterator<Item = usize>,
) -> AppResult<()> {
    let byte_count = byte_lengths
        .try_fold(0_usize, usize::checked_add)
        .unwrap_or(usize::MAX);
    if entries > MAX_REDIS_RESULT_ENTRIES || byte_count > MAX_REDIS_RESULT_BYTES {
        return Err(AppErrorDto::new(
            "database.result_too_large",
            "Redis 单次结果超过 100 项或约 2 MiB 上限，请缩小读取范围",
        ));
    }
    Ok(())
}

fn validate_range(start: i64, end: i64) -> AppResult<()> {
    if start < 0 || end < start || end - start >= 100 {
        return Err(domain::invalid(
            "range",
            "List 读取范围最多 100 项且必须为非负范围",
        ));
    }
    Ok(())
}

fn validate_stream_id(value: &str, allow_bounds: bool) -> AppResult<()> {
    let bound = allow_bounds && matches!(value, "-" | "+");
    let bytes = value.strip_prefix('(').unwrap_or(value);
    if value.len() > 64
        || (!bound
            && bytes.split_once('-').is_none_or(|(left, right)| {
                left.is_empty()
                    || right.is_empty()
                    || !left.bytes().all(|b| b.is_ascii_digit())
                    || !right.bytes().all(|b| b.is_ascii_digit())
            }))
    {
        return Err(domain::invalid("streamId", "Redis Stream ID 应为数字-数字"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn execute(
        service: &ManagedDatabaseService,
        connection_id: &str,
        database: u32,
        command: RedisCommand,
    ) -> RedisCommandResult {
        service
            .execute_redis_command(
                "main",
                RedisCommandRequest {
                    connection_id: connection_id.into(),
                    database,
                    command,
                },
            )
            .await
            .expect("isolated Redis command")
    }

    #[test]
    fn base64_input_is_bounded_before_decoding() {
        assert_eq!(
            decode_base64("value", "YWJj", 3).expect("three bytes"),
            b"abc"
        );
        assert_eq!(
            decode_base64("value", "YWJjZA==", 3)
                .expect_err("oversized input")
                .code,
            "database.result_too_large"
        );
    }

    #[test]
    fn response_budget_enforces_count_and_bytes() {
        assert!(enforce_response_budget(100, [1, 2, 3].into_iter()).is_ok());
        assert_eq!(
            enforce_response_budget(101, std::iter::empty())
                .expect_err("entry count")
                .code,
            "database.result_too_large"
        );
        assert_eq!(
            enforce_response_budget(1, [MAX_REDIS_RESULT_BYTES + 1].into_iter(),)
                .expect_err("byte count")
                .code,
            "database.result_too_large"
        );
    }

    #[test]
    fn redis_database_count_and_command_pages_are_bounded() {
        assert!(validate_redis_database(0).is_ok());
        assert!(validate_redis_database(15).is_ok());
        assert_eq!(
            validate_redis_database(16)
                .expect_err("database range")
                .code,
            "database.invalid_input"
        );
        assert!(safe_count(1).is_ok());
        assert!(safe_count(100).is_ok());
        assert!(safe_count(101).is_err());
    }

    #[test]
    fn stream_ids_reject_arbitrary_command_text() {
        assert!(validate_stream_id("1700000000000-0", false).is_ok());
        assert!(validate_stream_id("-", true).is_ok());
        assert!(validate_stream_id("+", true).is_ok());
        assert!(validate_stream_id("1-0|FLUSHALL", false).is_err());
    }

    #[tokio::test]
    #[ignore = "requires managed-redis-topology-isolated.py loopback fixture"]
    async fn isolated_redis_deployments_authentication_and_db_zero() {
        use super::super::domain::RedisConnectionOptions;
        use crate::infrastructure::{
            database::Persistence, managed_database_repository::ManagedDatabaseRepository,
            protection::TestDataProtector,
        };
        let directory = tempfile::tempdir().expect("fixture persistence");
        let persistence = Persistence::for_test(
            &directory.path().join("topology.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        let blocking = Arc::new(Semaphore::new(4));
        let service = ManagedDatabaseService::with_blocking_slots(
            ManagedDatabaseRepository::new(&persistence, blocking.clone()),
            crate::tasks::TaskRegistry::default(),
            blocking,
        );
        let physical_budget = service.0.physical_slots.available_permits();
        for (variable, deployment, authentication) in [
            (
                "REDIS_TEST_PORT",
                RedisDeployment::Standalone,
                RedisAuthentication::None,
            ),
            (
                "REDIS_AUTH_TEST_PORT",
                RedisDeployment::Standalone,
                RedisAuthentication::Password,
            ),
            (
                "REDIS_AUTH_TEST_PORT",
                RedisDeployment::Standalone,
                RedisAuthentication::UsernamePassword,
            ),
            (
                "REDIS_SENTINEL_TEST_PORT",
                RedisDeployment::Sentinel,
                RedisAuthentication::Password,
            ),
            (
                "REDIS_CLUSTER_TEST_PORT",
                RedisDeployment::Cluster,
                RedisAuthentication::None,
            ),
        ] {
            let mut config = domain::config();
            config.engine = DatabaseEngine::Redis;
            config.host = "127.0.0.1".into();
            config.port = std::env::var(variable)
                .expect("fixture port")
                .parse()
                .expect("port");
            // PASSWORD must ignore a stale ACL username.
            config.username = if authentication == RedisAuthentication::UsernamePassword {
                "fixture"
            } else {
                "ignored-stale-user"
            }
            .into();
            config.redis_database = Some(0);
            config.redis = Some(RedisConnectionOptions {
                deployment,
                authentication,
                sentinel_master: Some("fixture-master".into()),
                sentinel_use_authentication: false,
            });
            let password = if authentication == RedisAuthentication::None {
                DatabasePasswordChange::Clear
            } else {
                DatabasePasswordChange::Replace("fixture-only-password".into())
            };
            let connection = service
                .open_redis(
                    "main",
                    &config,
                    &password,
                    None,
                    service.0.shutdown.child_token(),
                )
                .await
                .expect("open topology");
            let id = uuid::Uuid::new_v4().to_string();
            service
                .0
                .redis
                .connections
                .write()
                .insert(id.clone(), connection);
            let node_count = if deployment == RedisDeployment::Cluster {
                3
            } else {
                1
            };
            assert_eq!(
                service.0.physical_slots.available_permits(),
                physical_budget - node_count
            );
            let count = if deployment == RedisDeployment::Cluster {
                24
            } else {
                1
            };
            for index in 0..count {
                let key = STANDARD.encode(format!("fixture:{}:{index}", id));
                service
                    .execute_redis_command(
                        "main",
                        RedisCommandRequest {
                            connection_id: id.clone(),
                            database: 0,
                            command: RedisCommand::Set {
                                key_base64: key.clone(),
                                value_base64: STANDARD.encode(b"value"),
                            },
                        },
                    )
                    .await
                    .expect("write across shards");
                let value = service
                    .execute_redis_command(
                        "main",
                        RedisCommandRequest {
                            connection_id: id.clone(),
                            database: 0,
                            command: RedisCommand::Get { key_base64: key },
                        },
                    )
                    .await
                    .expect("read db zero");
                assert_eq!(value.value_base64, Some(STANDARD.encode(b"value")));
            }
            let mut found = std::collections::HashSet::new();
            let mut cursor = None;
            for _ in 0..64 {
                let page = service
                    .list_redis_keys(
                        "main",
                        RedisKeyPageRequest {
                            connection_id: id.clone(),
                            database: 0,
                            pattern: format!("fixture:{id}:*"),
                            cursor,
                            page_size: 3,
                        },
                    )
                    .await
                    .expect("scan db zero");
                found.extend(page.keys.into_iter().map(|key| key.key_base64));
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            assert!(cursor.is_none(), "scan completed within budget");
            assert_eq!(found.len(), count);
            if deployment == RedisDeployment::Cluster {
                assert_eq!(
                    service.redis_databases("main", &id).expect("cluster dbs"),
                    vec!["0"]
                );
                assert!(
                    service
                        .list_redis_keys(
                            "main",
                            RedisKeyPageRequest {
                                connection_id: id.clone(),
                                database: 1,
                                pattern: "*".into(),
                                cursor: None,
                                page_size: 50
                            }
                        )
                        .await
                        .is_err()
                );
            }
            assert_eq!(
                service
                    .list_redis_keys(
                        "other",
                        RedisKeyPageRequest {
                            connection_id: id.clone(),
                            database: 0,
                            pattern: "*".into(),
                            cursor: None,
                            page_size: 50
                        }
                    )
                    .await
                    .expect_err("owner guard")
                    .code,
                "database.owner_mismatch"
            );
            service
                .close_redis("main", &id)
                .await
                .expect("close topology");
            assert_eq!(
                service.0.physical_slots.available_permits(),
                physical_budget
            );
            assert!(service.0.redis.cursors.lock().is_empty());
            if authentication == RedisAuthentication::None
                && deployment == RedisDeployment::Standalone
            {
                // Older configs can contain a username without a password; RESP2
                // previously performed no AUTH in that case and must keep working.
                config.redis = None;
                let legacy = service
                    .open_redis(
                        "main",
                        &config,
                        &DatabasePasswordChange::Clear,
                        None,
                        service.0.shutdown.child_token(),
                    )
                    .await
                    .expect("legacy no-auth config");
                service
                    .0
                    .redis
                    .connections
                    .write()
                    .insert(id.clone(), legacy);
                service
                    .close_redis("main", &id)
                    .await
                    .expect("close legacy config");
                assert_eq!(
                    service.0.physical_slots.available_permits(),
                    physical_budget
                );
            }
            if authentication != RedisAuthentication::None {
                let error = service
                    .open_redis(
                        "main",
                        &config,
                        &DatabasePasswordChange::Replace("wrong-fixture-password".into()),
                        None,
                        service.0.shutdown.child_token(),
                    )
                    .await
                    .err()
                    .expect("reject incorrect password");
                assert_eq!(error.code, "database.auth_failed");
                assert_eq!(
                    service.0.physical_slots.available_permits(),
                    physical_budget
                );
            }
        }
        // Regression: an empty SCAN batch with cursor != 0 is not an empty DB.
        let mut config = domain::config();
        config.engine = DatabaseEngine::Redis;
        config.host = "127.0.0.1".into();
        config.username.clear();
        config.port = std::env::var("REDIS_EMPTY_SCAN_TEST_PORT")
            .expect("mock port")
            .parse()
            .expect("port");
        let connection = service
            .open_redis(
                "main",
                &config,
                &DatabasePasswordChange::Clear,
                None,
                service.0.shutdown.child_token(),
            )
            .await
            .expect("open SCAN mock");
        let id = uuid::Uuid::new_v4().to_string();
        service
            .0
            .redis
            .connections
            .write()
            .insert(id.clone(), connection);
        let page = service
            .list_redis_keys(
                "main",
                RedisKeyPageRequest {
                    connection_id: id.clone(),
                    database: 0,
                    pattern: "*".into(),
                    cursor: None,
                    page_size: 50,
                },
            )
            .await
            .expect("continue empty batch");
        assert_eq!(page.keys.len(), 1);
        assert_eq!(page.keys[0].display_name, "fixture-empty-scan");
        assert!(page.next_cursor.is_none());
        service
            .close_redis("main", &id)
            .await
            .expect("close SCAN mock");
        assert_eq!(
            service.0.physical_slots.available_permits(),
            physical_budget
        );
        service.shutdown();
        service.wait_for_shutdown().await;
    }

    #[tokio::test]
    #[ignore = "requires isolated Redis 7.4 from the P11 fixture"]
    async fn isolated_redis_connection_scans_edits_types_switches_databases_and_closes() {
        use crate::infrastructure::{
            database::Persistence, managed_database_repository::ManagedDatabaseRepository,
            protection::TestDataProtector,
        };
        use crate::modules::managed_databases::domain::MAX_ACTIVE_CONNECTIONS;
        use tokio::sync::Semaphore;

        let port: u16 = std::env::var("REDIS_TEST_PORT")
            .expect("isolated Redis port")
            .parse()
            .expect("fixture port");
        let directory = tempfile::tempdir().expect("temporary persistence");
        let persistence = Persistence::for_test(
            &directory.path().join("redis.db"),
            Arc::new(TestDataProtector),
        )
        .await;
        let blocking = Arc::new(Semaphore::new(4));
        let service = ManagedDatabaseService::with_blocking_slots(
            ManagedDatabaseRepository::new(&persistence, blocking.clone()),
            crate::tasks::TaskRegistry::default(),
            blocking,
        );
        let mut config = domain::config();
        config.name = "P11 isolated Redis".into();
        config.engine = DatabaseEngine::Redis;
        config.redis_database = Some(0);
        config.host = "127.0.0.1".into();
        config.port = port;
        config.username.clear();
        config.connect_timeout_seconds = 5;
        let probe = service
            .test(
                "main",
                super::super::domain::TestDatabaseConnectionRequest {
                    ssh_credentials: None,
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    saved_connection_id: None,
                    config: config.clone(),
                    password: DatabasePasswordChange::Clear,
                },
            )
            .await
            .expect("test isolated Redis connection");
        assert_eq!(probe.databases.len(), 16);
        assert!(service.0.redis.connections.read().is_empty());
        let saved = service
            .save(
                "main",
                super::super::domain::SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config,
                    password: DatabasePasswordChange::Clear,
                },
            )
            .await
            .expect("save Redis connection");
        service
            .connect("main", &saved.id)
            .await
            .expect("connect isolated Redis");
        assert_eq!(
            service
                .databases("main", &saved.id)
                .await
                .expect("logical DBs")
                .len(),
            16
        );

        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let key = format!("tools:p11:{suffix}");
        let key_base64 = STANDARD.encode(key.as_bytes());
        let field_base64 = STANDARD.encode(b"field");
        let value_base64 = STANDARD.encode(b"value");
        let string = execute(
            &service,
            &saved.id,
            15,
            RedisCommand::Set {
                key_base64: key_base64.clone(),
                value_base64: value_base64.clone(),
            },
        )
        .await;
        assert_eq!(string.message, "OK");
        let other_database = execute(
            &service,
            &saved.id,
            0,
            RedisCommand::Get {
                key_base64: key_base64.clone(),
            },
        )
        .await;
        assert_eq!(other_database.value_base64, None);
        assert_eq!(
            execute(
                &service,
                &saved.id,
                15,
                RedisCommand::Get {
                    key_base64: key_base64.clone(),
                },
            )
            .await
            .value_base64,
            Some(value_base64.clone())
        );
        assert!(
            service
                .execute_redis_command(
                    "other-window",
                    RedisCommandRequest {
                        connection_id: saved.id.clone(),
                        database: 15,
                        command: RedisCommand::Pttl {
                            key_base64: key_base64.clone(),
                        },
                    },
                )
                .await
                .is_err()
        );

        let hash = format!("{key}:hash");
        let hash_base64 = STANDARD.encode(hash.as_bytes());
        execute(
            &service,
            &saved.id,
            15,
            RedisCommand::HSet {
                key_base64: hash_base64.clone(),
                field_base64: field_base64.clone(),
                value_base64: value_base64.clone(),
            },
        )
        .await;
        assert_eq!(
            execute(
                &service,
                &saved.id,
                15,
                RedisCommand::HScan {
                    key_base64: hash_base64,
                    cursor: "0".into(),
                    count: 100,
                },
            )
            .await
            .entries
            .len(),
            1
        );

        let list = format!("{key}:list");
        execute(
            &service,
            &saved.id,
            15,
            RedisCommand::RPush {
                key_base64: STANDARD.encode(list.as_bytes()),
                value_base64: value_base64.clone(),
            },
        )
        .await;
        assert_eq!(
            execute(
                &service,
                &saved.id,
                15,
                RedisCommand::LRange {
                    key_base64: STANDARD.encode(list.as_bytes()),
                    start: 0,
                    end: 99,
                },
            )
            .await
            .entries
            .len(),
            1
        );

        let set = format!("{key}:set");
        execute(
            &service,
            &saved.id,
            15,
            RedisCommand::SAdd {
                key_base64: STANDARD.encode(set.as_bytes()),
                member_base64: value_base64.clone(),
            },
        )
        .await;
        assert_eq!(
            execute(
                &service,
                &saved.id,
                15,
                RedisCommand::SScan {
                    key_base64: STANDARD.encode(set.as_bytes()),
                    cursor: "0".into(),
                    count: 100,
                },
            )
            .await
            .entries
            .len(),
            1
        );

        let zset = format!("{key}:zset");
        execute(
            &service,
            &saved.id,
            15,
            RedisCommand::ZAdd {
                key_base64: STANDARD.encode(zset.as_bytes()),
                member_base64: value_base64.clone(),
                score: 1.5,
            },
        )
        .await;
        assert_eq!(
            execute(
                &service,
                &saved.id,
                15,
                RedisCommand::ZScan {
                    key_base64: STANDARD.encode(zset.as_bytes()),
                    cursor: "0".into(),
                    count: 100,
                },
            )
            .await
            .entries[0]
                .score,
            Some(1.5)
        );

        let stream = format!("{key}:stream");
        execute(
            &service,
            &saved.id,
            15,
            RedisCommand::XAdd {
                key_base64: STANDARD.encode(stream.as_bytes()),
                id: "*".into(),
                fields: vec![RedisStreamField {
                    field_base64,
                    value_base64,
                }],
            },
        )
        .await;
        assert_eq!(
            execute(
                &service,
                &saved.id,
                15,
                RedisCommand::XRange {
                    key_base64: STANDARD.encode(stream.as_bytes()),
                    start: "-".into(),
                    end: "+".into(),
                    count: 100,
                },
            )
            .await
            .entries
            .len(),
            1
        );
        execute(
            &service,
            &saved.id,
            15,
            RedisCommand::Expire {
                key_base64: key_base64.clone(),
                milliseconds: 60_000,
            },
        )
        .await;
        assert!(
            execute(
                &service,
                &saved.id,
                15,
                RedisCommand::Pttl {
                    key_base64: key_base64.clone(),
                },
            )
            .await
            .ttl_millis
            .is_some_and(|ttl| ttl > 0)
        );
        assert_eq!(
            execute(
                &service,
                &saved.id,
                15,
                RedisCommand::Persist {
                    key_base64: key_base64.clone(),
                },
            )
            .await
            .integer,
            Some(1)
        );
        let key_page = service
            .list_redis_keys(
                "main",
                RedisKeyPageRequest {
                    connection_id: saved.id.clone(),
                    database: 15,
                    pattern: "tools:p11:*".into(),
                    cursor: None,
                    page_size: 50,
                },
            )
            .await
            .expect("bounded SCAN key page");
        assert!(
            key_page
                .keys
                .iter()
                .any(|item| item.key_base64 == key_base64)
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test listener");
        let cancel_port = listener.local_addr().expect("listener address").port();
        let stalled_server = tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await {
                tokio::time::sleep(Duration::from_secs(10)).await;
                drop(stream);
            }
        });
        let operation_id = uuid::Uuid::new_v4().to_string();
        let mut cancel_config = domain::config();
        cancel_config.name = "P11 cancelled Redis test".into();
        cancel_config.engine = DatabaseEngine::Redis;
        cancel_config.redis_database = Some(0);
        cancel_config.host = "127.0.0.1".into();
        cancel_config.port = cancel_port;
        cancel_config.username.clear();
        cancel_config.connect_timeout_seconds = 30;
        let test_service = service.clone();
        let test_operation_id = operation_id.clone();
        let test_task = tokio::spawn(async move {
            test_service
                .test(
                    "main",
                    TestDatabaseConnectionRequest {
                        ssh_credentials: None,
                        operation_id: test_operation_id,
                        saved_connection_id: None,
                        config: cancel_config,
                        password: DatabasePasswordChange::Clear,
                    },
                )
                .await
        });
        let test_key = format!("test:main:{operation_id}");
        tokio::time::timeout(Duration::from_secs(2), async {
            while !service.0.redis.tests.read().contains_key(&test_key) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("test operation is registered before connecting");
        service
            .cancel_test("main", &operation_id)
            .await
            .expect("cancel Redis connection test");
        assert_eq!(
            test_task
                .await
                .expect("test worker completes")
                .expect_err("cancelled Redis test")
                .code,
            "database.cancelled"
        );
        stalled_server.abort();
        let _ = stalled_server.await;

        service
            .close("main", &saved.id)
            .await
            .expect("close Redis connection");
        assert_eq!(
            service.0.logical_slots.available_permits(),
            MAX_ACTIVE_CONNECTIONS
        );
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }
}
