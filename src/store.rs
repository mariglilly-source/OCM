use crate::{tr, trf};
use crate::{Result, shorten, usable_path};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn is_id(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok()
}
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reference {
    pub kind: String,
    pub title: String,
    pub token: Option<String>,
    pub path: Option<PathBuf>,
    pub room_id: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Message {
    pub id: String,
    pub time: String,
    pub from: String,
    pub text: String,
    pub to: Option<String>,
    pub handoff: Option<String>,
    pub kind: Option<String>,
    pub refs: Vec<Reference>,
    pub native_message_id: Option<String>,
    pub run_id: Option<String>,
    pub source: Option<String>,
    /// 공동 개발에서 이 글을 쓸 때의 작업 종류와 모델. 예: `코드 작성 · gpt-6.3-astra · high`.
    pub work: Option<String>,
    /// 이 글을 쓰는 동안 AI가 쓴 도구들. 항목마다 첫 줄이 제목, 나머지가 상세 내용이다.
    pub steps: Vec<String>,
}

impl Message {
    pub fn new(from: &str, text: impl Into<String>) -> Self {
        Self {
            id: id(),
            time: now(),
            from: from.into(),
            text: text.into(),
            ..Default::default()
        }
    }

    /// Claude Code 세션에서 가져온 도구 호출 기록. 첫 줄이 제목, 나머지가 상세 내용이다.
    pub fn is_tool(&self) -> bool {
        self.kind.as_deref() == Some("tool")
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub image: bool,
    pub path: PathBuf,
    pub folder: PathBuf,
    pub message_id: String,
}

impl Output {
    pub fn open_path(&self) -> Result<PathBuf> {
        let path = usable_path(&self.path)?;
        let folder = usable_path(&self.folder)?;
        if !path.starts_with(folder) || !path.is_file() {
            return Err(tr("결과 파일이 원래 결과 폴더에 없습니다.", "The result file is not in its original results folder.").into());
        }
        Ok(path)
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Run {
    pub id: String,
    pub status: String,
    pub agent: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Room {
    pub id: String,
    pub title: String,
    pub mode: String,
    pub cwd: PathBuf,
    pub aliases: BTreeMap<String, String>,
    pub messages: Vec<Message>,
    pub files: Vec<Output>,
    pub run: Option<Run>,
    pub completed_runs: Vec<Run>,
    pub session_id: Option<String>,
    pub claude_commands: Vec<String>,
    pub deleted_at: Option<String>,
    pub forked_from: Option<String>,
    pub fork_replays_history: bool,
    pub context_start: usize,
    pub space_url: Option<String>,
    /// 이 방에서 위임할 때 생긴 Codex 세션 ID. 방을 지우면 함께 보관·삭제한다.
    pub codex_sessions: Vec<String>,
    /// 그중 일이 끝나 Codex에서 보관한 것. Codex 앱의 목록에는 보이지 않는다.
    pub codex_archived: Vec<String>,
    /// 이 방에서 쓰는 모델·추론 수준. 비어 있으면 각 CLI의 기본값을 쓴다.
    pub models: ModelChoice,
    /// 공동 개발에서 계속 이어 쓰는 Codex 대화.
    pub codex_main: Option<String>,
    pub duo: DuoSettings,
    /// 입력창에서 고른 받는 사람. 비어 있으면 Claude.
    pub recipient: String,
    /// Claude·Codex 데스크톱 앱에도 이 방의 세션을 보이게 한다.
    pub link: bool,
    /// Claude 앱에 이미 넘긴 Claude 세션.
    pub linked: Option<String>,
    /// AI별 컨텍스트 사용량: [쓴 토큰, 전체 창 크기].
    pub context: BTreeMap<String, [u64; 2]>,
    /// 작업이 끝났는데 아직 열어 보지 않았다.
    pub unread: bool,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelChoice {
    pub claude_model: Option<String>,
    pub claude_effort: Option<String>,
    /// Claude Code 권한 모드. 비어 있으면 acceptEdits(파일 수정만 자동 허용).
    pub permission: Option<String>,
    pub codex_model: Option<String>,
    pub codex_effort: Option<String>,
}

/// 공동 개발(두 AI가 번갈아 일하기) 설정.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DuoSettings {
    /// 켜져 있으면 이 방의 요청을 공동 개발로 처리한다.
    pub on: bool,
    /// 먼저 시작하는 AI.
    pub first: String,
    /// 두 AI를 합친 최대 차례 수.
    pub turns: u32,
    /// 남은 사용량이 이 비율(%) 밑으로 내려가면 멈춘다. 0이면 보지 않는다.
    pub floor: u32,
    /// 한 차례의 최대 시간(분).
    pub minutes: u32,
    /// 끝났는지 확인하는 명령. 성공해야 완료로 인정한다.
    pub check: String,
    /// 차례마다 Git에 되돌리기 지점을 남긴다.
    pub snapshot: bool,
}

impl Default for DuoSettings {
    fn default() -> Self {
        Self {
            on: false,
            first: "codex".into(),
            turns: 20,
            floor: 0,
            minutes: 120,
            check: String::new(),
            snapshot: true,
        }
    }
}

/// 작업 종류: ID, 이름, 설명.
pub fn tasks() -> [(&'static str, &'static str, &'static str); 8] {
    [
    ("plan", tr("기획·설계", "Planning"), tr("목표 정리, 구조 잡기, 할 일 나누기", "Goals, structure, splitting up the work")),
    ("script", tr("대본·글 수정", "Script editing"), tr("대본, 시나리오, 원고", "Scripts, scenarios, manuscripts")),
    ("copy", tr("웹사이트 문구", "Website copy"), tr("웹사이트와 상세페이지에 나가는 문장", "Text that appears on websites and product pages")),
    ("code", tr("코드 작성", "Coding"), tr("기능 구현, 버그 수정", "Building features, fixing bugs")),
    ("review", tr("검토·시험", "Review"), tr("상대가 한 일 확인, 시험 실행", "Checking the other AI's work, running tests")),
    ("image", tr("이미지 생성", "Images"), tr("그림, 아이콘, 시안", "Pictures, icons, drafts")),
    ("desktop", tr("화면 조작", "Desktop control"), tr("런처, 설치 프로그램, 편집기처럼 화면에서 눌러야 하는 PC 프로그램 조작", "Operating PC programs through the screen, such as launchers, installers and editors")),
    ("other", tr("그 밖의 작업", "Other work"), tr("자료 정리, 파일 정리 등", "Organizing notes and files")),
    ]
}

pub fn task_name(kind: &str) -> &'static str {
    tasks()
        .into_iter()
        .find(|(id, _, _)| *id == kind)
        .map_or(tr("그 밖의 작업", "Other work"), |(_, name, _)| name)
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskModel {
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// 작업 종류 하나를 누가, 어떤 모델로 맡는지.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskRule {
    /// `claude`, `codex`, `both`(두 AI가 정함).
    pub owner: String,
    pub claude: TaskModel,
    pub codex: TaskModel,
}

impl TaskRule {
    pub fn model(&self, agent: &str) -> &TaskModel {
        if agent == "codex" {
            &self.codex
        } else {
            &self.claude
        }
    }

    /// 이 작업을 맡을 AI. 담당이 정해져 있으면 그 AI, 아니면 요청한 AI.
    pub fn assign<'a>(&'a self, wanted: &'a str) -> &'a str {
        match self.owner.as_str() {
            owner @ ("claude" | "codex") => owner,
            _ => wanted,
        }
    }

    /// 품질 단계(0 절약, 1 균형, 2 최고)에 해당하는 두 AI의 모델.
    pub fn level(level: usize) -> (TaskModel, TaskModel) {
        let pick = |model: &str, effort: &str| TaskModel {
            model: Some(model.into()),
            effort: Some(effort.into()),
        };
        match level {
            0 => (
                pick("claude-haiku-5-5", "medium"),
                pick("gpt-5.6-luna", "medium"),
            ),
            1 => (
                pick("claude-sonnet-5-5", "medium"),
                pick("gpt-6.2-sol", "medium"),
            ),
            _ => (
                pick("claude-opus-5-5", "high"),
                pick("gpt-6.3-astra", "high"),
            ),
        }
    }

    /// 지금 값이 어느 품질 단계와 같은지. 직접 고른 값이면 None.
    pub fn current_level(&self) -> Option<usize> {
        (0..3).find(|level| Self::level(*level) == (self.claude.clone(), self.codex.clone()))
    }

    pub fn preset(kind: &str) -> Self {
        let (owner, level) = match kind {
            "image" | "copy" => ("codex", 0),
            // Claude Code는 OCM처럼 프로그램이 실행할 때 Computer Use를 쓰지 못한다(맥의 대화 창 전용).
            // Codex는 Codex 앱의 Computer Use를 빌려 쓰므로 화면 조작은 Codex가 맡는다.
            "desktop" => ("codex", 1),
            "other" => ("both", 1),
            _ => ("both", 2),
        };
        let (claude, codex) = Self::level(level);
        Self {
            owner: owner.into(),
            claude,
            codex,
        }
    }
}

/// 사용자가 바꾼 작업 종류만 담는다. 나머지는 기본값을 쓴다.
pub type TaskRules = BTreeMap<String, TaskRule>;

pub fn task_rule(rules: &TaskRules, kind: &str) -> TaskRule {
    rules
        .get(kind)
        .cloned()
        .unwrap_or_else(|| TaskRule::preset(kind))
}

impl Room {
    /// 입력창의 받는 사람: `claude` 또는 `codex`.
    pub fn recipient(&self) -> &'static str {
        if self.recipient == "codex" { "codex" } else { "claude" }
    }

    pub fn new(title: String, cwd: PathBuf) -> Self {
        Self {
            id: id(),
            title,
            mode: "live".into(),
            cwd,
            ..Default::default()
        }
    }

    pub fn name<'a>(&'a self, author: &'a str) -> &'a str {
        if let Some(name) = self.aliases.get(author).filter(|name| !name.is_empty()) {
            return name;
        }
        match author {
            "user" => tr("나", "You"),
            "system" => "OCM",
            "claude" => "Claude",
            "codex" => "Codex",
            other => other,
        }
    }

    /// 작업이 보낸 최신 기록을 받는다. 작업 중에 사용자가 바꾼 설정은 지킨다.
    pub fn update(&mut self, mut next: Room) {
        next.models = std::mem::take(&mut self.models);
        next.duo = std::mem::take(&mut self.duo);
        next.link = self.link;
        next.linked = self.linked.take();
        next.unread = self.unread;
        // 받는 사람은 사용자가 고른 대로 두되, AI가 방금 결정을 물었으면 그 AI로 바꾼다.
        let asked = next.messages.last().filter(|message| message.kind.as_deref() == Some("ask"));
        if !asked.is_some_and(|message| self.messages.iter().all(|old| old.id != message.id)) {
            next.recipient = std::mem::take(&mut self.recipient);
        }
        *self = next;
    }

    pub fn finish(&mut self, id: String, status: &str) {
        let run = Run {
            id,
            status: status.into(),
            agent: None,
        };
        self.run = Some(run.clone());
        self.completed_runs.push(run);
        let keep = self.completed_runs.len().saturating_sub(30);
        self.completed_runs.drain(..keep);
    }

    pub fn transcript(&self, messages: &[Message]) -> String {
        messages
            .iter()
            .filter(|message| !message.is_tool())
            .map(|message| {
                let from = self.name(&message.from);
                let route = message
                    .to
                    .as_deref()
                    .map(|to| format!("{from} → {}", self.name(to)))
                    .unwrap_or_else(|| from.into());
                format!("## {route}\n\n{}", message.text)
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    pub rooms: Vec<Room>,
    pub commands: BTreeMap<String, String>,
    pub dark: bool,
    pub selected_room: Option<String>,
    pub projects: BTreeMap<String, Project>,
    pub collapsed_projects: BTreeSet<String>,
    pub collapsed_forks: BTreeSet<String>,
    pub shortcuts: Shortcuts,
    pub layout: WorkspaceLayout,
    pub claude_limits: crate::usage::Limits,
    /// 작업 종류별 담당 AI와 모델.
    pub tasks: TaskRules,
    /// 화면 언어: `ko`, `en`. 없으면 설치할 때 고른 언어나 Windows 언어를 따른다.
    pub language: Option<String>,
    /// AI별로 구독과 API 크레딧 중 무엇을 쓸지.
    pub billing: crate::billing::Billing,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WorkspaceLayout {
    pub navigation_open: bool,
    pub details_open: bool,
    pub navigation_width: f32,
    pub details_width: f32,
    pub composer_height: f32,
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            navigation_open: true,
            details_open: true,
            navigation_width: 226.0,
            details_width: 244.0,
            composer_height: 122.0,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Project {
    pub cwd: PathBuf,
    pub title: String,
    pub removed: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shortcuts {
    pub dot: Option<String>,
    pub space: Option<String>,
}

impl Shortcuts {
    pub fn dot(&self) -> &str {
        self.dot
            .as_deref()
            .filter(|address| Self::valid(address))
            .unwrap_or("https://chatgpt.com/dots")
    }

    pub fn space(&self) -> &str {
        self.space
            .as_deref()
            .filter(|address| Self::valid(address))
            .unwrap_or("https://chatgpt.com/space")
    }

    pub fn parse(value: &str) -> Result<Option<String>> {
        let value = value.trim();
        if value.is_empty() {
            return Ok(None);
        }
        if !Self::valid(value) {
            return Err(tr("https://chatgpt.com/으로 시작하는 전체 링크를 입력해 주세요.", "Enter a full link that starts with https://chatgpt.com/.").into());
        }
        Ok(Some(value.to_owned()))
    }

    fn valid(value: &str) -> bool {
        value.starts_with("https://chatgpt.com/")
            && !value
                .contains(|character: char| character.is_whitespace() || character.is_control())
    }
}

#[derive(Clone)]
pub struct Location {
    pub root: PathBuf,
    pub data: PathBuf,
}

impl Location {
    pub fn new(root: PathBuf) -> Self {
        let data = std::env::var_os("OCM_DATA_DIR")
            .or_else(|| std::env::var_os("ORCHESTRA_DATA_DIR"))
            .map(|path| root.join(path))
            .unwrap_or_else(|| root.join(".orchestra"));
        Self { root, data }
    }
    pub fn file(&self) -> PathBuf {
        self.data.join("rooms.json")
    }
    pub fn inbox(&self) -> PathBuf {
        self.data.join("desktop-inbox")
    }
    pub fn read(&self) -> Result<State> {
        read_json(&self.file())
    }

    pub fn open(&self) -> Result<(State, File)> {
        fs::create_dir_all(self.inbox())?;
        fs::create_dir_all(self.data.join("prompts"))?;
        let lock = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(self.data.join("desktop.lock"))?;
        lock.try_lock().map_err(|_| tr("이미 OCM이 실행 중입니다.", "OCM is already running."))?;
        let mut state = if self.file().is_file() {
            self.read()?
        } else {
            initial(&self.root)
        };
        for room in &mut state.rooms {
            if let Some(run) = room.run.as_ref().filter(|run| run.status == "running") {
                let run_id = run.id.clone();
                room.finish(run_id, "cancelled");
                room.messages.push(Message::new(
                    "system",
                    tr("앱이 종료되어 진행 중인 작업이 중단되었습니다.", "The app was closed, so the work in progress was interrupted."),
                ));
            }
        }
        self.save(&state)?;
        Ok((state, lock))
    }

    pub fn save(&self, state: &State) -> Result<()> {
        write_json(&self.file(), state)
    }
}

fn initial(root: &Path) -> State {
    let mut demo = Room::new(tr("제품 런칭 이미지 기획", "Product launch image plan").into(), root.into());
    demo.mode = "demo".into();
    demo.messages.push(Message::new(
        "user",
        tr("오트 라떼 런칭 이미지의 구도를 잡아 줘.", "Work out the composition for the oat latte launch image."),
    ));
    demo.messages.push(Message::new(
        "claude",
        tr("아침 햇살과 오트 라떼의 질감이 드러나는 방향으로 기획하겠습니다.", "I will plan it around morning light and the texture of the oat latte."),
    ));
    State {
        selected_room: Some(demo.id.clone()),
        rooms: vec![demo, Room::new(tr("새 작업", "New task").into(), root.into())],
        dark: true,
        ..Default::default()
    }
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path)?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
    )?)
}

pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let temp = path.with_extension(format!("{}.tmp", id()));
    let result = (|| -> Result<()> {
        // 버퍼 없이 쓰면 글자 몇 개마다 디스크에 쓰여 20MB 기록이 5초나 걸렸다(방을 옮길 때마다 멈춤).
        let mut file = std::io::BufWriter::with_capacity(1 << 20, File::create(&temp)?);
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        file.flush()?;
        let file = file.into_inner().map_err(|error| error.into_error())?;
        file.sync_all()?;
        drop(file);
        for attempt in 0..5 {
            match fs::rename(&temp, path) {
                Err(error) if error.kind() == ErrorKind::PermissionDenied && attempt < 4 => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                result => return Ok(result?),
            }
        }
        unreachable!()
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeRequest {
    pub id: String,
    pub room_id: String,
    pub text: String,
    pub source: Option<String>,
}

pub fn branch_shell(source: &Room, point: Option<&str>) -> Result<Room> {
    let end = match point {
        Some(id) => {
            source
                .messages
                .iter()
                .position(|message| message.id == id)
                .ok_or(tr("포크할 메시지를 찾을 수 없습니다.", "The message to fork from was not found."))?
                + 1
        }
        None => source.messages.len(),
    };
    let mut branch = source.clone();
    branch.id = id();
    // 원본의 Codex 세션은 원본 방이 관리한다. 포크를 지워도 원본 기록은 남는다.
    branch.codex_sessions.clear();
    branch.codex_archived.clear();
    branch.title = trf!("{} · 포크", "{} · fork", shorten(&source.title, 74));
    branch.messages.truncate(end);
    branch.files.retain(|file| {
        branch
            .messages
            .iter()
            .any(|message| message.id == file.message_id)
    });
    for file in &mut branch.files {
        file.id = id();
    }
    branch.context_start = branch.context_start.min(end);
    branch.deleted_at = None;
    branch.run = None;
    branch.completed_runs.clear();
    branch.forked_from = Some(source.id.clone());
    branch.session_id = None;
    branch.codex_main = None;
    branch.linked = None;
    branch.fork_replays_history = source.session_id.is_some();
    Ok(branch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_job_does_not_undo_changed_settings() {
        let mut shown = Room::new("방".into(), PathBuf::new());
        let mut job = shown.clone();
        shown.duo.on = true;
        shown.models.claude_effort = Some("high".into());
        job.messages.push(Message::new("claude", "진행"));
        shown.update(job);
        assert!(shown.duo.on && shown.messages.len() == 1);
        assert_eq!(shown.models.claude_effort.as_deref(), Some("high"));
    }

    #[test]
    fn web_records_keep_user_messages_and_folder_settings() {
        let old = r#"{"rooms":[{"id":"old","title":"이전 대화","mode":"live","cwd":"C:\\project","aliases":{"claude":"새봄"},
            "messages":[{"id":"q","from":"user","text":"자료 검토","time":"2026-11-17T03:00:00Z"},
                        {"id":"a","from":"claude","text":"결과","time":"2026-11-17T03:01:00Z"}],
            "files":[],"run":null}],"commands":{}}"#;
        let state: State = serde_json::from_str(old).unwrap();
        let room = &state.rooms[0];
        assert_eq!(room.messages.len(), 2);
        assert_eq!(room.name("claude"), "새봄");
        assert_eq!(room.cwd, Path::new(r"C:\project"));
        let branch = branch_shell(room, Some("q")).unwrap();
        assert_eq!(branch.messages.len(), 1);
        assert_eq!(branch.messages[0].text, "자료 검토");
        assert_ne!(branch.id, room.id);
        assert_eq!(room.messages.len(), 2);
    }

    #[test]
    fn shortcut_defaults_work_without_a_room_and_invalid_saved_targets_are_ignored() {
        let state = State::default();
        assert!(state.rooms.is_empty());
        assert_eq!(state.shortcuts.dot(), "https://chatgpt.com/dots");
        assert_eq!(state.shortcuts.space(), "https://chatgpt.com/space");
        assert!(Shortcuts::parse("https://chatgpt.com.evil.example/").is_err());
        let shortcuts = Shortcuts {
            dot: Some("file:///C:/Windows/System32/cmd.exe".into()),
            space: Shortcuts::parse("https://chatgpt.com/space/example").unwrap(),
        };
        assert_eq!(shortcuts.dot(), "https://chatgpt.com/dots");
        assert_eq!(shortcuts.space(), "https://chatgpt.com/space/example");
    }

    #[test]
    fn the_chosen_recipient_survives_updates_unless_an_ai_asks() {
        let mut room = Room::new("방".into(), std::env::temp_dir());
        assert_eq!(room.recipient(), "claude");
        let mut next = room.clone();
        room.recipient = "codex".into();
        next.messages.push(Message::new("claude", "진행 중"));
        room.update(next.clone());
        assert_eq!(room.recipient(), "codex");
        let mut ask = Message::new("system", "결정을 기다립니다");
        ask.kind = Some("ask".into());
        next.messages.push(ask);
        next.recipient = "claude".into();
        room.update(next.clone());
        assert_eq!(room.recipient(), "claude");
        // 같은 질문이 다시 와도 사용자가 그 뒤에 고른 값은 지킨다.
        room.recipient = "codex".into();
        room.update(next);
        assert_eq!(room.recipient(), "codex");
    }
}