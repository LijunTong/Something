// 开机启动：写 HKCU\...\CurrentVersion\Run，与 旧版
// app.setLoginItemSettings 落的是同一处系统事实源（用户级，不需要管理员权限）。
//
// 不引入第三方 crate：windows-sys 已有，直接调 advapi32 的 RegGetValueW /
// RegSetValueExW / RegDeleteValueW。命令行带 --autostart，主窗口启动时据此不进前置。
//
// macOS：写 ~/Library/LaunchAgents/com.something.desktop.plist（RunAtLoad + --autostart），
// 同样只在登录时拉起应用、不弹主窗口。

#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

#[cfg(windows)]
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ,
};

#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 我们自己的值名。
#[cfg(windows)]
const VALUE_NAME: &str = "Something";
/// 旧 旧版用 appId 当值名（注册表里实测就是这一条）。
/// 升级后如果留着它，开机时会把旧 exe 拉起来，所以读的时候算「已启用」、写的时候顺手删掉。
#[cfg(windows)]
const LEGACY_NAME: &str = "com.something.jijianshi";

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

/// 写进注册表的命令行：带引号的可执行文件路径 + --autostart。
#[cfg(windows)]
pub fn command_line() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!("\"{}\" --autostart", exe.display())
}

/// 读一个值的字符串内容；不存在返回 None。
#[cfg(windows)]
fn read_value(name: &str) -> Option<String> {
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let sub = wide(RUN_KEY);
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0 {
            return None;
        }
        let name = wide(name);
        let mut size: u32 = 0;
        let probe = RegGetValueW(
            hkey,
            std::ptr::null(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        );
        if probe != 0 || size <= 2 {
            RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (size as usize + 1) / 2];
        let mut size2 = size;
        let rc = RegGetValueW(
            hkey,
            std::ptr::null(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut std::ffi::c_void,
            &mut size2,
        );
        RegCloseKey(hkey);
        if rc != 0 {
            return None;
        }
        let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

#[cfg(windows)]
fn delete_value(name: &str) {
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let sub = wide(RUN_KEY);
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) == 0 {
            let name = wide(name);
            // 不存在时返回 ERROR_FILE_NOT_FOUND(2)，忽略即可
            RegDeleteValueW(hkey, name.as_ptr());
            RegCloseKey(hkey);
        }
    }
}

/// 旧 旧版留下的启动项：迁移成新的值名，保住用户原本「开机启动」的意图。
pub fn migrate_legacy() {
    #[cfg(windows)]
    {
        if read_value(LEGACY_NAME).is_some() {
            let cmd = command_line();
            if set_value(&cmd).is_ok() {
                delete_value(LEGACY_NAME);
                eprintln!("[autostart] 已把旧 旧版 启动项迁移到 {}", cmd);
            }
        }
    }
}

#[cfg(windows)]
fn set_value(cmd: &str) -> Result<(), String> {
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        let sub = wide(RUN_KEY);
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey);
        if rc != 0 {
            return Err(format!("打开注册表启动项失败（{}）", rc));
        }
        let name = wide(VALUE_NAME);
        let data = wide(cmd);
        let rc = RegSetValueExW(
            hkey,
            name.as_ptr(),
            0,
            REG_SZ,
            data.as_ptr() as *const u8,
            (data.len() * 2) as u32,
        );
        RegCloseKey(hkey);
        if rc != 0 {
            return Err(format!("写入注册表启动项失败（{}）", rc));
        }
        Ok(())
    }
}

#[cfg(windows)]
pub fn is_enabled() -> bool {
    read_value(VALUE_NAME).is_some() || read_value(LEGACY_NAME).is_some()
}

#[cfg(windows)]
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    if enabled {
        set_value(&command_line())?;
    } else {
        delete_value(VALUE_NAME);
    }
    // 无论开还是关，都清掉旧 旧版 那条，避免开机时老版本被拉起来
    delete_value(LEGACY_NAME);
    Ok(())
}

#[cfg(target_os = "macos")]
mod mac {
    const LABEL: &str = "com.something.desktop";

    fn plist_path() -> Option<std::path::PathBuf> {
        let home = std::env::var("HOME").ok()?;
        if home.is_empty() {
            return None;
        }
        Some(
            std::path::PathBuf::from(home)
                .join("Library/LaunchAgents")
                .join(format!("{}.plist", LABEL)),
        )
    }

    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    pub fn is_enabled() -> bool {
        plist_path().map(|p| p.exists()).unwrap_or(false)
    }

    pub fn set_enabled(enabled: bool) -> Result<(), String> {
        let path = plist_path().ok_or_else(|| "取不到 HOME 目录".to_string())?;
        if !enabled {
            // 没有 bootstrap 过，登录前只需删掉 plist 即可
            if path.exists() {
                std::fs::remove_file(&path).map_err(|e| format!("删除开机启动项失败：{}", e))?;
            }
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(|e| format!("取不到应用路径：{}", e))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("创建 LaunchAgents 目录失败：{}", e))?;
        }
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>--autostart</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Interactive</string>
</dict>
</plist>
"#,
            label = LABEL,
            exe = xml_escape(&exe.to_string_lossy())
        );
        std::fs::write(&path, xml).map_err(|e| format!("写入开机启动项失败：{}", e))
    }
}

#[cfg(target_os = "macos")]
pub fn is_enabled() -> bool {
    mac::is_enabled()
}

#[cfg(target_os = "macos")]
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    mac::set_enabled(enabled)
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn set_enabled(_enabled: bool) -> Result<(), String> {
    Err("当前平台不支持开机启动".into())
}
