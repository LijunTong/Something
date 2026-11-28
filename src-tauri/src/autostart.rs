// 开机启动：写 HKCU\...\CurrentVersion\Run，与 Electron 版
// app.setLoginItemSettings 落的是同一处系统事实源（用户级，不需要管理员权限）。
//
// 不引入第三方 crate：windows-sys 已有，直接调 advapi32 的 RegGetValueW /
// RegSetValueExW / RegDeleteValueW。命令行带 --autostart，主窗口启动时据此不进前置。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

#[cfg(windows)]
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 我们自己的值名。
const VALUE_NAME: &str = "Something";
/// 旧 Electron 版用 appId 当值名（注册表里实测就是这一条）。
/// 升级后如果留着它，开机时会把旧 exe 拉起来，所以读的时候算「已启用」、写的时候顺手删掉。
const LEGACY_NAME: &str = "com.something.jijianshi";

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

/// 写进注册表的命令行：带引号的可执行文件路径 + --autostart。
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

/// 旧 Electron 版留下的启动项：迁移成新的值名，保住用户原本「开机启动」的意图。
pub fn migrate_legacy() {
    #[cfg(windows)]
    {
        if read_value(LEGACY_NAME).is_some() {
            let cmd = command_line();
            if set_value(&cmd).is_ok() {
                delete_value(LEGACY_NAME);
                eprintln!("[autostart] 已把旧 Electron 启动项迁移到 {}", cmd);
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
    // 无论开还是关，都清掉旧 Electron 那条，避免开机时老版本被拉起来
    delete_value(LEGACY_NAME);
    Ok(())
}

#[cfg(not(windows))]
pub fn is_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_enabled(_enabled: bool) -> Result<(), String> {
    Err("只有 Windows 支持开机启动".into())
}
