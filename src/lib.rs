pub mod agents;
pub mod billing;
pub mod brand;
pub mod context;
pub mod media;
pub mod navigation;
pub mod pack;
pub mod platform;
pub mod preview;
pub mod lang;
pub mod setup;
pub mod store;
pub mod theme;
pub mod update;
pub mod usage;
pub mod zipread;

use std::{ffi::OsStr, io, path::Path};

pub use lang::tr;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub fn open_native(target: impl AsRef<OsStr>) -> Result<()> {
    platform::open(target.as_ref())
}

pub use platform::quiet;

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
        platform::data_root(&parent)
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

/// 드라이브나 디스크의 맨 위 폴더인지. Codex의 Windows 격리는 이런 폴더를 작업 폴더로 쓰지 못한다.
pub fn is_drive_root(path: &Path) -> bool {
    path.parent().is_none()
}

pub fn shorten(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}
