//! 화면 언어. 문구는 쓰는 자리에 한국어와 영어를 나란히 적고, 여기서 하나를 고른다.

use std::{
    cell::Cell,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

static ENGLISH: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// 시험에서 이 스레드만 다른 언어로 볼 때 쓴다.
    static HERE: Cell<Option<bool>> = const { Cell::new(None) };
}

pub fn english() -> bool {
    HERE.get().unwrap_or_else(|| ENGLISH.load(Ordering::Relaxed))
}

pub fn set(english: bool) {
    ENGLISH.store(english, Ordering::Relaxed);
}

pub fn set_for_thread(english: Option<bool>) {
    HERE.set(english);
}

/// 쓸 언어가 영어인지 정한다: 사용자가 고른 언어, 설치할 때 고른 언어, Windows 언어 순서.
pub fn choose(saved: Option<&str>, root: &Path) -> bool {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    const KOREAN: u16 = 0x12;
    match saved.map(str::to_owned).or_else(|| crate::setup::installed_language(root)) {
        Some(language) => language != "ko",
        None => (unsafe { GetUserDefaultUILanguage() } & 0x3ff) != KOREAN,
    }
}

pub fn code() -> &'static str {
    if english() { "en" } else { "ko" }
}

/// 지금 언어에 맞는 문구.
pub fn tr(korean: &'static str, english: &'static str) -> &'static str {
    if self::english() { english } else { korean }
}

/// 값이 들어가는 문구. `format!`처럼 쓰되 한국어와 영어 틀을 차례로 적는다.
#[macro_export]
macro_rules! trf {
    ($korean:literal, $english:literal $(, $($value:tt)*)?) => {
        if $crate::lang::english() {
            format!($english $(, $($value)*)?)
        } else {
            format!($korean $(, $($value)*)?)
        }
    };
}
