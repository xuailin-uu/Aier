use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[cfg(feature = "desktop")]
const LOG_FILE_NAME: &str = "web-search-performance.log";
#[cfg(feature = "desktop")]
const MAX_LOG_FILE_BYTES: u64 = 10 * 1024 * 1024;
#[cfg(feature = "desktop")]
const RETAINED_LOG_FILES: usize = 5;

fn should_write_to_file(target: &str) -> bool {
    matches!(
        target,
        "web_search::performance"
            | "file_browser::performance"
            | "mcp_market::performance"
            | "app::logging"
            | "ai_agent::diagnostics"
    )
}

struct SizeRotatingLogWriter {
    directory: PathBuf,
    file_name: String,
    file: Option<File>,
    bytes_written: u64,
    max_file_bytes: u64,
    retained_files: usize,
}

impl SizeRotatingLogWriter {
    fn new(
        directory: &Path,
        file_name: &str,
        max_file_bytes: u64,
        retained_files: usize,
    ) -> io::Result<Self> {
        if max_file_bytes == 0 || retained_files == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "log file budgets must be positive",
            ));
        }
        fs::create_dir_all(directory)?;
        let mut writer = Self {
            directory: directory.to_path_buf(),
            file_name: file_name.to_string(),
            file: None,
            bytes_written: 0,
            max_file_bytes,
            retained_files,
        };
        let current_path = writer.generation_path(0);
        if current_path
            .metadata()
            .map(|metadata| metadata.len() >= max_file_bytes)
            .unwrap_or(false)
        {
            writer.rotate()?;
        } else {
            writer.open_current(true)?;
        }
        Ok(writer)
    }

    fn generation_path(&self, generation: usize) -> PathBuf {
        if generation == 0 {
            self.directory.join(&self.file_name)
        } else {
            self.directory
                .join(format!("{}.{}", self.file_name, generation))
        }
    }

    fn open_current(&mut self, append: bool) -> io::Result<()> {
        let path = self.generation_path(0);
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(&path)?;
        self.bytes_written = if append { file.metadata()?.len() } else { 0 };
        self.file = Some(file);
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        let oldest = self.generation_path(self.retained_files.saturating_sub(1));
        if oldest.exists() {
            fs::remove_file(&oldest)?;
        }
        for generation in (1..self.retained_files).rev() {
            let source = self.generation_path(generation - 1);
            if !source.exists() {
                continue;
            }
            let destination = self.generation_path(generation);
            fs::rename(source, destination)?;
        }
        self.open_current(false)
    }
}

impl Write for SizeRotatingLogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let incoming_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let fits_in_one_file = incoming_bytes <= self.max_file_bytes;
        if self.bytes_written >= self.max_file_bytes
            || (self.bytes_written > 0
                && fits_in_one_file
                && self.bytes_written.saturating_add(incoming_bytes) > self.max_file_bytes)
        {
            self.rotate()?;
        }
        let remaining = self.max_file_bytes.saturating_sub(self.bytes_written);
        let writable = usize::try_from(remaining)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let written = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("log file is not open"))?
            .write(&bytes[..writable])?;
        self.bytes_written = self
            .bytes_written
            .saturating_add(u64::try_from(written).unwrap_or(u64::MAX));
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("log file is not open"))?
            .flush()
    }
}

#[cfg(feature = "desktop")]
struct ImmediateStderr;

#[cfg(feature = "desktop")]
impl Write for ImmediateStderr {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut stderr = io::stderr().lock();
        let written = stderr.write(bytes)?;
        stderr.flush()?;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stderr().lock().flush()
    }
}

#[cfg(feature = "desktop")]
pub struct LogRuntime {
    worker_guard: parking_lot::Mutex<Option<tracing_appender::non_blocking::WorkerGuard>>,
    dropped_lines: tracing_appender::non_blocking::ErrorCounter,
}

#[cfg(feature = "desktop")]
impl Drop for LogRuntime {
    fn drop(&mut self) {
        let dropped = self.dropped_lines.dropped_lines();
        if dropped > 0 {
            eprintln!("logging queue dropped {dropped} lines");
        }
        self.worker_guard.get_mut().take();
    }
}

