use super::*;
use crate::modules::terminal_connections::TerminalTransferProtocol as Protocol;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Semaphore;
use tokio_util::task::TaskTracker;

pub(crate) struct Job {
    pub blocking: Arc<Semaphore>,
    pub path: PathBuf,
    pub receive: bool,
    pub protocol: Protocol,
    pub progress: Box<dyn Fn(u64) + Send + Sync>,
    pub cancel: CancellationToken,
    pub done: tokio::sync::oneshot::Sender<AppResult<String>>,
}

const SOH: u8 = 1;
const STX: u8 = 2;
const EOT: u8 = 4;
const ACK: u8 = 6;
const NAK: u8 = 21;
const CAN: u8 = 24;
const CRC: u8 = b'C';

fn protocol_error() -> AppErrorDto {
    AppErrorDto::new("ssh.modem_protocol", "传输数据异常，请检查双方协议和方向")
}
fn io_error(_: std::io::Error) -> AppErrorDto {
    AppErrorDto::new("ssh.modem_io", "无法读写本地传输文件，请检查权限和磁盘空间")
}
fn aborted() -> AppErrorDto {
    AppErrorDto::new("ssh.transfer_cancelled", "文件传输已取消")
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}
fn trailer(data: &[u8], crc: bool) -> Vec<u8> {
    if crc {
        crc16(data).to_be_bytes().to_vec()
    } else {
        vec![data.iter().copied().fold(0u8, u8::wrapping_add)]
    }
}

trait Link {
    async fn read_chunk(&mut self) -> AppResult<Vec<u8>>;
    async fn send(&mut self, data: Vec<u8>) -> AppResult<()>;
}
impl Link for SshShell {
    async fn read_chunk(&mut self) -> AppResult<Vec<u8>> {
        match self.next_event().await {
            SshShellEvent::Output(bytes) => Ok(bytes),
            _ => Err(AppErrorDto::new("terminal.closed", "传输过程中 SSH 已断开")),
        }
    }
    async fn send(&mut self, data: Vec<u8>) -> AppResult<()> {
        self.write(data).await
    }
}

// Never hold a general file permit while waiting for the remote peer.
// Dropping a JoinHandle cannot stop a rename already running on a worker.
struct LocalFiles {
    slots: Arc<Semaphore>,
    workers: TaskTracker,
    published: Arc<AtomicBool>,
}

impl LocalFiles {
    fn new(slots: Arc<Semaphore>) -> Self {
        Self {
            slots,
            workers: TaskTracker::new(),
            published: Arc::new(AtomicBool::new(false)),
        }
    }

    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce() -> std::io::Result<T> + Send + 'static,
    ) -> AppResult<T> {
        let slot = self
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| aborted())?;
        self.workers
            .spawn_blocking(move || {
                let _slot = slot;
                operation()
            })
            .await
            .map_err(|_| protocol_error())?
            .map_err(io_error)
    }

    async fn publish(&self, temp: tempfile::TempPath, destination: PathBuf) -> AppResult<()> {
        let published = self.published.clone();
        self.run(move || {
            temp.persist_noclobber(destination).map_err(|e| e.error)?;
            published.store(true, Ordering::Release);
            Ok(())
        })
        .await
    }

    async fn finish(&self, result: AppResult<String>) -> AppResult<String> {
        self.workers.close();
        self.workers.wait().await;
        if result.is_err() && self.published.load(Ordering::Acquire) {
            return Err(AppErrorDto::new(
                "ssh.transfer_partial",
                "传输未完整确认，已有文件保存到接收目录，请先检查再重试",
            ));
        }
        result
    }
}

struct Wire<'a, T> {
    link: &'a mut T,
    files: LocalFiles,
    pending: std::vec::IntoIter<u8>,
    progress: &'a (dyn Fn(u64) + Sync),
    reported: Instant,
    bytes: u64,
}

