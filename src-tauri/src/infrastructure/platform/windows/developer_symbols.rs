//! Capture in the application. Load debug data only in the short-lived copy
//! of this exact executable, before Tauri, the panic hook or plugins start.

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    io::{Read, Write},
    mem::{MaybeUninit, size_of},
    os::windows::ffi::OsStringExt,
    path::Path,
    process::Stdio,
    time::Duration,
};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{
            Diagnostics::{
                Debug::{
                    IMAGE_DEBUG_DIRECTORY, IMAGE_DEBUG_TYPE_CODEVIEW, IMAGE_DIRECTORY_ENTRY_DEBUG,
                    IMAGEHLP_MODULEW64, MAX_SYM_NAME, ReadProcessMemory, RtlCaptureStackBackTrace,
                    SYMBOL_INFO_PACKAGEW, SYMBOL_INFOW, SYMOPT_DEFERRED_LOADS,
                    SYMOPT_DISABLE_SYMSRV_AUTODETECT, SYMOPT_EXACT_SYMBOLS,
                    SYMOPT_FAIL_CRITICAL_ERRORS, SYMOPT_IGNORE_NT_SYMPATH, SYMOPT_NO_PROMPTS,
                    SYMOPT_UNDNAME, SymAddrIncludeInlineTrace, SymCleanup, SymDia, SymExport,
                    SymFromAddrW, SymFromInlineContextW, SymGetModuleInfoW64, SymInitializeW,
                    SymLoadModuleExW, SymPdb, SymQueryInlineTrace, SymSetOptions,
                },
                ToolHelp::{
                    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW,
                    TH32CS_SNAPMODULE,
                },
            },
            LibraryLoader::GetModuleHandleW,
            Memory::{MEM_IMAGE, MEMORY_BASIC_INFORMATION, VirtualQuery},
            SystemInformation::GetSystemDirectoryW,
            SystemServices::{IMAGE_DOS_HEADER, IMAGE_DOS_SIGNATURE, IMAGE_NT_SIGNATURE},
            Threading::{CREATE_NO_WINDOW, GetCurrentProcess},
        },
    },
    core::{GUID, HSTRING, PCWSTR},
};

#[cfg(target_pointer_width = "32")]
use windows::Win32::System::Diagnostics::Debug::IMAGE_NT_HEADERS32 as NtHeaders;
#[cfg(target_pointer_width = "64")]
use windows::Win32::System::Diagnostics::Debug::IMAGE_NT_HEADERS64 as NtHeaders;

use crate::infrastructure::{
    developer_diagnostics::{
        Frame, Frames, RETAINED_EVENTS, ResolvedStacks, STACK_FRAMES, SYMBOL_CHARS,
    },
    process_job::ProcessJob,
};

const HELPER_ARG: &str = "--aier-developer-symbols-v1";
const HELPER_TIMEOUT: Duration = Duration::from_secs(30);
const EXIT_GRACE: Duration = Duration::from_millis(250);
const REAP_TIMEOUT: Duration = Duration::from_secs(1);
// The measured 24-function debug PDB load peaks at 807 MiB. Leave room for
// resolving a full export, but never permit multiple workers or descendants.
const HELPER_COMMIT_LIMIT: usize = 2 * 1024 * 1024 * 1024;
const UNAVAILABLE: &str = "未能读取匹配的本机调试符号";
const BAD_RESULT: &str = "错误栈解析结果无效";
const CLEANUP_FAILED: &str = "无法确认错误栈解析进程已退出";
const UNKNOWN_FRAME: &str = "<未解析>";
// The windows-rs wrapper can be inlined. Cover both layouts, then remove
// the capture implementation by name before applying the old display cap.
const CAPTURE_FRAMES: usize = STACK_FRAMES + 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct CodeView {
    magic: [u8; 4],
    guid: GUID,
    age: u32,
}

#[derive(Clone, Copy)]
struct Image {
    base: usize,
    size: u32,
    image: [u8; 16],
    age: u32,
}