#[cfg(feature = "desktop")]
pub fn initialize(log_directory: &Path) -> Option<LogRuntime> {
    use tracing_subscriber::fmt::writer::MakeWriterExt as _;

    let file_writer = match SizeRotatingLogWriter::new(
        log_directory,
        LOG_FILE_NAME,
        MAX_LOG_FILE_BYTES,
        RETAINED_LOG_FILES,
    ) {
        Ok(writer) => writer,
        Err(error) => {
            initialize_stderr_only();
            eprintln!("failed to initialize file logging: {error}");
            return None;
        }
    };
    let (non_blocking, worker_guard) =
        tracing_appender::non_blocking::NonBlockingBuilder::default()
            .buffered_lines_limit(1_024)
            .lossy(true)
            .thread_name("tools-desktop-logging")
            .finish(file_writer);
    let dropped_lines = non_blocking.error_counter();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    if let Err(error) = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_writer(
            non_blocking
                .with_filter(|metadata| should_write_to_file(metadata.target()))
                .and(|| ImmediateStderr),
        )
        .with_ansi(false)
        .compact()
        .try_init()
    {
        eprintln!("failed to initialize tracing subscriber: {error}");
        return None;
    }
    tracing::info!(
        target: "app::logging",
        log_directory = %log_directory.display(),
        file_name = LOG_FILE_NAME,
        max_file_bytes = MAX_LOG_FILE_BYTES,
        retained_files = RETAINED_LOG_FILES,
        queue_lines = 1_024,
        "file logging initialized"
    );
    Some(LogRuntime {
        worker_guard: parking_lot::Mutex::new(Some(worker_guard)),
        dropped_lines,
    })
}

#[cfg(feature = "desktop")]
fn initialize_stderr_only() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_writer(|| ImmediateStderr)
        .with_ansi(false)
        .compact()
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_the_size_limit_and_bounds_retention() {
        let directory = tempfile::tempdir().expect("tempdir");
        let mut writer =
            SizeRotatingLogWriter::new(directory.path(), "test.log", 16, 3).expect("writer");
        writer
            .write_all(b"0123456789abcdefghijklmnopqrstuvwxyz")
            .expect("write logs");
        writer.flush().expect("flush logs");

        let files = fs::read_dir(directory.path())
            .expect("read log directory")
            .collect::<Result<Vec<_>, _>>()
            .expect("read log files");
        assert_eq!(files.len(), 3);
        assert!(files.iter().all(|entry| {
            entry
                .metadata()
                .map(|metadata| metadata.len() <= 16)
                .unwrap_or(false)
        }));
        assert!(directory.path().join("test.log").exists());
        assert!(directory.path().join("test.log.1").exists());
        assert!(directory.path().join("test.log.2").exists());
    }

    #[test]
    fn rotates_before_a_log_line_that_fits_in_one_file() {
        let directory = tempfile::tempdir().expect("tempdir");
        let mut writer =
            SizeRotatingLogWriter::new(directory.path(), "test.log", 16, 3).expect("writer");
        writer.write_all(b"first-line\n").expect("first line");
        writer.write_all(b"second-line\n").expect("second line");
        writer.flush().expect("flush logs");

        let current = fs::read_to_string(directory.path().join("test.log")).expect("current log");
        let previous =
            fs::read_to_string(directory.path().join("test.log.1")).expect("previous log");
        assert_eq!(current, "second-line\n");
        assert_eq!(previous, "first-line\n");
    }

    #[test]
    fn file_target_filter_excludes_general_ai_request_logs() {
        assert!(should_write_to_file("web_search::performance"));
        assert!(should_write_to_file("file_browser::performance"));
        assert!(should_write_to_file("app::logging"));
        assert!(should_write_to_file("mcp_market::performance"));
        assert!(should_write_to_file("ai_agent::diagnostics"));
        assert!(!should_write_to_file("ai::request"));
        assert!(!should_write_to_file("web_search::provider_response"));
    }
}
