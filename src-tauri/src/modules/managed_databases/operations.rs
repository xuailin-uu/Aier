use super::{
    domain::*,
    service::{ManagedDatabaseService, busy, driver_error},
};
use crate::error::{AppErrorDto, AppResult};
use futures::TryStreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{MySqlPool, Row};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
struct SchemaSnapshot {
    exists: bool,
    character_set: Option<String>,
    collation: Option<String>,
    tables: u32,
    views: u32,
    routines: u32,
    events: u32,
    triggers: u32,
    object_fingerprint: String,
    #[serde(skip)]
    data_bytes: u64,
    #[serde(skip)]
    index_bytes: u64,
    #[serde(skip)]
    active_query_tabs: u32,
}

impl SchemaSnapshot {
    fn missing() -> Self {
        Self {
            exists: false,
            character_set: None,
            collation: None,
            tables: 0,
            views: 0,
            routines: 0,
            events: 0,
            triggers: 0,
            object_fingerprint: format!("{:x}", Sha256::digest(b"")),
            data_bytes: 0,
            index_bytes: 0,
            active_query_tabs: 0,
        }
    }

    fn impact(&self) -> DatabaseOperationImpact {
        DatabaseOperationImpact {
            tables: self.tables,
            views: self.views,
            routines: self.routines,
            events: self.events,
            triggers: self.triggers,
            data_bytes: self.data_bytes.to_string(),
            index_bytes: self.index_bytes.to_string(),
            active_query_tabs: self.active_query_tabs,
        }
    }
}

fn protected_schema(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "information_schema" | "mysql" | "performance_schema" | "sys"
    )
}

fn validate_catalog_identifier(field: &str, value: &str) -> AppResult<()> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(invalid(field, "字符集或排序规则名称无效"));
    }
    Ok(())
}

fn operation_target(operation: &DatabaseOperation) -> &str {
    match operation {
        DatabaseOperation::Create { database, .. }
        | DatabaseOperation::Alter { database, .. }
        | DatabaseOperation::Drop { database } => database,
    }
}

fn preview_sql(operation: &DatabaseOperation) -> AppResult<String> {
    match operation {
        DatabaseOperation::Create {
            database,
            character_set,
            collation,
        } => Ok(format!(
            "CREATE DATABASE {} DEFAULT CHARACTER SET {} COLLATE {}",
            quote_mysql_identifier(database)?,
            quote_mysql_identifier(character_set)?,
            quote_mysql_identifier(collation)?
        )),
        DatabaseOperation::Alter {
            database,
            character_set,
            collation,
        } => Ok(format!(
            "ALTER DATABASE {} DEFAULT CHARACTER SET {} COLLATE {}",
            quote_mysql_identifier(database)?,
            quote_mysql_identifier(character_set)?,
            quote_mysql_identifier(collation)?
        )),
        DatabaseOperation::Drop { database } => Ok(format!(
            "DROP DATABASE {}",
            quote_mysql_identifier(database)?
        )),
    }
}

fn confirmation_token(
    operation: &DatabaseOperation,
    snapshot: &SchemaSnapshot,
) -> AppResult<String> {
    #[derive(Serialize)]
    struct Payload<'a> {
        operation: &'a DatabaseOperation,
        snapshot: &'a SchemaSnapshot,
    }

    let bytes = serde_json::to_vec(&Payload {
        operation,
        snapshot,
    })
    .map_err(|_| AppErrorDto::new("database.invalid_input", "操作预览无法编码"))?;
    let digest = Sha256::digest(bytes);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