impl<T: Link> Wire<'_, T> {
    fn advance(&mut self, n: usize) {
        self.bytes += n as u64;
        if self.reported.elapsed() >= Duration::from_millis(100) {
            self.reported = Instant::now();
            (self.progress)(self.bytes);
        }
    }
    async fn byte(&mut self) -> AppResult<u8> {
        loop {
            if let Some(b) = self.pending.next() {
                return Ok(b);
            }
            self.pending = self.link.read_chunk().await?.into_iter();
        }
    }
    async fn control(&mut self, expected: &[u8]) -> AppResult<u8> {
        loop {
            let b = self.byte().await?;
            if b == CAN {
                return Err(aborted());
            }
            if expected.contains(&b) {
                return Ok(b);
            }
        }
    }
    async fn packet(&mut self, id: u8, data: &[u8], crc: bool) -> AppResult<()> {
        let mut frame = vec![if data.len() == 128 { SOH } else { STX }, id, !id];
        frame.extend(data);
        frame.extend(trailer(data, crc));
        loop {
            self.link.send(frame.clone()).await?;
            if self.control(&[ACK, NAK]).await? == ACK {
                return Ok(());
            }
        }
    }
    async fn upload(&mut self, path: &Path, protocol: Protocol) -> AppResult<String> {
        let mut file = tokio::fs::File::open(path).await.map_err(io_error)?;
        let metadata = file.metadata().await.map_err(io_error)?;
        if !metadata.is_file() {
            return Err(protocol_error());
        }
        let name = local_file_name(path)?;
        let mut left = metadata.len();
        let batch = protocol == Protocol::Ymodem;
        let crc = self.control(&[CRC, NAK]).await? == CRC;
        if batch {
            let mut header = format!("{name}\0{left}\0").into_bytes();
            if header.len() > 1024 {
                return Err(protocol_error());
            }
            header.resize(if header.len() > 128 { 1024 } else { 128 }, 0);
            self.packet(0, &header, crc).await?;
            self.control(&[CRC, NAK]).await?;
        }
        let mut id = 1u8;
        while left > 0 {
            let size = if protocol == Protocol::Xmodem || (batch && left <= 128) {
                128
            } else {
                1024
            };
            let take = left.min(size as u64) as usize;
            let mut block = vec![0x1a; size];
            file.read_exact(&mut block[..take])
                .await
                .map_err(io_error)?;
            self.packet(id, &block, crc).await?;
            left -= take as u64;
            self.advance(take);
            id = id.wrapping_add(1);
        }
        loop {
            self.link.send(vec![EOT]).await?;
            if self.control(&[ACK, NAK]).await? == ACK {
                break;
            }
        }
        if batch {
            self.control(&[CRC, NAK]).await?;
            // The file is already ACKed. Some PTY versions of rb flush the
            // empty batch header's ACK on exit. Preserve their prompt for the
            // terminal parser instead of swallowing it while waiting for ACK.
            let mut end = vec![SOH, 0, 255];
            end.resize(131, 0);
            end.extend(trailer(&[0; 128], crc));
            loop {
                self.link.send(end.clone()).await?;
                match self.byte().await? {
                    ACK => break,
                    NAK => continue,
                    CAN => return Err(aborted()),
                    first => {
                        self.pending = std::iter::once(first)
                            .chain(self.pending.by_ref())
                            .collect::<Vec<_>>()
                            .into_iter();
                        break;
                    }
                }
            }
        }
        Ok(name.to_owned())
    }
    async fn read_frame(&mut self) -> AppResult<Option<(u8, Vec<u8>)>> {
        loop {
            let kind = self.control(&[SOH, STX, EOT]).await?;
            if kind == EOT {
                return Ok(None);
            }
            let id = self.byte().await?;
            let inverse = self.byte().await?;
            let mut data = vec![0; if kind == SOH { 128 } else { 1024 }];
            for b in &mut data {
                *b = self.byte().await?;
            }
            let crc = u16::from_be_bytes([self.byte().await?, self.byte().await?]);
            if inverse == !id && crc16(&data) == crc {
                return Ok(Some((id, data)));
            }
            self.link.send(vec![NAK]).await?;
        }
    }
    async fn download(&mut self, path: &Path, protocol: Protocol) -> AppResult<String> {
        let parent = validate_local_directory(path).await?;
        let batch = protocol == Protocol::Ymodem;
        let mut saved = None;
        loop {
            self.link.send(vec![CRC]).await?;
            let (name, mut remaining) = if batch {
                let Some((0, header)) = self.read_frame().await? else {
                    return Err(protocol_error());
                };
                if header[0] == 0 {
                    self.link.send(vec![ACK]).await?;
                    return saved.ok_or_else(protocol_error);
                }
                let end = header
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or_else(protocol_error)?;
                let name = std::str::from_utf8(&header[..end])
                    .map_err(|_| protocol_error())?
                    .to_owned();
                validate_local_file_name(&name)?;
                let length = header[end + 1..]
                    .split(|&b| b == 0 || b == b' ')
                    .next()
                    .unwrap_or_default();
                let size = if length.is_empty() {
                    None
                } else {
                    Some(
                        std::str::from_utf8(length)
                            .ok()
                            .and_then(|s| s.parse::<u64>().ok())
                            .ok_or_else(protocol_error)?,
                    )
                };
                self.link.send(vec![ACK, CRC]).await?;
                (name, size)
            } else {
                ("xmodem.bin".to_owned(), None)
            };
            let target = available_local_path(&parent, &name).await?;
            let folder = parent.clone();
            let temp = self
                .files
                .run(move || tempfile::NamedTempFile::new_in(folder))
                .await?;
            let (file, temp) = temp.into_parts();
            let mut file = tokio::fs::File::from_std(file);
            let mut expected = 1u8;
            while let Some((id, data)) = self.read_frame().await? {
                if id == expected {
                    let count = remaining.unwrap_or(u64::MAX).min(data.len() as u64) as usize;
                    if count == 0 {
                        return Err(protocol_error());
                    }
                    file.write_all(&data[..count]).await.map_err(io_error)?;
                    if let Some(left) = &mut remaining {
                        *left -= count as u64;
                    }
                    self.link.send(vec![ACK]).await?;
                    self.advance(count);
                    expected = expected.wrapping_add(1);
                } else if id == expected.wrapping_sub(1) {
                    self.link.send(vec![ACK]).await?;
                } else {
                    return Err(protocol_error());
                }
            }
            if remaining.unwrap_or(0) != 0 {
                return Err(protocol_error());
            }
            file.flush().await.map_err(io_error)?;
            drop(file);
            self.files.publish(temp, target.clone()).await?;
            self.link.send(vec![ACK]).await?;
            if !batch {
                return Ok(target.display().to_string());
            }
            saved = Some(if saved.is_none() {
                target.display().to_string()
            } else {
                parent.display().to_string()
            });
        }
    }
}

