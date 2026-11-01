use crate::{error::AppResult, modules::api_collections::domain::error};
use parking_lot::Mutex;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE},
    System::{
        IO::CancelSynchronousIo,
        Threading::{GetCurrentProcess, GetCurrentThread},
    },
};

#[derive(Default)]
struct Inner {
    requested: AtomicBool,
    thread: Mutex<Option<OwnedHandle>>,
}
#[derive(Clone, Default)]
pub(crate) struct FileIoCancellation {
    inner: Arc<Inner>,
}
pub(crate) struct FileIoScope {
    inner: Arc<Inner>,
}
impl FileIoCancellation {
    pub(crate) fn is_cancelled(&self) -> bool {
        self.inner.requested.load(Ordering::Acquire)
    }
    pub(crate) fn cancel(&self) {
        self.inner.requested.store(true, Ordering::Release);
        let thread = self.inner.thread.lock();
        if let Some(thread) = thread.as_ref() {
            // SAFETY: the mutex keeps the duplicate live and prevents unbinding
            // while cancellation is sent. This API requests cancellation; the
            // execution's join barrier separately waits for actual completion.
            let _ = unsafe { CancelSynchronousIo(HANDLE(thread.as_raw_handle())) };
        }
    }
    pub(crate) fn bind_current_thread(&self) -> AppResult<FileIoScope> {
        let mut duplicate = HANDLE::default();
        // SAFETY: process/thread pseudo-handles are valid for this call and must
        // not be closed. DuplicateHandle initializes one independently owned handle.
        unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                GetCurrentThread(),
                GetCurrentProcess(),
                &mut duplicate,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )
        }
        .map_err(|_| error("file_worker_failed", "无法登记文件操作的取消句柄"))?;
        // SAFETY: ownership of exactly this successful duplicate is transferred once.
        let handle = unsafe { OwnedHandle::from_raw_handle(duplicate.0) };
        let mut slot = self.inner.thread.lock();
        if slot.is_some() {
            return Err(error("file_worker_failed", "文件操作已绑定工作线程"));
        }
        *slot = Some(handle);
        drop(slot);
        if self.is_cancelled() {
            self.cancel();
        }
        Ok(FileIoScope {
            inner: self.inner.clone(),
        })
    }
}
impl Drop for FileIoScope {
    fn drop(&mut self) {
        // Clear before returning a pooled blocking thread: a late cancellation
        // must never target unrelated work subsequently scheduled on that thread.
        self.inner.thread.lock().take();
    }
}