// SAFETY: T must be a plain PE structure whose fields accept any bit pattern.
// Only read this process's mapped headers. A concurrent DLL unload returns an
// error rather than leaving an unchecked pointer to dereference.
unsafe fn header<T: Copy>(address: usize) -> Option<T> {
    let mut value = MaybeUninit::<T>::uninit();
    let mut read = 0;
    // SAFETY: the output is exactly size_of::<T>() writable bytes.
    unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const _,
            value.as_mut_ptr().cast(),
            size_of::<T>(),
            Some(&mut read),
        )
        .ok()?;
        (read == size_of::<T>()).then(|| value.assume_init())
    }
}

fn image_at(base: usize) -> Option<Image> {
    // SAFETY: the DOS, NT, debug directory and CodeView structures below
    // contain only integers, GUID bytes and integer newtypes.
    let dos: IMAGE_DOS_HEADER = unsafe { header(base) }?;
    if dos.e_magic != IMAGE_DOS_SIGNATURE {
        return None;
    }
    let nt: NtHeaders = unsafe { header(base.checked_add(dos.e_lfanew.try_into().ok()?)?) }?;
    if nt.Signature != IMAGE_NT_SIGNATURE {
        return None;
    }
    let size = nt.OptionalHeader.SizeOfImage;
    let debug = nt.OptionalHeader.DataDirectory[usize::from(IMAGE_DIRECTORY_ENTRY_DEBUG.0)];
    if debug.VirtualAddress.checked_add(debug.Size)? > size {
        return None;
    }
    let table = base.checked_add(debug.VirtualAddress as usize)?;
    for i in 0..debug.Size as usize / size_of::<IMAGE_DEBUG_DIRECTORY>() {
        let entry: IMAGE_DEBUG_DIRECTORY =
            unsafe { header(table.checked_add(i * size_of::<IMAGE_DEBUG_DIRECTORY>())?) }?;
        if entry.Type != IMAGE_DEBUG_TYPE_CODEVIEW
            || entry.SizeOfData < size_of::<CodeView>() as u32
            || entry.AddressOfRawData.checked_add(entry.SizeOfData)? > size
        {
            continue;
        }
        let cv: CodeView = unsafe { header(base.checked_add(entry.AddressOfRawData as usize)?) }?;
        if cv.magic == *b"RSDS" {
            return Some(Image {
                base,
                size,
                image: cv.guid.to_u128().to_be_bytes(),
                age: cv.age,
            });
        }
    }
    None
}

#[inline(never)]
pub(crate) fn capture() -> Frames {
    let mut addresses = [std::ptr::null_mut(); CAPTURE_FRAMES];
    // SAFETY: the API writes only into this bounded array. No symbol API,
    // loader lock, path lookup, COM or disk access is needed by the hook.
    let count = unsafe { RtlCaptureStackBackTrace(1, &mut addresses, None) };
    let mut previous: Option<Image> = None;
    addresses[..usize::from(count)]
        .iter()
        .map(|pc| {
            // A return PC identifies the next instruction. Resolve inside the call.
            let pc = (*pc as usize).checked_sub(1)?;
            let image = if let Some(image) =
                previous.filter(|image| pc.wrapping_sub(image.base) < image.size as usize)
            {
                image
            } else {
                let mut info = MEMORY_BASIC_INFORMATION::default();
                // SAFETY: the address is only queried and the output buffer is sized.
                if unsafe {
                    VirtualQuery(
                        Some(pc as *const _),
                        &mut info,
                        size_of::<MEMORY_BASIC_INFORMATION>(),
                    )
                } == 0
                    || info.Type != MEM_IMAGE
                {
                    return None;
                }
                let image = image_at(info.AllocationBase as usize)?;
                previous = Some(image);
                image
            };
            let offset = u32::try_from(pc.checked_sub(image.base)?).ok()?;
            (offset < image.size).then_some(Frame {
                image: image.image,
                age: image.age,
                offset,
            })
        })
        .collect()
}