async fn database_snapshot(
    pool: &MySqlPool,
    service: &ManagedDatabaseService,
    connection_id: &str,
    database: &str,
) -> AppResult<SchemaSnapshot> {
    let schema = sqlx::query(
        "SELECT DEFAULT_CHARACTER_SET_NAME AS character_set, DEFAULT_COLLATION_NAME AS collation FROM information_schema.SCHEMATA WHERE BINARY SCHEMA_NAME = BINARY ? LIMIT 1",
    )
    .bind(database)
    .fetch_optional(pool)
    .await
    .map_err(driver_error)?;
    let Some(schema) = schema else {
        return Ok(SchemaSnapshot::missing());
    };
    let character_set: String = schema.try_get("character_set").map_err(driver_error)?;
    let collation: String = schema.try_get("collation").map_err(driver_error)?;
    let rows = sqlx::query(
        "SELECT CAST(COALESCE(SUM(TABLE_TYPE = 'BASE TABLE'), 0) AS UNSIGNED) AS tables, CAST(COALESCE(SUM(TABLE_TYPE = 'VIEW'), 0) AS UNSIGNED) AS views, CAST(COALESCE(SUM(DATA_LENGTH), 0) AS UNSIGNED) AS data_bytes, CAST(COALESCE(SUM(INDEX_LENGTH), 0) AS UNSIGNED) AS index_bytes, CAST((SELECT COUNT(*) FROM information_schema.ROUTINES WHERE BINARY ROUTINE_SCHEMA = BINARY ?) AS UNSIGNED) AS routines, CAST((SELECT COUNT(*) FROM information_schema.EVENTS WHERE BINARY EVENT_SCHEMA = BINARY ?) AS UNSIGNED) AS events, CAST((SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE BINARY TRIGGER_SCHEMA = BINARY ?) AS UNSIGNED) AS triggers FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA = BINARY ?",
    )
    .bind(database)
    .bind(database)
    .bind(database)
    .bind(database)
    .fetch_one(pool)
    .await
    .map_err(driver_error)?;
    let mut objects = sqlx::query(
        "SELECT object_type, object_name FROM (SELECT TABLE_TYPE AS object_type, TABLE_NAME AS object_name FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA = BINARY ? UNION ALL SELECT 'ROUTINE', ROUTINE_NAME FROM information_schema.ROUTINES WHERE BINARY ROUTINE_SCHEMA = BINARY ? UNION ALL SELECT 'EVENT', EVENT_NAME FROM information_schema.EVENTS WHERE BINARY EVENT_SCHEMA = BINARY ? UNION ALL SELECT 'TRIGGER', TRIGGER_NAME FROM information_schema.TRIGGERS WHERE BINARY TRIGGER_SCHEMA = BINARY ?) AS schema_objects ORDER BY BINARY object_type, BINARY object_name LIMIT 10001",
    )
    .bind(database)
    .bind(database)
    .bind(database)
    .bind(database)
    .fetch(pool);
    let mut object_fingerprint = Sha256::new();
    let mut object_count = 0_u32;
    while let Some(object) = objects.try_next().await.map_err(driver_error)? {
        if object_count == 10_000 {
            return Err(AppErrorDto::new(
                "database.limit_exceeded",
                "数据库对象超过 10000 个的预览预算，无法安全生成影响确认",
            ));
        }
        let kind: String = object.try_get("object_type").map_err(driver_error)?;
        let name: String = object.try_get("object_name").map_err(driver_error)?;
        object_fingerprint.update((kind.len() as u64).to_be_bytes());
        object_fingerprint.update(kind.as_bytes());
        object_fingerprint.update((name.len() as u64).to_be_bytes());
        object_fingerprint.update(name.as_bytes());
        object_count += 1;
    }
    let active_query_tabs = service.active_database_sessions(connection_id, database);
    Ok(SchemaSnapshot {
        exists: true,
        character_set: Some(character_set),
        collation: Some(collation),
        tables: rows
            .try_get::<u64, _>("tables")
            .map_err(driver_error)?
            .min(u64::from(u32::MAX)) as u32,
        views: rows
            .try_get::<u64, _>("views")
            .map_err(driver_error)?
            .min(u64::from(u32::MAX)) as u32,
        routines: rows
            .try_get::<u64, _>("routines")
            .map_err(driver_error)?
            .min(u64::from(u32::MAX)) as u32,
        events: rows
            .try_get::<u64, _>("events")
            .map_err(driver_error)?
            .min(u64::from(u32::MAX)) as u32,
        triggers: rows
            .try_get::<u64, _>("triggers")
            .map_err(driver_error)?
            .min(u64::from(u32::MAX)) as u32,
        object_fingerprint: format!("{:x}", object_fingerprint.finalize()),
        data_bytes: rows.try_get("data_bytes").map_err(driver_error)?,
        index_bytes: rows.try_get("index_bytes").map_err(driver_error)?,
        active_query_tabs,
    })
}

