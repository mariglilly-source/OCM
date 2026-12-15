//! OCM 자신의 새 버전을 GitHub 공개 배포에서 찾고, 받아서 바꿔 끼운다.
use crate::{lang::tr, platform, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const LATEST: &str = "https://api.github.com/repos/mariglilly-source/OCM/releases/latest";
/// 지금 실행 중인 OCM의 버전.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// 이 운영체제에 맞는 설치 파일의 주소와 이름.
    pub url: String,
    pub file: String,
}

fn numbers(version: &str) -> Vec<u64> {
    version
        .trim_start_matches('v')
        .split(['.', '-'])
        .map_while(|part| part.parse().ok())
        .collect()
}

/// `new`가 `old`보다 새 버전이면 true.
pub fn newer(new: &str, old: &str) -> bool {
    numbers(new) > numbers(old)
}

fn asset_name(version: &str) -> String {
    if cfg!(windows) {
        format!("OCM-Setup-{version}.exe")
    } else {
        format!("OCM-{version}-mac.dmg")
    }
}

/// GitHub가 돌려준 최신 배포 정보에서 이 PC에 맞는 새 버전을 고른다.
pub fn pick(json: &serde_json::Value, current: &str) -> Option<Release> {
    let version = json["tag_name"].as_str()?.trim_start_matches('v').to_owned();
    if json["draft"].as_bool() == Some(true) || json["prerelease"].as_bool() == Some(true) || !newer(&version, current) {
        return None;
    }
    let file = asset_name(&version);
    let url = json["assets"]
        .as_array()?
        .iter()
        .find(|asset| asset["name"].as_str() == Some(file.as_str()))?["browser_download_url"]
        .as_str()?
        .to_owned();
    url.starts_with("https://github.com/mariglilly-source/OCM/releases/download/")
        .then_some(Release { version, url, file })
}

fn curl() -> Command {
    let mut command = Command::new(platform::curl());
    platform::quiet(&mut command);
    command.stdin(Stdio::null());
    command
}

/// 새 버전이 있으면 알려 준다. 인터넷이 안 되거나 새 버전이 없으면 None.
pub fn check() -> Option<Release> {
    let output = curl()
        .args(["-fsSL", "--max-time", "15", "-H", "Accept: application/vnd.github+json", "-A", "OCM-update-check", LATEST])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    pick(&serde_json::from_slice(&output.stdout).ok()?, CURRENT)
}

/// 설치 파일을 `folder`에 받는다.
pub fn download(release: &Release, folder: &Path) -> Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let path = folder.join(&release.file);
    let part = folder.join(format!("{}.part", release.file));
    let status = curl()
        .args(["-fsSL", "--max-time", "900", "-A", "OCM-update", "-o"])
        .arg(&part)
        .arg(&release.url)
        .status()?;
    if !status.success() || fs::metadata(&part).map(|meta| meta.len()).unwrap_or(0) < 1_000_000 {
        let _ = fs::remove_file(&part);
        return Err(tr("새 버전을 받지 못했습니다. 인터넷 연결을 확인해 주세요.", "Could not download the new version. Check the internet connection.").into());
    }
    fs::rename(&part, &path)?;
    Ok(path)
}

/// 바꿔 끼우는 실행 파일들.
#[cfg(windows)]
const PROGRAMS: [&str; 2] = ["OCM.exe", "ocm-cli.exe"];