pub(crate) async fn resolve(
    frames: Vec<Frames>,
    cancel: &CancellationToken,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> ResolvedStacks {
    let runtime = tokio::runtime::Handle::current();
    let cancel = cancel.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        runtime.block_on(run_helper(frames, &cancel))
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

async fn run_helper(frames: Vec<Frames>, cancel: &CancellationToken) -> ResolvedStacks {
    if cancel.is_cancelled() {
        return Err("错误栈解析已取消");
    }
    let exe = std::env::current_exe().map_err(|_| UNAVAILABLE)?;
    let request: Vec<_> = frames.iter().map(|stack| stack.as_ref()).collect();
    let input = serde_json::to_vec(&request).map_err(|_| BAD_RESULT)?;
    // Only a fixed switch is on the command line. No paths, addresses,
    // environment-provided symbol stores or arguments supplied by the UI.
    let mut child = tokio::process::Command::new(&exe)
        .arg(HELPER_ARG)
        .current_dir(exe.parent().ok_or(UNAVAILABLE)?)
        .env_remove("_NT_SYMBOL_PATH")
        .env_remove("_NT_ALTERNATE_SYMBOL_PATH")
        .env_remove("_NT_ALT_SYMBOL_PATH")
        .env_remove("_NT_EXECUTABLE_IMAGE_PATH")
        .env("RUST_BACKTRACE", "0")
        .env("RUST_LIB_BACKTRACE", "0")
        .creation_flags(CREATE_NO_WINDOW.0)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| UNAVAILABLE)?;
    // The child waits for stdin EOF before loading anything. No data is sent
    // until the private kill-on-close job has accepted this exact process.
    let job = match ProcessJob::attach_with_budget(child.id(), Some(HELPER_COMMIT_LIMIT)) {
        Ok(job) => job,
        Err(_) => {
            let _ = child.start_kill();
            tokio::time::timeout(REAP_TIMEOUT, child.wait())
                .await
                .map_err(|_| CLEANUP_FAILED)?
                .map_err(|_| CLEANUP_FAILED)?;
            return Err(UNAVAILABLE);
        }
    };
    let exchange = async {
        let mut stdin = child.stdin.take().ok_or(UNAVAILABLE)?;
        let stdout = child.stdout.take().ok_or(UNAVAILABLE)?;
        stdin.write_all(&input).await.map_err(|_| UNAVAILABLE)?;
        drop(stdin);
        // One Unicode scalar needs at most four bytes or a six-byte JSON escape.
        let output_limit = request.len() * (STACK_FRAMES * (6 * SYMBOL_CHARS + 3) + 8) + 2;
        let mut output = Vec::new();
        stdout
            .take(output_limit as u64 + 1)
            .read_to_end(&mut output)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if output.len() > output_limit {
            return Err(BAD_RESULT);
        }
        let status = child.wait().await.map_err(|_| UNAVAILABLE)?;
        if !status.success() {
            return Err(UNAVAILABLE);
        }
        let stacks: Vec<Option<Vec<String>>> =
            serde_json::from_slice(&output).map_err(|_| BAD_RESULT)?;
        if stacks.len() != request.len()
            || stacks.iter().flatten().any(|stack| {
                stack.len() > STACK_FRAMES || stack.iter().any(|symbol| !safe_symbol(symbol))
            })
        {
            return Err(BAD_RESULT);
        }
        Ok(stacks)
    };
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("错误栈解析已取消"),
        result = tokio::time::timeout(HELPER_TIMEOUT, exchange) => result.unwrap_or(Err("错误栈解析超时")),
    };
    if result.is_err()
        && !matches!(
            tokio::time::timeout(EXIT_GRACE, child.wait()).await,
            Ok(Ok(_))
        )
    {
        job.terminate_and_wait(REAP_TIMEOUT)
            .map_err(|_| CLEANUP_FAILED)?;
        tokio::time::timeout(REAP_TIMEOUT, child.wait())
            .await
            .map_err(|_| CLEANUP_FAILED)?
            .map_err(|_| CLEANUP_FAILED)?;
    }
    result
}

pub fn run_symbol_helper_if_requested() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(HELPER_ARG)) {
        return false;
    }
    if args.next().is_some() || helper_main().is_none() {
        std::process::exit(1);
    }
    true
}

