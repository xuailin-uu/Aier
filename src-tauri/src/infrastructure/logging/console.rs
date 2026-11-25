use std::{
    io::{self, Write},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::Duration,
};

// Console copies are best effort. A selected console or a full redirected pipe
// must not backpressure a tracing caller or the separate rotating file writer.
const QUEUE_LINES: usize = 128;
const MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Clone, Default)]
pub(super) struct ConsoleWriter(Weak<SyncSender<Box<[u8]>>>);

impl Write for ConsoleWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() <= MAX_LINE_BYTES
            && let Some(sender) = self.0.upgrade()
        {
            let _ = sender.try_send(bytes.into());
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) struct ConsoleWorker {
    sender: Option<Arc<SyncSender<Box<[u8]>>>>,
    stopping: Arc<AtomicBool>,
    finished: parking_lot::Mutex<mpsc::Receiver<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ConsoleWorker {
    pub(super) fn stderr() -> Option<(ConsoleWriter, Self)> {
        let sink = io::stderr();
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            let handle = sink.as_raw_handle();
            if handle.is_null() || handle as isize == -1 {
                return None;
            }
        }
        Self::start(sink).ok()
    }

    fn start(mut sink: impl Write + Send + 'static) -> io::Result<(ConsoleWriter, Self)> {
        let (tx, rx) = mpsc::sync_channel::<Box<[u8]>>(QUEUE_LINES);
        let sender = Arc::new(tx);
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let (done, finished) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("tools-desktop-stderr".into())
            .spawn(move || {
                for line in rx {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    if sink.write_all(&line).and_then(|()| sink.flush()).is_err() {
                        break;
                    }
                }
                let _ = done.send(());
            })?;
        Ok((
            ConsoleWriter(Arc::downgrade(&sender)),
            Self {
                sender: Some(sender),
                stopping,
                finished: parking_lot::Mutex::new(finished),
                thread: Some(thread),
            },
        ))
    }
}

impl Drop for ConsoleWorker {
    fn drop(&mut self) {
        self.sender.take();
        let Some(thread) = self.thread.take() else {
            return;
        };
        let done = self.finished.get_mut();
        if matches!(
            done.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            self.stopping.store(true, Ordering::Release);
            // A write may begin just after a cancellation attempt. Retry only
            // during this bounded shutdown window, on this worker's own handle.
            for _ in 0..10 {
                #[cfg(windows)]
                {
                    use std::os::windows::io::AsRawHandle;
                    use windows::Win32::{Foundation::HANDLE, System::IO::CancelSynchronousIo};
                    // SAFETY: the owned JoinHandle keeps this dedicated writer thread valid.
                    let _ = unsafe { CancelSynchronousIo(HANDLE(thread.as_raw_handle())) };
                }
                if !matches!(
                    done.recv_timeout(Duration::from_millis(50)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    let _ = thread.join();
                    return;
                }
            }
            return;
        }
        let _ = thread.join();
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn shutdown_reaps_the_writer_while_the_pipe_reader_is_stalled() {
        struct PipeSink(io::PipeWriter, mpsc::Sender<()>);
        impl Write for PipeSink {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                let _ = self.1.send(());
                self.0.write(buf)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }
        let (_reader, pipe) = io::pipe().unwrap();
        let (attempted, writing) = mpsc::channel();
        let (mut writer, guard) = ConsoleWorker::start(PipeSink(pipe, attempted)).unwrap();
        let lifetime = Arc::downgrade(&guard.stopping);
        let line = vec![b'x'; MAX_LINE_BYTES];
        for _ in 0..QUEUE_LINES + 2 {
            writer.write_all(&line).unwrap();
        }
        writing.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(guard);
        assert!(lifetime.upgrade().is_none(), "console worker still alive");
    }
}