impl Job {
    pub async fn run(mut self, shell: &mut SshShell) {
        let mut wire = Wire {
            link: shell,
            files: LocalFiles::new(self.blocking),
            pending: Vec::new().into_iter(),
            progress: &*self.progress,
            reported: Instant::now(),
            bytes: 0,
        };
        let result = tokio::select! {
            biased;
            _=self.cancel.cancelled()=>Err(aborted()),
            _=self.done.closed()=>Err(aborted()),
            result=async {
                (self.progress)(0);
                if self.receive {wire.download(&self.path,self.protocol).await}
                else {wire.upload(&self.path,self.protocol).await}
            }=>result,
        };
        if result.is_err() {
            let _ =
                tokio::time::timeout(Duration::from_secs(1), wire.link.write(vec![CAN; 8])).await;
        } else {
            wire.link.pending_output = wire.pending.collect();
        }
        (self.progress)(wire.bytes);
        let _ = self.done.send(wire.files.finish(result).await);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Peer(tokio::io::DuplexStream);
    impl Link for Peer {
        async fn read_chunk(&mut self) -> AppResult<Vec<u8>> {
            let mut data = vec![0; 47];
            let n = self.0.read(&mut data).await.map_err(io_error)?;
            if n == 0 {
                return Err(protocol_error());
            }
            data.truncate(n);
            Ok(data)
        }
        async fn send(&mut self, data: Vec<u8>) -> AppResult<()> {
            self.0.write_all(&data).await.map_err(io_error)
        }
    }
    fn wire(peer: &mut Peer) -> Wire<'_, Peer> {
        Wire {
            link: peer,
            files: LocalFiles::new(Arc::new(Semaphore::new(1))),
            pending: Vec::new().into_iter(),
            progress: &|_| {},
            reported: Instant::now(),
            bytes: 0,
        }
    }

