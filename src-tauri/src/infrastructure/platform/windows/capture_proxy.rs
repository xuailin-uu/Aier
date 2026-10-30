//! WinINet current-user LAN proxy options; never changes WinHTTP or requires elevation.
use crate::{
    error::{AppErrorDto, AppResult},
    modules::api_capture::system_proxy::Settings,
};
use windows::{
    Win32::{
        Foundation::{GlobalFree, HGLOBAL},
        Networking::WinInet::*,
    },
    core::PWSTR,
};
fn failure() -> AppErrorDto {
    AppErrorDto::new(
        "capture.system_proxy_failed",
        "无法读取或更新当前用户系统代理",
    )
}
fn options() -> [INTERNET_PER_CONN_OPTIONW; 4] {
    [
        INTERNET_PER_CONN_FLAGS,
        INTERNET_PER_CONN_PROXY_SERVER,
        INTERNET_PER_CONN_PROXY_BYPASS,
        INTERNET_PER_CONN_AUTOCONFIG_URL,
    ]
    .map(|option| INTERNET_PER_CONN_OPTIONW {
        dwOption: option,
        ..Default::default()
    })
}
fn list(options: &mut [INTERNET_PER_CONN_OPTIONW]) -> INTERNET_PER_CONN_OPTION_LISTW {
    INTERNET_PER_CONN_OPTION_LISTW {
        dwSize: std::mem::size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
        dwOptionCount: options.len() as u32,
        pOptions: options.as_mut_ptr(),
        ..Default::default()
    }
}
pub fn read() -> AppResult<Settings> {
    let mut options = options();
    let mut list = list(&mut options);
    let mut length = list.dwSize;
    // SAFETY: All buffers are valid for this synchronous call. WinINet allocates
    // returned strings with GlobalAlloc; every pointer is freed even on decode errors.
    unsafe {
        let result = InternetQueryOptionW(
            None,
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            Some((&mut list as *mut INTERNET_PER_CONN_OPTION_LISTW).cast()),
            &mut length,
        );
        let mut strings = Vec::with_capacity(3);
        let mut valid = result.is_ok();
        for option in &options[1..] {
            let ptr = option.Value.pszValue;
            if ptr.is_null() {
                strings.push(String::new());
                continue;
            }
            let mut length = 0;
            while length < 16 * 1024 && *ptr.0.add(length) != 0 {
                length += 1;
            }
            if length == 16 * 1024 {
                valid = false;
                strings.push(String::new());
            } else {
                match String::from_utf16(std::slice::from_raw_parts(ptr.0, length)) {
                    Ok(s) => strings.push(s),
                    Err(_) => {
                        valid = false;
                        strings.push(String::new());
                    }
                }
            }
            let _ = GlobalFree(Some(HGLOBAL(ptr.0.cast())));
        }
        if !valid {
            return Err(failure());
        }
        let mut strings = strings.into_iter();
        Ok(Settings {
            flags: options[0].Value.dwValue,
            server: strings.next().unwrap_or_default(),
            bypass: strings.next().unwrap_or_default(),
            pac: strings.next().unwrap_or_default(),
        })
    }
}
pub fn write(settings: &Settings) -> AppResult<()> {
    let mut options = options();
    let mut strings = [&settings.server, &settings.bypass, &settings.pac]
        .map(|s| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>());
    options[0].Value.dwValue = settings.flags;
    for (option, string) in options[1..].iter_mut().zip(&mut strings) {
        option.Value.pszValue = PWSTR(string.as_mut_ptr());
    }
    let list = list(&mut options);
    // SAFETY: The option list and all nul-terminated UTF-16 buffers outlive each
    // synchronous WinINet call. A null connection selects the current user's LAN settings.
    unsafe {
        InternetSetOptionW(
            None,
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            Some((&list as *const INTERNET_PER_CONN_OPTION_LISTW).cast()),
            list.dwSize,
        )
        .map_err(|_| failure())?;
        InternetSetOptionW(None, INTERNET_OPTION_SETTINGS_CHANGED, None, 0)
            .map_err(|_| failure())?;
        InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0).map_err(|_| failure())?;
    }
    Ok(())
}
