//! The model names virtual files. SQLite determines which version the active conversation owns.
use super::AgentJournal;
use crate::error::{AppErrorDto, AppResult, ResultExt};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub(crate) struct ContextFile {
    pub path: String,
    pub id: String,
    pub call: Option<String>,
}

fn io_error() -> AppErrorDto {
    AppErrorDto::new("ai.agent_context_file_unavailable", "会话原文文件不可用")
}

fn checked_dir(path: &Path, create: bool) -> AppResult<bool> {
    if create {
        match fs::create_dir(path) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(io_error()),
            _ => (),
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !linked(&meta) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err(io_error()),
    }
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub(crate) fn archive_directory(pool: &SqlitePool, thread: &str) -> AppResult<PathBuf> {
    let thread = uuid::Uuid::parse_str(thread).map_err(|_| io_error())?;
    Ok(pool
        .connect_options()
        .get_filename()
        .with_extension("context-files")
        .join(thread.to_string()))
}

pub(crate) fn remove_archive(dir: &Path) -> AppResult<()> {
    if checked_dir(dir.parent().ok_or_else(io_error)?, false)? && checked_dir(dir, false)? {
        fs::remove_dir_all(dir).app_error("ai.chat_write_failed", "无法删除会话原文文件")?;
    }
    Ok(())
}

// Paths below this directory are derived entirely from database-owned IDs. Old databases
// and interrupted writes rehydrate from the committed, already redacted evidence receipt.
pub(crate) fn evidence_file(
    dir: &Path,
    source: &str,
    call: &str,
    text: String,
) -> AppResult<String> {
    checked_dir(dir.parent().ok_or_else(io_error)?, true)?;
    checked_dir(dir, true)?;
    let key = Sha256::digest(format!("{source}/{call}").as_bytes());
    let path = dir.join(format!("{key:x}.txt"));
    match fs::symlink_metadata(&path) {
        Ok(meta) if linked(&meta) || !meta.is_file() => return Err(io_error()),
        Ok(meta) if meta.len() == text.len() as u64 => {
            let mut bytes = Vec::new();
            fs::File::open(&path)
                .and_then(|f| f.take(meta.len() + 1).read_to_end(&mut bytes))
                .map_err(|_| io_error())?;
            if bytes == text.as_bytes() {
                return String::from_utf8(bytes).map_err(|_| io_error());
            }
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io_error()),
        _ => (),
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| io_error())?;
    temp.write_all(text.as_bytes())
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|_| io_error())?;
    temp.persist(&path).map_err(|_| io_error())?;
    Ok(text)
}

impl AgentJournal {
    pub(crate) fn archive_directory(&self) -> AppResult<PathBuf> {
        archive_directory(&self.pool, &self.thread)
    }

    pub(crate) async fn context_paths(
        &self,
        path: &str,
        pattern: &str,
        glob: &str,
        count: u32,
    ) -> AppResult<Vec<ContextFile>> {
        self.context_paths_from(path, pattern, glob, count, None).await
    }

    pub(crate) async fn context_paths_from(
        &self,
        path: &str,
        pattern: &str,
        glob: &str,
        count: u32,
        from: Option<&str>,
    ) -> AppResult<Vec<ContextFile>> {
        self.verify_owner(true).await?;
        // Exclude subsequent turns during recovery, retired assistant versions, and summary command rows.
        let rows = sqlx::query(
            "WITH boundary AS (SELECT u.sequence AS seq FROM ai_agent_runs r JOIN ai_chat_messages u ON u.id=r.user_id
                 WHERE r.task_id=?1 AND r.thread_id=?2),
             files(path,leaf,id,call,content,seq) AS (
               SELECT '/conversation/messages/'||m.sequence||'.txt',m.sequence||'.txt',m.id,NULL,m.content,m.sequence
               FROM ai_chat_messages m,boundary b WHERE m.conversation_id=?2 AND m.sequence<b.seq
                 AND m.generation_kind='chat' AND m.is_context_compression=0 AND (m.status='completed' OR m.role='user'
                   OR (m.role='assistant' AND m.status IN ('failed','cancelled') AND trim(m.content)<>''
                     AND (m.agent_task_id IS NOT NULL OR m.agent_failure_code IS NOT NULL OR m.tool_calls_json<>'[]' OR m.todos_json<>'[]')))
               UNION ALL
               SELECT '/conversation/team.txt','team.txt','team-source',NULL,c.content,0
               FROM ai_team_context c,boundary b WHERE c.run_id=?2
               UNION ALL
               SELECT '/conversation/evidence/'||e.task_id||'/'||lower(hex(e.call_id))||'.txt',lower(hex(e.call_id))||'.txt',
                      e.task_id,e.call_id,e.content,m.sequence
               FROM ai_chat_messages m JOIN ai_agent_evidence e ON m.agent_task_id=e.task_id,boundary b
               WHERE m.conversation_id=?2 AND (m.sequence<b.seq OR e.task_id=?1)),
             matched AS (SELECT path,id,call,seq FROM files WHERE
               (path=?3 OR substr(path,1,length(?3)+1)=?3||'/') AND leaf GLOB ?4 AND (?5='' OR instr(content,?5)>0)),
             position AS (SELECT seq FROM matched WHERE path=?7)
             SELECT path,id,call FROM matched
             WHERE ?7 IS NULL OR seq<(SELECT seq FROM position)
               OR (seq=(SELECT seq FROM position) AND path>=?7)
             ORDER BY seq DESC,path LIMIT ?6"
        ).bind(&self.task).bind(&self.thread).bind(path).bind(glob).bind(pattern).bind(count).bind(from)
            .fetch_all(&self.pool).await.app_error("ai.chat_read_failed","无法检索会话原文")?;
        rows.into_iter()
            .map(|r| {
                Ok(ContextFile {
                    path: r.try_get("path").map_err(|_| io_error())?,
                    id: r.try_get("id").map_err(|_| io_error())?,
                    call: r.try_get("call").map_err(|_| io_error())?,
                })
            })
            .collect()
    }

    pub(crate) async fn has_team_source(&self) -> AppResult<bool> {
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM ai_team_context WHERE run_id=?)")
            .bind(&self.thread).fetch_one(&self.pool).await
            .app_error("ai.team_storage", "无法核实本轮群组资料")
    }

    pub(crate) async fn context_text(&self, file: &ContextFile) -> AppResult<String> {
        let text: Option<String> = if let Some(call) = &file.call {
            sqlx::query_scalar("SELECT e.content FROM ai_agent_evidence e JOIN ai_chat_messages m ON m.agent_task_id=e.task_id
                WHERE m.conversation_id=? AND e.task_id=? AND e.call_id=?")
                .bind(&self.thread).bind(&file.id).bind(call).fetch_optional(&self.pool).await
        } else if file.path == "/conversation/team.txt" {
            sqlx::query_scalar("SELECT content FROM ai_team_context WHERE run_id=?")
                .bind(&self.thread).fetch_optional(&self.pool).await
        } else {
            sqlx::query_scalar("SELECT content FROM ai_chat_messages WHERE conversation_id=? AND id=?")
                .bind(&self.thread).bind(&file.id).fetch_optional(&self.pool).await
        }.app_error("ai.chat_read_failed","无法读取会话原文")?;
        text.ok_or_else(io_error)
    }
}
