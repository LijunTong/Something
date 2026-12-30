fn main() {
    // dist 与图标变化必须触发 Rust 重编译：tauri-codegen 在宏展开期读取这些文件，
    // stable 下 cargo 不追踪宏读取的文件，否则前端改动后 exe 里嵌的仍是旧资源
    // （本轮实机反馈：17 项优化与挂件新样式全部因此未生效）。
    println!("cargo:rerun-if-changed=../dist");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.png");
    println!("cargo:rerun-if-changed=icons/icon.icns");
    println!("cargo:rerun-if-changed=icons/tray-32.png");
    tauri_build::build()
}
