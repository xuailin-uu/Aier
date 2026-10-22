//! Resolve the fixed legacy shell beside the registered local MongoDB service.
use std::path::PathBuf;

pub fn legacy_mongo_shell() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::{
            RegKey,
            enums::{HKEY_LOCAL_MACHINE, KEY_READ},
        };
        let service = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Services\MongoDB", KEY_READ)
            .ok()?;
        let image: String = service.get_value("ImagePath").ok()?;
        let image = image.trim();
        // Only a quoted executable or one whitespace-free executable is accepted;
        // this is not a general command-line parser and never executes ImagePath.
        let executable = if let Some(quoted) = image.strip_prefix('"') {
            quoted.split_once('"')?.0
        } else {
            image.split_whitespace().next()?
        };
        let path = PathBuf::from(executable);
        if !path.is_absolute()
            || !path
                .file_name()?
                .to_str()?
                .eq_ignore_ascii_case("mongod.exe")
        {
            return None;
        }
        let candidate = path.parent()?.join("mongo.exe");
        candidate.is_file().then_some(candidate)
    }
    #[cfg(not(windows))]
    {
        None
    }
}
