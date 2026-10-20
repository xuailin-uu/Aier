use super::{
    domain::*,
    service::{ManagedDatabaseService, busy, cancelled, driver_error},
};
use crate::error::{AppErrorDto, AppResult};
use futures::TryStreamExt;
use sqlx::Row;
use std::time::Duration;

impl ManagedDatabaseService {
    pub async fn load_objects(
        &self,
        owner: &str,
        request: LoadDatabaseObjectsRequest,
    ) -> AppResult<DatabaseObjectPage> {
        self.accepting()?;
        validate_database_name(&request.database)?;
        if request.offset > 100_000 {
            return Err(invalid("offset", "对象分页范围超过上限"));
        }
        if let Some(table) = &request.table {
            validate_database_name(table)?;
        }
        if request.kind != DatabaseObjectKind::Tables && request.table.is_none() {
            return Err(invalid("table", "请选择表"));
        }
        let connection = self.connected(owner, &request.connection_id)?;
        let _slot = connection.metadata_slot.try_acquire().map_err(|_| busy())?;
        let sql = match request.kind {
            DatabaseObjectKind::Tables => {
                "SELECT TABLE_NAME name, CAST(JSON_ARRAY(TABLE_TYPE, ENGINE, LEFT(TABLE_COMMENT,4096)) AS CHAR) details FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY ? AND (?='' OR BINARY TABLE_NAME=BINARY ?) ORDER BY BINARY TABLE_NAME LIMIT 201 OFFSET ?"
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
            while let Some(row) = rows.try_next().await.map_err(driver_error)? {
                if objects.len() == 200 {
                    has_more = true;
                    break;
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
            Ok(DatabaseObjectPage { objects, has_more })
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
}
