//! WebView2 层面的开关。
//!
//! 目前只有一件：关掉 WebView2 自带的右键菜单。它的菜单是宿主画的，页面里
//! `contextmenu` 里 `preventDefault()` 关不掉（实测 defaultPrevented=true 仍然弹），
//! 所以「右键换一句」这类交互只能先关掉原生菜单，再交给前端自绘菜单接管。

/// 关掉指定窗口的原生右键菜单（Windows 生效；其他平台无操作）。
#[cfg(windows)]
pub fn disable_default_context_menu(win: &tauri::WebviewWindow) {
    // cast::<ICoreWebView2Settings3>() 来自 windows_core::Interface
    use windows_core::Interface;

    let w = win.clone();
    let _ = w.with_webview(|pw| unsafe {
        let Ok(core) = pw.controller().CoreWebView2() else {
            eprintln!("[webview] 取不到 CoreWebView2，跳过关闭原生右键菜单");
            return;
        };
        let Ok(settings) = core.Settings() else {
            eprintln!("[webview] 取不到 Settings，跳过关闭原生右键菜单");
            return;
        };
        let Ok(settings3) =
            settings.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3>()
        else {
            eprintln!("[webview] Settings 不支持 ICoreWebView2Settings3，跳过关闭原生右键菜单");
            return;
        };
        if let Err(e) = settings3.SetAreDefaultContextMenusEnabled(false) {
            eprintln!("[webview] 关闭原生右键菜单失败：{e}");
        }
    });
}

#[cfg(not(windows))]
pub fn disable_default_context_menu(_win: &tauri::WebviewWindow) {}
