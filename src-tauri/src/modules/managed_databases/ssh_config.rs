use super::{
    domain::*,
    service::{Inner, ManagedDatabaseService, busy},
};
use crate::{
    error::{AppErrorDto, AppResult},
    modules::terminal_connections::{
        ConnectionTestResult, PreparedAuthentication, PreparedSshAsset,
    },
    tasks::TaskState,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Clone)]
pub(super) struct SshProbe {
    pub cancellation: CancellationToken,
    pub finished: CancellationToken,
}
struct ProbeGuard {
    inner: Arc<Inner>,
    key: String,
    probe: SshProbe,
}
impl Drop for ProbeGuard {
    fn drop(&mut self) {
        self.probe.cancellation.cancel();
        self.inner.ssh_probes.write().remove(&self.key);
        self.probe.finished.cancel();
    }
}

pub(super) async fn prepare(
    inner: &Arc<Inner>,
    config: &DatabaseConnectionConfig,
    saved_id: Option<&str>,
) -> AppResult<PreparedSshAsset> {
    let Some(ssh) = &config.ssh else {
        // Read compatibility for existing connections; new configurations never create terminal references.
        let id = config
            .ssh_asset_id
            .clone()
            .ok_or_else(|| invalid("ssh", "请填写 SSH 连接信息"))?;
        let repository = inner
            .terminal_assets
            .clone()
            .ok_or_else(|| invalid("ssh", "旧 SSH 连接不可用，请重新填写独立 SSH 配置"))?;
        let slot = inner
            .blocking_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        return tokio::task::spawn_blocking(move || {
            let _slot = slot;
            repository.prepare_ssh_asset(&id)
        })
        .await
        .map_err(|_| invalid("ssh", "无法读取 SSH 连接"))?;
    };
    let mut credentials = config.pending_ssh_credentials.clone();
    if credentials.is_none()
        && let Some(id) = saved_id
    {
        credentials = inner.ephemeral_ssh_credentials.read().get(id).cloned();
        if credentials.is_none() {
            credentials = inner.repository.ssh_credentials(id).await?;
        }
    }
    let credentials = credentials.ok_or_else(|| {
        AppErrorDto::new(
            "database.ssh_credentials_required",
            "请填写 SSH 验证信息；未保存的密码需要重新输入",
        )
    })?;
    credentials.validate(ssh.authentication)?;
    let authentication = match &credentials {
        DatabaseSshCredentials::Password { password } => {
            PreparedAuthentication::Password(Zeroizing::new(password.clone()))
        }
        DatabaseSshCredentials::PrivateKey {
            private_key,
            passphrase,
        } => {
            let key = Zeroizing::new(private_key.clone());
            let passphrase = Zeroizing::new(passphrase.clone());
            let slot = inner
                .blocking_slots
                .clone()
                .try_acquire_owned()
                .map_err(|_| busy())?;
            let key = tokio::task::spawn_blocking(move || {
                let _slot = slot;
                russh::keys::decode_secret_key(&key, passphrase.as_deref())
                    .map_err(|_| invalid("sshCredentials", "SSH 私钥或口令无效"))
            })
            .await
            .map_err(|_| invalid("sshCredentials", "无法解析 SSH 私钥"))??;
            PreparedAuthentication::PrivateKey(Arc::new(key))
        }
    };
    Ok(PreparedSshAsset {
        host: ssh.host.clone(),
        port: ssh.port,
        username: ssh.username.clone(),
        host_key_fingerprint: ssh.host_key_fingerprint.clone().unwrap_or_default(),
        authentication,
    })
}

