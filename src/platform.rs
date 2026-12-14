//! 운영체제마다 다르게 하는 일. Windows와 macOS의 차이는 되도록 여기에만 둔다.

use crate::{Result, tr};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Child, Command},
};

/// 창을 macOS 기본 제목줄(신호등 버튼)로 그린다.
pub const NATIVE_TITLE: bool = cfg!(target_os = "macos");

/// 파일이 든 폴더를 여는 메뉴의 이름.
pub fn show_in_folder() -> &'static str {
    if cfg!(target_os = "macos") {
        tr("Finder에서 보기", "Show in Finder")
    } else {
        tr("파일 탐색기에서 보기", "Show in File Explorer")
    }
}

/// `ocm-cli`의 위치.
pub fn cli(root: &Path) -> PathBuf {
    let name = format!("ocm-cli{}", std::env::consts::EXE_SUFFIX);
    let shipped = root.join(&name);
    if shipped.is_file() {
        return shipped;
    }
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|folder| folder.join(&name)))
        .unwrap_or(shipped)
}

/// 다른 AI에게 알려 줄 때 쓰는, 셸에서 `ocm-cli`를 부르는 말.
pub fn cli_call(root: &Path) -> String {
    let call = if cfg!(windows) { "& " } else { "" };
    format!("{call}\"{}\"", cli(root).display())
}

pub use system::*;

#[cfg(windows)]
mod system {
    use super::*;
    use crate::trf;
    use std::{ffi::OsString, os::windows::process::CommandExt, process::Stdio};

    fn windows() -> PathBuf {
        std::env::var_os("WINDIR").map_or_else(|| "C:\\Windows".into(), PathBuf::from)
    }

    /// 프로그램을 켜자마자 한 번 부른다.
    pub fn prepare() {}

    /// 자료를 둘 폴더. 실행 파일이 있는 곳이다.
    pub fn data_root(program: &Path) -> PathBuf {
        program.to_path_buf()
    }

    pub fn open(target: &OsStr) -> Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let target: Vec<u16> = target.encode_wide().chain([0]).collect();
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

    /// 파일을 고른 채로 그 폴더를 연다.
    pub fn reveal(path: &Path) -> Result<()> {
        let mut argument = OsString::from("/select,\"");
        argument.push(path);
        argument.push("\"");
        Command::new(windows().join("explorer.exe")).raw_arg(argument).spawn()?;
        Ok(())
    }

    /// 콘솔 창을 띄우지 않는다.
    pub fn quiet(command: &mut Command) -> &mut Command {
        command.creation_flags(0x0800_0000)
    }

