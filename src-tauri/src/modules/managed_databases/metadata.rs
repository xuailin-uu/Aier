use super::{
    domain::*,
    service::{ManagedDatabaseService, busy, cancelled, driver_error},
};
use crate::error::{AppErrorDto, AppResult};
use futures::TryStreamExt;
use sqlx::{Connection as _, Executor, Row, postgres::PgConnection};
use std::time::Duration;

impl ManagedDatabaseService {
    pub async fn load_objects(
        &self,
        owner: &str,
        request: LoadDatabaseObjectsRequest,
    ) -> AppResult<DatabaseObjectPage> {
        self.accepting()?;
        validate_database_name(&request.database)?;
        if let Some(schema) = &request.schema {
            validate_database_name(schema)?;
        }
        if request.offset > 100_000 {
            return Err(invalid("offset", "对象分页范围超过上限"));
        }
        if let Some(table) = &request.table {
            validate_database_name(table)?;
        }
        if self
            .0
            .mongo
            .connections
            .read()
            .contains_key(&request.connection_id)
        {
            return self.load_mongo_objects(owner, request).await;
        }
        if matches!(
            request.kind,
            DatabaseObjectKind::Columns
                | DatabaseObjectKind::Indexes
                | DatabaseObjectKind::ForeignKeys
        ) && request.table.is_none()
            && !(request.kind == DatabaseObjectKind::Indexes
                && self
                    .0
                    .sqlite
                    .connections
                    .read()
                    .contains_key(&request.connection_id))
        {
            return Err(invalid("table", "请选择表"));
        }
        let is_postgres = {
            self.0
                .postgres
                .connections
                .read()
                .contains_key(&request.connection_id)
        };
        if is_postgres {
            if matches!(
                request.kind,
                DatabaseObjectKind::Tables
                    | DatabaseObjectKind::Views
                    | DatabaseObjectKind::Functions
            ) && request.schema.is_none()
            {
                return Err(invalid("schema", "请选择 PostgreSQL Schema"));
            }
            if matches!(
                request.kind,
                DatabaseObjectKind::Columns
                    | DatabaseObjectKind::Indexes
                    | DatabaseObjectKind::ForeignKeys
            ) && request.schema.is_none()
            {
                return Err(invalid("schema", "请选择 PostgreSQL Schema"));
            }
            if request.kind == DatabaseObjectKind::Schemas
                && (request.schema.is_some() || request.table.is_some())
            {
                return Err(invalid("schema", "读取 Schema 列表时不能指定 Schema 或表"));
            }
            return self.load_postgres_objects(owner, request).await;
        }
        if self
            .0
            .sqlite
            .connections
            .read()
            .contains_key(&request.connection_id)
        {
            return self.load_sqlite_objects(owner, request).await;
        }
        if request.schema.is_some() || request.kind == DatabaseObjectKind::Schemas {
            return Err(AppErrorDto::new(
                "database.unsupported_operation",
                "MySQL 对象请求不能包含 PostgreSQL Schema",
            ));
        }
        let connection = self.connected(owner, &request.connection_id)?;
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        if request.kind == DatabaseObjectKind::Functions && request.table.is_some() {
            let name = request
                .table
                .as_deref()
                .ok_or_else(|| invalid("table", "请选择函数"))?;
            let sql = format!(
                "SHOW CREATE FUNCTION {}.{}",
                quote_mysql_identifier(&request.database)?,
                quote_mysql_identifier(name)?
            );
            let read = async {
                let row = sqlx::query(sqlx::AssertSqlSafe(sql.as_str()))
                    .fetch_one(&connection.pool)
                    .await
                    .map_err(driver_error)?;
                let definition: Option<String> =
                    row.try_get("Create Function").map_err(driver_error)?;
                let definition = definition.ok_or_else(|| {
                    AppErrorDto::new("database.permission_denied", "没有读取函数定义的权限")
                })?;
                if definition.len() > 1024 * 1024 {
                    return Err(AppErrorDto::new(
                        "database.result_too_large",
                        "函数定义超过 1 MiB 上限",
                    ));
                }
                Ok(DatabaseObjectPage {
                    total: Some(1),
                    has_more: false,
                    objects: vec![DatabaseObject {
                        name: name.into(),
                        details: vec![definition],
                    }],
                })
            };
            let result = tokio::select! {
                biased;
                _ = connection.cancellation.cancelled() => Err(cancelled()),
                result = tokio::time::timeout(Duration::from_secs(10), read) => result.unwrap_or_else(|_| Err(AppErrorDto::new("database.timeout", "读取函数定义超时"))),
            };
            if result.is_err() {
                connection.cancellation.cancel();
            }
            return result;
        }
        let sql = match request.kind {
            DatabaseObjectKind::Schemas | DatabaseObjectKind::Collections => {
                return Err(AppErrorDto::new(
                    "database.unsupported_operation",
                    "当前连接引擎不支持 Schema 列表",
                ));
            }
            DatabaseObjectKind::Tables => {
                "SELECT CAST(COUNT(*) OVER() AS SIGNED) object_count, TABLE_NAME name, CAST(JSON_ARRAY(TABLE_TYPE, ENGINE, LEFT(TABLE_COMMENT,4096)) AS CHAR) details FROM information_schema.TABLES WHERE TABLE_TYPE='BASE TABLE' AND BINARY TABLE_SCHEMA=BINARY ? AND (?='' OR BINARY TABLE_NAME=BINARY ?) ORDER BY BINARY TABLE_NAME LIMIT 201 OFFSET ?"
            }
            DatabaseObjectKind::Views => {
                "SELECT TABLE_NAME name, CAST(JSON_ARRAY('VIEW') AS CHAR) details FROM information_schema.VIEWS WHERE BINARY TABLE_SCHEMA=BINARY ? AND (?='' OR BINARY TABLE_NAME=BINARY ?) ORDER BY BINARY TABLE_NAME LIMIT 201 OFFSET ?"
            }
            DatabaseObjectKind::Functions => {
                "SELECT ROUTINE_NAME name, CAST(JSON_ARRAY(DATA_TYPE) AS CHAR) details FROM information_schema.ROUTINES WHERE ROUTINE_TYPE='FUNCTION' AND BINARY ROUTINE_SCHEMA=BINARY ? AND (?='' OR BINARY ROUTINE_NAME=BINARY ?) ORDER BY BINARY ROUTINE_NAME LIMIT 201 OFFSET ?"
            }
            DatabaseObjectKind::Columns => {
                "SELECT COLUMN_NAME name, CAST(JSON_ARRAY(LEFT(COLUMN_TYPE,4096),IF(IS_NULLABLE='YES','可空','非空'),COALESCE(LEFT(COLUMN_DEFAULT,4096),'NULL'),COLUMN_KEY,EXTRA) AS CHAR) details FROM information_schema.COLUMNS WHERE BINARY TABLE_SCHEMA=BINARY ? AND (?='' OR BINARY TABLE_NAME=BINARY ?) ORDER BY ORDINAL_POSITION LIMIT 201 OFFSET ?"
            }
            DatabaseObjectKind::Indexes => {
                "SELECT INDEX_NAME name, CAST(JSON_ARRAY(COALESCE(COLUMN_NAME,'表达式'),CAST(SEQ_IN_INDEX AS CHAR),IF(NON_UNIQUE=0,'唯一','非唯一'),INDEX_TYPE) AS CHAR) details FROM information_schema.STATISTICS WHERE BINARY TABLE_SCHEMA=BINARY ? AND (?='' OR BINARY TABLE_NAME=BINARY ?) ORDER BY INDEX_NAME, SEQ_IN_INDEX LIMIT 201 OFFSET ?"
            }
            DatabaseObjectKind::ForeignKeys => {
                "SELECT CONSTRAINT_NAME name, CAST(JSON_ARRAY(COLUMN_NAME,CAST(ORDINAL_POSITION AS CHAR),REFERENCED_TABLE_SCHEMA,REFERENCED_TABLE_NAME,REFERENCED_COLUMN_NAME) AS CHAR) details FROM information_schema.KEY_COLUMN_USAGE WHERE BINARY TABLE_SCHEMA=BINARY ? AND (?='' OR BINARY TABLE_NAME=BINARY ?) AND REFERENCED_TABLE_NAME IS NOT NULL ORDER BY CONSTRAINT_NAME, ORDINAL_POSITION LIMIT 201 OFFSET ?"
            }
        };
        // SQL is a closed backend constant; every WebView value is bound.
        let read = async {
            let table = request.table.as_deref().unwrap_or("");
            let mut rows = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(&request.database)
                .bind(table)
                .bind(table)
                .bind(request.offset)
                .fetch(&connection.pool);
            let mut objects = Vec::new();
            let mut bytes = 0usize;
            let mut has_more = false;
            let mut total = (request.kind == DatabaseObjectKind::Tables).then_some(0);
            while let Some(row) = rows.try_next().await.map_err(driver_error)? {
                if objects.len() == 200 {
                    has_more = true;
                    break;
                }
                if request.kind == DatabaseObjectKind::Tables {
                    total = Some(
                        row.try_get::<i64, _>("object_count")
                            .map_err(driver_error)?
                            .max(0)
                            .min(u32::MAX as i64) as u32,
                    );
                }
                let name: String = row.try_get("name").map_err(driver_error)?;
                let details: String = row.try_get("details").map_err(driver_error)?;
                bytes += name.len() + details.len();
                if bytes > 2 * 1024 * 1024 {
                    return Err(AppErrorDto::new(
                        "database.result_too_large",
                        "对象元数据超过 2 MiB 上限",
                    ));
                }
                let values: Vec<Option<String>> = serde_json::from_str(&details).map_err(|_| {
                    AppErrorDto::new("database.connection_failed", "对象元数据无法解析")
                })?;
                objects.push(DatabaseObject {
                    name,
                    details: values
                        .into_iter()
                        .map(|value| value.unwrap_or_default())
                        .collect(),
                });
            }
            Ok(DatabaseObjectPage {
                objects,
                has_more,
                total,
            })
        };
        let result = tokio::select! {
            biased;
            _ = connection.cancellation.cancelled() => Err(cancelled()),
            result = tokio::time::timeout(Duration::from_secs(10), read) => result.unwrap_or_else(|_| Err(AppErrorDto::new("database.timeout", "读取对象超时").retryable())),
        };
        // Dropping a stream can leave unread packets. Close on all failures;
        // normal pagination drains at most the remaining one bounded row.
        if result.is_err() {
            connection.cancellation.cancel();
        }
        result
    }