async fn require_collation(
    pool: &MySqlPool,
    character_set: &str,
    collation: &str,
) -> AppResult<()> {
    validate_catalog_identifier("characterSet", character_set)?;
    validate_catalog_identifier("collation", collation)?;
    let actual: Option<String> = sqlx::query_scalar(
        "SELECT CHARACTER_SET_NAME FROM information_schema.COLLATIONS WHERE BINARY COLLATION_NAME = BINARY ? LIMIT 1",
    )
    .bind(collation)
    .fetch_optional(pool)
    .await
    .map_err(driver_error)?;
    if actual.as_deref() != Some(character_set) {
        return Err(invalid("collation", "排序规则不存在，或不属于所选字符集"));
    }
    Ok(())
}

fn validate_operation(operation: &DatabaseOperation) -> AppResult<()> {
    validate_database_name(operation_target(operation))?;
    if protected_schema(operation_target(operation)) {
        return Err(AppErrorDto::new(
            "database.unsupported_operation",
            "系统数据库不支持通过此操作修改或删除",
        ));
    }
    match operation {
        DatabaseOperation::Create {
            character_set,
            collation,
            ..
        }
        | DatabaseOperation::Alter {
            character_set,
            collation,
            ..
        } => {
            validate_catalog_identifier("characterSet", character_set)?;
            validate_catalog_identifier("collation", collation)?;
            Ok(())
        }
        DatabaseOperation::Drop { .. } => Ok(()),
    }
}

impl ManagedDatabaseService {
    pub async fn load_operation_options(
        &self,
        owner: &str,
        request: LoadDatabaseOperationOptionsRequest,
    ) -> AppResult<DatabaseOperationOptions> {
        self.accepting()?;
        if let Some(database) = &request.database {
            validate_database_name(database)?;
        }
        if let Some(character_set) = &request.character_set {
            validate_catalog_identifier("characterSet", character_set)?;
        }
        let connection = self.connected(owner, &request.connection_id)?;
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        let config = self.0.repository.get(&request.connection_id).await?.config;
        if config.engine != DatabaseEngine::MySql {
            return Err(AppErrorDto::new(
                "database.unsupported_engine",
                "当前数据库操作尚未适配此引擎",
            ));
        }
        let current = if let Some(database) = &request.database {
            let snapshot =
                database_snapshot(&connection.pool, self, &request.connection_id, database).await?;
            if !snapshot.exists {
                return Err(AppErrorDto::new("database.not_found", "数据库不存在"));
            }
            Some(snapshot)
        } else {
            None
        };
        let character_set = request
            .character_set
            .as_deref()
            .or(current
                .as_ref()
                .and_then(|snapshot| snapshot.character_set.as_deref()))
            .unwrap_or("utf8mb4");
        let mut character_sets = sqlx::query_scalar::<_, String>(
            "SELECT CHARACTER_SET_NAME FROM information_schema.CHARACTER_SETS ORDER BY BINARY CHARACTER_SET_NAME LIMIT 65",
        )
        .fetch(&connection.pool);
        let mut sets = Vec::new();
        while let Some(value) = character_sets.try_next().await.map_err(driver_error)? {
            if sets.len() == 64 {
                return Err(AppErrorDto::new(
                    "database.limit_exceeded",
                    "服务器字符集目录超过支持上限",
                ));
            }
            sets.push(value);
        }
        drop(character_sets);
        if !sets.iter().any(|value| value == character_set) {
            return Err(invalid("characterSet", "服务器不支持所选字符集"));
        }
        let mut rows = sqlx::query_scalar::<_, String>(
            "SELECT COLLATION_NAME FROM information_schema.COLLATIONS WHERE BINARY CHARACTER_SET_NAME = BINARY ? ORDER BY IS_DEFAULT DESC, BINARY COLLATION_NAME LIMIT 129",
        )
        .bind(character_set)
        .fetch(&connection.pool);
        let mut collations = Vec::new();
        while let Some(value) = rows.try_next().await.map_err(driver_error)? {
            if collations.len() == 128 {
                return Err(AppErrorDto::new(
                    "database.limit_exceeded",
                    "服务器排序规则目录超过支持上限",
                ));
            }
            collations.push(value);
        }
        Ok(DatabaseOperationOptions {
            character_sets: sets,
            collations,
            current_character_set: current
                .as_ref()
                .and_then(|snapshot| snapshot.character_set.clone()),
            current_collation: current
                .as_ref()
                .and_then(|snapshot| snapshot.collation.clone()),
            impact: current.as_ref().map(SchemaSnapshot::impact),
        })
    }

