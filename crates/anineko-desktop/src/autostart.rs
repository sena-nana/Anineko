//! Windows HKCU Run auto-start registration (`--minimized` support) with cross-platform stub.

use std::path::Path;

/// Formats the HKCU `Run` command line string for `exe`, appending `--minimized` when enabled.
#[must_use]
pub fn format_autostart_command(exe: &Path, start_minimized: bool) -> String {
    let quoted = format!("\"{}\"", exe.display());
    if start_minimized {
        format!("{quoted} --minimized")
    } else {
        quoted
    }
}

/// Synchronizes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Anineko` with user settings.
#[cfg(windows)]
pub fn sync_autostart_registry(enabled: bool, start_minimized: bool) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "Anineko";

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (run_key, _) = hkcu
        .create_subkey(RUN_SUBKEY)
        .map_err(|err| format!("打开开机启动注册表项失败: {err}"))?;

    if enabled {
        let exe =
            std::env::current_exe().map_err(|err| format!("获取当前可执行文件路径失败: {err}"))?;
        let cmd = format_autostart_command(&exe, start_minimized);
        run_key
            .set_value(VALUE_NAME, &cmd)
            .map_err(|err| format!("写入开机启动项失败: {err}"))?;
    } else if let Err(err) = run_key.delete_value(VALUE_NAME)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!("移除开机启动项失败: {err}"));
    }
    Ok(())
}

/// Non-Windows stub returning `Ok(())`.
#[cfg(not(windows))]
pub fn sync_autostart_registry(_enabled: bool, _start_minimized: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::format_autostart_command;
    use std::path::Path;

    #[test]
    fn formats_quoted_autostart_command_with_optional_minimized_flag() {
        let exe = Path::new(r"C:\Program Files\Anineko\anineko-desktop.exe");
        assert_eq!(
            format_autostart_command(exe, false),
            r#""C:\Program Files\Anineko\anineko-desktop.exe""#
        );
        assert_eq!(
            format_autostart_command(exe, true),
            r#""C:\Program Files\Anineko\anineko-desktop.exe" --minimized"#
        );
    }
}
