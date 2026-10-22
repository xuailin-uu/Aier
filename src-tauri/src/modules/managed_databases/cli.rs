//! Native clients are fixed per engine. Renderer input never selects an executable,
//! command string, credentials, or filesystem path.
use super::{domain::*, service::ManagedDatabaseService};
use crate::{
    contracts::ShellCapabilities,
    error::{AppErrorDto, AppResult},
    modules::terminal::{TerminalProgram, profiles::ResolvedShell},
};
use portable_pty::CommandBuilder;
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

fn executable_name(engine: DatabaseEngine) -> &'static str {
    match engine {
        DatabaseEngine::MySql => "mysql.exe",
        DatabaseEngine::PostgreSql => "psql.exe",
        DatabaseEngine::Sqlite => "sqlite3.exe",
        DatabaseEngine::Redis => "redis-cli.exe",
        DatabaseEngine::MongoDb => "mongosh.exe",
    }
}
fn find_client(engine: DatabaseEngine, legacy_mongo: bool) -> AppResult<PathBuf> {
    let name = if legacy_mongo {
        "mongo.exe"
    } else {
        executable_name(engine)
    };
    if let Some(paths) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&paths).take(64) {
            if !directory.is_absolute() {
                continue;
            }
            let candidate = directory.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    if legacy_mongo
        && let Some(candidate) =
            crate::infrastructure::platform::windows::database_clients::legacy_mongo_shell()
    {
        return Ok(candidate);
    }
    Err(AppErrorDto::new(
        "database.cli_unavailable",
        format!("未找到 {name}，请先安装对应的数据库命令行客户端并加入 PATH"),
    ))
}

impl ManagedDatabaseService {
    pub(crate) async fn prepare_cli(
        &self,
        owner: &str,
        id: &str,
        database: Option<&str>,
    ) -> AppResult<TerminalProgram> {
        self.accepting()?;
        validate_id(id)?;
        if let Some(database) = database {
            validate_database_name(database)?;
        }
        let config = self.0.repository.get(id).await?.config;
        config.validate()?;
        if config.engine == DatabaseEngine::Redis
            && let Some(database) = database
        {
            let index = database
                .parse::<u32>()
                .map_err(|_| invalid("database", "Redis 逻辑库范围应为 0—15"))?;
            if index >= MAX_REDIS_DATABASES
                || config
                    .redis
                    .as_ref()
                    .is_some_and(|options| options.deployment == RedisDeployment::Cluster)
                    && index != 0
            {
                return Err(invalid("database", "Redis 逻辑库无效，集群仅支持 DB 0"));
            }
        }
        let engine = config.engine;
        let legacy_mongo = if engine == DatabaseEngine::MongoDb {
            self.connect(owner, id).await?;
            self.connected_mongo(owner, id)?.is_legacy()
        } else {
            false
        };
        let slot = self
            .0
            .blocking_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| super::service::busy())?;
        let executable = tokio::task::spawn_blocking(move || {
            let _slot = slot;
            find_client(engine, legacy_mongo)
        })
        .await
        .map_err(|_| cli_error())??;
        self.connect(owner, id).await?;
        if self.0.repository.get(id).await?.config != config {
            return Err(AppErrorDto::new(
                "database.stale_connection",
                "连接配置已变化，请重新打开命令行",
            ));
        }
        let (host, port, cancellation) = match engine {
            DatabaseEngine::MySql => {
                let connection = self.connected(owner, id)?;
                let options = connection.pool.connect_options();
                (
                    options.get_host().to_owned(),
                    options.get_port(),
                    connection.cancellation.clone(),
                )
            }
            DatabaseEngine::PostgreSql => {
                let connection = self.connected_postgres(owner, id)?;
                let options = connection.pool.connect_options();
                (
                    options.get_host().to_owned(),
                    options.get_port(),
                    connection.cancellation.clone(),
                )
            }
            DatabaseEngine::Redis => self.redis_cli_endpoint(owner, id).await?,
            DatabaseEngine::MongoDb => {
                let connection = self.connected_mongo(owner, id)?;
                (
                    connection.cli_endpoint.0.clone(),
                    connection.cli_endpoint.1,
                    connection.cancellation.clone(),
                )
            }
            DatabaseEngine::Sqlite => {
                let connection = self.connected_sqlite(owner, id)?;
                (String::new(), 0, connection.cancellation.clone())
            }
        };
        let sqlite_path = if engine == DatabaseEngine::Sqlite {
            Some(self.0.repository.sqlite_file_path(id).await?)
        } else {
            None
        };
        let secret = self
            .0
            .repository
            .password(Some(id), &DatabasePasswordChange::Keep)
            .await?;
        let physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_many_owned(if engine == DatabaseEngine::MongoDb {
                super::mongo::MONGO_TARGET_PHYSICAL_CONNECTIONS
            } else {
                1
            })
            .map_err(|_| {
                AppErrorDto::new(
                    "database.limit_exceeded",
                    "数据库物理连接预算不足，无法打开命令行",
                )
            })?;
        let database = database.map(str::to_owned);
        let slot = self
            .0
            .blocking_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| super::service::busy())?;
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            if cancellation.is_cancelled() {
                return Err(AppErrorDto::new(
                    "database.stale_connection",
                    "数据库连接已关闭",
                ));
            }
            let ca_file = if let Some(certificate) = config
                .tls_ca_certificate
                .as_ref()
                .filter(|_| config.tls_mode != DatabaseTlsMode::Disabled)
            {
                let mut file = NamedTempFile::new().map_err(|_| cli_error())?;
                file.write_all(certificate.as_bytes())
                    .map_err(|_| cli_error())?;
                Some(file)
            } else {
                None
            };
            let command = build_command(
                &executable,
                &config,
                &host,
                port,
                database.as_deref(),
                sqlite_path.as_deref(),
                secret.as_str(),
                ca_file.as_ref().map(|file| file.path()),
            )?;
            Ok(TerminalProgram {
                resolved: ResolvedShell {
                    command,
                    capabilities: ShellCapabilities {
                        command_blocks: false,
                        cwd_tracking: false,
                        exit_code: false,
                        bracketed_paste: false,
                    },
                    initial_cwd: None,
                    nonce: uuid::Uuid::new_v4().simple().to_string(),
                },
                lease: Box::new((physical, ca_file)),
                parent_cancellation: cancellation,
            })
        })
        .await
        .map_err(|_| cli_error())?
    }
}