    pub async fn preview_operation(
        &self,
        owner: &str,
        request: DatabaseOperationRequest,
    ) -> AppResult<DatabaseOperationPreview> {
        self.accepting()?;
        validate_operation(&request.operation)?;
        let connection = self.connected(owner, &request.connection_id)?;
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        let config = self.0.repository.get(&request.connection_id).await?.config;
        if config.engine != DatabaseEngine::MySql {
            return Err(AppErrorDto::new(
                "database.unsupported_engine",
                "当前数据库操作尚未适配此引擎",
            ));
        }
        if let DatabaseOperation::Create {
            character_set,
            collation,
            ..
        }
        | DatabaseOperation::Alter {
            character_set,
            collation,
            ..
        } = &request.operation
        {
            require_collation(&connection.pool, character_set, collation).await?;
        }
        let database = operation_target(&request.operation).to_owned();
        let snapshot =
            database_snapshot(&connection.pool, self, &request.connection_id, &database).await?;
        match &request.operation {
            DatabaseOperation::Create { .. } if snapshot.exists => {
                return Err(AppErrorDto::new("database.conflict", "同名数据库已存在"));
            }
            DatabaseOperation::Create { .. } => {}
            DatabaseOperation::Alter { .. } | DatabaseOperation::Drop { .. }
                if !snapshot.exists =>
            {
                return Err(AppErrorDto::new("database.not_found", "数据库不存在"));
            }

            DatabaseOperation::Alter { .. } => {}
            DatabaseOperation::Drop { .. } => {}
        }
        Ok(DatabaseOperationPreview {
            confirmation_token: confirmation_token(&request.operation, &snapshot)?,
            sql: preview_sql(&request.operation)?,
            target: database,
            impact: snapshot.impact(),
            current_character_set: snapshot.character_set,
            current_collation: snapshot.collation,
        })
    }

    pub async fn execute_operation(
        &self,
        owner: &str,
        request: ExecuteDatabaseOperationRequest,
    ) -> AppResult<DatabaseOperationResult> {
        self.accepting()?;
        validate_operation(&request.operation)?;
        if request.confirmation_token.len() != 64
            || !request
                .confirmation_token
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(invalid("confirmationToken", "操作预览已失效，请重新预览"));
        }
        let connection = self.connected(owner, &request.connection_id)?;
        let _operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        let config = self.0.repository.get(&request.connection_id).await?.config;
        if config.engine != DatabaseEngine::MySql {
            return Err(AppErrorDto::new(
                "database.unsupported_engine",
                "当前数据库操作尚未适配此引擎",
            ));
        }
        if let DatabaseOperation::Create {
            character_set,
            collation,
            ..
        }
        | DatabaseOperation::Alter {
            character_set,
            collation,
            ..
        } = &request.operation
        {
            require_collation(&connection.pool, character_set, collation).await?;
        }
        let database = operation_target(&request.operation).to_owned();
        let _schema_change =
            self.reserve_database_schema_change(&request.connection_id, &database)?;
        let snapshot =
            database_snapshot(&connection.pool, self, &request.connection_id, &database).await?;
        match &request.operation {
            DatabaseOperation::Create { .. } if snapshot.exists => {
                return Err(AppErrorDto::new("database.conflict", "同名数据库已存在"));
            }
            DatabaseOperation::Create { .. } => {}
            DatabaseOperation::Alter { .. } | DatabaseOperation::Drop { .. }
                if !snapshot.exists =>
            {
                return Err(AppErrorDto::new("database.not_found", "数据库不存在"));
            }

            DatabaseOperation::Alter { .. } => {}
            DatabaseOperation::Drop { .. } => {}
        }
        if confirmation_token(&request.operation, &snapshot)? != request.confirmation_token {
            return Err(AppErrorDto::new(
                "database.conflict",
                "数据库状态已变化，请重新读取并确认操作影响",
            ));
        }
        let sql = preview_sql(&request.operation)?;
        let execution = tokio::select! {
            biased;
            _ = connection.cancellation.cancelled() => Err(AppErrorDto::new("database.execution_unknown", "连接关闭时操作可能已送达服务器；请重新连接并核对数据库状态")),
            result = tokio::time::timeout(Duration::from_secs(30), sqlx::raw_sql(sqlx::AssertSqlSafe(sql.as_str())).execute(&connection.pool)) => match result {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(error)) => Err(operation_error(error)),
                Err(_) => Err(AppErrorDto::new("database.execution_unknown", "服务器未在 30 秒内确认操作；请重新连接并核对数据库状态")),
            }
        };
        if let Err(error) = execution {
            if error.code == "database.execution_unknown" {
                connection.cancellation.cancel();
                let _ =
                    tokio::time::timeout(Duration::from_secs(2), connection.finished.cancelled())
                        .await;
            }
            return Err(error);
        }
        let action = match &request.operation {
            DatabaseOperation::Create { .. } => "created",
            DatabaseOperation::Alter { .. } => "altered",
            DatabaseOperation::Drop { .. } => "dropped",
        };
        Ok(DatabaseOperationResult {
            database,
            action: action.into(),
        })
    }
}