    async fn load_postgres_objects(
        &self,
        owner: &str,
        request: LoadDatabaseObjectsRequest,
    ) -> AppResult<DatabaseObjectPage> {
        let connection = self.connected_postgres(owner, &request.connection_id)?;
        if connection.cancellation.is_cancelled() {
            return Err(cancelled());
        }
        let read = self.0.read_slots.try_acquire().map_err(|_| busy())?;
        let config = self.0.repository.get(&request.connection_id).await?.config;
        drop(read);
        let default_database = config.postgres_database.as_deref().unwrap_or("postgres");
        if request.database == default_database {
            let read = async {
                tokio::time::timeout(
                    Duration::from_secs(10),
                    postgres_page(&connection.pool, &request),
                )
                .await
                .unwrap_or_else(|_| {
                    Err(
                        AppErrorDto::new("database.timeout", "读取 PostgreSQL 对象超时")
                            .retryable(),
                    )
                })
            };
            return tokio::select! {
                biased;
                _ = connection.cancellation.cancelled() => Err(cancelled()),
                result = read => result,
            };
        }

        let physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| AppErrorDto::new("database.limit_exceeded", "数据库物理连接已达到上限"))?;
        let operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let options = connection
            .pool
            .connect_options()
            .as_ref()
            .clone()
            .database(&request.database);
        let mut postgres = tokio::time::timeout(
            Duration::from_secs(u64::from(config.connect_timeout_seconds)),
            PgConnection::connect_with(&options),
        )
        .await
        .map_err(|_| {
            AppErrorDto::new("database.timeout", "连接 PostgreSQL 数据库超时").retryable()
        })?
        .map_err(super::postgres::db_error)?;
        let result = tokio::select! {
            biased;
            _ = connection.cancellation.cancelled() => Err(cancelled()),
            result = tokio::time::timeout(Duration::from_secs(10), postgres_page(&mut postgres, &request)) => result.unwrap_or_else(|_| Err(AppErrorDto::new("database.timeout", "读取 PostgreSQL 对象超时").retryable())),
        };
        let close = tokio::time::timeout(Duration::from_secs(1), postgres.close()).await;
        drop(operation);
        drop(physical);
        match (result, close) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(_)) => Err(AppErrorDto::new(
                "database.timeout",
                "PostgreSQL 元数据连接仍在关闭",
            )),
            (Ok(_page), Ok(Err(error))) => Err(super::postgres::db_error(error)),
            (Ok(page), Ok(Ok(()))) => Ok(page),
        }
    }
}

