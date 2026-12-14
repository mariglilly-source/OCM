//! 설치와 제거가 하는 일. 화면은 `ocm-setup` 쪽에 있다.

use crate::{tr, trf};
use crate::{Result, pack, quiet};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

pub const APP: &str = "OCM";
pub const MAIN: &str = "OCM.exe";
pub const SETUP: &str = "ocm-setup.exe";
const MANIFEST: &str = "install.json";
const REGISTRY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OCM";

pub struct Plan {
    pub folder: PathBuf,
    pub desktop: bool,
    pub menu: bool,
    /// 시작 메뉴·바탕 화면 바로가기와 '설치된 앱' 목록에 손을 댈지. 시험에서는 끈다.
    pub system: bool,
    /// 설치하면서 고른 화면 언어(`ko`, `en`). OCM이 처음 켜질 때 이어받는다.
    pub language: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Manifest {
    version: String,
    files: Vec<String>,
    shortcuts: Vec<PathBuf>,
    #[serde(default)]
    language: Option<String>,
}

/// 설치 관리자에서 고른 언어. 설치하지 않고 쓰는 폴더면 없다.
pub fn installed_language(folder: &Path) -> Option<String> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(folder.join(MANIFEST)).ok()?).ok()?;
    manifest.language
}

pub fn default_folder() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| "C:/".into())
        .join("Programs")
        .join(APP)
}

/// 묶음 안의 이름이 설치 폴더 바로 아래의 평범한 파일 이름인지 본다.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
}

/// 설치 관리자 자신에서 묶음 앞부분(프로그램)만 잘라 `out`에 쓴다.
fn copy_stub(source: &Path, out: &Path) -> Result<()> {
    let mut file = File::open(source)?;
    let length = match pack::list(&mut File::open(source)?)?.first() {
        Some(first) => first.offset,
        None => file.metadata()?.len(),
    };
    let mut output = File::create(out)?;
    std::io::copy(&mut (&mut file).take(length), &mut output)?;
    Ok(())
}

/// 프로그램 뒤에 설치할 파일들을 붙여 배포용 설치 관리자를 만든다.
pub fn build(stub: &Path, out: &Path, files: &[(String, PathBuf)]) -> Result<()> {
    if let Some((name, _)) = files.iter().find(|(name, _)| !plain(name)) {
        return Err(trf!("{name}: 파일 이름만 쓸 수 있습니다.", "{name}: only a file name is allowed.").into());
    }
    copy_stub(stub, out)?;
    let mut output = fs::OpenOptions::new().read(true).write(true).open(out)?;
    pack::append(&mut output, files)
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "''"))
}

/// 바로가기를 만들고 만든 경로를 돌려준다.
fn shortcut(place: &str, target: &Path) -> Result<PathBuf> {
    let windows = std::env::var_os("WINDIR").map_or_else(|| "C:\\Windows".into(), PathBuf::from);
    let mut command = Command::new(windows.join("System32/WindowsPowerShell/v1.0/powershell.exe"));
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &format!(
            "$link = Join-Path ([Environment]::GetFolderPath('{place}')) '{APP}.lnk'; \
             $item = (New-Object -ComObject WScript.Shell).CreateShortcut($link); \
             $item.TargetPath = {target}; $item.WorkingDirectory = {folder}; $item.Save(); \
             [Console]::OutputEncoding = [Text.Encoding]::UTF8; $link",
            target = quoted(target),
            folder = quoted(target.parent().unwrap_or(target)),
        ),
    ]);
    let output = quiet(&mut command).output()?;
    let link = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || link.is_empty() {
        return Err(tr("바로가기를 만들지 못했습니다.", "Could not create the shortcut.").into());
    }
    Ok(link.into())
}

fn register(folder: &Path, version: &str) -> Result<()> {
    let setup = folder.join(SETUP);
    let values = [
        ("DisplayName", APP.to_owned()),
        ("DisplayVersion", version.to_owned()),
        ("Publisher", "STUDIO MUEIL".to_owned()),
        ("InstallLocation", folder.display().to_string()),
        ("DisplayIcon", folder.join(MAIN).display().to_string()),
        ("UninstallString", format!("\"{}\" --uninstall", setup.display())),
    ];
    for (name, value) in values {
        let mut command = Command::new("reg");
        command.args(["add", REGISTRY, "/v", name, "/t", "REG_SZ", "/d", &value, "/f"]);
        if !quiet(&mut command).output()?.status.success() {
            return Err(tr("설치된 앱 목록에 올리지 못했습니다.", "Could not add OCM to the installed apps list.").into());
        }
    }
    Ok(())
}

