//! Console autostart ("自动启动程序" toggle).
//!
//! Windows: HKCU\Software\Microsoft\Windows\CurrentVersion\Run value
//! `StrataConsole` = `"<exe>" --tray` (no PowerShell, no .lnk).
//! Elsewhere: best-effort XDG autostart .desktop file.

#[cfg(windows)]
pub fn set_console_autostart(on: bool) -> Result<(), String> {
    use winreg::enums::*;
    use winreg::RegKey;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            KEY_ALL_ACCESS,
        )
        .map_err(|e| format!("open Run key: {e}"))?;
    if on {
        let value = format!("\"{}\" --tray", exe.display());
        key.set_value("StrataConsole", &value)
            .map_err(|e| format!("set Run value: {e}"))?;
    } else {
        // ignore "not found" — already off
        let _ = key.delete_value("StrataConsole");
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_console_autostart(on: bool) -> Result<(), String> {
    let home = std::env::var("HOME").map_err(|_| "HOME not set".to_string())?;
    let dir = std::path::PathBuf::from(home).join(".config").join("autostart");
    let file = dir.join("strata-console.desktop");
    if on {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let body = format!(
            "[Desktop Entry]\nType=Application\nName=Strata Console\nExec=\"{}\" --tray\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        std::fs::write(&file, body).map_err(|e| e.to_string())?;
    } else if file.exists() {
        let _ = std::fs::remove_file(&file);
    }
    Ok(())
}