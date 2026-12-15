use crate::{platform, tr, trf};
use crate::{
    Result,
    context::{Compiled, home},
    media::{self, Kind},
    quiet, shorten,
    store::{self, Message, Output, Room, Run},
    usable_path,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant},
};

mod duo;
pub use duo::Duo;

#[derive(Clone)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub role: String,
    pub command: String,
    pub args: Vec<String>,
    pub executable: Option<PathBuf>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Config {
    agents: Vec<Configured>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Configured {
    id: String,
    name: String,
    role: String,
    command: String,
    args: Vec<String>,
}

pub fn discover(
    root: &Path,
    configured: &BTreeMap<String, String>,
) -> (Vec<Agent>, Option<String>) {
    let path = root.join("orchestra.config.json");
    let (config, error) = if path.is_file() {
        match store::read_json::<Config>(&path) {
            Ok(value) => (value, None),
            Err(error) => (
                Config::default(),
                Some(trf!(
                    "orchestra.config.json을 읽을 수 없습니다 · {error}", "Could not read orchestra.config.json · {error}"
                )),
            ),
        }
    } else {
        (Config::default(), None)
    };
    let mut values: Vec<Agent> = [
        ("claude", "Claude", tr("작업 총괄", "Lead")),
        ("codex", "Codex", tr("이미지 · 작업 지원", "Images and support")),
    ]
    .into_iter()
    .map(|(id, name, role)| Agent {
        id: id.into(),
        name: name.into(),
        role: role.into(),
        command: id.into(),
        args: vec![],
        executable: None,
    })
    .collect();
    for value in config.agents {
        if value.id.is_empty()
            || value.command.is_empty()
            || ["user", "system"].contains(&value.id.as_str())
        {
            continue;
        }
        if let Some(agent) = values.iter_mut().find(|agent| agent.id == value.id) {
            agent.command = value.command;
            agent.args = value.args;
        } else {
            values.push(Agent {
                name: if value.name.is_empty() {
                    value.id.clone()
                } else {
                    value.name
                },
                role: if value.role.is_empty() {
                    tr("작업 지원", "Support").into()
                } else {
                    value.role
                },
                id: value.id,
                command: value.command,
                args: value.args,
                executable: None,
            });
        }
    }
    for agent in &mut values {
        if let Some(command) = configured.get(&agent.id).filter(|value| !value.is_empty()) {
            agent.command.clone_from(command);
        }
        agent.executable = find_executable(root, &agent.command);
    }
    (values, error)
}

/// 이름만으로 설치된 명령을 찾는다(예: `ant`).
pub fn find_command(name: &str) -> Option<PathBuf> {
    find_executable(Path::new("."), name)
}

fn find_executable(root: &Path, name: &str) -> Option<PathBuf> {
    if name.contains(['/', '\\']) {
        let path = root.join(name);
        return path.is_file().then_some(path);
    }
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .collect();
    folders.push(home().join(".local/bin"));
    folders.extend(platform::cli_folders());
    for folder in folders {
        for suffix in platform::SUFFIXES {
            let path = folder.join(format!("{name}{suffix}"));
            if platform::runnable(&path) {
                return Some(path);
            }
        }
    }
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let (system, file) = platform::LOCAL_CLAUDE;
    let local = root.join(format!(
        ".orchestra/cli/node_modules/@anthropic-ai/claude-code-{system}-{arch}/{file}"
    ));
    (name == "claude" && local.is_file()).then_some(local)
}

/// OCM을 Claude Code 안에서 띄우면 물려받는 호스트 세션 표시. 자식 Claude에 넘기면
/// 대화가 저장되지 않거나(`CLAUDE_CODE_CHILD_SESSION`) 호스트 세션에 붙으려 하므로 지운다.
/// 사용자가 설정한 값(예: `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE`)은 남긴다.
pub fn host_markers() -> Vec<String> {
    const EXACT: [&str; 25] = [
        "CLAUDECODE",
        "CLAUDE_PID",
        "CLAUDE_PREVIEW_CLASSIFIER_FLOOR",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_SESSION_ATTENDED",
        "CLAUDE_CODE_TERMINAL_MCP_TOOLS",
        "CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH",
        "CLAUDE_CODE_DESKTOP_APP_VERSION",
        "CLAUDE_CODE_REPORT_FINDINGS",
        "CLAUDE_CODE_STARTUP_FAILURE_RESULTS",
        "CLAUDE_CODE_DISABLE_TERMINAL_TITLE",
        "CLAUDE_CODE_DISABLE_CRON",
        "CLAUDE_CODE_EAGER_FLUSH",
        "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING",
        "CLAUDE_CODE_ENABLE_ASK_USER_QUESTION_TOOL",
        "CLAUDE_CODE_SIMPLE",
        "CLAUDE_CODE_ACCOUNT_UUID",
        "CLAUDE_CODE_ORGANIZATION_UUID",
        "CLAUDE_CODE_USER_EMAIL",
        "MCP_CONNECTION_NONBLOCKING",
        "MCP_SERVER_CONNECTION_BATCH_SIZE",
        "CLAUDE_CODE_FORCE_SESSION_PERSISTENCE",
        "CLAUDE_CODE_SSE_PORT",
        "CLAUDE_CODE_IDE_HOST_OVERRIDE",
    ];
    const PREFIXES: [&str; 5] = [
        "CLAUDE_CODE_CHILD_",
        "CLAUDE_CODE_HOST_",
        "CLAUDE_CODE_MESSAGING_",
        "CLAUDE_CODE_EMIT_",
        "CLAUDE_AGENT_SDK_",
    ];
    std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| {
            EXACT.contains(&name.as_str()) || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        })
        .collect()
}

fn command(agent: &Agent) -> Result<Command> {
    let executable = agent
        .executable
        .as_ref()
        .ok_or_else(|| trf!("{} CLI를 찾을 수 없습니다.", "{} CLI not found.", agent.name))?;
    let mut command = if executable
        .extension()
        .is_some_and(|ext| ["cjs", "mjs", "js"].iter().any(|value| ext == *value))
    {
        let mut node = Command::new("node");
        node.arg(executable);
        node
    } else {
        Command::new(executable)
    };
    for name in host_markers() {
        command.env_remove(name);
    }
    Ok(command)
}

/// 설치된 것보다 새 버전이 나와 있는 CLI.
#[derive(Clone)]
pub struct NewVersion {
    pub id: String,
    pub name: String,
    pub current: String,
    pub latest: String,
}

fn version_numbers(text: &str) -> Option<(String, Vec<u64>)> {
    let word = text
        .split_whitespace()
        .find(|word| word.contains('.') && word.starts_with(|first: char| first.is_ascii_digit()))?;
    let numbers = word
        .split(['.', '-'])
        .map_while(|part| part.parse().ok())
        .collect::<Vec<u64>>();
    (numbers.len() >= 2).then(|| (word.to_owned(), numbers))
}

fn output_text(command: &mut Command) -> Result<String> {
    let output = quiet(command).stdin(Stdio::null()).output()?;
    if !output.status.success() {
        return Err(shorten(String::from_utf8_lossy(&output.stderr).trim(), 600).into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn package(agent: &Agent) -> Option<&'static str> {
    match agent.id.as_str() {
        "claude" => Some("@anthropic-ai/claude-code"),
        "codex" => Some("@openai/codex"),
        _ => None,
    }
}

fn installed(agent: &Agent) -> Option<(String, Vec<u64>)> {
    version_numbers(&output_text(command(agent).ok()?.arg("--version")).ok()?)
}

/// 이 CLI의 새 버전이 나와 있으면 알려 준다. 최신 버전 번호는 npm에서 읽는다.
pub fn new_version(agent: &Agent) -> Option<NewVersion> {
    let package = package(agent)?;
    let (current, have) = installed(agent)?;
    let mut npm = platform::npm();
    let (latest, newest) =
        version_numbers(&output_text(npm.args(["view", package, "version"])).ok()?)?;
    (newest > have).then(|| NewVersion {
        id: agent.id.clone(),
        name: agent.name.clone(),
        current,
        latest,
    })
}

/// CLI를 최신 버전으로 올리고, 올린 뒤의 버전을 돌려준다.
pub fn update(agent: &Agent) -> Result<String> {
    let executable = agent.executable.as_ref().ok_or(tr("CLI를 찾을 수 없습니다.", "CLI not found."))?;
    // npm으로 깐 것은 그 폴더에 npm으로 다시 깔고, 그 밖에는 CLI의 자체 업데이트를 쓴다.
    let prefix = executable
        .ancestors()
        .find(|folder| folder.file_name().is_some_and(|name| name == "node_modules"))
        .and_then(Path::parent);
    let mut process = match (prefix, package(agent)) {
        (Some(prefix), Some(package)) if agent.id == "claude" => {
            let mut npm = platform::npm();
            npm.args(["install", "--prefix"])
                .arg(prefix)
                .arg(format!("{package}@latest"));
            npm
        }
        _ => {
            let mut own = command(agent)?;
            own.arg("update");
            own
        }
    };
    output_text(&mut process)?;
    installed(agent)
        .map(|(version, _)| version)
        .ok_or_else(|| tr("업데이트한 뒤 버전을 확인하지 못했습니다.", "Could not confirm the version after updating.").into())
}

pub fn auth(claude: Option<&Agent>) -> &'static str {
    let Some(agent) = claude.filter(|agent| agent.executable.is_some()) else {
        return "missing";
    };
    let Ok(mut process) = command(agent) else {
        return "unknown";
    };
    let Ok(output) = quiet(process.args(["auth", "status"])).output() else {
        return "unknown";
    };
    match serde_json::from_slice::<Value>(&output.stdout)
        .ok()
        .and_then(|data| data["loggedIn"].as_bool())
    {
        Some(true) => "ready",
        Some(false) => "login",
        None => "unknown",
    }
}

pub fn interactive(agent: &Agent, cwd: &Path, session: Option<&str>, login: bool) -> Result<()> {
    let mut process = command(agent)?;
    process.current_dir(cwd);
    if login {
        process.args(["auth", "login"]);
    } else {
        process.args(&agent.args);
        if let Some(id) = session {
            process.args(["--resume", id]);
        }
    }
    if !process.status()?.success() {
        return Err(tr("Claude Code가 오류로 종료됐습니다.", "Claude Code exited with an error.").into());
    }
    Ok(())
}

pub enum Event {
    Preview {
        agent: String,
        label: String,
        text: String,
    },
    Stored(Box<Room>),
    Done(Box<Room>),
    /// Claude CLI가 알려 준 사용량 한도(`rate_limit_info`).
    Limits(Value),
    /// AI가 방금 쓴 도구 하나. 첫 줄이 제목, 나머지가 상세 내용이다.
    Step(String),
    /// 사용자의 승인이나 답이 있어야 다음으로 넘어간다.
    Ask(Ask),
    /// 지금 일하는 AI의 모델·추론 수준(`모델 · 수준`)과, 돌고 있는 하위 에이전트의 설명.
    Work { model: String, helpers: Vec<String> },
}

/// Codex 설정 파일에 적힌 기본 모델과 추론 수준.
fn codex_defaults() -> (Option<String>, Option<String>) {
    let path = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".codex"))
        .join("config.toml");
    let text = fs::read_to_string(path).unwrap_or_default();
    let value = |key: &str| {
        // 표([section])가 나오기 전의 맨 위 값만 본다.
        text.lines()
            .take_while(|line| !line.trim_start().starts_with('['))
            .find_map(|line| {
                let (name, value) = line.split_once('=')?;
                (name.trim() == key).then(|| value.trim().trim_matches('"').to_owned())
            })
            .filter(|value| !value.is_empty())
    };
    (value("model"), value("model_reasoning_effort"))
}

