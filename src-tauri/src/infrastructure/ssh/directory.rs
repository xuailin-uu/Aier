//! Read-only Linux directory and text accelerator. Only the bundled payload and its byte
//! length are sent to the bootstrap. Paths travel exclusively in binary frames.
use super::*;

const READER: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/remote-directory/reader-linux-x86_64.gz"
));
const MAX_REPLY: usize = 1 + MAX_REMOTE_DIRECTORY_ENTRIES * (32 + MAX_REMOTE_NAME_BYTES);
type Stream = ChannelStream<client::Msg>;

fn unavailable() -> AppErrorDto {
    AppErrorDto::new(
        "ssh.directory_reader_unavailable",
        "高速目录不可用。请确认远端为 Linux x86-64，允许执行临时程序并支持 gzip 和 GNU dd，或关闭高速目录使用 SFTP",
    )
}

fn bootstrap() -> String {
    // No files are shared between sessions. The shell owns the temporary
    // directory and waits for the reader before cleaning up on EOF.
    format!(
        r#"sh -c 'set -eu
test "$(uname -s)" = Linux && test "$(uname -m)" = x86_64 || exit 1
umask 077
d=$(mktemp -d /tmp/aier-directory.XXXXXXXX)
cleanup() {{ rm -f "$d/reader"; rmdir "$d"; }}
trap cleanup EXIT
trap "exit 1" HUP INT TERM
dd iflag=fullblock bs={} count=1 2>/dev/null | gzip -dc > "$d/reader"
chmod 700 "$d/reader"
"$d/reader"'"#,
        READER.len()
    )
}

async fn start(session: &client::Handle<HostVerifier>) -> AppResult<Stream> {
    let channel = session
        .channel_open_session()
        .await
        .map_err(|_| unavailable())?;
    channel
        .exec(true, bootstrap())
        .await
        .map_err(|_| unavailable())?;
    let mut stream = channel.into_stream();
    stream.write_all(READER).await.map_err(|_| unavailable())?;
    let mut hello = [0; 8];
    stream
        .read_exact(&mut hello)
        .await
        .map_err(|_| unavailable())?;
    if &hello != b"AIDIR02\n" {
        return Err(unavailable());
    }
    Ok(stream)
}

enum Request {
    Directory,
    Text,
}

async fn exchange(stream: &mut Stream, path: &str, kind: Request) -> AppResult<Vec<u8>> {
    let mut request = Vec::with_capacity(4 + path.len());
    let (flag, limit) = match kind {
        Request::Directory => (0, MAX_REPLY),
        Request::Text => (1 << 31, MAX_REMOTE_TEXT_FILE_BYTES as usize + 1),
    };
    put_u32(&mut request, flag | path.len() as u32);
    request.extend_from_slice(path.as_bytes());
    stream
        .write_all(&request)
        .await
        .map_err(|_| unavailable())?;
    let size = stream.read_u32().await.map_err(|_| unavailable())? as usize;
    if !(1..=limit).contains(&size) {
        return Err(unavailable());
    }
    let mut frame = vec![0; size];
    stream
        .read_exact(&mut frame)
        .await
        .map_err(|_| unavailable())?;
    Ok(frame)
}

fn decode(path: &str, frame: &[u8]) -> Result<DirectoryListing, SftpError> {
    let mut reader = SftpReader::new(frame);
    let status = reader.read_u8()?;
    if status != 0 && reader.remaining() != 0 {
        return Err(SftpError::Protocol);
    }
    match status {
        0 => {}
        1 => return Err(SftpError::Status(SFTP_STATUS_NO_SUCH_FILE)),
        2 => return Err(SftpError::Status(SFTP_STATUS_PERMISSION_DENIED)),
        3 => return Err(SftpError::Limit),
        4 | 5 => return Err(SftpError::Io),
        _ => return Err(SftpError::Protocol),
    }
    let mut entries = Vec::new();
    while reader.remaining() != 0 {
        if entries.len() >= MAX_REMOTE_DIRECTORY_ENTRIES {
            return Err(SftpError::Limit);
        }
        let name =
            std::str::from_utf8(reader.read_string_bytes()?).map_err(|_| SftpError::Protocol)?;
        if !valid_remote_name(name) {
            return Err(SftpError::Protocol);
        }
        let permissions = reader.read_u32()?;
        let user_id = reader.read_u32()?;
        let group_id = reader.read_u32()?;
        let size = reader.read_u64()?;
        let modified = reader.read_u64()? as i64;
        let is_directory = permissions & SFTP_MODE_TYPE_MASK == SFTP_MODE_DIRECTORY;
        let entry_ref = join_remote_path(path, name);
        entries.push(DirectoryEntry {
            name: name.to_owned(),
            display_path: entry_ref.clone(),
            entry_ref,
            is_directory,
            is_symlink: permissions & SFTP_MODE_TYPE_MASK == SFTP_MODE_SYMLINK,
            is_hidden: name.starts_with('.'),
            size_bytes: if is_directory {
                None
            } else {
                i64::try_from(size).ok()
            },
            modified_at: chrono::DateTime::from_timestamp(modified, 0).map(|d| d.to_rfc3339()),
            permissions: Some(permissions),
            user_id: Some(user_id),
            group_id: Some(group_id),
            created_at: None,
        });
    }
    Ok(DirectoryListing {
        entries,
        parent: remote_parent(path).map(|display_path| DirectoryLocation {
            directory_ref: display_path.clone(),
            display_path,
        }),
    })
}