#[allow(clippy::too_many_arguments)]
fn build_command(
    executable: &Path,
    config: &DatabaseConnectionConfig,
    host: &str,
    port: u16,
    database: Option<&str>,
    sqlite_path: Option<&Path>,
    secret: &str,
    ca: Option<&Path>,
) -> AppResult<CommandBuilder> {
    let mut command = CommandBuilder::new(executable);
    for name in [
        "MYSQL_PWD",
        "PGPASSWORD",
        "PGSERVICE",
        "PGSERVICEFILE",
        "PGOPTIONS",
        "REDISCLI_AUTH",
        "TOOLBOX_DATABASE_URI",
    ] {
        command.env_remove(name);
    }
    match config.engine {
        DatabaseEngine::MySql => {
            command.args(["--no-defaults", "--protocol=TCP"]);
            command.arg(format!("--host={host}"));
            command.arg(format!("--port={port}"));
            command.arg(format!("--user={}", config.username));
            command.arg(format!(
                "--connect-timeout={}",
                config.connect_timeout_seconds
            ));
            command.arg(format!(
                "--ssl-mode={}",
                match config.tls_mode {
                    DatabaseTlsMode::Disabled => "DISABLED",
                    DatabaseTlsMode::Required => "REQUIRED",
                    DatabaseTlsMode::VerifyCa => "VERIFY_CA",
                    DatabaseTlsMode::VerifyIdentity => "VERIFY_IDENTITY",
                }
            ));
            if let Some(ca) = ca {
                command.arg(format!("--ssl-ca={}", ca.display()));
            }
            if let Some(database) = database {
                command.arg(format!("--database={database}"));
            }
            if !secret.is_empty() {
                command.env("MYSQL_PWD", secret);
            }
            command.env("MYSQL_HISTFILE", "NUL");
        }
        DatabaseEngine::PostgreSql => {
            command.arg("--no-psqlrc");
            command.env("PGHOST", host);
            command.env("PGPORT", port.to_string());
            command.env("PGUSER", &config.username);
            command.env(
                "PGDATABASE",
                database
                    .or(config.postgres_database.as_deref())
                    .unwrap_or("postgres"),
            );
            command.env(
                "PGCONNECT_TIMEOUT",
                config.connect_timeout_seconds.to_string(),
            );
            command.env(
                "PGSSLMODE",
                match config.tls_mode {
                    DatabaseTlsMode::Disabled => "disable",
                    DatabaseTlsMode::Required => "require",
                    DatabaseTlsMode::VerifyCa => "verify-ca",
                    DatabaseTlsMode::VerifyIdentity => "verify-full",
                },
            );
            if let Some(ca) = ca {
                command.env("PGSSLROOTCERT", ca);
            }
            if !secret.is_empty() {
                command.env("PGPASSWORD", secret);
            }
            command.env("PSQL_HISTORY", "NUL");
        }
        DatabaseEngine::Sqlite => {
            if config.sqlite_read_only {
                command.arg("-readonly");
            }
            command.arg(sqlite_path.ok_or_else(cli_error)?);
            command.env("SQLITE_HISTORY", "NUL");
        }
        DatabaseEngine::Redis => {
            command.arg("-h");
            command.arg(host);
            command.arg("-p");
            command.arg(port.to_string());
            command.arg("-n");
            command.arg(
                database
                    .and_then(|value| value.parse::<u32>().ok())
                    .unwrap_or(config.redis_database.unwrap_or_default())
                    .to_string(),
            );
            let auth = config
                .redis
                .as_ref()
                .map(|options| options.authentication)
                .unwrap_or(if secret.is_empty() {
                    RedisAuthentication::None
                } else if config.username.is_empty() {
                    RedisAuthentication::Password
                } else {
                    RedisAuthentication::UsernamePassword
                });
            if auth == RedisAuthentication::UsernamePassword {
                command.arg("--user");
                command.arg(&config.username);
            }
            if auth != RedisAuthentication::None {
                command.env("REDISCLI_AUTH", secret);
            }
            if config
                .redis
                .as_ref()
                .is_some_and(|options| options.deployment == RedisDeployment::Cluster)
            {
                command.arg("-c");
            }
            if config.tls_mode != DatabaseTlsMode::Disabled {
                command.arg("--tls");
                if let Some(ca) = ca {
                    command.arg("--cacert");
                    command.arg(ca);
                }
            }
            command.env("REDISCLI_HISTFILE", "NUL");
        }
        DatabaseEngine::MongoDb => {
            if executable
                .file_name()
                .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("mongo.exe"))
            {
                if config.mongo_authentication(!secret.is_empty()) == MongoAuthentication::Password
                {
                    return Err(AppErrorDto::new(
                        "database.unsupported_authentication",
                        "旧版 MongoDB 命令行连接当前仅支持 None 验证",
                    ));
                }
                command.args([
                    "--norc",
                    "--quiet",
                    "--host",
                    host,
                    "--port",
                    &port.to_string(),
                ]);
                let database = database
                    .or(config.mongo_database.as_deref())
                    .unwrap_or("test");
                super::mongo::validate_mongo_database(database)?;
                command.arg("--");
                command.arg(database);
                return Ok(command);
            }
            let mut uri = reqwest::Url::parse("mongodb://localhost/").map_err(|_| cli_error())?;
            let uri_host = if host.contains(':') && !host.starts_with('[') {
                format!("[{host}]")
            } else {
                host.to_owned()
            };
            uri.set_host(Some(&uri_host)).map_err(|_| cli_error())?;
            uri.set_port(Some(port)).map_err(|_| cli_error())?;
            uri.set_path(
                database
                    .or(config.mongo_database.as_deref())
                    .unwrap_or("test"),
            );
            if config.mongo_authentication(!secret.is_empty()) == MongoAuthentication::Password {
                uri.set_username(&config.username)
                    .map_err(|_| cli_error())?;
                if !secret.is_empty() {
                    uri.set_password(Some(secret)).map_err(|_| cli_error())?;
                }
            }
            {
                let mut query = uri.query_pairs_mut();
                query.append_pair(
                    "authSource",
                    config.mongo_auth_database.as_deref().unwrap_or("admin"),
                );
                query.append_pair("directConnection", "true");
                query.append_pair("maxPoolSize", "1");
                query.append_pair("minPoolSize", "0");
                query.append_pair("maxConnecting", "1");
                query.append_pair(
                    "connectTimeoutMS",
                    &(config.connect_timeout_seconds * 1000).to_string(),
                );
                if config.tls_mode != DatabaseTlsMode::Disabled {
                    query.append_pair("tls", "true");
                    if let Some(ca) = ca {
                        query.append_pair("tlsCAFile", &ca.to_string_lossy());
                    }
                }
            }
            command.env("TOOLBOX_DATABASE_URI", uri.as_str());
            command.args(["--norc", "--nodb", "--quiet", "--shell", "--eval", "{ const uri = process.env.TOOLBOX_DATABASE_URI; delete process.env.TOOLBOX_DATABASE_URI; db = connect(uri); }"]);
        }
    }
    Ok(command)
}
fn cli_error() -> AppErrorDto {
    AppErrorDto::new("database.cli_failed", "无法准备数据库命令行连接")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn managed_database_cli_legacy_shell_uses_the_selected_endpoint_without_credentials() {
        let mut config = super::super::domain::config();
        config.engine = DatabaseEngine::MongoDb;
        config.mongo = Some(MongoConnectionOptions {
            deployment: MongoDeployment::Standalone,
            authentication: MongoAuthentication::None,
        });
        let command = build_command(
            Path::new("mongo.exe"),
            &config,
            "127.0.0.1",
            23338,
            Some("fixture"),
            None,
            "",
            None,
        )
        .expect("legacy shell");
        let args = command
            .get_argv()
            .iter()
            .map(|value| value.to_string_lossy())
            .collect::<Vec<_>>();
        assert_eq!(
            args,
            [
                "mongo.exe",
                "--norc",
                "--quiet",
                "--host",
                "127.0.0.1",
                "--port",
                "23338",
                "--",
                "fixture"
            ]
        );
        assert!(command.get_env("TOOLBOX_DATABASE_URI").is_none());
        let flag_like_database = build_command(
            Path::new("mongo.exe"),
            &config,
            "127.0.0.1",
            23338,
            Some("--eval=quit(23)"),
            None,
            "",
            None,
        )
        .expect("database is positional");
        let args = flag_like_database.get_argv();
        assert_eq!(args[args.len() - 2], "--");
        assert_eq!(args[args.len() - 1], "--eval=quit(23)");
        assert!(
            build_command(
                Path::new("mongo.exe"),
                &config,
                "127.0.0.1",
                23338,
                Some("unsafe.js"),
                None,
                "",
                None
            )
            .is_err()
        );
        config.mongo.as_mut().expect("options").authentication = MongoAuthentication::Password;
        assert_eq!(
            build_command(
                Path::new("mongo.exe"),
                &config,
                "127.0.0.1",
                27017,
                None,
                None,
                "fixture",
                None
            )
            .expect_err("unsupported old authentication")
            .code,
            "database.unsupported_authentication"
        );
    }
    #[test]
    fn managed_database_cli_legacy_mongo_without_password_omits_default_username() {
        let mut config = super::super::domain::config();
        config.engine = DatabaseEngine::MongoDb;
        config.username = "root".into();
        for (secret, expects_auth) in [("", false), ("fixture", true)] {
            let command = build_command(
                Path::new("mongosh.exe"),
                &config,
                "127.0.0.1",
                27017,
                None,
                None,
                secret,
                None,
            )
            .expect("legacy client");
            let uri = reqwest::Url::parse(
                command
                    .get_env("TOOLBOX_DATABASE_URI")
                    .expect("URI")
                    .to_str()
                    .expect("UTF-8"),
            )
            .expect("parsed URI");
            assert_eq!(!uri.username().is_empty(), expects_auth);
            assert_eq!(uri.password().is_some(), expects_auth);
        }
    }
    #[test]
    fn managed_database_cli_mongo_none_does_not_send_leftover_credentials() {
        let mut config = super::super::domain::config();
        config.engine = DatabaseEngine::MongoDb;
        config.mongo = Some(MongoConnectionOptions {
            deployment: MongoDeployment::Standalone,
            authentication: MongoAuthentication::None,
        });
        config.username = "must-be-ignored".into();
        let command = build_command(
            Path::new("mongosh.exe"),
            &config,
            "::1",
            27017,
            None,
            None,
            "must-be-ignored",
            None,
        )
        .expect("None client");
        let uri = reqwest::Url::parse(
            command
                .get_env("TOOLBOX_DATABASE_URI")
                .expect("URI")
                .to_str()
                .expect("UTF-8"),
        )
        .expect("parsed URI");
        assert!(uri.username().is_empty());
        assert!(uri.password().is_none());
        assert_eq!(uri.host_str(), Some("[::1]"));
    }
    #[test]
    fn managed_database_cli_uses_fixed_clients_and_keeps_passwords_out_of_arguments() {
        for engine in [
            DatabaseEngine::MySql,
            DatabaseEngine::PostgreSql,
            DatabaseEngine::Sqlite,
            DatabaseEngine::Redis,
            DatabaseEngine::MongoDb,
        ] {
            let mut config = super::super::domain::config();
            config.engine = engine;
            let command = build_command(
                Path::new(executable_name(engine)),
                &config,
                "127.0.0.1",
                12345,
                Some("selected"),
                Some(Path::new("C:/fixture/db.sqlite")),
                "fixture-secret-'\"$()",
                None,
            )
            .expect("fixed client plan");
            let arguments = command
                .get_argv()
                .iter()
                .map(|value| value.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ");
            assert!(!arguments.contains("fixture-secret"));
            assert!(!arguments.contains("powershell"));
            assert!(!arguments.contains("cmd.exe"));
            if engine == DatabaseEngine::PostgreSql {
                assert_eq!(
                    command.get_env("PGDATABASE"),
                    Some(std::ffi::OsStr::new("selected"))
                );
            }
            if engine == DatabaseEngine::MongoDb {
                assert!(
                    command
                        .get_env("TOOLBOX_DATABASE_URI")
                        .expect("URI")
                        .to_string_lossy()
                        .contains("maxPoolSize=1")
                );
            }
        }
    }
    #[test]
    fn managed_database_cli_preserves_sqlite_readonly_and_redis_acl_and_cluster() {
        let mut config = super::super::domain::config();
        config.engine = DatabaseEngine::Sqlite;
        config.sqlite_read_only = true;
        let sqlite = build_command(
            Path::new("sqlite3.exe"),
            &config,
            "",
            0,
            None,
            Some(Path::new("C:/with spaces/db.sqlite")),
            "",
            None,
        )
        .expect("sqlite");
        assert_eq!(sqlite.get_argv()[1], "-readonly");
        assert_eq!(sqlite.get_argv()[2], "C:/with spaces/db.sqlite");
        config.engine = DatabaseEngine::Redis;
        config.redis = Some(RedisConnectionOptions {
            deployment: RedisDeployment::Cluster,
            authentication: RedisAuthentication::UsernamePassword,
            sentinel_master: None,
            sentinel_use_authentication: false,
        });
        let redis = build_command(
            Path::new("redis-cli.exe"),
            &config,
            "host",
            6379,
            Some("0"),
            None,
            "secret",
            None,
        )
        .expect("redis");
        assert!(redis.get_argv().iter().any(|value| value == "-c"));
        assert!(redis.get_argv().iter().any(|value| value == "--user"));
        assert_eq!(
            redis.get_env("REDISCLI_AUTH"),
            Some(std::ffi::OsStr::new("secret"))
        );
    }
}
