//! 사용량을 구독에서 쓸지 API 크레딧에서 쓸지 AI별로 정한다.
//!
//! - Claude: 구독 로그인을 그 실행에서만 가리고(`CLAUDE_SECURESTORAGE_CONFIG_DIR`),
//!   저장한 API 키나 `ant auth login`으로 받은 Console 인증을 넘긴다. 설정과 대화 기록은 그대로다.
//! - Codex: 저장한 OpenAI API 키를 `CODEX_API_KEY`로 넘긴다.
//!
//! 키는 OCM 기록 파일에 넣지 않는다. Windows에서는 사용자 계정으로 암호화한 파일에,
//! macOS에서는 키체인에 둔다.

use crate::{Result, tr};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
#[cfg(not(test))]
use std::sync::Mutex;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Billing {
    pub claude_api: bool,
    pub codex_api: bool,
}

impl Billing {
    pub fn api(&self, agent: &str) -> bool {
        match agent {
            "claude" => self.claude_api,
            "codex" => self.codex_api,
            _ => false,
        }
    }
}

#[cfg(not(test))]
static CURRENT: Mutex<Option<(Billing, PathBuf)>> = Mutex::new(None);
// 시험은 여러 스레드에서 동시에 돌므로, 한 시험의 설정이 다른 시험에 새지 않게 스레드마다 둔다.
#[cfg(test)]
thread_local! {
    static CURRENT: std::cell::RefCell<Option<(Billing, PathBuf)>> = const { std::cell::RefCell::new(None) };
}

fn read<R>(f: impl FnOnce(&Option<(Billing, PathBuf)>) -> R) -> R {
    #[cfg(not(test))]
    {
        let current = CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&current)
    }
    #[cfg(test)]
    {
        CURRENT.with_borrow(f)
    }
}

/// 지금 쓰는 설정과 데이터 폴더를 알려 둔다. 앱과 CLI가 기록을 읽은 뒤 부른다.
pub fn set(billing: &Billing, data: &Path) {
    let value = Some((billing.clone(), data.to_path_buf()));
    #[cfg(not(test))]
    {
        *CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = value;
    }
    #[cfg(test)]
    {
        CURRENT.set(value);
    }
}

pub fn current() -> Billing {
    read(|current| current.as_ref().map(|item| item.0.clone()).unwrap_or_default())
}

fn data() -> Option<PathBuf> {
    read(|current| current.as_ref().map(|item| item.1.clone()))
}

/// 키 이름: Claude는 Anthropic API 키, Codex는 OpenAI API 키.
fn secret_name(agent: &str) -> &'static str {
    if agent == "codex" { "openai-api-key" } else { "anthropic-api-key" }
}

pub fn save_key(agent: &str, key: &str) -> Result<()> {
    let key = key.trim();
    if key.is_empty() || key.chars().any(char::is_whitespace) {
        return Err(tr("API 키가 비어 있거나 공백이 들어 있습니다.", "The API key is empty or contains spaces.").into());
    }
    secret::save(&data().ok_or("OCM data folder is not set")?, secret_name(agent), key)
}

pub fn delete_key(agent: &str) -> Result<()> {
    secret::delete(&data().ok_or("OCM data folder is not set")?, secret_name(agent))
}

pub fn key(agent: &str) -> Option<String> {
    secret::load(&data()?, secret_name(agent)).filter(|key| !key.is_empty())
}

fn ant() -> Option<PathBuf> {
    crate::agents::find_command("ant")
}

