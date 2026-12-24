use std::collections::{HashMap, HashSet};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;

use crate::contracts::ShellKind;
use crate::error::{AppErrorDto, AppResult};

pub const MAX_ASSETS: usize = 2048;
pub const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "method",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SshAuthentication {
    #[default]
    None,
    Password {
        credential_id: Option<String>,
    },
    PrivateKey {
        key_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SshPrivateKey {
    pub id: String,
    pub name: String,
    pub file_name: String,
    pub algorithm: String,
    pub fingerprint: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TerminalAssetTarget {
    Directory,
    LocalTerminal {
        shell_kind: ShellKind,
        starting_directory: Option<String>,
    },
    Ssh {
        host: String,
        port: u16,
        username: String,
        #[serde(default)]
        authentication: SshAuthentication,
        #[serde(default)]
        host_key_fingerprint: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TerminalAssetIconColor {
    Blue,
    Cyan,
    Green,
    Amber,
    Yellow,
    Purple,
    Rose,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalAssetInput {
    #[serde(default)]
    #[specta(optional)]
    pub icon_color: Option<TerminalAssetIconColor>,
    pub parent_id: Option<String>,
    pub name: String,
    pub notes: String,
    pub expires_at: Option<String>,
    pub target: TerminalAssetTarget,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalAsset {
    pub id: String,
    pub created_at: String,
    pub updated_at: String,
    pub input: TerminalAssetInput,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalAssetLibrary {
    pub schema_version: u32,
    pub revision: u32,
    pub assets: Vec<TerminalAsset>,
    #[serde(default)]
    pub private_keys: Vec<SshPrivateKey>,
}

impl Default for TerminalAssetLibrary {
    fn default() -> Self {
        Self {
            schema_version: 1,
            revision: 0,
            assets: Vec::new(),
            private_keys: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum TerminalAssetMutation {
    Create {
        input: TerminalAssetInput,
    },
    Update {
        id: String,
        input: TerminalAssetInput,
    },
    Rename {
        id: String,
        name: String,
    },
    Clone {
        id: String,
    },
    Delete {
        id: String,
    },
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MutateTerminalAssetRequest {
    pub expected_revision: u32,
    pub mutation: TerminalAssetMutation,
    /// Transient IPC input; only its DPAPI ciphertext is persisted.
    #[serde(default)]
    pub password: Option<String>,
}

fn invalid(message: &str) -> AppErrorDto {
    AppErrorDto::new("terminal.asset_invalid", message)
}

pub fn validate_input(input: &TerminalAssetInput) -> AppResult<()> {
    if input.name.trim().is_empty()
        || input.name.chars().count() > 80
        || input.name.chars().any(char::is_control)
    {
        return Err(invalid("名称需为 1–80 个字符，不能包含控制字符").with_field("name"));
    }
    if input.notes.len() > 4096 || input.notes.contains('\0') {
        return Err(invalid("备注超过长度限制"));
    }
    if let Some(value) = &input.expires_at {
        chrono::DateTime::parse_from_rfc3339(value).map_err(|_| invalid("到期时间无效"))?;
    }
    match &input.target {
        TerminalAssetTarget::Directory => {}
        TerminalAssetTarget::LocalTerminal {
            starting_directory, ..
        } => {
            if starting_directory
                .as_ref()
                .is_some_and(|path| path.len() > 4096 || path.chars().any(char::is_control))
            {
                return Err(invalid("启动目录无效").with_field("startingDirectory"));
            }
        }
        TerminalAssetTarget::Ssh {
            host,
            port,
            username,
            authentication,
            host_key_fingerprint,
        } => {
            if *port == 0
                || host.is_empty()
                || host.len() > 253
                || !host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c))
                || host.starts_with('-')
            {
                return Err(
                    invalid("请输入有效的 SSH 主机和 1–65535 范围内的端口").with_field("host")
                );
            }
            if username.is_empty()
                || username.len() > 128
                || username.starts_with('-')
                || username
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(invalid("SSH 用户名无效").with_field("username"));
            }
            if host_key_fingerprint.as_ref().is_some_and(|value| {
                value.len() != 50
                    || !value.starts_with("SHA256:")
                    || !value[7..]
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"+/".contains(&byte))
            }) {
                return Err(invalid("主机指纹无效"));
            }
            let reference = match authentication {
                SshAuthentication::None => None,
                SshAuthentication::Password { credential_id } => credential_id.as_ref(),
                SshAuthentication::PrivateKey { key_id } => Some(key_id),
            };
            if reference.is_some_and(|id| Uuid::parse_str(id).is_err()) {
                return Err(invalid("SSH 凭据标识无效"));
            }
        }
    }
    Ok(())
}

pub fn validate_library(library: &TerminalAssetLibrary) -> AppResult<()> {
    if library.schema_version != 1 || library.assets.len() > MAX_ASSETS {
        return Err(invalid("资产配置版本或数量无效（最多 2048 项）"));
    }
    if library.private_keys.len() > 128 {
        return Err(invalid("最多保存 128 个私钥"));
    }
    let mut key_ids = HashSet::new();
    let mut key_names = HashSet::new();
    for key in &library.private_keys {
        if Uuid::parse_str(&key.id).is_err()
            || !key_ids.insert(&key.id)
            || key.name.trim().is_empty()
            || key.name.chars().count() > 80
            || key.name.chars().any(char::is_control)
            || !key_names.insert(key.name.trim().to_lowercase())
            || key.file_name.len() > 255
            || key.file_name.chars().any(char::is_control)
            || key.algorithm.len() > 80
            || key.fingerprint.len() > 128
            || chrono::DateTime::parse_from_rfc3339(&key.updated_at).is_err()
        {
            return Err(invalid("私钥名称、标识或元数据无效（名称不能重复）"));
        }
    }
    let by_id: HashMap<_, _> = library
        .assets
        .iter()
        .map(|asset| (asset.id.as_str(), asset))
        .collect();
    if by_id.len() != library.assets.len() {
        return Err(invalid("资产标识重复"));
    }
    let mut names = HashSet::new();
    for asset in &library.assets {
        if Uuid::parse_str(&asset.id).is_err() {
            return Err(invalid("资产标识无效"));
        }
        validate_input(&asset.input)?;
        if let TerminalAssetTarget::Ssh {
            authentication: SshAuthentication::PrivateKey { key_id },
            ..
        } = &asset.input.target
            && !key_ids.contains(key_id)
        {
            return Err(invalid("所选私钥不存在，请重新选择"));
        }
        chrono::DateTime::parse_from_rfc3339(&asset.created_at)
            .map_err(|_| invalid("创建时间无效"))?;
        chrono::DateTime::parse_from_rfc3339(&asset.updated_at)
            .map_err(|_| invalid("修改时间无效"))?;
        if !names.insert((
            asset.input.parent_id.as_deref(),
            asset.input.name.trim().to_lowercase(),
        )) {
            return Err(AppErrorDto::new(
                "terminal.asset_name_conflict",
                "同一目录下已存在同名资产",
            )
            .with_field("name"));
        }
        let mut parent = asset.input.parent_id.as_deref();
        let mut seen = HashSet::from([asset.id.as_str()]);
        while let Some(id) = parent {
            if !seen.insert(id) || seen.len() > MAX_DEPTH {
                return Err(invalid("目录不能循环嵌套，最多支持 16 层"));
            }
            let directory = by_id.get(id).ok_or_else(|| invalid("上级目录不存在"))?;
            if directory.input.target != TerminalAssetTarget::Directory {
                return Err(invalid("资产只能放在目录下"));
            }
            parent = directory.input.parent_id.as_deref();
        }
    }
    Ok(())
}

fn normalized(mut input: TerminalAssetInput) -> TerminalAssetInput {
    input.name = input.name.trim().to_owned();
    if let TerminalAssetTarget::Ssh { host, username, .. } = &mut input.target {
        *host = host.trim().to_owned();
        *username = username.trim().to_owned();
    }
    if let TerminalAssetTarget::LocalTerminal {
        starting_directory: Some(path),
        ..
    } = &mut input.target
    {
        *path = path.trim().to_owned();
    }
    input
}

pub fn descendants(library: &TerminalAssetLibrary, id: &str) -> HashSet<String> {
    let mut ids = HashSet::from([id.to_owned()]);
    for _ in 0..MAX_DEPTH {
        let before = ids.len();
        for asset in &library.assets {
            if asset
                .input
                .parent_id
                .as_ref()
                .is_some_and(|parent| ids.contains(parent))
            {
                ids.insert(asset.id.clone());
            }
        }
        if before == ids.len() {
            break;
        }
    }
    ids
}

pub fn apply_mutation(
    current: &TerminalAssetLibrary,
    request: MutateTerminalAssetRequest,
) -> AppResult<TerminalAssetLibrary> {
    if request.expected_revision != current.revision {
        return Err(AppErrorDto::new(
            "terminal.assets_conflict",
            "资产已更新，请刷新后重试",
        ));
    }
    let mut next = current.clone();
    let now = Utc::now().to_rfc3339();
    let index = |id: &str| {
        current
            .assets
            .iter()
            .position(|asset| asset.id == id)
            .ok_or_else(|| AppErrorDto::new("terminal.asset_not_found", "资产已不存在，请刷新列表"))
    };
    match request.mutation {
        TerminalAssetMutation::Create { input } => next.assets.push(TerminalAsset {
            id: Uuid::new_v4().to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
            input: normalized(input),
        }),
        TerminalAssetMutation::Update { id, input } => {
            let asset = &mut next.assets[index(&id)?];
            if std::mem::discriminant(&input.target) != std::mem::discriminant(&asset.input.target)
            {
                return Err(invalid("编辑时不能改变资产类型"));
            }
            asset.input = normalized(input);
            asset.updated_at = now.clone();
        }
        TerminalAssetMutation::Rename { id, name } => {
            let asset = &mut next.assets[index(&id)?];
            asset.input.name = name.trim().to_owned();
            asset.updated_at = now.clone();
        }
        TerminalAssetMutation::Delete { id } => {
            index(&id)?;
            let ids = descendants(current, &id);
            next.assets.retain(|asset| !ids.contains(&asset.id));
        }
        TerminalAssetMutation::Clone { id } => {
            let source = &current.assets[index(&id)?];
            let ids = descendants(current, &id);
            if current.assets.len() + ids.len() > MAX_ASSETS {
                return Err(invalid("克隆后资产数量将超过 2048 项"));
            }
            let remap: HashMap<_, _> = ids
                .iter()
                .map(|id| (id.clone(), Uuid::new_v4().to_string()))
                .collect();
            let stem: String = source.input.name.chars().take(65).collect();
            let name = (1..=MAX_ASSETS)
                .map(|number| {
                    if number == 1 {
                        format!("{stem}（副本）")
                    } else {
                        format!("{stem}（副本 {number}）")
                    }
                })
                .find(|candidate| {
                    !current.assets.iter().any(|asset| {
                        asset.input.parent_id == source.input.parent_id
                            && asset.input.name.to_lowercase() == candidate.to_lowercase()
                    })
                })
                .ok_or_else(|| invalid("无法生成副本名称"))?;
            for original in current
                .assets
                .iter()
                .filter(|asset| ids.contains(&asset.id))
            {
                let mut asset = original.clone();
                asset.id = remap[&original.id].clone();
                asset.created_at = now.clone();
                asset.updated_at = now.clone();
                if original.id == id {
                    asset.input.name = name.clone();
                } else if let Some(parent) = &original.input.parent_id {
                    asset.input.parent_id = remap.get(parent).cloned();
                }
                next.assets.push(asset);
            }
        }
    }
    next.revision = next
        .revision
        .checked_add(1)
        .ok_or_else(|| invalid("资产配置版本达到上限"))?;
    validate_library(&next)?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, parent: Option<&str>) -> TerminalAssetInput {
        TerminalAssetInput {
            icon_color: None,
            parent_id: parent.map(str::to_owned),
            name: name.into(),
            notes: String::new(),
            expires_at: None,
            target: TerminalAssetTarget::Directory,
        }
    }
    #[test]
    fn icon_color_round_trips_and_legacy_assets_use_the_default() {
        let mut asset = input("work", None);
        let mut json = serde_json::to_value(&asset).unwrap();
        json.as_object_mut().unwrap().remove("iconColor");
        asset = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(asset.icon_color, None);
        json["iconColor"] = serde_json::json!("rose");
        asset = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(asset.icon_color, Some(TerminalAssetIconColor::Rose));
        assert_eq!(serde_json::to_value(&asset).unwrap(), json);
        json["iconColor"] = serde_json::json!("unknown");
        assert!(serde_json::from_value::<TerminalAssetInput>(json).is_err());
    }

    fn mutate(
        library: &TerminalAssetLibrary,
        mutation: TerminalAssetMutation,
    ) -> AppResult<TerminalAssetLibrary> {
        apply_mutation(
            library,
            MutateTerminalAssetRequest {
                password: None,
                expected_revision: library.revision,
                mutation,
            },
        )
    }
    fn create(
        library: &TerminalAssetLibrary,
        name: &str,
        parent: Option<&str>,
    ) -> TerminalAssetLibrary {
        mutate(
            library,
            TerminalAssetMutation::Create {
                input: input(name, parent),
            },
        )
        .unwrap()
    }

    #[test]
    fn terminal_assets_clone_and_delete_whole_subtrees() {
        let root = create(&TerminalAssetLibrary::default(), "开发", None);
        let root_id = root.assets[0].id.clone();
        let nested = create(&root, "服务", Some(&root_id));
        let child_id = nested.assets[1].id.clone();
        let library = create(&nested, "日志", Some(&child_id));
        let cloned = mutate(
            &library,
            TerminalAssetMutation::Clone {
                id: root_id.clone(),
            },
        )
        .unwrap();
        assert_eq!(cloned.assets.len(), 6);
        assert_eq!(cloned.assets[3].input.name, "开发（副本）");
        assert_eq!(
            cloned.assets[4].input.parent_id.as_ref(),
            Some(&cloned.assets[3].id)
        );
        assert_eq!(
            cloned.assets[5].input.parent_id.as_ref(),
            Some(&cloned.assets[4].id)
        );
        let deleted = mutate(&cloned, TerminalAssetMutation::Delete { id: root_id }).unwrap();
        assert_eq!(deleted.assets.len(), 3);
        validate_library(&deleted).unwrap();
    }

    #[test]
    fn terminal_assets_reject_cycles_and_non_directory_parents() {
        let root = create(&TerminalAssetLibrary::default(), "根目录", None);
        let root_id = root.assets[0].id.clone();
        let nested = create(&root, "子目录", Some(&root_id));
        assert!(
            mutate(
                &nested,
                TerminalAssetMutation::Update {
                    id: root_id.clone(),
                    input: input("根目录", Some(&nested.assets[1].id))
                }
            )
            .is_err()
        );
        let mut ssh = input("远程", None);
        ssh.target = TerminalAssetTarget::Ssh {
            authentication: Default::default(),
            host_key_fingerprint: None,
            host: "example.test".into(),
            port: 22,
            username: "root".into(),
        };
        let remote = mutate(&root, TerminalAssetMutation::Create { input: ssh }).unwrap();
        assert!(
            mutate(
                &remote,
                TerminalAssetMutation::Create {
                    input: input("非法子项", Some(&remote.assets[1].id))
                }
            )
            .is_err()
        );
        assert!(
            mutate(
                &root,
                TerminalAssetMutation::Create {
                    input: input("孤立", Some("missing"))
                }
            )
            .is_err()
        );
    }

    #[test]
    fn terminal_assets_reject_duplicate_names_and_stale_updates() {
        let root = create(&TerminalAssetLibrary::default(), " Production ", None);
        assert_eq!(root.assets[0].input.name, "Production");
        assert_eq!(
            mutate(
                &root,
                TerminalAssetMutation::Create {
                    input: input("production", None)
                }
            )
            .unwrap_err()
            .code,
            "terminal.asset_name_conflict"
        );
        assert_eq!(
            apply_mutation(
                &root,
                MutateTerminalAssetRequest {
                    password: None,
                    expected_revision: 0,
                    mutation: TerminalAssetMutation::Delete {
                        id: root.assets[0].id.clone()
                    }
                }
            )
            .unwrap_err()
            .code,
            "terminal.assets_conflict"
        );
        assert_eq!(root.assets.len(), 1);
    }

    #[test]
    fn terminal_assets_rename_move_and_clone_keep_siblings_distinct() {
        let root = create(&TerminalAssetLibrary::default(), "A", None);
        let root = create(&root, "B", None);
        let moved = mutate(
            &root,
            TerminalAssetMutation::Update {
                id: root.assets[1].id.clone(),
                input: input("B", Some(&root.assets[0].id)),
            },
        )
        .unwrap();
        let renamed = mutate(
            &moved,
            TerminalAssetMutation::Rename {
                id: moved.assets[1].id.clone(),
                name: "服务".into(),
            },
        )
        .unwrap();
        let clone = mutate(
            &renamed,
            TerminalAssetMutation::Clone {
                id: renamed.assets[1].id.clone(),
            },
        )
        .unwrap();
        let clone = mutate(
            &clone,
            TerminalAssetMutation::Clone {
                id: renamed.assets[1].id.clone(),
            },
        )
        .unwrap();
        assert_eq!(clone.assets[3].input.name, "服务（副本 2）");
        assert_eq!(clone.assets[1].created_at, root.assets[1].created_at);
    }

    #[test]
    fn terminal_assets_enforce_depth_and_count_budgets() {
        let mut library = TerminalAssetLibrary::default();
        let mut parent = None;
        for depth in 0..MAX_DEPTH {
            library = create(&library, &format!("层 {depth}"), parent.as_deref());
            parent = Some(library.assets.last().unwrap().id.clone());
        }
        assert!(
            mutate(
                &library,
                TerminalAssetMutation::Create {
                    input: input("超限", parent.as_deref())
                }
            )
            .is_err()
        );
        let template = library.assets[0].clone();
        library.assets = (0..MAX_ASSETS)
            .map(|index| {
                let mut asset = template.clone();
                asset.id = Uuid::new_v4().to_string();
                asset.input.name = format!("资产 {index}");
                asset
            })
            .collect();
        validate_library(&library).unwrap();
        assert!(
            mutate(
                &library,
                TerminalAssetMutation::Create {
                    input: input("超限", None)
                }
            )
            .is_err()
        );
        assert!(
            mutate(
                &library,
                TerminalAssetMutation::Clone {
                    id: library.assets[0].id.clone()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn terminal_assets_validate_ssh_fields_and_reject_secrets() {
        for (host, port, user) in [
            ("-oProxyCommand=calc", 22, "root"),
            ("host;calc", 22, "root"),
            ("example.test", 0, "root"),
            ("example.test", 22, "root\nuser"),
        ] {
            let mut value = input("SSH", None);
            value.target = TerminalAssetTarget::Ssh {
                authentication: Default::default(),
                host_key_fingerprint: None,
                host: host.into(),
                port,
                username: user.into(),
            };
            assert!(validate_input(&value).is_err());
        }
        assert!(serde_json::from_str::<TerminalAssetTarget>(r#"{"kind":"ssh","host":"example.test","port":22,"username":"root","password":"secret"}"#).is_err());
        let mut local = input("本地", None);
        local.target = TerminalAssetTarget::LocalTerminal {
            shell_kind: ShellKind::Cmd,
            starting_directory: Some("C:\\work\0secret".into()),
        };
        assert!(validate_input(&local).is_err());
    }

    #[test]
    fn terminal_assets_validate_metadata_and_asset_type_changes() {
        let library = create(&TerminalAssetLibrary::default(), "目录", None);
        let mut value = input("目录", None);
        value.target = TerminalAssetTarget::LocalTerminal {
            shell_kind: ShellKind::Cmd,
            starting_directory: None,
        };
        assert!(
            mutate(
                &library,
                TerminalAssetMutation::Update {
                    id: library.assets[0].id.clone(),
                    input: value
                }
            )
            .is_err()
        );
        let mut value = input("", None);
        assert!(validate_input(&value).is_err());
        value.name = "有效名称".into();
        value.expires_at = Some("invalid".into());
        assert!(validate_input(&value).is_err());
        value.expires_at = None;
        value.notes = "x".repeat(4097);
        assert!(validate_input(&value).is_err());
    }
}