    #[tokio::test]
    async fn round_trip_protocols() {
        assert_eq!(crc16(b"123456789"), 0x31c3);
        for protocol in [Protocol::Xmodem, Protocol::Xmodem1K, Protocol::Ymodem] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("测试.bin");
            let original = (0..33025).map(|i| i as u8).collect::<Vec<_>>();
            tokio::fs::write(&path, &original).await.unwrap();
            let (a, b) = tokio::io::duplex(64);
            let (mut a, mut b) = (Peer(a), Peer(b));
            let (mut tx, mut rx) = (wire(&mut a), wire(&mut b));
            let (sent, received) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(
                    tx.upload(&path, protocol),
                    rx.download(folder.path(), protocol)
                )
            })
            .await
            .unwrap();
            assert_eq!(sent.unwrap(), "测试.bin");
            let output = PathBuf::from(received.unwrap());
            assert_ne!(output, path);
            let data = tokio::fs::read(output).await.unwrap();
            assert_eq!(&data[..original.len()], original);
            if protocol == Protocol::Ymodem {
                assert_eq!(data.len(), original.len());
            } else {
                assert!(data[original.len()..].iter().all(|&b| b == 0x1a));
            }
        }
    }

    #[tokio::test]
    async fn batch_end_preserves_shell_prompt_after_file_ack() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("empty");
        tokio::fs::write(&path, []).await.unwrap();
        let (a, mut b) = tokio::io::duplex(512);
        let mut a = Peer(a);
        let mut tx = wire(&mut a);
        b.write_all(&[CRC, ACK, CRC, ACK, CRC, NAK, 27, b']'])
            .await
            .unwrap();
        assert_eq!(tx.upload(&path, Protocol::Ymodem).await.unwrap(), "empty");
        assert_eq!(tx.pending.as_slice(), &[27, b']']);
    }

    #[tokio::test]
    async fn corrupt_frame_rejected_and_cancel_cleans_staging() {
        let folder = tempfile::tempdir().unwrap();
        let (a, mut b) = tokio::io::duplex(512);
        let mut a = Peer(a);
        let mut rx = wire(&mut a);
        let (result, ()) = tokio::join!(rx.download(folder.path(), Protocol::Xmodem), async {
            assert_eq!(b.read_u8().await.unwrap(), CRC);
            let mut corrupt = vec![SOH, 1, 254];
            corrupt.resize(133, 1);
            b.write_all(&corrupt).await.unwrap();
            assert_eq!(b.read_u8().await.unwrap(), NAK);
            b.write_u8(CAN).await.unwrap();
        });
        assert_eq!(result.unwrap_err().code, "ssh.transfer_cancelled");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
    #[tokio::test]
    async fn disconnect_before_ack_does_not_advance_or_publish_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let (a, mut b) = tokio::io::duplex(512);
        let mut a = Peer(a);
        let mut rx = wire(&mut a);
        let (result, ()) = tokio::join!(rx.download(folder.path(), Protocol::Xmodem), async move {
            assert_eq!(b.read_u8().await.unwrap(), CRC);
            let mut data = vec![SOH, 1, 254];
            data.extend([b'x'; 128]);
            data.extend(trailer(&data[3..], true));
            b.write_all(&data).await.unwrap();
            drop(b);
        });
        assert!(result.is_err());
        assert_eq!(rx.bytes, 0);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn duplicate_packet_is_acked_without_advancing_twice() {
        let folder = tempfile::tempdir().unwrap();
        let (a, mut b) = tokio::io::duplex(512);
        let mut a = Peer(a);
        let mut rx = wire(&mut a);
        let (result, ()) = tokio::join!(rx.download(folder.path(), Protocol::Xmodem), async {
            assert_eq!(b.read_u8().await.unwrap(), CRC);
            let mut data = vec![SOH, 1, 254];
            data.extend([b'x'; 128]);
            data.extend(trailer(&data[3..], true));
            for _ in 0..2 {
                b.write_all(&data).await.unwrap();
                assert_eq!(b.read_u8().await.unwrap(), ACK);
            }
            b.write_u8(EOT).await.unwrap();
            assert_eq!(b.read_u8().await.unwrap(), ACK);
        });
        assert_eq!(rx.bytes, 128);
        assert_eq!(tokio::fs::read(result.unwrap()).await.unwrap(), [b'x'; 128]);
    }

    #[tokio::test]
    async fn cancelled_file_work_is_joined_without_consuming_an_extra_slot() {
        let slots = Arc::new(Semaphore::new(1));
        let files = Arc::new(LocalFiles::new(slots.clone()));
        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let worker = files.clone();
        let task = tokio::spawn(async move {
            worker
                .run(move || {
                    let _ = started.send(());
                    resume.recv_timeout(Duration::from_secs(3)).unwrap();
                    Ok(())
                })
                .await
        });
        ready.await.unwrap();
        task.abort();
        let _ = task.await;
        assert_eq!(slots.available_permits(), 0);
        assert!(!files.workers.is_empty());
        release.send(()).unwrap();
        assert_eq!(
            files.finish(Err(aborted())).await.unwrap_err().code,
            "ssh.transfer_cancelled"
        );
        assert!(files.workers.is_empty());
        assert_eq!(slots.available_permits(), 1);
    }

    #[tokio::test]
    async fn failed_final_ack_reports_saved_data_and_never_overwrites_an_existing_file() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("received");
        let staged = || {
            tempfile::NamedTempFile::new_in(folder.path())
                .unwrap()
                .into_temp_path()
        };
        let files = LocalFiles::new(Arc::new(Semaphore::new(1)));
        let first = staged();
        std::fs::write(&first, b"original").unwrap();
        files.publish(first, target.clone()).await.unwrap();
        assert!(files.publish(staged(), target.clone()).await.is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        assert_eq!(
            files.finish(Err(aborted())).await.unwrap_err().code,
            "ssh.transfer_partial"
        );
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
