//! Entry point of `kern-shell`.
//!
//! On Windows it runs the Win32 host; anywhere else it explains that only the
//! headless layers are runnable on this host (the Windows host is validated by
//! a cross-target `cargo check` and on a Windows machine).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    kern_shell::win32::run();
}

#[cfg(not(windows))]
fn main() {
    println!("kern-shell is a Windows GUI application.");
    println!("On this host only the headless layers run: cargo test -p kern-shell -p kern-view");
    println!("The Windows host is validated by:");
    println!("  cargo check --workspace --target x86_64-pc-windows-gnu");
}