async fn postgres_page<'e, E>(
    executor: E,
    request: &LoadDatabaseObjectsRequest,
) -> AppResult<DatabaseObjectPage>
where
    E: Executor<'e, Database = sqlx::Postgres>,
{
    let sql = match request.kind {
        DatabaseObjectKind::Schemas => {
            "SELECT schema_name AS name, json_build_array(schema_owner)::text AS details FROM information_schema.schemata WHERE catalog_name=$1 AND $2::text IS NULL AND $3::text IS NULL AND schema_name <> 'information_schema' AND schema_name NOT LIKE 'pg_%' ORDER BY schema_name LIMIT 201 OFFSET $4"
        }
        DatabaseObjectKind::Tables => {
            "SELECT COUNT(*) OVER() AS object_count, table_name AS name, json_build_array(table_type)::text AS details FROM information_schema.tables WHERE table_type='BASE TABLE' AND table_catalog=$1 AND table_schema=$2 AND ($3::text IS NULL OR table_name=$3) ORDER BY table_name LIMIT 201 OFFSET $4"
        }
        DatabaseObjectKind::Views => {
            "SELECT table_name AS name, json_build_array('VIEW')::text AS details FROM information_schema.views WHERE table_catalog=$1 AND table_schema=$2 AND ($3::text IS NULL OR table_name=$3) ORDER BY table_name LIMIT 201 OFFSET $4"
        }
        DatabaseObjectKind::Functions => {
            "SELECT p.proname || '(' || pg_catalog.pg_get_function_identity_arguments(p.oid) || ')' AS name, json_build_array(pg_catalog.pg_get_functiondef(p.oid), quote_ident(n.nspname) || '.' || quote_ident(p.proname) || '(' || pg_catalog.pg_get_function_identity_arguments(p.oid) || ')')::text AS details FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid=p.pronamespace WHERE current_database()=$1 AND n.nspname=$2 AND p.prokind='f' AND ($3::text IS NULL OR p.proname || '(' || pg_catalog.pg_get_function_identity_arguments(p.oid) || ')'=$3) ORDER BY p.proname,p.oid LIMIT 201 OFFSET $4"
        }
        DatabaseObjectKind::Collections => return Err(invalid("kind", "PostgreSQL 不支持集合")),
        DatabaseObjectKind::Columns => {
            "SELECT column_name AS name, json_build_array(data_type, udt_name, is_nullable, COALESCE(column_default,''))::text AS details FROM information_schema.columns WHERE table_catalog=$1 AND table_schema=$2 AND table_name=$3 ORDER BY ordinal_position LIMIT 201 OFFSET $4"
        }
        DatabaseObjectKind::Indexes => {
            "SELECT indexname AS name, json_build_array(indexdef)::text AS details FROM pg_catalog.pg_indexes WHERE current_database()=$1 AND schemaname=$2 AND tablename=$3 ORDER BY indexname LIMIT 201 OFFSET $4"
        }
        DatabaseObjectKind::ForeignKeys => {
            "SELECT c.conname AS name, json_build_array(pg_catalog.pg_get_constraintdef(c.oid, true))::text AS details FROM pg_catalog.pg_constraint c JOIN pg_catalog.pg_class t ON t.oid=c.conrelid JOIN pg_catalog.pg_namespace n ON n.oid=t.relnamespace WHERE current_database()=$1 AND n.nspname=$2 AND t.relname=$3 AND c.contype='f' ORDER BY c.conname LIMIT 201 OFFSET $4"
        }
    };
    let mut rows = sqlx::query(sql)
        .bind(&request.database)
        .bind(request.schema.as_deref())
        .bind(request.table.as_deref())
        .bind(i64::from(request.offset))
        .fetch(executor);
    let mut objects = Vec::new();
    let mut bytes = 0usize;
    let mut has_more = false;
    let mut total = (request.kind == DatabaseObjectKind::Tables).then_some(0);
    while let Some(row) = rows.try_next().await.map_err(super::postgres::db_error)? {
        if objects.len() == 200 {
            has_more = true;
            break;
        }
        if request.kind == DatabaseObjectKind::Tables {
            total = Some(
                row.try_get::<i64, _>("object_count")
                    .map_err(super::postgres::db_error)?
                    .max(0)
                    .min(u32::MAX as i64) as u32,
            );
        }
        let name: String = row.try_get("name").map_err(super::postgres::db_error)?;
        let details: String = row.try_get("details").map_err(super::postgres::db_error)?;
        bytes = bytes
            .saturating_add(name.len())
            .saturating_add(details.len());
        if bytes > 2 * 1024 * 1024 {
            return Err(AppErrorDto::new(
                "database.result_too_large",
                "PostgreSQL 对象元数据超过 2 MiB 上限",
            ));
        }
        let values: Vec<Option<String>> = serde_json::from_str(&details)
            .map_err(|_| AppErrorDto::new("database.connection_failed", "对象元数据无法解析"))?;
        objects.push(DatabaseObject {
            name,
            details: values
                .into_iter()
                .map(|value| value.unwrap_or_default())
                .collect(),
        });
    }
    Ok(DatabaseObjectPage {
        objects,
        has_more,
        total,
    })
}