/// `ant auth login`으로 로그인한 Console 조직 이름. 로그인하지 않았으면 `None`.
pub fn ant_organization() -> Option<String> {
    let output = crate::quiet(&mut Command::new(ant()?))
        .args(["auth", "print-credentials"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    json["access_token"].as_str()?;
    Some(json["organization_name"].as_str().unwrap_or("Console").to_owned())
}

/// 이 실행을 API 크레딧으로 돌리는 데 필요한 환경 변수. 구독으로 쓰면 빈 목록이다.
/// `once`: 결과만 받고 이어 쓰지 않는 대화. 캐시를 길게 둘 이유가 없다.
pub fn env(agent: &str, once: bool) -> Result<Vec<(String, String)>> {
    if !current().api(agent) {
        return Ok(Vec::new());
    }
    let mut values = Vec::new();
    if agent == "codex" {
        let key = key("codex").ok_or_else(|| {
            tr(
                "Codex를 API 크레딧으로 쓰도록 설정했지만 OpenAI API 키가 없습니다. 연결 설정에서 키를 넣거나 구독으로 바꿔 주세요.",
                "Codex is set to use API credits, but there is no OpenAI API key. Add a key under Connection settings or switch back to the subscription.",
            )
        })?;
        values.push(("CODEX_API_KEY".into(), key));
        return Ok(values);
    }
    if agent != "claude" {
        return Ok(values);
    }
    if let Some(key) = key("claude") {
        values.push(("ANTHROPIC_API_KEY".into(), key));
    } else {
        let output = ant()
            .and_then(|path| crate::quiet(&mut Command::new(path)).args(["auth", "print-credentials", "--env"]).output().ok())
            .filter(|output| output.status.success())
            .ok_or_else(|| {
                tr(
                    "Claude를 API 크레딧으로 쓰도록 설정했지만 API 키도 ant 로그인도 없습니다. 터미널에서 `ant auth login`으로 로그인하거나, 연결 설정에서 Anthropic API 키를 넣어 주세요.",
                    "Claude is set to use API credits, but there is no API key and no ant sign-in. Run `ant auth login` in a terminal, or add an Anthropic API key under Connection settings.",
                )
            })?;
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some((name, value)) = line.trim().split_once('=')
                && name.starts_with("ANTHROPIC_")
                && !value.is_empty()
            {
                values.push((name.to_owned(), value.trim_matches('"').to_owned()));
            }
        }
        if values.is_empty() {
            return Err(tr("ant 로그인 정보를 읽지 못했습니다. 터미널에서 `ant auth login`을 다시 해 주세요.", "Could not read the ant sign-in. Run `ant auth login` again in a terminal.").into());
        }
    }
    // 구독 로그인을 이 실행에서만 가린다. 설정·대화 기록 폴더는 그대로라 대화를 이어 쓸 수 있다.
    let folder = data().ok_or("OCM data folder is not set")?.join("claude-api-login");
    fs::create_dir_all(&folder)?;
    values.push(("CLAUDE_SECURESTORAGE_CONFIG_DIR".into(), folder.display().to_string()));
    // 구독 계정을 가리키는 값이 남아 있으면 다른 조직으로 청구될 수 있어 함께 지운다.
    for name in ["CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_ORGANIZATION_UUID", "CLAUDE_CODE_ACCOUNT_UUID"] {
        values.push((name.into(), String::new()));
    }
    // API는 기본 캐시가 5분이라, 다른 AI가 일하는 사이에 사라진다. 이어 쓰는 대화는 1시간으로 둔다.
    if std::env::var_os("CLAUDE_CODE_PROMPT_CACHE_TTL").is_none() {
        values.push(("CLAUDE_CODE_PROMPT_CACHE_TTL".into(), if once { "5m" } else { "1h" }.into()));
    }
    Ok(values)
}

#[cfg(windows)]
mod secret {
    use crate::Result;
    use std::{fs, path::Path, ptr};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData},
    };

    fn path(data: &Path, name: &str) -> std::path::PathBuf {
        data.join("secrets").join(format!("{name}.bin"))
    }

    /// 현재 Windows 사용자만 풀 수 있게 암호화한다(DPAPI).
    pub fn save(data: &Path, name: &str, value: &str) -> Result<()> {
        let input = CRYPT_INTEGER_BLOB { cbData: value.len() as u32, pbData: value.as_ptr() as *mut u8 };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: ptr::null_mut() };
        let ok = unsafe { CryptProtectData(&input, ptr::null(), ptr::null(), ptr::null(), ptr::null(), 0, &mut output) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let bytes = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
        unsafe { LocalFree(output.pbData as _) };
        let file = path(data, name);
        fs::create_dir_all(file.parent().unwrap_or(data))?;
        fs::write(file, bytes)?;
        Ok(())
    }

    pub fn load(data: &Path, name: &str) -> Option<String> {
        let mut bytes = fs::read(path(data, name)).ok()?;
        let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_mut_ptr() };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: ptr::null_mut() };
        let ok = unsafe { CryptUnprotectData(&input, ptr::null_mut(), ptr::null(), ptr::null(), ptr::null(), 0, &mut output) };
        if ok == 0 {
            return None;
        }
        let value = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
        unsafe { LocalFree(output.pbData as _) };
        String::from_utf8(value).ok()
    }

    pub fn delete(data: &Path, name: &str) -> Result<()> {
        match fs::remove_file(path(data, name)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

#[cfg(not(windows))]
mod secret {
    use crate::Result;
    use std::{path::Path, process::Command};

    const SERVICE: &str = "OCM";

    /// macOS 키체인에 둔다.
    pub fn save(_: &Path, name: &str, value: &str) -> Result<()> {
        let status = Command::new("security")
            .args(["add-generic-password", "-U", "-s", SERVICE, "-a", name, "-w", value])
            .status()?;
        if status.success() { Ok(()) } else { Err("Could not save the key to the keychain".into()) }
    }

    pub fn load(_: &Path, name: &str) -> Option<String> {
        let output = Command::new("security").args(["find-generic-password", "-s", SERVICE, "-a", name, "-w"]).output().ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    pub fn delete(_: &Path, name: &str) -> Result<()> {
        let _ = Command::new("security").args(["delete-generic-password", "-s", SERVICE, "-a", name]).output();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 구독이면 아무것도 넘기지 않고, API면 Codex 키와 Claude 구독 가리기·캐시 1시간을 넘긴다.
    #[test]
    fn api_mode_passes_keys_and_hides_the_subscription_login() {
        crate::lang::set_for_thread(Some(false));
        let folder = std::env::temp_dir().join(format!("ocm-billing-{}", crate::store::id()));
        fs::create_dir_all(&folder).unwrap();
        set(&Billing::default(), &folder);
        assert!(env("claude", false).unwrap().is_empty());
        assert!(env("codex", false).unwrap().is_empty());
        set(&Billing { claude_api: true, codex_api: true }, &folder);
        let error = env("codex", false).unwrap_err().to_string();
        assert!(error.contains("OpenAI API 키가 없습니다"), "{error}");
        // macOS에서는 진짜 키체인을 건드리므로 키 저장은 Windows에서만 시험한다.
        if !cfg!(windows) {
            let _ = fs::remove_dir_all(&folder);
            crate::lang::set_for_thread(None);
            return;
        }
        save_key("codex", " sk-test-codex ").unwrap();
        save_key("claude", "sk-ant-test").unwrap();
        assert_eq!(key("codex").as_deref(), Some("sk-test-codex"));
        // 파일에는 평문이 남지 않는다.
        let raw = fs::read(folder.join("secrets/openai-api-key.bin")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("sk-test-codex"));
        assert_eq!(env("codex", false).unwrap(), vec![("CODEX_API_KEY".to_owned(), "sk-test-codex".to_owned())]);
        let claude = env("claude", false).unwrap();
        let get = |name: &str| claude.iter().find(|item| item.0 == name).map(|item| item.1.clone());
        assert_eq!(get("ANTHROPIC_API_KEY").as_deref(), Some("sk-ant-test"));
        assert!(get("CLAUDE_SECURESTORAGE_CONFIG_DIR").is_some_and(|dir| Path::new(&dir).is_dir()));
        if std::env::var_os("CLAUDE_CODE_PROMPT_CACHE_TTL").is_none() {
            assert_eq!(get("CLAUDE_CODE_PROMPT_CACHE_TTL").as_deref(), Some("1h"));
            let once = env("claude", true).unwrap();
            assert!(once.iter().any(|item| item.0 == "CLAUDE_CODE_PROMPT_CACHE_TTL" && item.1 == "5m"));
        }
        delete_key("codex").unwrap();
        delete_key("claude").unwrap();
        assert!(key("codex").is_none());
        set(&Billing::default(), &folder);
        let _ = fs::remove_dir_all(&folder);
        crate::lang::set_for_thread(None);
    }
}