/// 설치 관리자(`source`)에 붙은 파일을 `plan.folder`에 풀고 바로가기를 만든다.
pub fn install(
    source: &Path,
    plan: &Plan,
    version: &str,
    mut progress: impl FnMut(f32, &str),
) -> Result<()> {
    let mut file = File::open(source)?;
    let items = pack::list(&mut file)?;
    if items.is_empty() {
        return Err(tr("이 파일에는 설치할 프로그램이 들어 있지 않습니다.", "This file does not contain a program to install.").into());
    }
    if let Some(item) = items.iter().find(|item| !plain(&item.name)) {
        return Err(trf!("{}: 설치할 수 없는 파일 이름입니다.", "{}: this file name cannot be installed.", item.name).into());
    }
    fs::create_dir_all(&plan.folder)?;
    let total: u64 = items.iter().map(|item| item.size.max(1)).sum();
    let mut done = 0;
    let mut manifest = Manifest {
        version: version.to_owned(),
        language: Some(plan.language.clone()),
        ..Manifest::default()
    };
    for item in &items {
        progress(done as f32 / total as f32, &item.name);
        let target = plan.folder.join(&item.name);
        let fresh = plan.folder.join(format!("{}.new", item.name));
        pack::extract(&mut file, item, &fresh)?;
        fs::rename(&fresh, &target).map_err(|error| {
            let _ = fs::remove_file(&fresh);
            trf!("{}을(를) 바꾸지 못했습니다. OCM이 켜져 있으면 끄고 다시 해 보세요. ({error})", "Could not replace {}. If OCM is running, close it and try again. ({error})", item.name)
        })?;
        manifest.files.push(item.name.clone());
        done += item.size.max(1);
    }
    progress(0.96, tr("마무리", "Finishing"));
    copy_stub(source, &plan.folder.join(SETUP))?;
    manifest.files.push(SETUP.into());
    if plan.system {
        let main = plan.folder.join(MAIN);
        for (wanted, place) in [(plan.desktop, "Desktop"), (plan.menu, "Programs")] {
            if wanted {
                manifest.shortcuts.push(shortcut(place, &main)?);
            }
        }
        register(&plan.folder, version)?;
    }
    File::create(plan.folder.join(MANIFEST))?.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
    progress(1.0, "");
    Ok(())
}

/// 설치할 때 적어 둔 파일과 바로가기만 지운다. 대화 기록 폴더(.orchestra)와 그 밖의 파일은 건드리지 않는다.
/// 지금 돌고 있는 제거 프로그램 자신은 남고, 돌려주는 값은 지우지 못한 파일 이름이다.
pub fn uninstall(folder: &Path, system: bool) -> Result<Vec<String>> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(folder.join(MANIFEST))?)
        .map_err(|_| tr("설치 기록을 읽을 수 없습니다.", "Could not read the install record."))?;
    let mut left = Vec::new();
    for name in manifest.files.iter().filter(|name| plain(name)) {
        let path = folder.join(name);
        if path.is_file() && fs::remove_file(&path).is_err() {
            left.push(name.clone());
        }
    }
    if system {
        for link in &manifest.shortcuts {
            let named = link.file_name().is_some_and(|name| name == format!("{APP}.lnk").as_str());
            if named && link.is_file() {
                let _ = fs::remove_file(link);
            }
        }
        let mut command = Command::new("reg");
        command.args(["delete", REGISTRY, "/f"]);
        let _ = quiet(&mut command).output();
    }
    let _ = fs::remove_file(folder.join(MANIFEST));
    Ok(left)
}

/// 제거 프로그램이 끝난 뒤 자신을 지우고, 폴더가 비었으면 폴더도 지운다.
pub fn remove_self_later(folder: &Path) {
    let script = format!(
        "Start-Sleep -Seconds 2; Remove-Item -LiteralPath {setup} -Force -ErrorAction SilentlyContinue; \
         if (-not (Get-ChildItem -LiteralPath {folder} -Force)) {{ Remove-Item -LiteralPath {folder} -Force }}",
        setup = quoted(&folder.join(SETUP)),
        folder = quoted(folder),
    );
    let windows = std::env::var_os("WINDIR").map_or_else(|| "C:\\Windows".into(), PathBuf::from);
    let mut command = Command::new(windows.join("System32/WindowsPowerShell/v1.0/powershell.exe"));
    command.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script]);
    let _ = quiet(&mut command).spawn();
}

pub fn installed_version(folder: &Path) -> Option<String> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(folder.join(MANIFEST)).ok()?).ok()?;
    Some(manifest.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_listed_files_and_removes_only_those() {
        let base = std::env::temp_dir().join(format!("ocm-setup-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        let stub = base.join("stub.exe");
        fs::write(&stub, b"setup program").unwrap();
        let main = base.join("main.bin");
        fs::write(&main, b"main program ".repeat(200)).unwrap();
        let installer = base.join("OCM-Setup.exe");
        assert!(build(&stub, &installer, &[("../evil.exe".into(), main.clone())]).is_err());
        build(&stub, &installer, &[(MAIN.into(), main.clone()), ("README.md".into(), stub.clone())]).unwrap();

        let folder = base.join("installed");
        let plan = Plan { folder: folder.clone(), desktop: true, menu: true, system: false, language: "en".into() };
        let mut steps = Vec::new();
        install(&installer, &plan, "9.9.9", |part, _| steps.push(part)).unwrap();
        assert_eq!(fs::read(folder.join(MAIN)).unwrap(), fs::read(&main).unwrap());
        assert_eq!(fs::read(folder.join(SETUP)).unwrap(), b"setup program");
        assert_eq!(installed_version(&folder).as_deref(), Some("9.9.9"));
        assert_eq!(steps.last(), Some(&1.0));
        // 다시 설치해도 덮어써진다.
        install(&installer, &plan, "9.9.9", |_, _| {}).unwrap();

        fs::create_dir_all(folder.join(".orchestra")).unwrap();
        fs::write(folder.join(".orchestra/rooms.json"), "{}").unwrap();
        fs::write(folder.join("mine.txt"), "내 파일").unwrap();
        assert!(uninstall(&folder, false).unwrap().is_empty());
        assert!(!folder.join(MAIN).exists() && !folder.join(SETUP).exists());
        assert!(folder.join(".orchestra/rooms.json").is_file() && folder.join("mine.txt").is_file());
        assert!(install(&stub, &plan, "1", |_, _| {}).is_err());
    }
}