/// 받은 설치 파일에서 실행 파일을 꺼내 `install` 폴더의 것과 바꾼다.
/// 돌고 있는 실행 파일은 지울 수 없지만 이름은 바꿀 수 있으므로, 옛 파일을 `.old`로 옮긴 뒤 새 파일을 놓는다.
#[cfg(windows)]
pub fn apply(setup: &Path, install: &Path) -> Result<()> {
    let unpack = setup.with_extension("files");
    let _ = fs::remove_dir_all(&unpack);
    let status = Command::new(setup).arg("--extract-to").arg(&unpack).stdin(Stdio::null()).status()?;
    if !status.success() || !PROGRAMS.iter().all(|name| unpack.join(name).is_file()) {
        return Err(tr("설치 파일을 풀지 못했습니다.", "Could not unpack the installer.").into());
    }
    let mut moved = Vec::new();
    for name in PROGRAMS {
        let target = install.join(name);
        let old = install.join(format!("{name}.old"));
        let _ = fs::remove_file(&old);
        if target.exists() {
            if let Err(error) = fs::rename(&target, &old) {
                undo(install, &moved);
                return Err(error.into());
            }
        }
        moved.push(name);
        if let Err(error) = fs::copy(unpack.join(name), &target) {
            undo(install, &moved);
            return Err(error.into());
        }
    }
    let _ = fs::remove_dir_all(&unpack);
    let _ = fs::remove_file(setup);
    Ok(())
}

#[cfg(windows)]
fn undo(install: &Path, moved: &[&str]) {
    for name in moved {
        let old = install.join(format!("{name}.old"));
        if old.exists() {
            let _ = fs::remove_file(install.join(name));
            let _ = fs::rename(old, install.join(name));
        }
    }
}

/// 맥에서는 받은 디스크 이미지를 연다. 사용자가 응용 프로그램 폴더로 옮긴다.
#[cfg(not(windows))]
pub fn apply(setup: &Path, _install: &Path) -> Result<()> {
    crate::open_native(setup)
}

/// 지난 업데이트에서 남은 옛 실행 파일을 치운다.
pub fn clean(install: &Path) {
    #[cfg(windows)]
    for name in PROGRAMS {
        let _ = fs::remove_file(install.join(format!("{name}.old")));
    }
    #[cfg(not(windows))]
    let _ = install;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실제 설치 파일로 바꿔 끼우기를 시험한다. `OCM_TEST_SETUP`에 설치 파일 경로를 준다.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn swaps_the_programs_from_a_real_installer() {
        let Some(source) = std::env::var_os("OCM_TEST_SETUP") else { return };
        let root = std::env::temp_dir().join(format!("ocm-update-{}", uuid::Uuid::new_v4()));
        let install = root.join("install");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("OCM.exe"), "old").unwrap();
        fs::write(install.join("keep.txt"), "mine").unwrap();
        let setup = root.join("OCM-Setup-test.exe");
        fs::copy(source, &setup).unwrap();
        apply(&setup, &install).unwrap();
        assert!(fs::metadata(install.join("OCM.exe")).unwrap().len() > 1_000_000);
        assert!(install.join("ocm-cli.exe").is_file());
        assert_eq!(fs::read_to_string(install.join("OCM.exe.old")).unwrap(), "old");
        assert_eq!(fs::read_to_string(install.join("keep.txt")).unwrap(), "mine");
        assert!(!setup.exists());
        clean(&install);
        assert!(!install.join("OCM.exe.old").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_newer_release_with_this_systems_file_is_offered() {
        let release = |tag: &str| {
            let file = asset_name(tag.trim_start_matches('v'));
            serde_json::json!({"tag_name": tag, "draft": false, "prerelease": false, "assets": [
                {"name": file, "browser_download_url": format!("https://github.com/mariglilly-source/OCM/releases/download/{tag}/{file}")}
            ]})
        };
        assert!(newer("2.1.10", "2.1.9") && !newer("2.1.5", "2.1.5") && !newer("2.1.4", "2.1.5"));
        assert_eq!(pick(&release("v2.1.6"), "2.1.5").map(|found| found.version), Some("2.1.6".into()));
        assert_eq!(pick(&release("v2.1.5"), "2.1.5"), None);
        let mut other = release("v2.2.0");
        other["assets"][0]["browser_download_url"] = "https://example.com/OCM.exe".into();
        assert_eq!(pick(&other, "2.1.5"), None);
    }
}