fn operation_error(error: sqlx::Error) -> AppErrorDto {
    let number = error
        .as_database_error()
        .and_then(|error| error.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
        .map(|error| error.number());
    match number {
        Some(1007 | 1008 | 1050) => AppErrorDto::new(
            "database.conflict",
            "数据库已存在或其状态已变化，请刷新后重试",
        ),
        Some(1044 | 1142 | 1227 | 1045 | 1698) => AppErrorDto::new(
            "database.permission_denied",
            "数据库账号没有执行此操作的权限",
        ),
        Some(1049 | 1051) => AppErrorDto::new("database.not_found", "数据库不存在"),
        Some(1010 | 1205 | 1213) => {
            AppErrorDto::new("database.busy", "数据库对象正被占用；请关闭相关会话后重试")
                .retryable()
        }
        Some(_) => AppErrorDto::new(
            "database.operation_failed",
            "数据库操作失败，请检查目标与服务器约束",
        ),
        None => {
            let mapped = driver_error(error);
            if mapped.code == "database.connection_failed" {
                AppErrorDto::new(
                    "database.execution_unknown",
                    "连接中断，无法确认数据库操作是否完成；请重新连接并核对服务器状态",
                )
            } else {
                mapped
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::{
        database::Persistence, managed_database_repository::ManagedDatabaseRepository,
        protection::TestDataProtector,
    };
    use crate::tasks::TaskRegistry;
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    async fn setup(
        username: &str,
    ) -> (
        tempfile::TempDir,
        Persistence,
        ManagedDatabaseService,
        String,
    ) {
        let port: u16 = std::env::var("MYSQL_TEST_PORT")
            .expect("isolated port")
            .parse()
            .expect("port");
        let directory = tempfile::tempdir().expect("temporary persistence");
        let persistence =
            Persistence::for_test(&directory.path().join("p5.db"), Arc::new(TestDataProtector))
                .await;
        let service = ManagedDatabaseService::new(
            ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
            TaskRegistry::default(),
        );
        let mut config = super::super::domain::config();
        config.port = port;
        config.username = username.into();
        config.connect_timeout_seconds = 5;
        let view = service
            .save(
                "main",
                SaveDatabaseConnectionRequest {
                    ssh_credentials: None,
                    id: None,
                    config,
                    password: DatabasePasswordChange::Clear,
                },
            )
            .await
            .expect("save connection");
        service
            .connect("main", &view.id)
            .await
            .expect("connect isolated MySQL");
        (directory, persistence, service, view.id)
    }

    async fn cleanup(persistence: Persistence, service: &ManagedDatabaseService) {
        service.shutdown();
        service.wait_for_shutdown().await;
        persistence.close().await;
    }

    #[test]
    fn database_operation_sql_escapes_names_and_quotes_catalog_identifiers() {
        let operation = DatabaseOperation::Create {
            database: "customer`records".into(),
            character_set: "utf8mb4".into(),
            collation: "utf8mb4_0900_ai_ci".into(),
        };
        assert_eq!(
            preview_sql(&operation).expect("safe SQL"),
            "CREATE DATABASE `customer``records` DEFAULT CHARACTER SET `utf8mb4` COLLATE `utf8mb4_0900_ai_ci`"
        );
    }

    #[test]
    fn database_operation_rejects_system_schema_mutations() {
        for database in ["mysql", "information_schema", "performance_schema", "sys"] {
            assert!(
                validate_operation(&DatabaseOperation::Drop {
                    database: database.into(),
                })
                .is_err()
            );
        }
        assert!(
            validate_operation(&DatabaseOperation::Alter {
                database: "application".into(),
                character_set: "utf8mb4; DROP DATABASE mysql".into(),
                collation: "utf8mb4_0900_ai_ci".into(),
            })
            .is_err()
        );
    }

    #[test]
    fn operation_confirmation_token_changes_with_schema_snapshot() {
        let operation = DatabaseOperation::Drop {
            database: "fixture".into(),
        };
        let before = SchemaSnapshot::missing();
        let mut after = before.clone();
        after.tables = 1;
        assert_ne!(
            confirmation_token(&operation, &before).expect("token"),
            confirmation_token(&operation, &after).expect("token")
        );
    }

    #[tokio::test]
    #[ignore = "requires isolated MYSQL_TEST_PORT and toolbox_writer database DDL privileges"]
    async fn database_create_alter_drop_preview_revalidates_impact_and_active_sessions() {
        let (_directory, persistence, service, connection_id) = setup("toolbox_writer").await;
        let database = format!("toolbox_p5_{}", uuid::Uuid::new_v4().simple());
        let create = DatabaseOperation::Create {
            database: database.clone(),
            character_set: "utf8mb4".into(),
            collation: "utf8mb4_0900_ai_ci".into(),
        };
        let request = DatabaseOperationRequest {
            connection_id: connection_id.clone(),
            operation: create.clone(),
        };
        let preview = service
            .preview_operation("main", request)
            .await
            .expect("create preview");
        assert_eq!(preview.impact.tables, 0);
        assert!(preview.sql.contains("CREATE DATABASE"));
        service
            .execute_operation(
                "main",
                ExecuteDatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: create.clone(),
                    confirmation_token: preview.confirmation_token,
                },
            )
            .await
            .expect("create database");

        let duplicate = service
            .preview_operation(
                "main",
                DatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: create.clone(),
                },
            )
            .await
            .expect_err("an existing database name conflicts");
        assert_eq!(duplicate.code, "database.conflict");

        let alter = DatabaseOperation::Alter {
            database: database.clone(),
            character_set: "utf8mb4".into(),
            collation: "utf8mb4_bin".into(),
        };
        let alter_preview = service
            .preview_operation(
                "main",
                DatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: alter.clone(),
                },
            )
            .await
            .expect("alter preview");
        let connection = service
            .connected("main", &connection_id)
            .expect("connection");
        let table = format!("CREATE TABLE `{database}`.`fixture` (id INT PRIMARY KEY)");
        sqlx::query(sqlx::AssertSqlSafe(table.as_str()))
            .execute(&connection.pool)
            .await
            .expect("create fixture table");
        let stale = service
            .execute_operation(
                "main",
                ExecuteDatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: alter.clone(),
                    confirmation_token: alter_preview.confirmation_token,
                },
            )
            .await
            .expect_err("changed impact requires reconfirmation");
        assert_eq!(stale.code, "database.conflict");

        let current = service
            .load_operation_options(
                "main",
                LoadDatabaseOperationOptionsRequest {
                    connection_id: connection_id.clone(),
                    database: Some(database.clone()),
                    character_set: None,
                },
            )
            .await
            .expect("load schema options");
        assert_eq!(current.current_character_set.as_deref(), Some("utf8mb4"));
        assert!(
            current
                .collations
                .iter()
                .any(|value| value == "utf8mb4_bin")
        );
        let alter_preview = service
            .preview_operation(
                "main",
                DatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: alter.clone(),
                },
            )
            .await
            .expect("fresh alter preview");
        service
            .execute_operation(
                "main",
                ExecuteDatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: alter,
                    confirmation_token: alter_preview.confirmation_token,
                },
            )
            .await
            .expect("alter database");
        let altered = service
            .load_operation_options(
                "main",
                LoadDatabaseOperationOptionsRequest {
                    connection_id: connection_id.clone(),
                    database: Some(database.clone()),
                    character_set: None,
                },
            )
            .await
            .expect("read altered schema");
        assert_eq!(altered.current_collation.as_deref(), Some("utf8mb4_bin"));

        let table = format!("CREATE VIEW `{database}`.`fixture_view` AS SELECT 1 AS id");
        sqlx::query(sqlx::AssertSqlSafe(table.as_str()))
            .execute(&connection.pool)
            .await
            .expect("create fixture view");
        let trigger = format!(
            "CREATE TRIGGER `{database}`.`fixture_trigger` BEFORE INSERT ON `{database}`.`fixture` FOR EACH ROW SET NEW.id = NEW.id"
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(trigger.as_str()))
            .execute(&connection.pool)
            .await
            .expect("create fixture trigger");
        let routine = format!("CREATE PROCEDURE `{database}`.`fixture_procedure`() SELECT 1");
        sqlx::raw_sql(sqlx::AssertSqlSafe(routine.as_str()))
            .execute(&connection.pool)
            .await
            .expect("create fixture routine");
        let event = format!(
            "CREATE EVENT `{database}`.`fixture_event` ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 DAY DO SELECT 1"
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(event.as_str()))
            .execute(&connection.pool)
            .await
            .expect("create fixture event");
        let reservation = service
            .reserve_database_schema_change(&connection_id, &database)
            .expect("reserve schema operation");
        let blocked = service
            .open_session(
                "main",
                OpenDatabaseSessionRequest {
                    connection_id: connection_id.clone(),
                    tab_id: uuid::Uuid::new_v4().to_string(),
                    database: Some(database.clone()),
                },
            )
            .await
            .expect_err("new sessions cannot race schema operations");
        assert_eq!(blocked.code, "database.busy");
        drop(reservation);
        let session = service
            .open_session(
                "main",
                OpenDatabaseSessionRequest {
                    connection_id: connection_id.clone(),
                    tab_id: uuid::Uuid::new_v4().to_string(),
                    database: Some(database.clone()),
                },
            )
            .await
            .expect("open database session");
        let in_use = service
            .preview_operation(
                "main",
                DatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: DatabaseOperation::Drop {
                        database: database.clone(),
                    },
                },
            )
            .await
            .expect("idle query tab does not block database operation preview");
        assert_eq!(in_use.impact.active_query_tabs, 1);
        service
            .close_session("main", &session.id)
            .await
            .expect("close session");
        let drop_operation = DatabaseOperation::Drop {
            database: database.clone(),
        };
        let drop_preview = service
            .preview_operation(
                "main",
                DatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: drop_operation.clone(),
                },
            )
            .await
            .expect("drop preview");
        assert_eq!(drop_preview.impact.tables, 1);
        assert_eq!(drop_preview.impact.views, 1);
        assert_eq!(drop_preview.impact.routines, 1);
        assert_eq!(drop_preview.impact.events, 1);
        assert_eq!(drop_preview.impact.triggers, 1);
        service
            .execute_operation(
                "main",
                ExecuteDatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: drop_operation,
                    confirmation_token: drop_preview.confirmation_token,
                },
            )
            .await
            .expect("drop database");

        cleanup(persistence, &service).await;
    }

    #[tokio::test]
    #[ignore = "requires isolated MYSQL_TEST_PORT with toolbox_reader lacking database DDL privileges"]
    async fn database_ddl_permission_denial_is_stable_and_does_not_create_schema() {
        let (_directory, persistence, service, connection_id) = setup("toolbox_reader").await;
        let database = format!("toolbox_p5_denied_{}", uuid::Uuid::new_v4().simple());
        let operation = DatabaseOperation::Create {
            database: database.clone(),
            character_set: "utf8mb4".into(),
            collation: "utf8mb4_0900_ai_ci".into(),
        };
        let preview = service
            .preview_operation(
                "main",
                DatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation: operation.clone(),
                },
            )
            .await
            .expect("read-only preview");
        let error = service
            .execute_operation(
                "main",
                ExecuteDatabaseOperationRequest {
                    connection_id: connection_id.clone(),
                    operation,
                    confirmation_token: preview.confirmation_token,
                },
            )
            .await
            .expect_err("read-only account cannot create schema");
        assert_eq!(error.code, "database.permission_denied");
        cleanup(persistence, &service).await;
    }
}
