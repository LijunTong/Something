//! WebView2 层面的开关。
//!
//! 一条：拦掉 WebView2 自带的右键菜单（刷新、另存为、检查…），交给前端自绘菜单接管。
//! 但输入框 / textarea / contentEditable 必须保留原生菜单，否则右键粘贴没了。
//! 宿主菜单在页面 `contextmenu` 里 `preventDefault()` 关不掉（实测 defaultPrevented=true
//! 仍然弹），所以用 `ContextMenuRequested` 按目标类型选择性拦截：可编辑目标交还原生菜单，
//! 其余标 Handled 让页面自己处理。

/// 拦掉指定窗口的原生右键菜单（Windows 生效；其他平台无操作）。
#[cfg(windows)]
pub fn disable_default_context_menu(win: &tauri::WebviewWindow) {
    use webview2_com::ContextMenuRequestedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_11;
    // cast::<ICoreWebView2_11>() 来自 windows_core::Interface
    use windows_core::Interface;

    let w = win.clone();
    let _ = w.with_webview(|pw| unsafe {
        let Ok(core) = pw.controller().CoreWebView2() else {
            eprintln!("[webview] 取不到 CoreWebView2，跳过右键菜单拦截");
            return;
        };
        let Ok(core11) = core.cast::<ICoreWebView2_11>() else {
            eprintln!("[webview] CoreWebView2 不支持 ContextMenuRequested，跳过右键菜单拦截");
            return;
        };
        let handler = ContextMenuRequestedEventHandler::create(Box::new(|_sender, args| {
            let Some(args) = args else { return Ok(()) };
            unsafe {
                // 可编辑目标（输入框、textarea、contentEditable）保留原生菜单，
                // 剪切/复制/粘贴仍然可用；其余区域直接拦掉，交给前端自绘菜单。
                let editable = args
                    .ContextMenuTarget()
                    .ok()
                    .map(|target| {
                        let mut flag = windows_core::BOOL(0);
                        let _ = target.IsEditable(&mut flag);
                        flag.as_bool()
                    })
                    .unwrap_or(false);
                if !editable {
                    let _ = args.SetHandled(true);
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        if let Err(e) = core11.add_ContextMenuRequested(&handler, &mut token) {
            eprintln!("[webview] 注册右键菜单拦截失败：{e}");
        }
    });
}

#[cfg(not(windows))]
pub fn disable_default_context_menu(_win: &tauri::WebviewWindow) {}