/// AI가 사용자에게 묻는 것. 도구 사용 승인이거나, 선택지가 있는 질문이다.
pub struct Ask {
    pub agent: String,
    /// 승인을 구하는 도구의 제목과 상세 내용. 질문이면 비어 있다.
    pub title: String,
    pub detail: String,
    pub questions: Vec<Question>,
    /// "앞으로 묻지 않기"를 고를 수 있다.
    pub always: bool,
    pub reply: Sender<Answer>,
}

pub struct Question {
    pub text: String,
    /// (선택지, 설명)
    pub options: Vec<(String, String)>,
    pub multi: bool,
}

pub enum Answer {
    Allow,
    Always,
    Deny,
    /// 질문 순서대로의 답.
    Answers(Vec<String>),
}

thread_local! {
    /// 방금 끝난 실행이 쓴 도구들과 컨텍스트 양. 그 답을 방에 적을 때 함께 옮긴다.
    static STEPS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static CONTEXT: std::cell::Cell<Option<[u64; 2]>> = const { std::cell::Cell::new(None) };
}

/// Codex가 끝낸 일 하나를 Claude의 도구 이름에 맞춰 적는다.
fn codex_step(item: &Value) -> Option<String> {
    let text = |key: &str| item[key].as_str().unwrap_or_default();
    let (name, summary, detail) = match text("type") {
        "command_execution" => (
            "Bash",
            text("command").to_owned(),
            format!("{}\n\n{}", text("command"), shorten(text("aggregated_output"), 4000)),
        ),
        "file_change" => {
            let paths: Vec<_> = item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|change| change["path"].as_str())
                .collect();
            ("Edit", paths.first().copied().unwrap_or_default().to_owned(), paths.join("\n"))
        }
        "web_search" => ("WebSearch", text("query").to_owned(), String::new()),
        "mcp_tool_call" => (
            tr("도구", "Tool"),
            format!("{} {}", text("server"), text("tool")),
            String::new(),
        ),
        "image_generation" => (tr("이미지 생성", "Image generation"), text("saved_path").to_owned(), String::new()),
        _ => return None,
    };
    let summary = shorten(&summary.replace(['\r', '\n'], " "), 140);
    Some(format!("{name} · {summary}\n{}", detail.trim()))
}

pub struct Job {
    pub room: Room,
    pub agents: Vec<Agent>,
    pub compiled: Compiled,
    pub id: String,
    pub user_id: String,
    pub prompt_dir: PathBuf,
    pub stop: Arc<AtomicBool>,
    pub tx: Sender<Event>,
    /// 작업 종류별 담당과 모델.
    pub tasks: store::TaskRules,
    /// 있으면 공동 개발로 실행한다.
    pub duo: Option<Duo>,
    /// 요청 없이, 두 데스크톱 앱에 보일 세션만 만든다.
    pub setup: bool,
}

struct Invocation<'a> {
    cwd: &'a Path,
    title: &'a str,
    stop: &'a AtomicBool,
    instruction: Option<&'a Path>,
    resume: Option<&'a str>,
    session_id: Option<&'a str>,
    uuid: Option<&'a str>,
    material: &'a [String],
    images: &'a [PathBuf],
    /// 실행 중 받은 세션 ID. 작업이 실패해도 생긴 세션을 추적할 수 있다.
    started: Option<&'a std::cell::Cell<Option<String>>>,
    models: &'a store::ModelChoice,
    /// Claude에게 확인 없이 허용할 도구. 공동 개발의 완료 확인 명령에 쓴다.
    allow: &'a [String],
    limits: Option<&'a std::sync::Mutex<crate::usage::Limits>>,
    /// 다시 이어 쓰지 않을 대화. Claude는 기록을 남기지 않는다.
    once: bool,
    /// 오래 이어지는 일. 대화가 이 크기를 넘으면 CLI가 앞부분을 요약하게 한다.
    compact: Option<u64>,
}

/// 설정 파일의 인자에서 방에서 고른 값과 겹치는 옵션(값 포함)을 뺀다.
fn without(args: &[String], flags: &[&str]) -> Vec<String> {
    let mut output = Vec::new();
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
            continue;
        }
        if flags.contains(&arg.as_str()) {
            skip = true;
            continue;
        }
        if flags
            .iter()
            .any(|flag| flag.starts_with("--") && arg.starts_with(&format!("{flag}=")))
        {
            continue;
        }
        output.push(arg.clone());
    }
    output
}

#[derive(Default)]
struct Response {
    text: String,
    session: Option<String>,
    message_id: Option<String>,
    commands: Vec<String>,
    has_output: bool,
}

/// 승인 요청이나 질문을 화면에 보내고 답을 기다려, CLI에 돌려줄 응답을 만든다.
fn ask_user(
    agent: &str,
    request: &Value,
    tx: &Sender<Event>,
    stop: &AtomicBool,
) -> Option<(Value, String)> {
    let input = &request["input"];
    let name = request["tool_name"].as_str().unwrap_or_default();
    let questions: Vec<Question> = if name == "AskUserQuestion" {
        input["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| Question {
                text: item["question"].as_str().unwrap_or_default().to_owned(),
                options: item["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|option| {
                        (
                            option["label"].as_str().unwrap_or_default().to_owned(),
                            option["description"].as_str().unwrap_or_default().to_owned(),
                        )
                    })
                    .collect(),
                multi: item["multiSelect"].as_bool() == Some(true),
            })
            .collect()
    } else {
        Vec::new()
    };
    let (title, detail) = if questions.is_empty() {
        crate::context::tool_call(name, input)
    } else {
        Default::default()
    };
    let suggestions = &request["permission_suggestions"];
    let (reply, answers) = mpsc::channel();
    let asked = title.clone();
    let _ = tx.send(Event::Ask(Ask {
        agent: agent.into(),
        title,
        detail: shorten(&detail, 3000),
        always: questions.is_empty() && suggestions.as_array().is_some_and(|list| !list.is_empty()),
        questions,
        reply,
    }));
    let answer = loop {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        match answers.recv_timeout(Duration::from_millis(80)) {
            Ok(answer) => break answer,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break Answer::Deny,
        }
    };
    Some(match answer {
        Answer::Allow => (
            json!({"behavior":"allow","updatedInput":input}),
            trf!("승인 · {asked}", "Approved · {asked}"),
        ),
        Answer::Always => (
            json!({"behavior":"allow","updatedInput":input,"updatedPermissions":suggestions}),
            trf!("승인 · {asked}", "Approved · {asked}"),
        ),
        Answer::Deny => (
            json!({"behavior":"deny","message":tr("사용자가 허용하지 않았습니다.", "The user did not allow this.")}),
            trf!("거절 · {asked}", "Denied · {asked}"),
        ),
        Answer::Answers(list) => {
            let mut filled = input.clone();
            let mut answers = serde_json::Map::new();
            let mut record = String::from(tr("질문과 답", "Q&A"));
            for (question, answer) in input["questions"].as_array().into_iter().flatten().zip(list) {
                let question = question["question"].as_str().unwrap_or_default();
                record.push_str(&format!("\n{question}\n→ {answer}"));
                answers.insert(question.to_owned(), json!(answer));
            }
            filled["answers"] = Value::Object(answers);
            (json!({"behavior":"allow","updatedInput":filled}), record)
        }
    })
}

fn interrupt(child: &mut Child) {
    platform::kill_tree(child);
    let _ = child.kill();
    let _ = child.wait();
}

fn read_pipe(
    stream: impl std::io::Read + Send + 'static,
    stdout: bool,
    lines: Sender<(bool, String)>,
) {
    thread::spawn(move || {
        for line in BufReader::new(stream)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if lines.send((stdout, line)).is_err() {
                break;
            }
        }
    });
}

/// 두 AI에게 알려 주는 도구 나누기.
fn tools() -> &'static str {
    tr(
        "각자 설치된 스킬과 플러그인을 쓸 수 있습니다.\n\
- 크롬: 사용자의 크롬(로그인된 탭)을 보거나 조작하는 일은 Claude가 claude-in-chrome 도구로 합니다. browser-use, Playwright, 새 크롬 실행처럼 로그인되지 않은 별도 브라우저를 띄우지 마세요. claude-in-chrome이 없으면 사용자에게 크롬의 Claude 확장 프로그램 연결을 확인해 달라고 하세요. Codex는 OCM 안에서 크롬 확장 프로그램을 쓸 수 없으니, 크롬 일은 Claude가 맡습니다.\n\
- 영상: Codex에는 영상과 소리를 직접 보는 Video Understanding 도구가 있습니다. 이 도구는 이 PC의 영상 파일만 엽니다. 유튜브·SNS 링크라면 Claude가 `uvx yt-dlp`로 작업 폴더에 영상 파일을 받아 그 경로를 넘깁니다. Codex의 격리 환경은 인터넷이 막혀 있어 직접 받지 못합니다. Codex는 영상 파일을 받으면 Video Understanding으로 보고, 영상을 볼 수 없다고 답하지 마세요.\n\
- 화면 조작: Claude는 OCM 안에서 Computer Use를 쓸 수 없습니다. 런처, 설치 프로그램, 게임 엔진 편집기처럼 화면에서 눌러야 하는 PC 프로그램 조작은 작업 종류 desktop으로 Codex에 맡기세요. 맡길 때는 어느 프로그램에서 무엇을 눌러 어떤 결과를 얻어야 하는지 적습니다. Codex가 \"Computer Use was not approved to use …\" 오류를 받으면 다시 시도하지 말고, 사용자에게 Codex 앱에서 그 프로그램을 \"항상 허용\"해 달라고 하세요. OCM이 연 Codex 대화에는 앱에서 대화마다 준 허용이 넘어오지 않습니다.\n\
- 로그인, 결제, 약관 동의, 무언가를 지우거나 보내는 단추는 누르지 말고 사용자에게 물으세요.",
        "Each of you can use the skills and plugins you have installed.\n\
- Chrome: viewing or operating the user's Chrome (its signed-in tabs) is Claude's job, with the claude-in-chrome tools. Do not start a separate browser that is not signed in, such as browser-use, Playwright or a new Chrome. If claude-in-chrome is missing, ask the user to check that Chrome's Claude extension is connected. Codex cannot use the Chrome extension inside OCM, so Chrome work stays with Claude.\n\
- Video: Codex has a Video Understanding tool that watches and listens to videos directly. It opens only video files on this PC. For a YouTube or social link, Claude downloads the video into the working folder with `uvx yt-dlp` and passes the path; Codex's sandbox has no internet, so it cannot download it. When Codex gets a video file it uses Video Understanding and does not say it cannot watch videos.\n\
- Desktop control: Claude cannot use computer use inside OCM. Hand work that needs clicking through PC programs on screen, such as launchers, installers or game engine editors, to Codex with the task kind desktop, saying which program, what to click and what result is needed. If Codex gets \"Computer Use was not approved to use …\", it does not retry and asks the user to set that program to \"Always allow\" in the Codex app. Approvals the app gives per conversation do not carry over to conversations OCM opens.\n\
- Do not sign in, pay, accept terms, or press buttons that delete or send anything; ask the user instead.",
    )
}

