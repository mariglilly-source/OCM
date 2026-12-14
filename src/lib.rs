pub mod agents;
pub mod brand;
pub mod context;
pub mod media;
pub mod navigation;
pub mod pack;
pub mod preview;
pub mod lang;
pub mod setup;
pub mod store;
pub mod theme;
pub mod usage;
pub mod zipread;

use std::{ffi::OsStr, io, path::Path, process::Command};

pub use lang::tr;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub fn open_native(target: impl AsRef<OsStr>) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let target: Vec<u16> = target.as_ref().encode_wide().chain([0]).collect();
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if rc as isize <= 32 {
        return Err(trf!("Windows에서 대상 열기 실패 ({})", "Windows could not open the target ({})", rc as isize).into());
    }
    Ok(())
}

pub fn quiet(command: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000)
}

pub fn desktop_root() -> std::path::PathBuf {
    if let Some(path) = std::env::var_os("OCM_ROOT") {
        return path.into();
    }
    let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
    else {
        return Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    };
    if parent.join(".cargo-lock").exists() {
        Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
    } else {
        parent
    }
}

pub fn usable_path(path: &Path) -> io::Result<std::path::PathBuf> {
    let full = path.canonicalize()?;
    let text = full.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return Ok(format!(r"\\{unc}").into());
    }
    Ok(text.strip_prefix(r"\\?\").map(Into::into).unwrap_or(full))
}

pub fn shorten(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}