impl SshRemoteFiles {
    // File opens may reuse a reader explicitly enabled by the current session.
    // Never bootstrap one on a double-click. Save conflict checks stay on SFTP.
    pub(crate) async fn open_text_file(
        &mut self,
        path: &str,
        cancellation: &CancellationToken,
    ) -> AppResult<TextFileContent> {
        validate_canonical_remote_directory_path(path)?;
        check_transfer_cancelled(cancellation)?;
        let Some(mut stream) = self.reader.take() else {
            return self.read_text_file(path, cancellation).await;
        };
        let mut frame = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Err(transfer::cancelled_transfer()),
            reply = exchange(&mut stream,path,Request::Text) => reply?,
        };
        let status = frame[0];
        if status > 8 || (status != 0 && frame.len() != 1) {
            return Err(unavailable());
        }
        self.reader = Some(stream);
        match status {
            0 => {
                frame.remove(0);
                decode_remote_text_file(frame)
            }
            1 => Err(SftpError::Status(SFTP_STATUS_NO_SUCH_FILE).app_error("无法读取远程文本文件")),
            2 => {
                Err(SftpError::Status(SFTP_STATUS_PERMISSION_DENIED)
                    .app_error("无法读取远程文本文件"))
            }
            3 => Err(remote_text_too_large()),
            6 => Err(AppErrorDto::new(
                "ssh.remote_symlink_unsupported",
                "不支持打开远程符号链接",
            )),
            7 => Err(AppErrorDto::new(
                "ssh.remote_entry_changed",
                "远程项目类型已变化，请刷新后重试",
            )),
            8 => Err(AppErrorDto::new(
                "ssh.remote_entry_unsupported",
                "不支持操作远程特殊文件",
            )),
            _ => Err(SftpError::Io.app_error("无法读取远程文本文件")),
        }
    }

    pub(crate) async fn stop_reader(&mut self) {
        if let Some(mut stream) = self.reader.take() {
            let _ = tokio::time::timeout(CLEANUP_TIMEOUT, async {
                stream.shutdown().await?;
                stream.read_u8().await
            })
            .await;
        }
    }

    pub(crate) async fn list_accelerated(
        &mut self,
        session: &client::Handle<HostVerifier>,
        path: &str,
    ) -> AppResult<DirectoryListing> {
        validate_canonical_remote_directory_path(path)?;
        let started = Instant::now();
        let cold = self.reader.is_none();
        // The session mutex serializes frames. Take ownership so cancellation
        // or a truncated response drops this channel instead of reusing it.
        let mut stream = match self.reader.take() {
            Some(stream) => stream,
            None => start(session).await?,
        };
        let startup_ms = elapsed_millis(started);
        let reply = exchange(&mut stream, path, Request::Directory).await?;
        let result = decode(path, &reply);
        if matches!(result, Err(SftpError::Protocol)) {
            return Err(unavailable());
        }
        self.reader = Some(stream);
        let listing = result.map_err(|err| err.app_error("高速目录读取失败"))?;
        tracing::info!(target: "file_browser::performance", operation = "accelerated_list_directory",
            cold, startup_ms, entries = listing.entries.len(), total_ms = elapsed_millis(started),
            "Remote directory reader completed");
        Ok(listing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_rejects_incomplete_and_out_of_scope_names() {
        for name in ["", ".", "..", "a/b", "bad\n", "file"] {
            let mut frame = vec![0];
            put_string(&mut frame, name.as_bytes()).unwrap();
            if name != "file" {
                frame.extend([0; 28]);
            }
            assert!(matches!(decode("/", &frame), Err(SftpError::Protocol)));
        }
        assert!(decode("/", &[0]).unwrap().entries.is_empty());
        assert!(matches!(decode("/", &[1, 0]), Err(SftpError::Protocol)));
        assert!(matches!(
            decode("/", &[2]),
            Err(SftpError::Status(SFTP_STATUS_PERMISSION_DENIED))
        ));
        assert!(matches!(decode("/", &[3]), Err(SftpError::Limit)));
    }

    #[test]
    fn reader_preserves_link_and_metadata_without_following_targets() {
        let mut frame = vec![0];
        put_string(&mut frame, ".目录 ' a".as_bytes()).unwrap();
        for value in [SFTP_MODE_SYMLINK | 0o777, 1000, 12] {
            put_u32(&mut frame, value);
        }
        put_u64(&mut frame, 28);
        put_u64(&mut frame, 0);
        let result = decode("/work", &frame).unwrap();
        let entry = &result.entries[0];
        assert!(entry.is_symlink && !entry.is_directory && entry.is_hidden);
        assert_eq!(entry.entry_ref, "/work/.目录 ' a");
        assert_eq!(
            (entry.user_id, entry.group_id, entry.size_bytes),
            (Some(1000), Some(12), Some(28))
        );
        assert_eq!(result.parent.unwrap().directory_ref, "/");
    }
}