    /// 프로그램과 그 아래에서 켜진 것까지 모두 끝낸다.
    pub fn kill_tree(child: &Child) {
        let mut kill = Command::new("taskkill.exe");
        let _ = quiet(kill.args(["/PID", &child.id().to_string(), "/T", "/F"]))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    /// 명령 한 줄을 셸로 실행한다.
    pub fn shell(line: &str) -> Command {
        let mut command = Command::new("cmd.exe");
        command.raw_arg(format!("/D /S /C \"chcp 65001>nul & {line}\""));
        command
    }

    pub fn npm() -> Command {
        let mut command = Command::new("cmd");
        command.args(["/c", "npm"]);
        command
    }

    pub fn curl() -> PathBuf {
        windows().join("System32/curl.exe")
    }

    /// 새 터미널 창에서 실행한다. 돌려주는 프로세스는 창의 일이 끝날 때까지 살아 있다.
    pub fn terminal(command: &mut Command, _scratch: &Path) -> Result<Child> {
        Ok(command.creation_flags(0x10).spawn()?)
    }

    /// CLI를 찾을 폴더(PATH 밖)와 파일 이름 뒤에 붙는 말.
    pub fn cli_folders() -> Vec<PathBuf> {
        let mut folders = vec![crate::context::home().join("scoop/shims")];
        if let Some(appdata) = std::env::var_os("APPDATA") {
            folders.push(PathBuf::from(appdata).join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            folders.extend([
                local.join("Microsoft/WinGet/Links"),
                local.join("Programs/OpenAI/Codex/bin"),
            ]);
        }
        folders
    }
    pub const SUFFIXES: &[&str] = &[".exe", ".cmd", ".bat", ""];
    /// OCM 폴더에 npm으로 깐 Claude Code의 실행 파일.
    pub const LOCAL_CLAUDE: (&str, &str) = ("win32", "claude.exe");

    pub fn runnable(path: &Path) -> bool {
        path.is_file()
    }

    pub fn korean() -> bool {
        use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
        const KOREAN: u16 = 0x12;
        (unsafe { GetUserDefaultUILanguage() } & 0x3ff) == KOREAN
    }

    /// 설정에서 애니메이션 효과를 꺼 두었으면 거짓.
    pub fn motion() -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
        let mut on = 1_i32;
        let read = unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0)
        };
        read == 0 || on != 0
    }

    /// Pretendard에 없는 글자를 받을 글꼴.
    pub fn fonts() -> Vec<PathBuf> {
        ["Fonts/malgun.ttf", "Fonts/seguisym.ttf"].map(|file| windows().join(file)).to_vec()
    }

    /// 처음 여는 창의 크기. 작업 표시줄을 뺀 화면에 들어가게 한다.
    pub fn window_size() -> [f32; 2] {
        use windows_sys::Win32::{
            Foundation::RECT,
            UI::{
                HiDpi::GetDpiForSystem,
                WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW},
            },
        };
        let mut area = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let mut size = [1350.0_f32, 860.0_f32];
        if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) } != 0 {
            let scale = (unsafe { GetDpiForSystem() }.max(96)) as f32 / 96.0;
            size[0] = size[0].min(((area.right - area.left) as f32 / scale - 28.0).max(790.0));
            size[1] = size[1].min(((area.bottom - area.top) as f32 / scale - 50.0).max(520.0));
        }
        size
    }

    pub const PDF_FILE: &str = "pdf-pages.ps1";
    const PDF_SCRIPT: &str = include_str!("pdf/pages.ps1");

    /// PDF를 쪽마다 PNG로 그리는 명령. Windows에 들어 있는 PDF 기능을 쓴다.
    pub fn pdf(script: &Path) -> Result<Command> {
        std::fs::write(script, PDF_SCRIPT)?;
        let mut command = Command::new(windows().join("System32/WindowsPowerShell/v1.0/powershell.exe"));
        command
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(script);
        Ok(command)
    }
}

#[cfg(not(windows))]
mod system {
    use super::*;
    use crate::context::home;
    use std::{
        fs,
        io::Read,
        os::unix::{fs::PermissionsExt, process::CommandExt},
        process::Stdio,
        sync::mpsc,
        thread,
        time::Duration,
    };