const START: &str = "<<<위임>>>";
const END: &str = "<<<위임 끝>>>";

fn visible(text: &str) -> &str {
    if let Some(index) = text.find(START) {
        return text[..index].trim_end();
    }
    for (offset, _) in START
        .char_indices()
        .rev()
        .take_while(|(offset, _)| *offset > 0)
    {
        if let Some(prefix) = text.strip_suffix(&START[..offset]) {
            return prefix.trim_end();
        }
    }
    text
}

/// Codex의 Windows 격리는 드라이브 맨 위를 작업 폴더로 쓰지 못한다.
fn drive_check(agent: &Agent, cwd: &Path) -> Result<()> {
    if agent.id == "codex" && cfg!(windows) && crate::is_drive_root(cwd) {
        return Err(trf!(
            "작업 폴더가 드라이브 전체({})라 Codex가 Windows 격리 안에서 명령을 실행할 수 없습니다. 채팅방 설정에서 프로젝트 폴더를 작업 폴더로 골라 주세요.", "The working folder is a whole drive ({}), so Codex cannot run commands inside the Windows sandbox. Choose the project folder as the working folder in the chat settings.",
            cwd.display()
        )
        .into());
    }
    Ok(())
}

fn invoke(
    agent: &Agent,
    prompt: &str,
    options: Invocation<'_>,
    tx: &Sender<Event>,
) -> Result<Response> {
    if options.stop.load(Ordering::Acquire) {
        return Err(tr("작업이 중지되었습니다.", "Work stopped.").into());
    }
    drive_check(agent, options.cwd)?;
    let paid = crate::billing::current().api(&agent.id);
    let billing = crate::billing::env(&agent.id, options.once)?;
    STEPS.with_borrow_mut(Vec::clear);
    CONTEXT.set(None);
    let mut process = command(agent)?;
    for (name, value) in &billing {
        if value.is_empty() {
            process.env_remove(name);
        } else {
            process.env(name, value);
        }
    }
    process
        .current_dir(options.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut input = prompt.to_owned();
    if agent.id == "claude" {
        process
            .args([
                "-p",
                "--verbose",
                "--output-format",
                "stream-json",
                "--include-partial-messages",
                "--input-format",
                "stream-json",
                // 승인이 필요한 도구와 질문을 이 프로그램에 물어보게 한다.
                "--permission-prompt-tool",
                "stdio",
                "--permission-mode",
                options
                    .models
                    .permission
                    .as_deref()
                    .unwrap_or("acceptEdits"),
            ]);
        let mut flags = vec!["--permission-mode"];
        if options.models.claude_model.is_some() {
            flags.push("--model");
        }
        if options.models.claude_effort.is_some() {
            flags.push("--effort");
        }
        process.args(without(&agent.args, &flags));
        if let Some(model) = &options.models.claude_model {
            process.args(["--model", model]);
        }
        if let Some(effort) = &options.models.claude_effort {
            process.args(["--effort", effort]);
        }
        if let Some(resume) = options.resume {
            process.args(["--resume", resume]);
        } else if let Some(id) = options.session_id {
            process.args(["--session-id", id]);
        }
        if options.once {
            process.arg("--no-session-persistence");
        }
        if let Some(size) = options.compact.filter(|_| std::env::var_os("CLAUDE_CODE_AUTO_COMPACT_WINDOW").is_none()) {
            process.env("CLAUDE_CODE_AUTO_COMPACT_WINDOW", size.to_string());
        }
        if let Some(file) = options.instruction {
            process
                .arg("--append-system-prompt-file")
                .arg(file)
                .args(["--system-prompt-snapshot", "off"]);
        }
        // Chrome 확장으로 브라우저를 다루는 도구. 확장이 연결돼 있을 때만 동작한다.
        process.args(["--chrome", "--allowedTools=mcp__claude-in-chrome"]);
        for tool in options.allow {
            process.arg(format!("--allowedTools={tool}"));
        }
        process.args(["--name", options.title]);
        let content = if options.images.is_empty() {
            json!(prompt)
        } else {
            let mut blocks = vec![json!({"type":"text","text":prompt})];
            for path in options.images {
                let data = media::base64(&media::vision_jpeg(path)?);
                blocks.push(json!({"type":"image","source":{
                    "type":"base64","media_type":"image/jpeg","data":data
                }}));
            }
            json!(blocks)
        };
        let mut message = json!({"type":"user","parent_tool_use_id":null,
            "message":{"role":"user","content":content}});
        if let Some(uuid) = options.uuid {
            message["uuid"] = json!(uuid);
        }
        if !options.material.is_empty() {
            message["pasted_content"] = json!(options.material);
        }
        input = format!("{message}\n");
    } else if agent.id == "codex" {
        process
            .args([
                "-a",
                "never",
                "exec",
                "--json",
                "--sandbox",
                "workspace-write",
                "--color",
                "never",
                "--skip-git-repo-check",
            ]);
        let mut flags = vec![];
        if options.models.codex_model.is_some() {
            flags.extend(["--model", "-m"]);
        }
        process.args(without(&agent.args, &flags));
        if let Some(model) = &options.models.codex_model {
            process.args(["--model", model]);
        }
        if let Some(effort) = &options.models.codex_effort {
            process.arg("-c").arg(format!("model_reasoning_effort=\"{effort}\""));
        }
        if let Some(size) = options.compact {
            process.arg("-c").arg(format!("model_auto_compact_token_limit={size}"));
        }
        for path in options.images {
            // Clap accepts a comma-delimited list here. Files staged by OCM have
            // unique parent folders and the prompt also includes their full paths.
            if !path.to_string_lossy().contains(',') {
                process.arg("--image").arg(path);
            }
        }
        if let Some(thread) = options.resume {
            process.args(["resume", thread]);
        }
        process.arg("-");
    } else {
        process.args(&agent.args);
    }
    let mut child = quiet(&mut process).spawn()?;
    let (send, lines) = mpsc::channel();
    read_pipe(child.stdout.take().expect("stdout"), true, send.clone());
    read_pipe(child.stderr.take().expect("stderr"), false, send);
    // Claude는 실행 중에 승인 답을 받아야 하므로 입력을 열어 둔다. 결과가 나오면 닫는다.
    let stdin = Arc::new(std::sync::Mutex::new(child.stdin.take()));
    let keep_open = agent.id == "claude";
    {
        let stdin = stdin.clone();
        thread::spawn(move || {
            if let Ok(mut slot) = stdin.lock() {
                if let Some(pipe) = slot.as_mut() {
                    let _ = pipe.write_all(input.as_bytes());
                    let _ = pipe.flush();
                }
                if !keep_open {
                    *slot = None;
                }
            }
        });
    }
    let step = |text: String| {
        STEPS.with_borrow_mut(|steps| {
            if steps.len() < 400 {
                steps.push(text.clone());
            }
        });
        let _ = tx.send(Event::Step(text));
    };
    let (model, effort) = if agent.id == "codex" {
        let (model, effort) = codex_defaults();
        (options.models.codex_model.clone().or(model), options.models.codex_effort.clone().or(effort))
    } else if agent.id == "claude" {
        (options.models.claude_model.clone(), options.models.claude_effort.clone())
    } else {
        (None, None)
    };
    let api = paid.then(|| "API".to_owned());
    let mut model = [model, effort, api.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    // 하위 에이전트: (도구 호출 ID, 설명, 백그라운드 여부)
    let mut helpers: Vec<(String, String, bool)> = Vec::new();
    let work = |model: &str, helpers: &[(String, String, bool)]| {
        let _ = tx.send(Event::Work {
            model: model.to_owned(),
            helpers: helpers.iter().map(|item| item.1.clone()).collect(),
        });
    };
    work(&model, &helpers);
    let mut window = None;
    let mut response = Response::default();
    let mut stderr = String::new();
    let mut failure = None;
    let mut authentication_failed = false;
    let mut last_status = None;
    let mut label = tr("요청 처리 중", "Processing the request").to_owned();
    let mut messages: Vec<(String, String)> = Vec::new();
    let mut partial = String::new();
    let mut final_text = None;
    loop {
        if options.stop.load(Ordering::Acquire) {
            interrupt(&mut child);
            return Err(tr("작업이 중지되었습니다.", "Work stopped.").into());
        }
        let event = match lines.recv_timeout(Duration::from_millis(45)) {
            Ok(event) => event,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if last_status.is_none() {
                    last_status = child.try_wait()?;
                }
                continue;
            }
        };
        let (stdout, line) = event;
        if !stdout {
            stderr = shorten(&format!("{line}\n{stderr}"), 3500);
            continue;
        }
        if agent.id != "claude" && agent.id != "codex" {
            if response.text.len() < 400_000 {
                response.text.push_str(&line);
                response.text.push('\n');
            }
            let _ = tx.send(Event::Preview {
                agent: agent.id.clone(),
                label: label.clone(),
                text: response.text.clone(),
            });
            continue;
        }
        let Ok(json) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let kind = json["type"].as_str().unwrap_or_default();
        if agent.id == "claude" {
            // API 크레딧으로 쓸 때 오는 한도는 구독 사용량이 아니다.
            if kind == "rate_limit_event" && paid {
                continue;
            }
            if kind == "rate_limit_event" {
                if let Some(mut limits) = options.limits.and_then(|limits| limits.lock().ok()) {
                    crate::usage::claude_event(
                        &mut limits,
                        &json["rate_limit_info"],
                        chrono::Utc::now().timestamp(),
                    );
                }
                let _ = tx.send(Event::Limits(json["rate_limit_info"].clone()));
                continue;
            }
            if kind == "system" && json["subtype"] == "init" {
                // 모델을 정하지 않았으면 Claude Code가 실제로 고른 모델을 보여 준다.
                if options.models.claude_model.is_none()
                    && let Some(actual) = json["model"].as_str()
                {
                    model = [Some(actual.to_owned()), options.models.claude_effort.clone(), api.clone()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ");
                    work(&model, &helpers);
                }
                response.session = json["session_id"].as_str().map(str::to_owned);
                if let Some(slot) = options.started {
                    slot.set(response.session.clone());
                }
                response.commands = ["slash_commands", "skills"]
                    .into_iter()
                    .flat_map(|key| json[key].as_array().into_iter().flatten())
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect();
            }
            if kind == "system" && json["subtype"] == "commands_changed" {
                response.commands = json["commands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry["name"].as_str().map(str::to_owned))
                    .collect();
            }
            if kind == "control_request" && json["request"]["subtype"] == "can_use_tool" {
                let _ = tx.send(Event::Preview {
                    agent: agent.id.clone(),
                    label: tr("답을 기다리는 중", "Waiting for your answer").into(),
                    text: String::new(),
                });
                let Some((answer, record)) = ask_user(&agent.id, &json["request"], tx, options.stop) else {
                    interrupt(&mut child);
                    return Err(tr("작업이 중지되었습니다.", "Work stopped.").into());
                };
                step(record);
                let _ = tx.send(Event::Preview {
                    agent: agent.id.clone(),
                    label: label.clone(),
                    text: String::new(),
                });
                let reply = json!({"type":"control_response","response":{
                    "subtype":"success","request_id":json["request_id"],"response":answer}});
                if let Ok(mut slot) = stdin.lock() {
                    if let Some(pipe) = slot.as_mut() {
                        let _ = pipe.write_all(format!("{reply}\n").as_bytes());
                        let _ = pipe.flush();
                    }
                }
                continue;
            }
            if kind == "system" && json["subtype"] == "compact_boundary" {
                step(tr("컨텍스트 자동 압축\n대화가 길어져 앞부분을 요약했습니다.", "Context auto-compacted\nThe conversation grew long, so the earlier part was summarized.").into());
            }
            if kind == "assistant" && json["parent_tool_use_id"].is_null() {
                authentication_failed |= json["error"].as_str() == Some("authentication_failed");
                let usage = &json["message"]["usage"];
                let used: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"]
                    .iter()
                    .filter_map(|key| usage[*key].as_u64())
                    .sum();
                if used > 0 {
                    CONTEXT.set(Some([used, window.unwrap_or(0)]));
                }
                for block in json["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_use" && ["Agent", "Task"].contains(&block["name"].as_str().unwrap_or_default()) {
                        let input = &block["input"];
                        let about = input["description"].as_str().or(input["subagent_type"].as_str()).unwrap_or_default();
                        helpers.push((
                            block["id"].as_str().unwrap_or_default().to_owned(),
                            shorten(about, 60),
                            input["run_in_background"].as_bool() == Some(true),
                        ));
                        work(&model, &helpers);
                    }
                    if block["type"] == "tool_use" && block["name"] != "AskUserQuestion" {
                        let (title, detail) = crate::context::tool_call(
                            block["name"].as_str().unwrap_or_default(),
                            &block["input"],
                        );
                        step(format!("{title}\n{}", shorten(&detail, 4000)));
                    }
                }
                let text = json["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|block| block["type"] == "text")
                    .filter_map(|block| block["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if !text.is_empty() {
                    response.message_id = json["uuid"].as_str().map(str::to_owned);
                    update_message(
                        &mut messages,
                        json["message"]["id"].as_str().unwrap_or_default(),
                        text,
                    );
                }
                partial.clear();
            }
            if kind == "user" && json["parent_tool_use_id"].is_null() && !helpers.is_empty() {
                let before = helpers.len();
                for block in json["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_result" {
                        let id = block["tool_use_id"].as_str().unwrap_or_default();
                        // 백그라운드 하위 에이전트는 시작했다는 답만 먼저 오므로 남겨 둔다.
                        helpers.retain(|item| item.0 != id || item.2);
                    }
                }
                if helpers.len() != before {
                    work(&model, &helpers);
                }
            }
            if kind == "stream_event" {
                let item = &json["event"];
                if item["type"] == "message_start" {
                    partial.clear();
                }
                if item["delta"]["type"] == "text_delta" {
                    partial.push_str(item["delta"]["text"].as_str().unwrap_or_default());
                }
                if item["content_block"]["type"] == "tool_use" {
                    label = tool_label(item["content_block"]["name"].as_str()).into();
                }
            }
            if kind == "result" {
                if paid && let Some(cost) = json["total_cost_usd"].as_f64() {
                    step(trf!("API 비용 ${:.4}\n이번 실행에서 Console 계정의 크레딧으로 청구된 추정 금액입니다.", "API cost ${:.4}\nEstimated amount billed to the Console account's credits for this run.", cost));
                }
                if !helpers.is_empty() {
                    helpers.clear();
                    work(&model, &helpers);
                }
                // 더 보낼 것이 없으니 입력을 닫아 CLI가 끝나게 한다.
                if let Ok(mut slot) = stdin.lock() {
                    *slot = None;
                }
                window = json["modelUsage"]
                    .as_object()
                    .into_iter()
                    .flat_map(|models| models.values())
                    .filter_map(|model| model["contextWindow"].as_u64())
                    .max();
                if let (Some([used, _]), Some(window)) = (CONTEXT.get(), window) {
                    CONTEXT.set(Some([used, window]));
                }
                if let Some(id) = json["session_id"].as_str() {
                    response.session = Some(id.into());
                }
                if json["is_error"].as_bool() == Some(true) {
                    let errors = json["errors"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n");
                    failure = Some(
                        json["result"]
                            .as_str()
                            .filter(|text| !text.is_empty())
                            .unwrap_or(&errors)
                            .to_owned(),
                    );
                } else {
                    final_text = json["result"]
                        .as_str()
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned);
                    response.has_output = json["subtype"] == "success";
                }
            }
        } else {
            let item = &json["item"];
            if kind == "thread.started" {
                response.session = json["thread_id"].as_str().map(str::to_owned);
                if let Some(slot) = options.started {
                    slot.set(response.session.clone());
                }
            }
            if item["type"] == "agent_message" {
                if let Some(text) = item["text"].as_str() {
                    // 작업 도중의 진행 안내는 미리보기에만 쓰고, 결과에는 최종 답만 남긴다.
                    if item["phase"] == "final_answer" {
                        final_text = Some(text.to_owned());
                    }
                    update_message(
                        &mut messages,
                        item["id"].as_str().unwrap_or_default(),
                        text.into(),
                    );
                }
            } else if kind == "item.started" && item["type"] != "reasoning" {
                label = tool_label(item["type"].as_str()).into();
            }
            // Codex의 하위 에이전트(collab) 호출.
            if item["type"].as_str().is_some_and(|kind| kind.starts_with("collab")) {
                let id = item["id"].as_str().unwrap_or_default().to_owned();
                if kind == "item.started" && !helpers.iter().any(|item| item.0 == id) {
                    let about = item["prompt"].as_str().or(item["tool"].as_str()).unwrap_or_default();
                    helpers.push((id, shorten(about.lines().next().unwrap_or_default(), 60), false));
                    work(&model, &helpers);
                } else if kind == "item.completed" {
                    helpers.retain(|item| item.0 != id);
                    work(&model, &helpers);
                }
            }
            if kind == "item.completed" {
                if let Some(text) = codex_step(item) {
                    step(text);
                }
            }
            if kind == "item.completed"
                && item["type"] == "image_generation"
                && item["failure"].is_null()
            {
                response.has_output = true;
            }
            if kind == "turn.failed" {
                failure = json["error"]["message"].as_str().map(str::to_owned);
            }
        }
        let text = messages
            .iter()
            .map(|item| item.1.as_str())
            .chain((!partial.is_empty()).then_some(partial.as_str()))
            .collect::<Vec<_>>()
            .join("\n\n");
        let text = visible(&text);
        let _ = tx.send(Event::Preview {
            agent: agent.id.clone(),
            label: label.clone(),
            text: shorten(text, 100_000),
        });
    }
    let status = last_status.map(Ok).unwrap_or_else(|| child.wait())?;
    if !status.success() || failure.is_some() {
        if authentication_failed {
            return Err(tr("Claude Code CLI 로그인이 확인되지 않습니다. OCM의 연결 설정에서 Claude 로그인을 마친 뒤 다시 보내 주세요.", "Claude Code CLI is not signed in. Sign in to Claude under Connection settings in OCM, then send again.").into());
        }
        let message = failure.filter(|text| !text.is_empty()).unwrap_or_else(|| {
            if stderr.trim().is_empty() {
                trf!("CLI 실행 종료 · {status}", "CLI exited · {status}")
            } else {
                stderr.trim().into()
            }
        });
        return Err(shorten(&message, 1800).into());
    }
    if agent.id == "codex" {
        if let Some(context) = response.session.as_deref().and_then(crate::usage::codex_context) {
            CONTEXT.set(Some(context));
        }
    }
    if agent.id == "claude" || agent.id == "codex" {
        response.text = final_text.unwrap_or_else(|| {
            messages
                .into_iter()
                .map(|item| item.1)
                .collect::<Vec<_>>()
                .join("\n\n")
        });
    }
    response.text = response.text.trim().into();
    if response.text.is_empty() && !response.has_output {
        return Err(tr("CLI가 표시할 응답을 반환하지 않았습니다.", "The CLI returned nothing to show.").into());
    }
    Ok(response)
}

fn update_message(messages: &mut Vec<(String, String)>, id: &str, text: String) {
    if let Some(item) = messages
        .iter_mut()
        .find(|item| !id.is_empty() && item.0 == id)
    {
        item.1 = text;
    } else {
        messages.push((id.into(), text));
    }
}

fn tool_label(tool: Option<&str>) -> &'static str {
    match tool.unwrap_or_default() {
        "Read" | "Glob" | "Grep" => tr("파일 확인 중", "Reading files"),
        "Edit" | "Write" | "file_change" => tr("파일 편집 중", "Editing files"),
        "Bash" | "PowerShell" | "command_execution" => tr("명령 실행 중", "Running a command"),
        "Skill" => tr("스킬 적용 중", "Applying a skill"),
        "image_generation" => tr("이미지 생성 중", "Generating an image"),
        "web_search" => tr("웹 검색 중", "Searching the web"),
        "Agent" | "Task" | "collab_tool_call" => tr("하위 에이전트 실행 중", "Running sub-agents"),
        _ => tr("도구 실행 중", "Running a tool"),
    }
}

#[derive(Deserialize)]
struct Handoff {
    agent: String,
    task: String,
    /// 작업 종류(`store::TASKS`). 모델과 추론 수준을 정한다.
    #[serde(default)]
    kind: String,
}

fn split_reply(text: &str) -> Result<(&str, Option<Handoff>)> {
    let Some((summary, control)) = text.rsplit_once(START) else {
        return Ok((text, None));
    };
    let json = control
        .trim()
        .strip_suffix(END)
        .ok_or(tr("Claude 위임 요청이 도중에 끊겼습니다.", "Claude's handoff request was cut off."))?;
    let task: Handoff =
        serde_json::from_str(json.trim()).map_err(|_| tr("Claude 위임 요청을 읽을 수 없습니다.", "Could not read Claude's handoff request."))?;
    if task.agent == "claude" || task.task.trim().is_empty() {
        return Err(tr("유효한 위임 대상과 작업을 지정해야 합니다.", "A handoff needs a valid agent and a task.").into());
    }
    Ok((summary.trim_end(), Some(task)))
}

fn output_dir(room: &Room) -> Result<PathBuf> {
    let cwd = usable_path(&room.cwd)?;
    let base = cwd.join("orchestra-output");
    fs::create_dir_all(&base)?;
    let base = usable_path(&base)?;
    if !base.starts_with(&cwd) {
        return Err(tr("결과 폴더가 프로젝트 폴더 바깥을 가리킵니다.", "The results folder points outside the project folder.").into());
    }
    let folder = base.join(store::id());
    fs::create_dir(&folder)?;
    Ok(folder)
}

fn files(root: &Path, visit: &mut Vec<PathBuf>, remaining: usize) -> Result<()> {
    for entry in fs::read_dir(root)? {
        if visit.len() >= 50 {
            break;
        }
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_file() {
            visit.push(entry.path());
        }
        if ty.is_dir() && remaining > 0 {
            files(&entry.path(), visit, remaining - 1)?;
        }
    }
    Ok(())
}

fn is_image(path: &Path) -> bool {
    media::kind(path) == Kind::Image
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("avif"))
}

fn publish(
    room: &mut Room,
    folder: &Path,
    message: &str,
    codex_session: Option<&str>,
) -> Result<()> {
    if usable_path(folder)? != folder {
        return Err(tr("결과 폴더의 경로가 바뀌었습니다.", "The path of the results folder has changed.").into());
    }
    let mut paths = Vec::new();
    files(folder, &mut paths, 3)?;
    if !paths.iter().any(|path| is_image(path)) {
        if let Some(session) = codex_session.filter(|session| store::is_id(session)) {
            let cache = std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home().join(".codex"))
                .join("generated_images")
                .join(session);
            if cache.is_dir() {
                let mut generated = Vec::new();
                files(&cache, &mut generated, 3)?;
                for (index, source) in generated
                    .iter()
                    .filter(|path| is_image(path))
                    .take(8)
                    .enumerate()
                {
                    let dest = folder.join(format!(
                        "image-{}.{}",
                        index + 1,
                        source.extension().unwrap_or_default().to_string_lossy()
                    ));
                    fs::copy(source, &dest)?;
                    paths.push(dest);
                }
            }
        }
    }
    for path in paths {
        if let Ok(canonical) = usable_path(&path) {
            if canonical.starts_with(folder) && canonical.is_file() {
                room.files.push(Output {
                    id: store::id(),
                    name: canonical
                        .strip_prefix(folder)?
                        .to_string_lossy()
                        .into_owned(),
                    image: is_image(&canonical),
                    path: canonical,
                    folder: folder.into(),
                    message_id: message.into(),
                });
            }
        }
    }
    Ok(())
}

impl Job {
    /// 일이 끝난 Codex 세션을 Codex에서 보관한다. 결과는 방에 남아 있고, 세션도 지우지 않는다.
    fn put_away(&mut self, codex: &Agent, session: &str) {
        if self.room.codex_archived.iter().any(|id| id == session) {
            return;
        }
        // 보관에 실패해도 작업 결과에는 영향을 주지 않는다.
        if codex_sessions(codex, &[session.to_owned()], "archive").is_empty() {
            self.room.codex_archived.push(session.to_owned());
        }
    }
    fn add(&mut self, mut message: Message) -> String {
        message.run_id = Some(self.id.clone());
        // 방금 끝난 실행이 쓴 도구와 컨텍스트 양을 그 AI의 글에 붙인다.
        if message.from == "claude" || message.from == "codex" {
            message.steps = STEPS.take();
            if let Some(context) = CONTEXT.take() {
                let slot = self.room.context.entry(message.from.clone()).or_default();
                *slot = [context[0], if context[1] > 0 { context[1] } else { slot[1] }];
            }
        }
        let id = message.id.clone();
        self.room.messages.push(message);
        id
    }
    fn step(&mut self, agent: &str, label: &str) {
        self.room.run = Some(Run {
            id: self.id.clone(),
            status: "running".into(),
            agent: Some(agent.into()),
        });
        let _ = self.tx.send(Event::Stored(Box::new(self.room.clone())));
        let _ = self.tx.send(Event::Preview {
            agent: agent.into(),
            label: label.into(),
            text: String::new(),
        });
    }
    fn handoff(
        &mut self,
        from: &str,
        to: &str,
        text: String,
        original: &str,
        kind: &str,
        native_id: Option<String>,
    ) -> String {
        let mut message = Message::new(from, text);
        message.to = Some(to.into());
        message.handoff = Some(original.into());
        message.kind = Some(kind.into());
        message.native_message_id = native_id;
        self.add(message)
    }
    fn demo(&mut self) -> Result<()> {
        let id = store::id();
        self.step("claude", tr("데모 요청 확인 중", "Reading the demo request"));
        self.wait()?;
        self.add(Message::new(
            "claude",
            tr("요청을 확인했습니다. Codex에 보조 작업을 넘기는 흐름을 보여드릴게요.", "Got it. I will show you how a supporting task is handed to Codex."),
        ));
        self.handoff(
            "claude",
            "codex",
            trf!(
                "다음 요청에서 필요한 조건을 짚어 주세요.\n\n{}", "Point out what this request needs.\n\n{}",
                shorten(&self.compiled.prompt, 400)
            ),
            &id,
            "request",
            None,
        );
        self.step("codex", tr("데모 보조 작업 중", "Working on the demo task"));
        self.wait()?;
        self.handoff(
            "codex",
            "claude",
            tr("결과 형식과 필요한 자료, 검토 기준을 먼저 정하면 작업을 구체화할 수 있습니다.", "Settle the output format, the materials and the review criteria first, and the work becomes concrete.").into(),
            &id,
            "result",
            None,
        );
        self.step("claude", tr("데모 결과 검토 중", "Reviewing the demo result"));
        self.wait()?;
        self.add(Message::new("claude", tr("받은 결과를 검토했습니다. 실작업 방에서 CLI 에이전트에 같은 방식으로 요청할 수 있습니다.", "I reviewed the result. In a real chat you can ask the CLI agents in the same way.")));
        Ok(())
    }
    /// 방을 만들 때 두 AI의 세션을 미리 열어 각 데스크톱 앱에 보이게 한다.
    fn open_sessions(&mut self) -> Result<()> {
        let prompt = trf!(
            "OCM에서 채팅방 {:?}을 만들었습니다. 이 폴더가 작업 폴더입니다. 아직 할 일은 없으니 파일을 건드리지 말고 '준비됨'이라고만 답하세요.", "OCM created a chat named {:?}. This folder is the working folder. There is nothing to do yet, so do not touch any files and reply only 'Ready'.",
            self.room.title
        );
        let mut made = Vec::new();
        let mut failed = Vec::new();
        for (id, model) in [("claude", "claude-haiku-5-5"), ("codex", "gpt-5.6-luna")] {
            let Some(agent) = self
                .agents
                .iter()
                .find(|agent| agent.id == id && agent.executable.is_some())
                .cloned()
            else {
                continue;
            };
            self.step(id, tr("앱에 보일 세션 만드는 중", "Creating sessions for the apps"));
            let mut models = store::ModelChoice::default();
            if id == "codex" {
                models.codex_model = Some(model.into());
                models.codex_effort = Some("low".into());
            } else {
                models.claude_model = Some(model.into());
                models.claude_effort = Some("low".into());
            }
            let fresh = store::id();
            let started = std::cell::Cell::new(None);
            let answer = invoke(
                &agent,
                &prompt,
                Invocation {
                    cwd: &self.room.cwd,
                    title: &self.room.title,
                    stop: &self.stop,
                    instruction: None,
                    resume: None,
                    session_id: Some(&fresh),
                    uuid: None,
                    material: &[],
                    images: &[],
                    started: Some(&started),
                    models: &models,
                    allow: &[],
                    limits: None,
                    once: false,
                    compact: None,
                },
                &self.tx,
            );
            if self.stop.load(Ordering::Acquire) {
                return Err(tr("작업이 중지되었습니다.", "Work stopped.").into());
            }
            let session = answer
                .as_ref()
                .ok()
                .and_then(|answer| answer.session.clone())
                .or_else(|| started.take())
                .filter(|session| store::is_id(session));
            match (answer, session) {
                (Ok(_), Some(session)) if id == "codex" => {
                    let _ = codex_rename(&agent, &session, &codex_title(&self.room.title, ""));
                    self.room.codex_sessions.push(session.clone());
                    self.room.codex_main = Some(session);
                    made.push("Codex");
                }
                (Ok(_), Some(session)) => {
                    self.room.session_id = Some(session);
                    made.push("Claude");
                }
                (Err(error), _) => failed.push(format!("{} · {error}", agent.name)),
                _ => failed.push(trf!("{} · 세션 번호를 받지 못했습니다.", "{} · no session ID was returned.", agent.name)),
            }
        }
        if !made.is_empty() {
            self.add(Message::new(
                "system",
                trf!("{} 앱에서도 이 방의 세션을 볼 수 있습니다.", "You can also see this chat's session in the {} app.", made.join(tr("와 ", " and"))),
            ));
        }
        if !failed.is_empty() {
            return Err(trf!("세션을 만들지 못했습니다.\n{}", "Could not create the sessions.\n{}", failed.join("\n")).into());
        }
        Ok(())
    }
    /// 작업 종류별 담당을 Claude에게 알려 주는 글.
    fn duties(&self) -> String {
        let mut text = String::from(tools());
        text.push_str(
            tr("\nkind에는 아래 종류 중 하나를 씁니다. 종류에 따라 쓰는 모델이 달라지므로 정확히 고르세요.", "\nUse one of the kinds below for kind. The model depends on it, so choose carefully."),
        );
        for (id, name, about) in store::tasks() {
            let owner = match store::task_rule(&self.tasks, id).owner.as_str() {
                "codex" => tr("codex에 맡김", "hand to codex"),
                "claude" => tr("직접 처리", "do it yourself"),
                _ => tr("직접 하거나 codex에 맡김", "do it yourself or hand to codex"),
            };
            text.push_str(&format!("\n- {id}: {name}({about}) · {owner}"));
        }
        text
    }
    fn wait(&self) -> Result<()> {
        for _ in 0..12 {
            if self.stop.load(Ordering::Acquire) {
                return Err(tr("작업이 중지되었습니다.", "Work stopped.").into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
    /// 이어 갈 대화가 없는 AI에게 줄, 이 방의 이전 기록.
    fn earlier(&self) -> Option<String> {
        let start = self.room.context_start.min(self.room.messages.len());
        let mut earlier: Vec<_> = self.room.messages[start..]
            .iter()
            .filter(|message| {
                message.id != self.user_id && message.from != "system" && !message.is_tool()
            })
            .rev()
            .take(36)
            .cloned()
            .collect();
        earlier.reverse();
        (!earlier.is_empty()).then(|| {
            trf!(
                "이 방의 이전 대화 기록\n{}", "Earlier conversation in this chat\n{}",
                shorten(&self.room.transcript(&earlier), 48_000)
            )
        })
    }
    /// 사용자가 Codex를 받는 사람으로 골랐을 때. 이 방의 Codex 대화를 이어 쓴다.
    fn live_codex(&mut self) -> Result<()> {
        let codex = self
            .agents
            .iter()
            .find(|agent| agent.id == "codex" && agent.executable.is_some())
            .cloned()
            .ok_or(tr("Codex CLI를 연결해 주세요.", "Connect the Codex CLI first."))?;
        // 결과 폴더를 만들기 전에 Codex가 일할 수 있는 폴더인지 본다.
        drive_check(&codex, &self.room.cwd)?;
        self.step("codex", tr("요청 살펴보는 중", "Looking at the request"));
        let output = output_dir(&self.room)?;
        let mut prompt = trf!(
            "OCM 채팅방에서 사용자가 당신({})에게 직접 보낸 요청입니다. 사용자가 쓰는 언어로 답하세요. 결과 파일은 {output:?}에 저장하세요. 파일과 폴더는 Markdown 링크나 백틱 경로로, 웹 페이지는 전체 주소로 적으세요.\n\n", "This request was sent to you ({}) directly in an OCM chat. Reply in the user's language. Save result files in {output:?}. Give files and folders as Markdown links or paths in backticks, and web pages as full addresses.\n\n",
            self.room.name("codex")
        );
        if self.room.codex_main.is_none()
            && let Some(earlier) = self.earlier()
        {
            prompt.push_str(&shorten(&earlier, 50_000));
            prompt.push_str("\n\n");
        }
        for text in &self.compiled.material {
            prompt.push_str(&trf!("참고 자료\n{}\n\n", "Reference material\n{}\n\n", shorten(text, 50_000)));
        }
        prompt.push_str(&trf!("사용자의 요청\n{}", "The user's request\n{}", self.compiled.prompt));
        let images: Vec<_> = self
            .room
            .files
            .iter()
            .filter(|file| file.message_id == self.user_id && media::kind(&file.path) == Kind::Image)
            .map(|file| file.path.clone())
            .collect();
        let started = std::cell::Cell::new(None);
        let response = invoke(
            &codex,
            &prompt,
            Invocation {
                cwd: &self.room.cwd,
                title: &self.room.title,
                stop: &self.stop,
                instruction: None,
                resume: self.room.codex_main.as_deref(),
                session_id: None,
                uuid: None,
                material: &[],
                images: &images,
                started: Some(&started),
                models: &self.room.models.clone(),
                allow: &[],
                limits: None,
                once: false,
                compact: None,
            },
            &self.tx,
        );
        let session = response
            .as_ref()
            .ok()
            .and_then(|answer| answer.session.clone())
            .or_else(|| started.take())
            .filter(|id| store::is_id(id));
        if let Some(id) = session {
            if !self.room.codex_sessions.contains(&id) {
                self.room.codex_sessions.push(id.clone());
                let _ = codex_rename(&codex, &id, &codex_title(&self.room.title, ""));
            }
            self.room.codex_main = Some(id);
        }
        let answer = match response {
            Ok(answer) => answer,
            Err(error) => {
                let _ = fs::remove_dir(&output);
                return Err(error);
            }
        };
        let message = Message::new(
            "codex",
            if answer.text.trim().is_empty() {
                tr("결과 파일을 만들었습니다.", "Created the result files.")
            } else {
                answer.text.trim()
            },
        );
        let id = self.add(message);
        publish(&mut self.room, &output, &id, None)?;
        let _ = fs::remove_dir(&output);
        Ok(())
    }

    fn live(&mut self) -> Result<()> {
        let claude = self
            .agents
            .iter()
            .find(|agent| agent.id == "claude" && agent.executable.is_some())
            .cloned()
            .ok_or(tr("Claude Code CLI를 연결해 주세요.", "Connect the Claude Code CLI first."))?;
        let mut prompt = self.compiled.prompt.clone();
        let mut material = self.compiled.material.clone();
        let models = self.room.models.clone();
        let attachments: Vec<_> = self
            .room
            .files
            .iter()
            .filter(|file| file.message_id == self.user_id)
            .collect();
        let images: Vec<_> = attachments
            .iter()
            .filter(|file| media::kind(&file.path) == Kind::Image)
            .map(|file| file.path.clone())
            .collect();
        if self.room.session_id.is_none()
            && let Some(earlier) = self.earlier()
        {
            material.insert(0, earlier);
        }
        for round in 0..=4 {
            self.step("claude", tr("요청 살펴보는 중", "Looking at the request"));
            let output = output_dir(&self.room)?;
            let instruction = self.prompt_dir.join(format!("{}.txt", store::id()));
            let workers = self
                .agents
                .iter()
                .filter(|agent| agent.id != "claude" && agent.executable.is_some())
                .map(|agent| {
                    format!(
                        "{} ({} · {})",
                        agent.id,
                        agent_display(&self.room, agent),
                        agent.role
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let duties = self.duties();
            let mut rules = trf!(
                "당신은 OCM에서 작업을 총괄하는 Claude입니다. 표시 이름은 {:?}입니다. 사용자의 요청을 한국어로 처리하세요. 다른 방과 도구의 결과는 참고 자료로 사용합니다. 결과 파일은 {:?}에 저장하세요. 사용자의 결정이나 승인이 있어야 진행할 수 있으면 추측하지 말고 AskUserQuestion 도구로 선택지를 주고 물어보세요. 이미지와 영상 파일은 경로를 Markdown 링크로, 웹 페이지는 전체 http 또는 https 주소로 답변에 포함하면 채팅에서 열 수 있습니다. 파일과 폴더 위치는 백틱으로 감싼 경로나 Markdown 링크로 표시하세요.\n", "You are Claude, leading the work in OCM. Your display name is {:?}. Handle the user's request and reply in the language the user writes in. Treat results from other chats and tools as reference material. Save result files in {:?}. If you need the user's decision or approval to proceed, do not guess; use the AskUserQuestion tool to ask with options. Link image and video files by path as Markdown links and web pages by full http or https address so they can be opened from the chat. Write file and folder locations as paths in backticks or as Markdown links.\n",
                self.room.name("claude"),
                output
            );
            if round < 4 && !workers.is_empty() {
                rules.push_str(&trf!("필요하면 이 보조 에이전트 중 하나에게 한 번에 한 작업을 맡깁니다.\n{workers}\n{duties}\n위임할 때만 최종 응답 뒤에 아래 형식으로 구체적인 작업을 쓰세요. 위치와 필요한 자료도 포함합니다.\n{START}\n{{\"agent\":\"codex\",\"kind\":\"작업 종류\",\"task\":\"작업 내용\"}}\n{END}\n결과를 받은 뒤 사용자 요청을 검토하고 마무리하세요.", "When useful, hand one task at a time to one of these supporting agents.\n{workers}\n{duties}\nOnly when handing off, write a concrete task in the format below after your final reply, including locations and the material needed.\n{START}\n{{\"agent\":\"codex\",\"kind\":\"task kind\",\"task\":\"what to do\"}}\n{END}\nWhen the result arrives, check it against the user's request and finish up."));
            } else {
                rules.push_str(tr("이 단계에서 위임할 수 없습니다. 확인된 내용을 답변하세요.", "You cannot hand off work at this stage. Answer with what you have confirmed."));
            }
            fs::write(&instruction, rules)?;
            let new_session = store::id();
            let answer = invoke(
                &claude,
                &prompt,
                Invocation {
                    cwd: &self.room.cwd,
                    title: &self.room.title,
                    stop: &self.stop,
                    instruction: Some(&instruction),
                    resume: self.room.session_id.as_deref(),
                    session_id: Some(&new_session),
                    uuid: (round == 0).then_some(self.user_id.as_str()),
                    material: &material,
                    images: if round == 0 { &images } else { &[] },
                    started: None,
                    models: &models,
                    allow: &[],
                    limits: None,
                    once: false,
                    compact: None,
                },
                &self.tx,
            );
            let _ = fs::remove_file(&instruction);
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) => {
                    let _ = fs::remove_dir(&output);
                    return Err(error);
                }
            };
            if let Some(session) = answer.session.filter(|session| store::is_id(session)) {
                self.room.session_id = Some(session);
                if round == 0 {
                    if let Some(message) = self
                        .room
                        .messages
                        .iter_mut()
                        .find(|message| message.id == self.user_id)
                    {
                        message.native_message_id = Some(self.user_id.clone());
                    }
                }
            }
            if !answer.commands.is_empty() {
                self.room.claude_commands = answer.commands;
            }
            let (summary, task) = split_reply(&answer.text)?;
            let mut published = None;
            if !summary.is_empty() || task.is_none() {
                let mut message = Message::new(
                    "claude",
                    if summary.is_empty() {
                        tr("명령을 실행했습니다.", "Ran the command.")
                    } else {
                        summary
                    },
                );
                if task.is_none() {
                    message.native_message_id = answer.message_id.clone();
                }
                published = Some(self.add(message));
            }
            if let Some(id) = published.as_deref() {
                publish(&mut self.room, &output, id, None)?;
            }
            let Some(task) = task else {
                let _ = fs::remove_dir(&output);
                return Ok(());
            };
            if round == 4 {
                return Err(tr("한 요청에서 위임할 수 있는 작업 수에 도달했습니다.", "This request has reached the limit of handoffs.").into());
            }
            let worker = self
                .agents
                .iter()
                .find(|agent| agent.id == task.agent && agent.executable.is_some())
                .cloned()
                .ok_or(tr("Claude가 지정한 보조 에이전트를 연결할 수 없습니다.", "The supporting agent Claude chose is not connected."))?;
            let handoff_id = store::id();
            let request_id = self.handoff(
                "claude",
                &worker.id,
                shorten(task.task.trim(), 8000),
                &handoff_id,
                "request",
                answer.message_id,
            );
            if published.is_none() {
                publish(&mut self.room, &output, &request_id, None)?;
            }
            let _ = fs::remove_dir(&output);
            self.step(&worker.id, tr("위임받은 작업 처리 중", "Working on the delegated task"));
            let output = output_dir(&self.room)?;
            let image = if worker.id == "codex" {
                tr("이미지 생성 요청에는 내장 이미지 생성 도구를 사용하세요. 실패하면 사유를 적으세요.", "For image requests, use the built-in image generation tool. If it fails, say why.")
            } else {
                ""
            };
            let helper = trf!(
                "OCM의 {}입니다. {}의 요청을 처리하고 결과 파일을 {:?}에 저장하세요. 검증 결과를 한국어로 반환하세요. {image}\n파일과 폴더는 Markdown 링크 또는 백틱 경로, 웹 페이지는 전체 http 또는 https URL로 제공하세요.\n\n사용자 요청\n{}\n\n위임 작업\n{}", "You are {} in OCM. Handle the request from {} and save result files in {:?}. Report what you verified, in the language the user writes in. {image}\nGive files and folders as Markdown links or paths in backticks, and web pages as full http or https URLs.\n\nUser request\n{}\n\nDelegated task\n{}",
                agent_display(&self.room, &worker),
                self.room.name("claude"),
                output,
                self.compiled.prompt,
                task.task
            );
            // Codex는 작업 종류별 설정을 따른다.
            let rule = store::task_rule(&self.tasks, &task.kind);
            let models = store::ModelChoice {
                codex_model: rule.codex.model,
                codex_effort: rule.codex.effort,
                ..models.clone()
            };
            let started = std::cell::Cell::new(None);
            let response = invoke(
                &worker,
                &helper,
                Invocation {
                    cwd: &self.room.cwd,
                    title: &self.room.title,
                    stop: &self.stop,
                    instruction: None,
                    resume: None,
                    session_id: None,
                    uuid: None,
                    material: &[],
                    images: &images,
                    started: Some(&started),
                    models: &models,
                    allow: &[],
                    limits: None,
                    once: false,
                    compact: None,
                },
                &self.tx,
            );
            if let Some(thread) = started.take().filter(|_| worker.id == "codex") {
                let name = codex_title(&self.room.title, &task.task);
                if !self.room.codex_sessions.contains(&thread) {
                    self.room.codex_sessions.push(thread.clone());
                }
                // 이름 붙이기에 실패해도 작업 결과에는 영향을 주지 않는다.
                let _ = codex_rename(&worker, &thread, &name);
            }
            let (reply, status, codex_session) = match response {
                Ok(response) => (
                    if response.text.is_empty() {
                        tr("결과 파일을 생성했습니다.", "Created the result files.").into()
                    } else {
                        response.text
                    },
                    "result",
                    response.session,
                ),
                Err(error) if self.stop.load(Ordering::Acquire) => {
                    let _ = fs::remove_dir(&output);
                    return Err(error);
                }
                Err(error) => (
                    trf!("작업을 완료하지 못했습니다. {error}", "Could not finish the task. {error}"),
                    "failure",
                    None,
                ),
            };
            let reply_id = self.handoff(
                &worker.id,
                "claude",
                reply.clone(),
                &handoff_id,
                status,
                None,
            );
            if status == "result" {
                publish(
                    &mut self.room,
                    &output,
                    &reply_id,
                    if worker.id == "codex" {
                        codex_session.as_deref()
                    } else {
                        None
                    },
                )?;
                if let Some(session) = codex_session.as_deref().filter(|_| worker.id == "codex") {
                    self.put_away(&worker, session);
                }
            }
            let _ = fs::remove_dir(&output);
            let files: Vec<_> = self
                .room
                .files
                .iter()
                .filter(|file| file.message_id == reply_id)
                .map(|file| &file.path)
                .collect();
            prompt = trf!(
                "OCM 위임 작업의 결과가 도착했습니다. 이전 사용자 요청에 맞춰 검토하세요.\n{}", "The result of the task delegated through OCM has arrived. Check it against the user's earlier request.\n{}",
                json!({
                    "from":agent_display(&self.room, &worker),"status":status,"task":task.task,"result":shorten(&reply, 14000),"files":files
                })
            );
            material.clear();
        }
        Ok(())
    }

    pub fn execute(mut self) {
        let result = if self.room.mode == "demo" {
            self.demo()
        } else if self.setup {
            self.open_sessions()
        } else if self.duo.is_some() {
            self.run_duo()
        } else if self.room.recipient() == "codex" {
            self.live_codex()
        } else {
            self.live()
        };
        let status = match result {
            Ok(()) => "completed",
            Err(_) if self.stop.load(Ordering::Acquire) => {
                self.add(Message::new("system", tr("작업을 중지했습니다.", "Work stopped.")));
                "cancelled"
            }
            Err(error) => {
                let mut message =
                    Message::new("system", trf!("작업 중 오류가 발생했습니다.\n{error}", "An error occurred while working.\n{error}"));
                message.kind = Some("failure".into());
                self.add(message);
                "failed"
            }
        };
        self.room.finish(self.id, status);
        let _ = self.tx.send(Event::Done(Box::new(self.room)));
    }
}

/// Codex 세션 이름: `[OCM - 방 이름 - 날짜] 작업 첫 줄`.
pub fn codex_title(room: &str, task: &str) -> String {
    let room = room.replace(['\r', '\n'], " ");
    let first = task.trim().lines().next().unwrap_or_default().trim();
    let head = format!(
        "[OCM - {} - {}]",
        shorten(room.trim(), 40),
        chrono::Local::now().format("%Y-%m-%d")
    );
    if first.is_empty() {
        head
    } else {
        format!("{head} {}", shorten(first, 60))
    }
}

/// Codex 앱 서버(`codex app-server`)에 세션 이름을 바꾸도록 요청한다.
pub fn codex_rename(agent: &Agent, thread: &str, name: &str) -> Result<()> {
    let mut process = command(agent)?;
    let mut child = quiet(
        process
            .arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .spawn()?;
    let (send, lines) = mpsc::channel();
    read_pipe(child.stdout.take().expect("stdout"), true, send);
    let mut stdin = child.stdin.take().expect("stdin");
    let requests = [
        json!({"id":0,"method":"initialize","params":{"clientInfo":{"name":"ocm","title":"OCM","version":env!("CARGO_PKG_VERSION")}}}),
        json!({"method":"initialized"}),
        json!({"id":1,"method":"thread/name/set","params":{"threadId":thread,"name":name}}),
    ];
    let result = (|| -> Result<()> {
        for (index, request) in requests.iter().enumerate() {
            writeln!(stdin, "{request}")?;
            stdin.flush()?;
            if index == 1 {
                continue;
            }
            let id = request["id"].clone();
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let (_, line) = lines
                    .recv_timeout(left)
                    .map_err(|_| tr("Codex 앱 서버가 응답하지 않습니다.", "The Codex app server is not responding."))?;
                let Ok(reply) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if reply["id"] != id {
                    continue;
                }
                if let Some(error) = reply["error"]["message"].as_str() {
                    return Err(trf!("Codex 세션 이름을 바꾸지 못했습니다 · {error}", "Could not rename the Codex session · {error}").into());
                }
                break;
            }
        }
        Ok(())
    })();
    drop(stdin);
    interrupt(&mut child);
    result
}

/// 방을 휴지통에 넣거나 복원하거나 영구 삭제할 때 그 방의 Codex 세션에도 같은 일을 한다.
pub fn codex_sessions(agent: &Agent, ids: &[String], action: &str) -> Vec<String> {
    let mut failed = Vec::new();
    for id in ids {
        let Ok(mut process) = command(agent) else {
            return ids.to_vec();
        };
        process.arg(action).arg(id);
        if action == "delete" {
            process.arg("--force");
        }
        let ok = quiet(&mut process)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !ok {
            failed.push(id.clone());
        }
    }
    failed
}

pub fn agent_display<'a>(room: &'a Room, agent: &'a Agent) -> &'a str {
    room.aliases
        .get(&agent.id)
        .filter(|name| !name.is_empty())
        .map(String::as_str)
        .unwrap_or(&agent.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 진짜 Claude CLI로 승인 요청과 질문이 오가는지 본다. `OCM_CLAUDE_EXE`에 실행 파일을 준다.
    #[test]
    #[ignore]
    fn real_claude_asks_before_writing_and_takes_the_answer() {
        let executable = PathBuf::from(std::env::var("OCM_CLAUDE_EXE").expect("OCM_CLAUDE_EXE"));
        let folder = std::env::temp_dir().join(format!("ocm-ask-{}", store::id()));
        fs::create_dir_all(&folder).unwrap();
        let agent = Agent {
            id: "claude".into(),
            name: "Claude".into(),
            role: String::new(),
            command: String::new(),
            args: Vec::new(),
            executable: Some(executable),
        };
        let models = store::ModelChoice {
            claude_model: Some("claude-haiku-5-5".into()),
            permission: Some("default".into()),
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();
        let seen = thread::spawn(move || {
            let mut asked = Vec::new();
            for event in rx {
                if let Event::Ask(ask) = event {
                    if ask.questions.is_empty() {
                        asked.push(ask.title.clone());
                        let _ = ask.reply.send(Answer::Allow);
                    } else {
                        asked.push(ask.questions[0].text.clone());
                        let _ = ask.reply.send(Answer::Answers(vec!["파랑".into()]));
                    }
                }
            }
            asked
        });
        let stop = AtomicBool::new(false);
        let answer = invoke(
            &agent,
            "Write 도구로 hello.txt 파일에 hi 라고 쓰세요. 그다음 AskUserQuestion 도구로 빨강과 파랑 중 어느 색이 좋은지 묻고, 내 답을 그대로 알려 주세요.",
            Invocation {
                cwd: &folder,
                title: "OCM 시험",
                stop: &stop,
                instruction: None,
                resume: None,
                session_id: None,
                uuid: None,
                material: &[],
                images: &[],
                started: None,
                models: &models,
                allow: &[],
                limits: None,
                once: false,
                compact: None,
            },
            &tx,
        )
        .unwrap();
        drop(tx);
        let asked = seen.join().unwrap();
        let steps = STEPS.take();
        println!("asked: {asked:?}\nsteps: {steps:?}\ncontext: {:?}\nanswer: {}", CONTEXT.get(), answer.text);
        assert_eq!(asked.len(), 2, "쓰기 승인 한 번, 질문 한 번");
        assert!(folder.join("hello.txt").is_file());
        assert!(answer.text.contains("파랑"));
        assert!(steps.iter().any(|step| step.starts_with("승인 · Write")));
        assert!(steps.iter().any(|step| step.starts_with("질문과 답")));
        assert!(CONTEXT.get().is_some_and(|[used, window]| used > 0 && window >= used));
        let _ = fs::remove_file(folder.join("hello.txt"));
        let _ = fs::remove_dir(&folder);
    }

    #[test]
    fn version_words_are_compared_by_number() {
        let (word, numbers) = version_numbers("codex-cli 0.177.4").unwrap();
        assert_eq!((word.as_str(), numbers), ("0.177.4", vec![0, 177, 4]));
        let old = version_numbers("2.1.325 (Claude Code)").unwrap().1;
        let new = version_numbers("2.1.347\n").unwrap().1;
        assert!(new > old && version_numbers("no version").is_none());
    }

    /// API 크레딧으로 설정하면 구독이 아니라 ant 로그인의 Console 계정으로 청구된다.
    /// 크레딧이 없는 계정이면 "Credit balance is too low"로 거절되는 것이 그 증거다.
    #[test]
    #[ignore]
    fn real_claude_bills_the_console_account_in_api_mode() {
        let executable = PathBuf::from(std::env::var("OCM_CLAUDE_EXE").expect("OCM_CLAUDE_EXE"));
        let folder = std::env::temp_dir().join(format!("ocm-api-{}", store::id()));
        fs::create_dir_all(&folder).unwrap();
        crate::billing::set(&crate::billing::Billing { claude_api: true, codex_api: false }, &folder);
        let agent = Agent { id: "claude".into(), name: "Claude".into(), role: String::new(), command: String::new(), args: Vec::new(), executable: Some(executable) };
        let models = store::ModelChoice { claude_model: Some("claude-haiku-5-5".into()), claude_effort: Some("low".into()), ..Default::default() };
        let (tx, rx) = mpsc::channel();
        let stop = AtomicBool::new(false);
        let result = invoke(&agent, "say ok", Invocation {
            cwd: &folder, title: "OCM 시험", stop: &stop, instruction: None, resume: None, session_id: None, uuid: None,
            material: &[], images: &[], started: None, models: &models, allow: &[], limits: None, once: true, compact: None,
        }, &tx);
        drop(tx);
        let model = rx.into_iter().find_map(|event| match event { Event::Work { model, .. } => Some(model), _ => None });
        println!("model: {model:?}\nresult: {:?}", result.as_ref().map(|answer| answer.text.clone()).map_err(|error| error.to_string()));
        assert_eq!(model.as_deref(), Some("claude-haiku-5-5 · low · API"));
        match result {
            Ok(_) => assert!(STEPS.with_borrow(|steps| steps.iter().any(|step| step.starts_with("API 비용") || step.starts_with("API cost")))),
            Err(error) => assert!(error.to_string().contains("Credit balance"), "{error}"),
        }
        crate::billing::set(&crate::billing::Billing::default(), &folder);
        let _ = fs::remove_dir_all(&folder);
    }

    /// 진짜 Claude CLI가 하위 에이전트를 띄우면 시작과 끝이 표시 정보로 전해진다.
    #[test]
    #[ignore]
    fn real_claude_reports_its_model_and_sub_agents() {
        let executable = PathBuf::from(std::env::var("OCM_CLAUDE_EXE").expect("OCM_CLAUDE_EXE"));
        let folder = std::env::temp_dir().join(format!("ocm-helper-{}", store::id()));
        fs::create_dir_all(&folder).unwrap();
        let agent = Agent {
            id: "claude".into(),
            name: "Claude".into(),
            role: String::new(),
            command: String::new(),
            args: Vec::new(),
            executable: Some(executable),
        };
        let models = store::ModelChoice {
            claude_model: Some("claude-haiku-5-5".into()),
            claude_effort: Some("low".into()),
            permission: Some("bypassPermissions".into()),
            ..Default::default()
        };
        let (tx, rx) = mpsc::channel();
        let seen = thread::spawn(move || {
            rx.into_iter()
                .filter_map(|event| match event {
                    Event::Work { model, helpers } => Some((model, helpers)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        });
        let stop = AtomicBool::new(false);
        let answer = invoke(
            &agent,
            "Agent 도구로 하위 에이전트를 하나만 띄워 '17 곱하기 3'을 계산하게 하고, 그 결과 숫자만 답하세요. 파일은 만들지 마세요.",
            Invocation {
                cwd: &folder,
                title: "OCM 시험",
                stop: &stop,
                instruction: None,
                resume: None,
                session_id: None,
                uuid: None,
                material: &[],
                images: &[],
                started: None,
                models: &models,
                allow: &[],
                limits: None,
                once: true,
                compact: None,
            },
            &tx,
        )
        .unwrap();
        drop(tx);
        let seen = seen.join().unwrap();
        println!("answer: {}\nwork: {seen:?}", answer.text);
        assert_eq!(seen[0].0, "claude-haiku-5-5 · low");
        assert!(seen.iter().any(|(_, helpers)| helpers.len() == 1), "no sub-agent seen");
        assert!(seen.last().unwrap().1.is_empty());
        assert!(answer.text.contains("51"));
        // 끝난 직후에는 CLI가 폴더를 잠깐 잡고 있을 수 있다.
        let _ = fs::remove_dir_all(&folder);
    }

    /// 설치된 CLI와 npm의 최신 버전을 실제로 비교해 본다. 설치는 하지 않는다.
    #[test]
    #[ignore]
    fn real_version_check_reports_newer_releases() {
        for (id, variable) in [("claude", "OCM_CLAUDE_EXE"), ("codex", "OCM_CODEX_EXE")] {
            let agent = Agent {
                id: id.into(),
                name: id.into(),
                role: String::new(),
                command: String::new(),
                args: Vec::new(),
                executable: Some(PathBuf::from(std::env::var(variable).expect(variable))),
            };
            let found = new_version(&agent);
            println!(
                "{id}: installed {:?}, newer {:?}",
                installed(&agent).map(|item| item.0),
                found.map(|item| item.latest)
            );
        }
    }

    fn job_for(room: Room, agents: Vec<Agent>, text: &str) -> (Job, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let mut room = room;
        let user = Message::new("user", text);
        let user_id = user.id.clone();
        room.messages.push(user);
        let job = Job {
            room,
            agents,
            compiled: Compiled { prompt: text.into(), refs: Vec::new(), material: Vec::new() },
            id: store::id(),
            user_id,
            prompt_dir: std::env::temp_dir(),
            stop: Arc::new(AtomicBool::new(false)),
            tx,
            tasks: Default::default(),
            duo: None,
            setup: false,
        };
        (job, rx)
    }

    fn codex_agent(executable: PathBuf) -> Agent {
        Agent {
            id: "codex".into(),
            name: "Codex".into(),
            role: String::new(),
            command: String::new(),
            args: Vec::new(),
            executable: Some(executable),
        }
    }

    /// 드라이브 전체가 작업 폴더면 Codex를 부르지 않고 바로 이유를 알린다.
    #[test]
    #[cfg(windows)]
    fn codex_is_not_started_on_a_whole_drive() {
        crate::lang::set_for_thread(Some(false));
        let drive = PathBuf::from(r"C:\");
        // 실행 파일이 없어도 그 전에 멈추므로 아무것도 실행되지 않는다.
        let mut room = Room::new("방".into(), drive.clone());
        room.recipient = "codex".into();
        let (job, rx) = job_for(room, vec![codex_agent(PathBuf::from(r"C:\없는\codex.exe"))], "안녕");
        job.execute();
        let room = rx.into_iter().find_map(|event| match event {
            Event::Done(room) => Some(room),
            _ => None,
        }).expect("no result");
        let last = room.messages.last().unwrap();
        assert_eq!(last.kind.as_deref(), Some("failure"));
        assert!(last.text.contains("드라이브 전체"), "{}", last.text);
        assert!(room.codex_main.is_none());
    }

    /// 받는 사람을 Codex로 고르면 Codex가 직접 답하고, 다음 요청은 같은 대화를 잇는다.
    #[test]
    #[ignore]
    fn real_codex_takes_a_request_directly() {
        crate::lang::set_for_thread(Some(false));
        let executable = PathBuf::from(std::env::var("OCM_CODEX_EXE").expect("OCM_CODEX_EXE"));
        let folder = std::env::temp_dir().join(format!("ocm-codex-{}", store::id()));
        fs::create_dir_all(&folder).unwrap();
        let mut room = Room::new("받는 사람 시험".into(), usable_path(&folder).unwrap());
        room.recipient = "codex".into();
        room.models.codex_model = Some("gpt-5.6-luna".into());
        room.models.codex_effort = Some("low".into());
        let mut thread = None;
        for (text, expect) in [("숫자 7을 기억하고 '알았다'고만 답하세요.", "알았"), ("아까 기억한 숫자만 답하세요.", "7")] {
            let (job, rx) = job_for(room.clone(), vec![codex_agent(executable.clone())], text);
            job.execute();
            let done = rx.into_iter().find_map(|event| match event {
                Event::Done(room) => Some(room),
                _ => None,
            });
            room = *done.unwrap();
            let last = room.messages.last().unwrap();
            println!("{}: {}", last.from, last.text);
            assert_eq!(last.from, "codex");
            assert!(last.text.contains(expect));
            assert!(room.codex_main.is_some());
            if let Some(first) = &thread {
                assert_eq!(room.codex_main.as_ref(), Some(first));
            }
            thread = room.codex_main.clone();
        }
        let id = thread.unwrap();
        codex_sessions(&codex_agent(executable), &[id], "archive");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn room_choice_replaces_configured_model_flags() {
        let args: Vec<String> = ["--model", "gpt-5.6-sol", "--verbose", "--effort=high", "-m", "x"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(without(&args, &["--model", "-m"]), ["--verbose", "--effort=high"]);
        assert_eq!(without(&args, &["--effort"]), ["--model", "gpt-5.6-sol", "--verbose", "-m", "x"]);
        assert_eq!(without(&args, &[]), args);
    }
}

/// Codex 모델 목록(`~/.codex/models_cache.json`에서 목록에 보이는 모델만).
#[derive(Clone)]
pub struct CodexModel {
    pub slug: String,
    pub name: String,
    pub efforts: Vec<String>,
}

pub fn codex_models() -> Vec<CodexModel> {
    let path = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".codex"))
        .join("models_cache.json");
    let Ok(data) = store::read_json::<Value>(&path) else {
        return Vec::new();
    };
    data["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["visibility"] == "list")
        .filter_map(|model| {
            Some(CodexModel {
                slug: model["slug"].as_str()?.to_owned(),
                name: model["display_name"]
                    .as_str()
                    .or(model["slug"].as_str())?
                    .to_owned(),
                efforts: model["supported_reasoning_levels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|level| level["effort"].as_str().map(str::to_owned))
                    .collect(),
            })
        })
        .collect()
}