fn helper_main() -> Option<()> {
    // A Frame encodes 16 decimal bytes, two u32s and fixed JSON field names.
    const MAX_REQUEST: usize = RETAINED_EVENTS * (CAPTURE_FRAMES * 128 + 3) + 2;
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_REQUEST as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_REQUEST {
        return None;
    }
    let stacks: Vec<Vec<Option<Frame>>> = serde_json::from_slice(&bytes).ok()?;
    if stacks.is_empty()
        || stacks.len() > RETAINED_EVENTS
        || stacks
            .iter()
            .any(|stack| stack.is_empty() || stack.len() > CAPTURE_FRAMES)
    {
        return None;
    }
    let symbols = Symbols::open(&stacks)?;
    let output: Vec<_> = stacks.iter().map(|stack| symbols.stack(stack)).collect();
    drop(symbols);
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &output).ok()?;
    stdout.flush().ok()
}

fn safe_symbol(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= SYMBOL_CHARS
        && !name.contains(['/', '\\', '"'])
        && !name.contains("0x")
        && !name.chars().any(char::is_control)
}

struct Symbols {
    process: HANDLE,
    main: usize,
    modules: HashMap<([u8; 16], u32), Image>,
}

impl Drop for Symbols {
    fn drop(&mut self) {
        // SAFETY: only this single-threaded helper owns this DbgHelp session.
        let _ = unsafe { SymCleanup(self.process) };
    }
}