    /// Finder에서 켠 앱은 `claude`, `node`, `brew`가 있는 PATH를 물려받지 못한다.
    /// 로그인 셸의 PATH와 흔히 쓰는 폴더를 더한다. 스레드를 만들기 전에 한 번 부른다.
    pub fn prepare() {
        let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths)
            .collect();
        if std::env::var_os("TERM").is_none()
            && let Some(path) = shell_path()
        {
            folders.splice(0..0, std::env::split_paths(&path).collect::<Vec<_>>());
        }
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        folders.extend(
            [".local/bin", ".npm-global/bin", ".bun/bin", ".volta/bin", ".claude/local"]
                .map(|folder| home().join(folder)),
        );
        let mut seen = std::collections::HashSet::new();
        folders.retain(|folder| folder.is_absolute() && seen.insert(folder.clone()));
        if let Ok(path) = std::env::join_paths(folders) {
            unsafe { std::env::set_var("PATH", path) };
        }
        if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|name| std::env::var_os(name).is_none()) {
            unsafe { std::env::set_var("LC_CTYPE", "UTF-8") };
        }
    }

    fn shell_path() -> Option<String> {
        const MARK: &str = "OCM_PATH=";
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
        let mut command = Command::new(shell);
        let mut child = quiet(command.args(["-ilc", &format!("printf '\\n{MARK}%s\\n' \"$PATH\"")]))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut output = child.stdout.take()?;
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = output.read_to_end(&mut bytes);
            let _ = send.send(bytes);
        });
        // 셸 설정이 오래 걸리거나 멈춰 있으면 기다리지 않는다.
        let bytes = receive.recv_timeout(Duration::from_secs(4));
        kill_tree(&child);
        let _ = child.kill();
        let _ = child.wait();
        String::from_utf8_lossy(&bytes.ok()?)
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix(MARK).map(str::to_owned))
    }

    /// 자료를 둘 폴더. 앱 묶음 안에는 쓸 수 없으므로 사용자 자료 폴더를 쓴다.
    pub fn data_root(_program: &Path) -> PathBuf {
        if cfg!(target_os = "macos") {
            home().join("Library/Application Support/OCM")
        } else {
            home().join(".local/share/ocm")
        }
    }

    const OPEN: &str = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };

    fn run(command: &mut Command) -> Result<()> {
        let output = command.stdin(Stdio::null()).output()?;
        if output.status.success() {
            return Ok(());
        }
        let reason = String::from_utf8_lossy(&output.stderr);
        Err(crate::trf!("대상을 열지 못했습니다 · {}", "Could not open the target · {}", crate::shorten(reason.trim(), 200)).into())
    }

    pub fn open(target: &OsStr) -> Result<()> {
        run(Command::new(OPEN).arg(target))
    }

    /// 파일을 고른 채로 그 폴더를 연다.
    pub fn reveal(path: &Path) -> Result<()> {
        if cfg!(target_os = "macos") {
            run(Command::new(OPEN).arg("-R").arg(path))
        } else {
            open(path.parent().unwrap_or(path).as_os_str())
        }
    }

    /// 따로 묶어 두어, 멈출 때 그 아래에서 켜진 것까지 함께 끝낼 수 있게 한다.
    pub fn quiet(command: &mut Command) -> &mut Command {
        command.process_group(0)
    }

    /// 프로그램과 그 아래에서 켜진 것까지 모두 끝낸다.
    /// AI가 띄운 셸은 저마다 다른 묶음을 쓰므로 부모를 따라 찾는다.
    pub fn kill_tree(child: &Child) {
        let root = child.id() as i32;
        let mut family = vec![root];
        if let Ok(output) = Command::new("/bin/ps").args(["-axo", "pid=,ppid="]).output() {
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            let pairs: Vec<(i32, i32)> = text
                .lines()
                .filter_map(|line| {
                    let mut numbers = line.split_whitespace().filter_map(|word| word.parse().ok());
                    Some((numbers.next()?, numbers.next()?))
                })
                .collect();
            let mut at = 0;
            while at < family.len() {
                let parent = family[at];
                family.extend(pairs.iter().filter(|(_, owner)| *owner == parent).map(|(pid, _)| *pid));
                at += 1;
            }
        }
        unsafe {
            libc::killpg(root, libc::SIGKILL);
            for pid in family {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }

    /// 명령 한 줄을 셸로 실행한다.
    pub fn shell(line: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", line]);
        command
    }

    pub fn npm() -> Command {
        Command::new("npm")
    }

    pub fn curl() -> PathBuf {
        "/usr/bin/curl".into()
    }

    fn quoted(text: &OsStr) -> String {
        format!("'{}'", text.to_string_lossy().replace('\'', r"'\''"))
    }

    /// 터미널 앱의 새 창에서 실행한다. 돌려주는 프로세스는 창의 일이 끝날 때까지 살아 있다.
    pub fn terminal(command: &mut Command, scratch: &Path) -> Result<Child> {
        fs::create_dir_all(scratch)?;
        let id = crate::store::id();
        let script = scratch.join(format!("terminal-{id}.command"));
        let done = scratch.join(format!("terminal-{id}.done"));
        let mut text = format!(
            "#!/bin/sh\ntrap 'code=$?; echo $code > {}' EXIT\ntrap 'exit 129' HUP INT TERM\nclear\n",
            quoted(done.as_os_str()).replace('\'', "\"")
        );
        if let Some(folder) = command.get_current_dir() {
            text.push_str(&format!("cd {} || exit 1\n", quoted(folder.as_os_str())));
        }
        if let Some(path) = std::env::var_os("PATH") {
            text.push_str(&format!("export PATH={}\n", quoted(&path)));
        }
        for (name, value) in command.get_envs() {
            if let Some(value) = value {
                text.push_str(&format!("export {}={}\n", name.to_string_lossy(), quoted(value)));
            }
        }
        text.push_str(&quoted(command.get_program()));
        for arg in command.get_args() {
            text.push(' ');
            text.push_str(&quoted(arg));
        }
        text.push('\n');
        fs::write(&script, text)?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700))?;
        // 한 시간이 지나도 끝나지 않으면 기다리기를 그만둔다. 터미널 창은 그대로 둔다.
        let wait = "open -a Terminal \"$1\" || exit 1; n=0; while [ ! -s \"$2\" ]; do n=$((n+1)); \
                    [ $n -gt 3600 ] && exit 1; sleep 1; done; code=$(cat \"$2\"); rm -f \"$1\" \"$2\"; exit \"$code\"";
        let mut waiter = Command::new("/bin/sh");
        waiter
            .args(["-c", wait, "ocm"])
            .arg(&script)
            .arg(&done)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(quiet(&mut waiter).spawn()?)
    }

    /// CLI를 찾을 폴더(PATH 밖)와 파일 이름 뒤에 붙는 말.
    pub fn cli_folders() -> Vec<PathBuf> {
        vec!["/Applications/Codex.app/Contents/Resources".into()]
    }
    pub const SUFFIXES: &[&str] = &[""];
    /// OCM 폴더에 npm으로 깐 Claude Code의 실행 파일.
    pub const LOCAL_CLAUDE: (&str, &str) = ("darwin", "claude");

    pub fn runnable(path: &Path) -> bool {
        fs::metadata(path).is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
    }

    fn preference(domain: &str, key: &str) -> String {
        Command::new("/usr/bin/defaults")
            .args(["read", domain, key])
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
            .unwrap_or_default()
    }

    pub fn korean() -> bool {
        let languages = preference("-g", "AppleLanguages");
        languages
            .split(['(', ')', ',', '"', '\n', ' '])
            .find(|word| !word.is_empty())
            .is_some_and(|word| word.starts_with("ko"))
    }

    /// 설정에서 '동작 줄이기'를 켜 두었으면 거짓.
    pub fn motion() -> bool {
        preference("com.apple.universalaccess", "reduceMotion").trim() != "1"
    }

    /// Pretendard에 없는 글자를 받을 글꼴.
    pub fn fonts() -> Vec<PathBuf> {
        ["Supplemental/Arial Unicode.ttf", "Apple Symbols.ttf"]
            .map(|file| Path::new("/System/Library/Fonts").join(file))
            .to_vec()
    }

    /// 처음 여는 창의 크기. 화면보다 크면 창을 만들 때 화면에 맞춰 줄어든다.
    pub fn window_size() -> [f32; 2] {
        [1350.0, 820.0]
    }

    pub const PDF_FILE: &str = "pdf-pages.js";
    const PDF_SCRIPT: &str = include_str!("pdf/pages.js");

    /// PDF를 쪽마다 PNG로 그리는 명령. macOS에 들어 있는 PDFKit을 쓴다.
    pub fn pdf(script: &Path) -> Result<Command> {
        fs::write(script, PDF_SCRIPT)?;
        let mut command = Command::new("/usr/bin/osascript");
        command.args(["-l", "JavaScript"]).arg(script);
        Ok(command)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::Instant;

        #[test]
        fn stopping_also_ends_what_the_program_started() {
            let mark = std::env::temp_dir().join(format!("ocm-kill-{}", crate::store::id()));
            // 아래에서 켠 셸이 다른 묶음으로 옮겨 가도 끝나야 한다.
            let line = format!("set -m; (sleep 2; touch '{}') & wait", mark.display());
            let mut child = quiet(&mut shell(&line)).spawn().unwrap();
            thread::sleep(Duration::from_millis(500));
            kill_tree(&child);
            child.wait().unwrap();
            thread::sleep(Duration::from_millis(2500));
            assert!(!mark.exists());
        }

        #[test]
        fn login_shell_path_is_read_quickly() {
            let start = Instant::now();
            let path = shell_path();
            assert!(start.elapsed() < Duration::from_secs(6));
            assert!(path.is_none_or(|path| path.contains("/bin")));
        }
    }
}