impl ManagedDatabaseService {
    pub async fn probe_ssh(
        &self,
        owner: &str,
        mut request: TestDatabaseConnectionRequest,
    ) -> AppResult<ConnectionTestResult> {
        self.accepting()?;
        if owner != "main" {
            return Err(AppErrorDto::new(
                "database.owner_mismatch",
                "当前窗口不能配置 SSH 隧道",
            ));
        }
        validate_id(&request.operation_id)?;
        request.config.pending_ssh_credentials = request.ssh_credentials.clone();
        request.config.validate()?;
        let ssh = request
            .config
            .ssh
            .as_ref()
            .ok_or_else(|| invalid("ssh", "请启用 SSH 隧道"))?;
        let _operation = self
            .0
            .operation_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let _physical = self
            .0
            .physical_slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| busy())?;
        let key = format!("{owner}:{}", request.operation_id);
        let probe = SshProbe {
            cancellation: self.0.shutdown.child_token(),
            finished: CancellationToken::new(),
        };
        {
            let mut probes = self.0.ssh_probes.write();
            if probes.contains_key(&key) || probes.len() >= 2 {
                return Err(busy());
            }
            probes.insert(key.clone(), probe.clone());
        }
        let guard = ProbeGuard {
            inner: self.0.clone(),
            key: key.clone(),
            probe: probe.clone(),
        };
        let registration = self
            .0
            .tasks
            .register(format!("database-ssh:{key}"), "database_ssh_probe");
        self.0.tasks.set_state(&registration.id, TaskState::Running);
        self.0.tracker.track_future(async {
            let result = async {
                let prepared = prepare(&self.0, &request.config, request.saved_connection_id.as_deref()).await?;
                let check = crate::infrastructure::ssh::test_ssh(&ssh.host, ssh.port, &ssh.username, ssh.host_key_fingerprint.clone(), prepared.authentication, probe.cancellation.clone());
                tokio::pin!(check);
                tokio::select! {
                    result = &mut check => result,
                    _ = registration.cancellation.cancelled() => { probe.cancellation.cancel(); check.await }
                }
            }.await;
            self.0.tasks.set_state(&registration.id, if probe.cancellation.is_cancelled() { TaskState::Cancelled } else if result.is_ok() { TaskState::Completed } else { TaskState::Failed });
            drop(_physical); drop(_operation); drop(guard);
            result
        }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        infrastructure::{
            database::Persistence, managed_database_repository::ManagedDatabaseRepository,
            protection::TestDataProtector,
        },
        tasks::TaskRegistry,
    };
    use tokio::sync::Semaphore;

    #[tokio::test]
    async fn independent_ssh_credentials_are_protected_or_session_only_and_never_copy_to_new_connections()
     {
        for save_password in [true, false] {
            let directory = tempfile::tempdir().expect("temp directory");
            let persistence = Persistence::for_test(
                &directory.path().join("app.sqlite"),
                Arc::new(TestDataProtector),
            )
            .await;
            let service = ManagedDatabaseService::new(
                ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
                TaskRegistry::default(),
            );
            let mut config = super::super::domain::config();
            config.ssh = Some(DatabaseSshConfig {
                host: "ssh.example.test".into(),
                port: 22,
                username: "fixture".into(),
                authentication: DatabaseSshAuthentication::Password,
                save_password,
                host_key_fingerprint: Some("SHA256:fixture".into()),
            });
            let secret = DatabaseSshCredentials::Password {
                password: "isolated-ssh-secret".into(),
            };
            let saved = service
                .save(
                    "main",
                    SaveDatabaseConnectionRequest {
                        id: None,
                        config,
                        password: DatabasePasswordChange::Clear,
                        ssh_credentials: Some(secret.clone()),
                    },
                )
                .await
                .expect("save independent SSH");
            assert!(service.0.terminal_assets.is_none());
            assert_eq!(
                service
                    .0
                    .repository
                    .ssh_credentials(&saved.id)
                    .await
                    .expect("read protected secret")
                    .is_some(),
                save_password
            );
            assert!(
                !serde_json::to_string(&saved)
                    .expect("public view")
                    .contains("isolated-ssh-secret")
            );
            let raw: String = sqlx::query_scalar(
                "SELECT config_json FROM managed_database_connections WHERE id=?",
            )
            .bind(&saved.id)
            .fetch_one(&persistence.pool_handle().expect("test pool"))
            .await
            .expect("stored config");
            assert!(!raw.contains("isolated-ssh-secret"));
            let prepared = prepare(&service.0, &saved.config, Some(&saved.id))
                .await
                .expect("prepare without terminal assets");
            assert_eq!(prepared.host, "ssh.example.test");
            assert!(
                matches!(prepared.authentication, PreparedAuthentication::Password(password) if password.as_str() == "isolated-ssh-secret")
            );
            let edited = service
                .save(
                    "main",
                    SaveDatabaseConnectionRequest {
                        id: Some(saved.id.clone()),
                        config: saved.config,
                        password: DatabasePasswordChange::Keep,
                        ssh_credentials: None,
                    },
                )
                .await
                .expect("retain secret while editing nonsecret fields");
            assert!(
                prepare(&service.0, &edited.config, Some(&edited.id))
                    .await
                    .is_ok()
            );
            let copied = service.copy(&edited.id).await.expect("copy configuration");
            assert!(
                service
                    .0
                    .repository
                    .ssh_credentials(&copied.id)
                    .await
                    .expect("copied secret")
                    .is_none()
            );
            assert!(
                prepare(&service.0, &copied.config, Some(&copied.id))
                    .await
                    .is_err()
            );
            service.shutdown();
            service.wait_for_shutdown().await;
            assert!(service.0.ephemeral_ssh_credentials.read().is_empty());
            persistence.close().await;
        }
    }