impl Symbols {
    fn open(stacks: &[Vec<Option<Frame>>]) -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let directory = exe.parent()?;
        let search = HSTRING::from(directory.as_os_str());
        // SAFETY: the pseudo handle and main image remain valid until exit.
        let process = unsafe { GetCurrentProcess() };
        let main = unsafe { GetModuleHandleW(PCWSTR::null()).ok()? }.0 as usize;
        // SAFETY: DbgHelp is confined to the helper. The explicit local search
        // root and exact match prohibit symbol-server and mismatched PDB use.
        unsafe {
            SymSetOptions(
                SYMOPT_DEFERRED_LOADS
                    | SYMOPT_UNDNAME
                    | SYMOPT_FAIL_CRITICAL_ERRORS
                    | SYMOPT_NO_PROMPTS
                    | SYMOPT_IGNORE_NT_SYMPATH
                    | SYMOPT_DISABLE_SYMSRV_AUTODETECT
                    | SYMOPT_EXACT_SYMBOLS,
            );
            SymInitializeW(process, &search, false).ok()?;
        }
        let mut symbols = Self {
            process,
            main,
            modules: HashMap::new(),
        };
        let mut system = [0; 261];
        // SAFETY: the system writes at most the supplied slice's length.
        let n = unsafe { GetSystemDirectoryW(Some(&mut system)) } as usize;
        let system = OsString::from_wide(system.get(..n)?);
        // SAFETY: this enumerates only the helper's own loaded images.
        let snapshot =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, std::process::id()) }.ok()?;
        let mut module = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: snapshot is held until enumeration ends and module is initialized.
        let mut item = unsafe { Module32FirstW(snapshot, &mut module) };
        while item.is_ok() {
            let base = module.modBaseAddr as usize;
            if let Some(image) = image_at(base)
                && stacks
                    .iter()
                    .flatten()
                    .flatten()
                    .any(|frame| frame.image == image.image && frame.age == image.age)
            {
                let path = &module.szExePath[..module
                    .szExePath
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(module.szExePath.len())];
                let path = OsString::from_wide(path);
                if base == main {
                    symbols.load(image, &exe);
                } else if Path::new(&path).parent() == Some(Path::new(&system)) {
                    symbols.load(image, Path::new(&path));
                }
            }
            // SAFETY: same live snapshot and correctly sized output as above.
            item = unsafe { Module32NextW(snapshot, &mut module) };
        }
        // SAFETY: this is the sole owned reference to the completed snapshot.
        let _ = unsafe { CloseHandle(snapshot) };
        Some(symbols)
    }

    fn load(&mut self, image: Image, path: &Path) {
        let path = HSTRING::from(path.as_os_str());
        // SAFETY: only the helper's executable and already loaded system images
        // are registered. No path or module name comes from the request.
        let base = unsafe {
            SymLoadModuleExW(
                self.process,
                None,
                &path,
                PCWSTR::null(),
                image.base as u64,
                image.size,
                None,
                None,
            )
        };
        if base == image.base as u64 {
            self.modules.insert((image.image, image.age), image);
        }
    }

    fn stack(&self, stack: &[Option<Frame>]) -> Option<Vec<String>> {
        let mut names = Vec::new();
        let mut matched_main = false;
        for frame in stack {
            let Some((image, pc)) = frame.and_then(|frame| {
                let image = self.modules.get(&(frame.image, frame.age))?;
                (frame.offset < image.size)
                    .then_some((image, image.base as u64 + u64::from(frame.offset)))
            }) else {
                names.push(UNKNOWN_FRAME.to_owned());
                continue;
            };
            // A name lookup triggers deferred loading. Reject the result until
            // the exact GUID and Age have been checked against the captured PE.
            let name = self.name(pc, None);
            let mut module = IMAGEHLP_MODULEW64 {
                SizeOfStruct: size_of::<IMAGEHLP_MODULEW64>() as u32,
                ..Default::default()
            };
            // SAFETY: the initialized output describes this address in our own session.
            let loaded = unsafe { SymGetModuleInfoW64(self.process, pc, &mut module) }.is_ok();
            let pdb = (module.SymType == SymPdb || module.SymType == SymDia)
                && !module.PdbUnmatched.as_bool()
                && module.PdbSig70.to_u128().to_be_bytes() == image.image
                && module.PdbAge == image.age;
            if !loaded || !(pdb || image.base != self.main && module.SymType == SymExport) {
                names.push(UNKNOWN_FRAME.to_owned());
                continue;
            }
            if name
                .as_ref()
                .is_some_and(|s| s.ends_with("::developer_symbols::capture"))
            {
                continue;
            }
            matched_main |= image.base == self.main && name.is_some();
            // SAFETY: lookup is restricted to the verified local module. The
            // returned contexts correspond to inlined calls at this same PC.
            let count = unsafe { SymAddrIncludeInlineTrace(self.process, pc) };
            let mut context = 0;
            let mut index = 0;
            if count > 0
                && unsafe {
                    SymQueryInlineTrace(self.process, pc, 0, pc, pc, &mut context, &mut index)
                }
                .is_ok()
            {
                for slot in 0..count.min(STACK_FRAMES as u32) {
                    if let Some(symbol) = self.name(pc, context.checked_add(slot)) {
                        names.push(symbol);
                    }
                }
            }
            names.push(name.unwrap_or_else(|| UNKNOWN_FRAME.to_owned()));
            if names.len() >= STACK_FRAMES {
                break;
            }
        }
        names.truncate(STACK_FRAMES);
        matched_main.then_some(names)
    }

    fn name(&self, pc: u64, inline: Option<u32>) -> Option<String> {
        let mut buffer = SYMBOL_INFO_PACKAGEW::default();
        buffer.si.SizeOfStruct = size_of::<SYMBOL_INFOW>() as u32;
        buffer.si.MaxNameLen = MAX_SYM_NAME;
        // SAFETY: the SDK's package includes the variable-length name storage.
        unsafe {
            match inline {
                Some(context) => {
                    SymFromInlineContextW(self.process, pc, context, None, &mut buffer.si)
                }
                None => SymFromAddrW(self.process, pc, None, &mut buffer.si),
            }
            .ok()?;
        }
        if buffer.si.NameLen >= MAX_SYM_NAME {
            return None;
        }
        // SAFETY: the returned length was checked against the package capacity.
        let chars = unsafe {
            std::slice::from_raw_parts(buffer.si.Name.as_ptr(), buffer.si.NameLen as usize)
        };
        let symbol = String::from_utf16(chars).ok()?;
        let name: String = format!("{:#}", rustc_demangle::demangle(&symbol))
            .chars()
            .take(SYMBOL_CHARS)
            .collect();
        safe_symbol(&name).then_some(name)
    }
}
