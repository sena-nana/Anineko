//! Hand-offs to the operating system shell: folders in the file manager, links in the browser.

use std::path::Path;

/// Opens a directory in the OS file manager, or reveals a specific file when `raw_path` is a file.
pub(super) fn open_local_path_in_explorer(raw_path: &str) -> Result<(), String> {
    let trimmed = raw_path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return Err("路径为空".into());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("路径包含非法控制字符".into());
    }
    let path = Path::new(trimmed);
    let target = if path.is_file() {
        (true, path.to_path_buf())
    } else if path.is_dir() {
        (false, path.to_path_buf())
    } else if let Some(parent) = path.parent().filter(|p| p.is_dir()) {
        (false, parent.to_path_buf())
    } else {
        return Err(format!("目标路径不存在：{trimmed}"));
    };

    #[cfg(windows)]
    {
        if target.0 {
            use std::os::windows::process::CommandExt;
            let sanitized = target.1.to_string_lossy().replace('"', "");
            std::process::Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{sanitized}\""))
                .spawn()
                .map_err(|e| format!("无法启动资源管理器：{e}"))?;
            return Ok(());
        }
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{PCWSTR, w};

        let wide: Vec<u16> = OsStr::new(target.1.as_os_str())
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated UTF-16 and lives across the synchronous ShellExecuteW call.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if (result.0 as isize) <= 32 {
            return Err(format!("ShellExecuteW 返回错误码 {}", result.0 as isize));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        Err("当前平台暂不支持打开本地文件夹".into())
    }
}

/// Strictly validates an HTTPS URL and launches it in the OS default browser.
pub(super) fn open_external_https_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return Err("仅允许打开安全的 https:// 链接".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("链接包含非法控制字符".into());
    }
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{PCWSTR, w};

        let wide: Vec<u16> = OsStr::new(trimmed)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is NUL-terminated UTF-16 and lives across the synchronous ShellExecuteW call.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if (result.0 as isize) <= 32 {
            return Err(format!("ShellExecuteW 返回错误码 {}", result.0 as isize));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(format!("当前平台不支持直接打开浏览器：{trimmed}"))
    }
}