    #[tokio::test]
    async fn ssh_probe_cancel_and_shutdown_release_socket_tasks_and_budgets() {
        use tokio::io::AsyncReadExt;
        for shutdown in [false, true] {
            let directory = tempfile::tempdir().expect("temp");
            let persistence = Persistence::for_test(
                &directory.path().join("app.sqlite"),
                Arc::new(TestDataProtector),
            )
            .await;
            let service = ManagedDatabaseService::new(
                ManagedDatabaseRepository::new(&persistence, Arc::new(Semaphore::new(4))),
                TaskRegistry::default(),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("local TCP fixture");
            let port = listener.local_addr().expect("fixture address").port();
            let (accepted, ready) = tokio::sync::oneshot::channel();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.expect("accept probe");
                let _ = accepted.send(());
                let mut buffer = [0u8; 256];
                loop {
                    if stream.read(&mut buffer).await.expect("read fixture socket") == 0 {
                        break;
                    }
                }
            });
            let id = uuid::Uuid::new_v4().to_string();
            let mut config = super::super::domain::config();
            config.ssh = Some(DatabaseSshConfig {
                host: "127.0.0.1".into(),
                port,
                username: "fixture".into(),
                authentication: DatabaseSshAuthentication::Password,
                save_password: false,
                host_key_fingerprint: None,
            });
            let runner = service.clone();
            let operation_id = id.clone();
            let probe = tokio::spawn(async move {
                runner
                    .probe_ssh(
                        "main",
                        TestDatabaseConnectionRequest {
                            operation_id,
                            saved_connection_id: None,
                            config,
                            password: DatabasePasswordChange::Clear,
                            ssh_credentials: Some(DatabaseSshCredentials::Password {
                                password: "fixture".into(),
                            }),
                        },
                    )
                    .await
            });
            tokio::time::timeout(std::time::Duration::from_secs(5), ready)
                .await
                .expect("probe reached fixture")
                .expect("fixture ready");
            if shutdown {
                service.shutdown();
                service.wait_for_shutdown().await;
            } else {
                service
                    .cancel_test("main", &id)
                    .await
                    .expect("cancel and wait");
            }
            assert!(probe.await.expect("probe worker").is_err());
            tokio::time::timeout(std::time::Duration::from_secs(5), server)
                .await
                .expect("socket released")
                .expect("fixture completed");
            assert!(service.0.ssh_probes.read().is_empty());
            assert_eq!(service.0.operation_slots.available_permits(), 2);
            assert_eq!(service.0.physical_slots.available_permits(), 16);
            service.shutdown();
            service.wait_for_shutdown().await;
            persistence.close().await;
        }
    }

    #[test]
    fn ssh_credentials_validate_method_size_and_redact_debug_and_public_serialization() {
        let secret = DatabaseSshCredentials::Password {
            password: "do-not-expose".into(),
        };
        assert!(!format!("{secret:?}").contains("do-not-expose"));
        assert!(
            secret
                .validate(DatabaseSshAuthentication::PrivateKey)
                .is_err()
        );
        let mut config = super::super::domain::config();
        config.pending_ssh_credentials = Some(secret);
        assert!(
            !serde_json::to_string(&config)
                .expect("config JSON")
                .contains("do-not-expose")
        );
        config.ssh = Some(DatabaseSshConfig {
            host: "host;invalid".into(),
            port: 22,
            username: "fixture".into(),
            authentication: DatabaseSshAuthentication::Password,
            save_password: false,
            host_key_fingerprint: None,
        });
        assert!(config.validate().is_err());
    }
}
