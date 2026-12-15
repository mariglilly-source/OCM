use ocm::{tr, trf};
mod chat;
mod composer;
mod duo_view;
mod hud;
mod markup;
mod media_view;
mod terminal;
mod viewer;
mod workspace;

use eframe::egui::{
    self, Align, Align2, Button, Color32, Context, Frame, Layout, Margin, RichText, ScrollArea,
    Stroke, TextEdit, Ui, Vec2,
};
use ocm::{
    Result,
    agents::{self, Agent, Event, Job},
    context::{self, NativeSession},
    media::{self, Attachment, Kind, Link, Target},
    navigation::{self, ProjectRow, ProjectTree},
    open_native, shorten,
    store::{self, BridgeRequest, Location, Message, Output, Project, Room, Run, Shortcuts, State},
    usable_path,
};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

/// 채팅 화면에 한 번에 펼치는 메시지 수.
const PAGE: usize = 200;
/// 채팅 열의 최대 너비. 창이 넓으면 가운데에 둔다.
const COLUMN: f32 = 800.0;

#[derive(Clone, Copy)]
struct Palette {
    rail: Color32,
    main: Color32,
    surface: Color32,
    ink: Color32,
    muted: Color32,
    line: Color32,
    selection: Color32,
    action: Color32,
    action_ink: Color32,
    user: Color32,
    claude: AgentColors,
    codex: AgentColors,
    success: Color32,
    error: Color32,
}

#[derive(Clone, Copy)]
struct AgentColors {
    accent: Color32,
    panel: Color32,
    border: Color32,
}

impl Palette {
    fn get(dark: bool) -> Self {
        let c = |hex: u32| Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
        if dark {
            Self {
                rail: c(0x0e0f22),
                main: c(0x0b0c1c),
                surface: c(0x15162b),
                ink: c(0xf5f6f8),
                muted: c(0xaba7d3),
                line: c(0x25264a),
                selection: c(0x1e1f3c),
                action: c(0xc9b6f5),
                action_ink: c(0x151433),
                user: c(0x181931),
                claude: AgentColors {
                    accent: c(0xff9486),
                    panel: c(0x1a1220),
                    border: c(0x43283a),
                },
                codex: AgentColors {
                    accent: c(0x8ab4ff),
                    panel: c(0x0f1430),
                    border: c(0x26366a),
                },
                success: c(0x8fd1a6),
                error: c(0xff9b9b),
            }
        } else {
            Self {
                rail: c(0xf4f3fa),
                main: c(0xfcfbfe),
                surface: Color32::WHITE,
                ink: c(0x151433),
                muted: c(0x5a5676),
                line: c(0xe2dff0),
                selection: c(0xeae6f7),
                action: c(0x5b47b0),
                action_ink: Color32::WHITE,
                user: c(0xf0eef8),
                claude: AgentColors {
                    accent: c(0xa5321f),
                    panel: c(0xfff4f1),
                    border: c(0xecc4bb),
                },
                codex: AgentColors {
                    accent: c(0x1f4fb0),
                    panel: c(0xf0f5ff),
                    border: c(0xbccdee),
                },
                success: c(0x275a3a),
                error: c(0x9c292d),
            }
        }
    }

    fn agent(self, id: &str) -> AgentColors {
        match id {
            "claude" => self.claude,
            "codex" => self.codex,
            _ => AgentColors {
                accent: self.ink,
                panel: self.user,
                border: self.line,
            },
        }
    }

    fn apply(self, ctx: &Context, dark: bool) {
        ctx.set_theme(if dark {
            egui::ThemePreference::Dark
        } else {
            egui::ThemePreference::Light
        });
        let mut style = (*ctx.style()).clone();
        let mut visual = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visual.override_text_color = Some(self.ink);
        visual.weak_text_color = Some(self.muted);
        visual.panel_fill = self.main;
        visual.window_fill = self.surface;
        visual.extreme_bg_color = self.surface;
        visual.faint_bg_color = self.rail;
        visual.selection.bg_fill = self.action.gamma_multiply(if dark { 0.30 } else { 0.22 });
        visual.window_corner_radius = 14.into();
        visual.menu_corner_radius = 10.into();
        visual.window_stroke = Stroke::new(1.0_f32, self.line);
        visual.window_shadow = egui::Shadow {
            offset: [0, 14],
            blur: 36,
            spread: 0,
            color: Color32::from_black_alpha(if dark { 130 } else { 46 }),
        };
        visual.popup_shadow = egui::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(if dark { 110 } else { 36 }),
        };
        visual.selection.stroke.color = self.ink;
        visual.text_cursor.stroke.color = self.ink;
        visual.hyperlink_color = self.codex.accent;
        visual.error_fg_color = self.error;
        visual.widgets.inactive.bg_fill = self.rail;
        visual.widgets.inactive.weak_bg_fill = self.rail;
        visual.widgets.hovered.bg_fill = self.selection;
        visual.widgets.hovered.weak_bg_fill = self.selection;
        visual.widgets.active.bg_fill = self.selection;
        visual.widgets.active.weak_bg_fill = self.selection;
        for widget in [
            &mut visual.widgets.noninteractive,
            &mut visual.widgets.inactive,
            &mut visual.widgets.hovered,
            &mut visual.widgets.active,
            &mut visual.widgets.open,
        ] {
            widget.bg_stroke = Stroke::new(1.0_f32, self.line);
            widget.corner_radius = 8.into();
        }
        visual.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, self.muted.gamma_multiply(0.5));
        visual.widgets.active.bg_stroke = Stroke::new(1.0_f32, self.action);
        style.visuals = visual;
        style.spacing.interact_size.y = 28.0;
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.menu_margin = Margin::same(8);
        style.spacing.window_margin = Margin::same(20);
        for (text, size) in [
            (egui::TextStyle::Small, 11.5),
            (egui::TextStyle::Body, 13.5),
            (egui::TextStyle::Button, 13.5),
            (egui::TextStyle::Heading, 19.0),
            (egui::TextStyle::Monospace, 12.5),
        ] {
            if let Some(font) = style.text_styles.get_mut(&text) {
                font.size = size;
            }
        }
        ctx.set_style(style);
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if dark {
            egui::SystemTheme::Dark
        } else {
            egui::SystemTheme::Light
        }));
    }
}

pub(crate) use ocm::brand::{bold, fonts};

#[derive(Default)]
struct Preview {
    agent: String,
    label: String,
    text: String,
    /// 지금 쓰는 모델과 추론 수준(`모델 ID · 수준`).
    model: String,
    /// 돌고 있는 하위 에이전트의 설명.
    helpers: Vec<String>,
}

enum PreviewImage {
    Ready(Anim, u64),
    Failed,
}

/// 한 장짜리 이미지 또는 GIF 애니메이션.
#[derive(Clone)]
pub(crate) struct Anim {
    frames: Vec<(egui::TextureHandle, f32)>,
    total: f32,
}

impl Anim {
    fn new(ctx: &Context, name: &str, frames: Vec<(image::RgbaImage, u32)>) -> Self {
        let frames: Vec<_> = frames
            .into_iter()
            .enumerate()
            .map(|(index, (image, delay))| {
                let size = [image.width() as usize, image.height() as usize];
                let texture = ctx.load_texture(
                    format!("{name}#{index}"),
                    egui::ColorImage::from_rgba_unmultiplied(size, &image),
                    egui::TextureOptions::LINEAR,
                );
                (texture, delay as f32 / 1000.0)
            })
            .collect();
        let total = frames.iter().map(|frame| frame.1).sum();
        Self { frames, total }
    }

    fn size(&self) -> Vec2 {
        self.frames[0].0.size_vec2()
    }

    /// 지금 보여 줄 프레임. 애니메이션이면 다음 프레임 시각에 다시 그린다.
    fn frame(&self, ctx: &Context) -> &egui::TextureHandle {
        if self.frames.len() < 2 || self.total <= 0.0 {
            return &self.frames[0].0;
        }
        let mut at = (ctx.input(|input| input.time) as f32) % self.total;
        for (texture, delay) in &self.frames {
            if at < *delay {
                ctx.request_repaint_after(Duration::from_secs_f32((delay - at).max(0.016)));
                return texture;
            }
            at -= delay;
        }
        &self.frames[0].0
    }
}

/// 작업 중에 미리 적어 둔 다음 요청.
struct Queued {
    id: String,
    room_id: String,
    text: String,
    attachments: Vec<Attachment>,
}
struct Running {
    room_id: String,
    id: String,
    stop: Arc<AtomicBool>,
    rx: Receiver<Event>,
    preview: Preview,
    /// 공동 개발 중이면, 다음 차례에 전달할 사용자의 말.
    notes: Option<Arc<std::sync::Mutex<Vec<String>>>>,
    /// 공동 개발 중이면, 지금 차례를 끊고 말을 바로 전하는 스위치.
    cut: Option<Arc<AtomicBool>>,
    /// 지금 쓰고 있는 답에 딸린 작업 과정.
    steps: Vec<String>,
    /// 사용자의 승인이나 답을 기다리는 요청과, 질문마다 고른 선택지.
    ask: Option<agents::Ask>,
    picks: Vec<Vec<usize>>,
}

struct RoomForm {
    id: Option<String>,
    title: String,
    cwd: String,
    claude: String,
    codex: String,
    link: bool,
}

enum Dialog {
    Room(RoomForm),
    RenameRoom {
        id: String,
        title: String,
    },
    RenameProject {
        project: ProjectRow,
        title: String,
    },
    RemoveProject(ProjectRow),
    Trash,
    Delete(String, bool),
    Sessions {
        query: String,
        native: Vec<NativeSession>,
        reference: bool,
        loading: bool,
    },
    Settings {
        claude: String,
        codex: String,
    },
    RoomTools(String),
    Tasks,
    Shortcuts {
        dot: String,
        space: String,
    },
    Help,
}

enum SidebarAction {
    Select(String),
    Fork(String),
    Rename(String),
    Settings(String),
    Remove(String),
    ToggleProject(String),
    ToggleForks(String),
    NewRoom(PathBuf),
    RenameProject(ProjectRow),
    RemoveProject(ProjectRow),
    OpenFolder(PathBuf),
}

pub struct Desktop {
    /// 연결 설정에서 입력 중인 API 키(Claude, Codex). 저장하면 비운다.
    key_inputs: [String; 2],
    /// `ant auth login`으로 로그인한 Console 조직. 처음 확인하기 전에는 `None`.
    ant_org: Option<Option<String>>,
    location: Location,
    state: State,
    _lock: File,
    agents: Vec<Agent>,
    auth: &'static str,
    auth_rx: Option<Receiver<&'static str>>,
    login_process: Option<Child>,
    dialog: Option<Dialog>,
    message: Option<(String, bool)>,
    drafts: HashMap<String, String>,
    draft: String,
    /// 방마다 하나씩, 동시에 돌고 있는 작업.
    runs: Vec<Running>,
    jump: Option<String>,
    last_bridge: Instant,
    suggestions: (String, Vec<(String, String, String)>),
    focus_composer: bool,
    closing: bool,
    attachments: HashMap<String, Vec<Attachment>>,
    links: HashMap<(String, PathBuf), Arc<media::Content>>,
    previews: HashMap<Target, PreviewImage>,
    preview_jobs: Vec<(Target, Receiver<Result<Vec<(image::RgbaImage, u32)>>>)>,
    viewer: viewer::Viewer,
    /// 다른 방의 미리보기 탭. 방을 옮기면 그 방의 탭으로 바꿔 끼운다.
    viewers: HashMap<String, viewer::Viewer>,
    /// 파일·폴더가 있는지 잠깐 기억한다. 화면을 그릴 때마다 디스크를 묻지 않으려고.
    path_kinds: HashMap<PathBuf, (Instant, Option<bool>)>,
    /// 로딩 화면이 끝나는 때와 그 배경 그림.
    splash: Option<(Instant, egui::TextureHandle)>,
    visible_room: Option<Arc<Room>>,
    codex_limits: Option<ocm::usage::Limits>,
    usage_rx: Option<Receiver<Option<ocm::usage::Limits>>>,
    usage_checked: Option<Instant>,
    /// 화면에 그리는 최근 메시지 수. 긴 세션은 뒤에서부터 나눠 보여 준다.
    history: usize,
    sessions_rx: Option<Receiver<Vec<NativeSession>>>,
    /// 방 삭제·복원에 맞춰 Codex 세션을 정리하는 작업의 실패 알림.
    codex_jobs: Vec<Receiver<String>>,
    queue: Vec<Queued>,
    /// 사용자가 작업을 중지하면 대기열 자동 전송을 멈춘다.
    queue_paused: bool,
    /// 지난 프레임의 입력창 글자 영역 너비. 입력창 높이 계산에 쓴다.
    editor_width: f32,
    expanded_tools: std::collections::HashSet<String>,
    thumbs: HashMap<u64, Anim>,
    markup: Option<markup::Markup>,
    codex_models: Option<Vec<agents::CodexModel>>,
    /// 모델 표에서 '직접'을 눌러 세부 선택을 펼친 작업 종류.
    custom_tasks: std::collections::HashSet<String>,
    /// 다음 프레임에 맞출 입력창 스크롤 위치(커서 줄이 보이게).
    draft_scroll: Option<f32>,
    /// 방별 대화형 Claude 터미널(시험판).
    terminals: HashMap<String, terminal::Term>,
    /// 터미널 화면을 보고 있는 방.
    terminal_rooms: std::collections::HashSet<String>,
    focus_terminal: bool,
    /// 개발 확인용: `OCM_TERMINAL_DEMO=1`이면 시작하자마자 선택된 방에서 터미널을 띄운다.
    terminal_demo: bool,
    /// 채팅방 배경 빛 그림.
    glow: Option<egui::TextureHandle>,
    /// 메시지별 작업 과정 요약. (메시지, 과정 수)로 찾는다.
    step_info: HashMap<(String, usize), Arc<chat::StepInfo>>,
    updates: chat::Updates,
}

impl Desktop {
    pub fn new(location: Location, ctx: &Context) -> Result<Self> {
        let (mut state, lock) = location.open()?;
        if !state
            .rooms
            .iter()
            .any(|room| Some(&room.id) == state.selected_room.as_ref() && room.deleted_at.is_none())
        {
            state.selected_room = state
                .rooms
                .iter()
                .filter(|room| room.deleted_at.is_none())
                .find(|room| room.mode == "demo")
                .or_else(|| state.rooms.iter().find(|room| room.deleted_at.is_none()))
                .map(|room| room.id.clone());
        }
        fonts(ctx);
        if !cfg!(test) {
            ocm::lang::set(ocm::lang::choose(state.language.as_deref(), &location.root));
        }
        Palette::get(state.dark).apply(ctx, state.dark);
        let (agents, error) = agents::discover(&location.root, &state.commands);
        ocm::billing::set(&state.billing, &location.data);
        let mut result = Self {
            location,
            state,
            _lock: lock,
            agents,
            auth: "checking",
            key_inputs: [String::new(), String::new()],
            ant_org: None,
            auth_rx: None,
            login_process: None,
            dialog: None,
            message: error.map(|error| (error, true)),
            drafts: HashMap::new(),
            draft: String::new(),
            runs: Vec::new(),
            jump: None,
            last_bridge: Instant::now(),
            suggestions: Default::default(),
            focus_composer: false,
            closing: false,
            attachments: HashMap::new(),
            links: HashMap::new(),
            previews: HashMap::new(),
            preview_jobs: Vec::new(),
            viewer: viewer::Viewer::default(),
            viewers: HashMap::new(),
            path_kinds: HashMap::new(),
            splash: (!cfg!(test) && std::env::var_os("OCM_NO_SPLASH").is_none())
                .then(|| (Instant::now(), ocm::brand::sky(ctx, 832, 472))),
            visible_room: None,
            codex_limits: None,
            usage_rx: None,
            usage_checked: None,
            history: PAGE,
            sessions_rx: None,
            codex_jobs: Vec::new(),
            queue: Vec::new(),
            queue_paused: false,
            editor_width: 600.0,
            expanded_tools: Default::default(),
            thumbs: HashMap::new(),
            markup: None,
            glow: None,
            step_info: HashMap::new(),
            updates: Default::default(),
            codex_models: None,
            custom_tasks: Default::default(),
            draft_scroll: None,
            terminals: HashMap::new(),
            terminal_rooms: Default::default(),
            focus_terminal: false,
            terminal_demo: std::env::var_os("OCM_TERMINAL_DEMO").is_some(),
        };
        result.refresh_auth();
        // 개발 확인용: `OCM_SHOW=tasks`면 작업 종류별 모델 표를 연 채로 시작한다.
        #[cfg(debug_assertions)]
        if std::env::var("OCM_SHOW").is_ok_and(|view| view == "tasks") {
            result.dialog = Some(Dialog::Tasks);
        }
        // 개발 확인용: `OCM_SHOW=working|approve|question`이면 그 상태의 모습만 띄운다. 실제 작업은 없다.
        #[cfg(debug_assertions)]
        if let (Ok(view), Some(room)) = (std::env::var("OCM_SHOW"), result.state.selected_room.clone()) {
            if ["working", "approve", "question"].contains(&view.as_str()) {
                let (tx, rx) = mpsc::channel();
                let (reply, answers) = mpsc::channel();
                // 채널이 닫히면 작업이 끊긴 것으로 보므로, 보내는 쪽을 살려 둔다.
                std::mem::forget((tx, answers));
                let ask = match view.as_str() {
                    "approve" => Some(agents::Ask {
                        agent: "claude".into(),
                        title: "Bash · cargo build --release".into(),
                        detail: "cargo build --release --locked".into(),
                        questions: Vec::new(),
                        always: true,
                        reply,
                    }),
                    "question" => Some(agents::Ask {
                        agent: "claude".into(),
                        title: String::new(),
                        detail: String::new(),
                        questions: vec![agents::Question {
                            text: tr("런칭 이미지의 비율을 어떻게 할까요?", "What aspect ratio should the launch image use?").into(),
                            options: vec![
                                (tr("4:5 세로", "4:5 portrait").into(), tr("인스타그램 피드", "Instagram feed").into()),
                                (tr("1:1 정사각", "1:1 square").into(), String::new()),
                                (tr("16:9 가로", "16:9 landscape").into(), String::new()),
                            ],
                            multi: false,
                        }],
                        always: false,
                        reply,
                    }),
                    _ => None,
                };
                result.runs.push(Running {
                    room_id: room,
                    id: "show".into(),
                    stop: Arc::new(AtomicBool::new(false)),
                    rx,
                    preview: Preview {
                        agent: "claude".into(),
                        label: if ask.is_some() { tr("답을 기다리는 중", "Waiting for your answer").into() } else { tr("명령 실행 중", "Running a command").into() },
                        text: tr("창가 자연광 기준으로 시안을 다시 뽑고 있습니다.", "Redrawing the drafts based on natural window light.").into(),
                        model: "claude-opus-5-5 · high".into(),
                        helpers: vec![tr("참고 이미지 조사", "Research reference images").into()],
                    },
                    notes: None,
                    cut: None,
                    steps: vec![
                        "Read · F:\\OCM-Render-Video\\2026-12-15_redesign\\samples\\sky.png".into(),
                        "Bash · cargo build --release\ncargo build --release".into(),
                    ],
                    ask,
                    picks: Vec::new(),
                });
            }
        }
        // 개발 확인용: `OCM_PREVIEW=경로|경로`면 그 파일들을 미리보기 탭으로 연 채로 시작한다.
        #[cfg(debug_assertions)]
        if let Ok(files) = std::env::var("OCM_PREVIEW") {
            for file in files.split('|') {
                result.open_preview(ctx, Path::new(file));
            }
            if let Some(tab) = std::env::var("OCM_PREVIEW_TAB").ok().and_then(|tab| tab.parse().ok()) {
                result.viewer.active = Some(tab);
            }
        }
        Ok(result)
    }

    fn room(&self) -> Option<&Room> {
        self.state.rooms.iter().find(|room| {
            Some(&room.id) == self.state.selected_room.as_ref() && room.deleted_at.is_none()
        })
    }
    fn find(&self, id: &str) -> Option<&Room> {
        self.state.rooms.iter().find(|room| room.id == id)
    }
    fn find_mut(&mut self, id: &str) -> Option<&mut Room> {
        self.state.rooms.iter_mut().find(|room| room.id == id)
    }
    fn busy(&self, id: &str) -> bool {
        self.run_in(id).is_some()
    }
    fn run_in(&self, room: &str) -> Option<&Running> {
        self.runs.iter().find(|running| running.room_id == room)
    }
    fn run_in_mut(&mut self, room: &str) -> Option<&mut Running> {
        self.runs.iter_mut().find(|running| running.room_id == room)
    }
    fn error(&mut self, error: impl std::fmt::Display) {
        self.message = Some((error.to_string(), true));
    }
    fn notice(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), false));
    }
    fn save(&mut self) -> bool {
        self.visible_room = None;
        ocm::billing::set(&self.state.billing, &self.location.data);
        if let Err(error) = self.location.save(&self.state) {
            self.error(trf!("채팅 기록 저장 실패 · {error}", "Could not save chat history · {error}"));
            false
        } else {
            true
        }
    }
    /// 폴더면 Some(true), 파일이면 Some(false), 없으면 None. 몇 초 동안 기억한다.
    fn path_kind(&mut self, path: &Path) -> Option<bool> {
        if let Some((when, kind)) = self.path_kinds.get(path) {
            if when.elapsed() < Duration::from_secs(5) {
                return *kind;
            }
        }
        if self.path_kinds.len() > 4_000 {
            self.path_kinds.clear();
        }
        let kind = fs::metadata(path).ok().map(|meta| meta.is_dir());
        self.path_kinds.insert(path.to_owned(), (Instant::now(), kind));
        kind
    }
    fn select(&mut self, id: String) {
        if self.state.selected_room.as_deref() == Some(&id) {
            if navigation::reveal(&mut self.state, &id) {
                self.save();
            }
            return;
        }
        let mut viewer = std::mem::take(&mut self.viewer);
        viewer.quiet_except(None);
        if let Some(previous) = self.state.selected_room.take() {
            self.drafts
                .insert(previous.clone(), std::mem::take(&mut self.draft));
            self.viewers.insert(previous, viewer);
        }
        self.viewer = self.viewers.remove(&id).unwrap_or_default();
        self.draft = self.drafts.remove(&id).unwrap_or_default();
        self.history = PAGE;
        // 본문의 링크는 메시지마다 한 번만 찾는다. 방을 오갈 때마다 다시 찾으면 디스크를 많이 읽는다.
        if self.links.len() > 4_000 {
            self.links.clear();
        }
        navigation::reveal(&mut self.state, &id);
        if let Some(room) = self.find_mut(&id) {
            room.unread = false;
        }
        self.state.selected_room = Some(id);
        self.suggestions = Default::default();
        self.message = None;
        self.save();
    }
    fn refresh_auth(&mut self) {
        self.auth = "checking";
        let agent = self
            .agents
            .iter()
            .find(|agent| agent.id == "claude")
            .cloned();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(agents::auth(agent.as_ref()));
        });
        self.auth_rx = Some(rx);
    }
    fn reload_agents(&mut self) {
        let (next, error) = agents::discover(&self.location.root, &self.state.commands);
        self.agents = next;
        if let Some(error) = error {
            self.error(error);
        }
        self.refresh_auth();
    }

    /// 연결 설정의 "사용량 청구" 부분: AI별 구독/API 크레딧 선택과 API 키.
    fn billing_settings(&mut self, ui: &mut Ui, p: Palette) {
        ui.label(RichText::new(tr("사용량 청구", "Billing")).family(bold()));
        ui.label(RichText::new(tr("AI마다 구독 한도와 API 크레딧 중 무엇을 쓸지 고릅니다. API는 쓴 만큼 바로 청구됩니다.", "Choose for each AI whether work uses the subscription limits or API credits. API use is billed as you go.")).small().color(p.muted));
        for (index, agent) in ["claude", "codex"].into_iter().enumerate() {
            ui.add_space(6.0);
            let mut api = self.state.billing.api(agent);
            ui.horizontal(|ui| {
                ui.add_sized([60.0, 22.0], egui::Label::new(RichText::new(if agent == "claude" { "Claude" } else { "Codex" }).family(bold())));
                ui.selectable_value(&mut api, false, tr("구독", "Subscription"));
                ui.selectable_value(&mut api, true, tr("API 크레딧", "API credits"));
            });
            if api != self.state.billing.api(agent) {
                if agent == "claude" { self.state.billing.claude_api = api; } else { self.state.billing.codex_api = api; }
                self.save();
            }
            if !api {
                continue;
            }
            let saved = ocm::billing::key(agent).is_some();
            let status = if saved {
                tr("저장한 API 키로 청구합니다.", "Billed with the saved API key.").to_owned()
            } else if agent == "claude" {
                if self.ant_org.is_none() {
                    self.ant_org = Some(ocm::billing::ant_organization());
                }
                match self.ant_org.clone().flatten() {
                    Some(org) => trf!("ant 로그인({})의 Console 크레딧으로 청구합니다.", "Billed to the Console credits of the ant sign-in ({}).", org),
                    None => tr("API 키를 넣거나, 터미널에서 `ant auth login`으로 로그인해 주세요.", "Add an API key, or run `ant auth login` in a terminal.").to_owned(),
                }
            } else {
                tr("OpenAI API 키를 넣어 주세요. 키가 없으면 Codex가 시작하지 않습니다.", "Add an OpenAI API key. Codex will not start without one.").to_owned()
            };
            ui.label(RichText::new(status).small().color(p.muted));
            ui.horizontal(|ui| {
                let hint = if agent == "claude" { "sk-ant-api…" } else { "sk-…" };
                ui.add(TextEdit::singleline(&mut self.key_inputs[index]).password(true).hint_text(hint).desired_width(220.0));
                if ui.add_enabled(!self.key_inputs[index].trim().is_empty(), Button::new(tr("키 저장", "Save key"))).clicked() {
                    match ocm::billing::save_key(agent, &self.key_inputs[index]) {
                        Ok(()) => {
                            self.key_inputs[index].clear();
                            self.notice(tr("API 키를 저장했습니다. OCM 기록 파일에는 넣지 않습니다.", "Saved the API key. It is not stored in the OCM history file."));
                        }
                        Err(error) => self.error(error),
                    }
                }
                if saved && ui.button(tr("키 지우기", "Remove key")).clicked() {
                    if let Err(error) = ocm::billing::delete_key(agent) { self.error(error); }
                }
                if agent == "claude" && !saved && ui.button(tr("다시 확인", "Check again")).clicked() {
                    self.ant_org = None;
                }
            });
        }
        ui.add_space(4.0);
        ui.label(RichText::new(tr("Claude를 API로 쓰면 이어 쓰는 대화의 캐시를 1시간 유지합니다. 다른 AI가 일하는 동안 캐시가 사라져 처음부터 다시 읽는 일을 줄입니다.", "When Claude uses the API, continuing conversations keep their cache for an hour, so it is not lost while the other AI works.")).small().color(p.muted));
    }
    fn save_cli_settings(&mut self, claude: &str, codex: &str) -> bool {
        let previous = self.state.commands.clone();
        for (key, value) in [("claude", claude.trim()), ("codex", codex.trim())] {
            if value.is_empty() {
                self.state.commands.remove(key);
            } else {
                self.state.commands.insert(key.into(), value.into());
            }
        }
        self.message = None;
        if !self.save() {
            self.state.commands = previous;
            return false;
        }
        self.reload_agents();
        true
    }
    fn theme(&mut self, ctx: &Context, dark: bool) {
        self.state.dark = dark;
        Palette::get(dark).apply(ctx, dark);
        self.save();
    }
    /// 화면 언어를 바꾼다. 이미 적힌 대화는 그대로 두고, 다음에 그리는 문구와 AI에게 보내는 글부터 바뀐다.
    fn language(&mut self, english: bool) {
        ocm::lang::set(english);
        self.state.language = Some(ocm::lang::code().into());
        self.step_info.clear();
        self.suggestions = Default::default();
        self.save();
    }
    fn room_form(&mut self, edit: bool) {
        let room = self.room();
        let id = room.filter(|_| edit).map(|room| room.id.clone());
        let cwd = room
            .filter(|room| room.mode == "live")
            .map(|room| room.cwd.clone());
        self.room_form_at(id.as_deref(), cwd);
    }

    fn room_form_at(&mut self, id: Option<&str>, fallback_cwd: Option<PathBuf>) {
        let editing = id.and_then(|id| self.find(id));
        self.dialog = Some(Dialog::Room(RoomForm {
            id: editing.map(|room| room.id.clone()),
            link: editing.is_none_or(|room| room.link),
            title: editing.map_or_else(String::new, |room| room.title.clone()),
            cwd: editing
                .map(|room| &room.cwd)
                .or(fallback_cwd.as_ref())
                .unwrap_or(&self.location.root)
                .display()
                .to_string(),
            claude: editing
                .and_then(|room| room.aliases.get("claude"))
                .cloned()
                .unwrap_or_default(),
            codex: editing
                .and_then(|room| room.aliases.get("codex"))
                .cloned()
                .unwrap_or_default(),
        }));
    }

    fn rename_dialog(&mut self, id: &str) {
        if let Some(room) = self.find(id) {
            self.dialog = Some(Dialog::RenameRoom {
                id: id.to_owned(),
                title: room.title.clone(),
            });
        }
    }

    fn rename_room(&mut self, id: &str, title: &str) -> Result<()> {
        if self.busy(id) {
            return Err(tr("작업을 마치거나 중지한 뒤 채팅방 이름을 바꿔 주세요.", "Finish or stop the current work before renaming the chat.").into());
        }
        let title = required_title(title, tr("채팅방", "chat"))?;
        let room = self
            .find_mut(id)
            .filter(|room| room.deleted_at.is_none())
            .ok_or(tr("채팅방을 찾을 수 없습니다.", "Chat not found."))?;
        if room.title != title {
            if let Some(session) = room.session_id.as_deref() {
                let _ = context::rename_native(session, title);
            }
            room.title = title.to_owned();
            self.save();
        }
        Ok(())
    }

    fn rename_project(&mut self, project: &ProjectRow, title: &str) -> Result<()> {
        let title = required_title(title, tr("프로젝트", "project"))?;
        let project_name = self.project_settings(project)?;
        project_name.title = title.to_owned();
        self.save();
        Ok(())
    }

    fn project_settings(&mut self, project: &ProjectRow) -> Result<&mut Project> {
        let cwd = project
            .cwd
            .clone()
            .ok_or(tr("데모 폴더의 설정을 바꿀 수 없습니다.", "The demo folder's settings cannot be changed."))?;
        Ok(self
            .state
            .projects
            .entry(project.key.clone())
            .or_insert(Project {
                cwd,
                title: String::new(),
                removed: false,
            }))
    }

    fn add_project(&mut self) {
        let Some(picked) = rfd::FileDialog::new()
            .set_title(tr("프로젝트 폴더 추가", "Add a project folder"))
            .set_directory(&self.location.root)
            .pick_folder()
        else {
            return;
        };
        let cwd = match usable_path(&picked) {
            Ok(cwd) => cwd,
            Err(error) => {
                self.error(error);
                return;
            }
        };
        let key = navigation::folder_key(&cwd);
        let project = self.state.projects.entry(key.clone()).or_insert(Project {
            cwd,
            title: String::new(),
            removed: false,
        });
        project.removed = false;
        self.state.collapsed_projects.remove(&key);
        self.save();
    }

    fn remove_project(&mut self, project: &ProjectRow) -> Result<()> {
        let rooms = navigation::tree(&self.state)
            .into_iter()
            .find(|group| group.project.key == project.key)
            .map(|group| {
                group
                    .sessions
                    .iter()
                    .map(|row| row.room.id.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if rooms.iter().any(|id| self.busy(id)) {
            return Err(tr("이 프로젝트의 작업을 먼저 마치거나 중지해 주세요.", "Finish or stop the work in this project first.").into());
        }
        self.project_settings(project)?.removed = true;
        let removed_at = store::now();
        for id in &rooms {
            if let Some(room) = self.find_mut(id) {
                room.deleted_at = Some(removed_at.clone());
            }
        }
        for id in &rooms {
            self.sync_codex(id, "archive");
        }
        self.state.collapsed_projects.remove(&project.key);
        self.refresh_selection();
        self.save();
        Ok(())
    }

    fn restore_room(&mut self, id: String) {
        if let Some(room) = self.find_mut(&id) {
            room.deleted_at = None;
        }
        self.sync_codex(&id, "unarchive");
        let key = navigation::tree(&self.state)
            .into_iter()
            .find(|group| group.sessions.iter().any(|row| row.room.id == id))
            .map(|group| group.project.key);
        if let Some(project) = key
            .as_ref()
            .and_then(|key| self.state.projects.get_mut(key))
        {
            project.removed = false;
        }
        self.select(id);
        self.save();
    }
    fn save_room(&mut self, form: &RoomForm) -> Result<()> {
        let path = Path::new(form.cwd.trim());
        if !path.is_absolute() {
            return Err(tr("프로젝트 폴더의 전체 경로를 입력해 주세요.", "Enter the full path of the project folder.").into());
        }
        let cwd = usable_path(path)?;
        if !cwd.is_dir() {
            return Err(tr("프로젝트 폴더를 찾을 수 없습니다.", "Project folder not found.").into());
        }
        let title = if form.title.trim().is_empty() {
            tr("새 작업", "New task")
        } else {
            form.title.trim()
        };
        let title = required_title(title, tr("채팅방", "chat"))?;
        if [&form.claude, &form.codex]
            .iter()
            .any(|value| value.chars().count() > 36 || value.contains(['\n', '\r']))
        {
            return Err(tr("에이전트 이름은 한 줄, 36자 이내로 입력해 주세요.", "Agent names must be one line of 36 characters or fewer.").into());
        }
        let aliases = BTreeMap::from([
            ("claude".into(), form.claude.trim().into()),
            ("codex".into(), form.codex.trim().into()),
        ]);
        if let Some(id) = form.id.as_deref() {
            if self.busy(id) {
                return Err(tr("작업을 마치거나 중지한 뒤 설정을 바꿔 주세요.", "Finish or stop the current work before changing settings.").into());
            }
            let room = self.find_mut(id).ok_or(tr("채팅방을 찾을 수 없습니다.", "Chat not found."))?;
            if room.cwd != cwd {
                room.session_id = None;
                room.codex_main = None;
                room.claude_commands.clear();
            } else if room.title != title {
                if let Some(session) = room.session_id.as_deref() {
                    let _ = context::rename_native(session, title);
                }
            }
            room.title = title.into();
            room.cwd = cwd;
            room.aliases = aliases;
            room.link = form.link;
            self.suggestions = Default::default();
            self.save();
        } else {
            let mut room = Room::new(title.into(), cwd);
            room.aliases = aliases;
            // 새 방은 지금 보고 있던 방의 모델 선택을 이어받는다.
            room.models = self.room().map(|room| room.models.clone()).unwrap_or_default();
            let id = room.id.clone();
            room.link = form.link;
            self.state.rooms.insert(0, room);
            self.select(id.clone());
            if form.link {
                self.make_app_sessions(&id);
            }
        }
        Ok(())
    }
    /// 새 방의 세션을 두 데스크톱 앱에 만든다. 다른 작업 중이면 첫 요청 때 연결된다.
    fn make_app_sessions(&mut self, id: &str) {
        if self.busy(id) || cfg!(test) {
            return;
        }
        let Some(room) = self.find(id).filter(|room| room.mode == "live").cloned() else {
            return;
        };
        let run = store::id();
        if let Some(slot) = self.find_mut(id) {
            slot.run = Some(Run {
                id: run.clone(),
                status: "running".into(),
                agent: Some("claude".into()),
            });
        }
        self.save();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let job = Job {
            room,
            agents: self.agents.clone(),
            compiled: context::Compiled {
                prompt: String::new(),
                refs: Vec::new(),
                material: Vec::new(),
            },
            id: run.clone(),
            user_id: String::new(),
            prompt_dir: self.location.data.join("prompts"),
            stop: stop.clone(),
            tx,
            tasks: Default::default(),
            duo: None,
            setup: true,
        };
        thread::spawn(move || job.execute());
        self.runs.push(Running {
            room_id: id.into(),
            id: run,
            stop,
            rx,
            preview: Preview::default(),
            notes: None,
            cut: None,
            steps: Vec::new(),
            ask: None,
            picks: Vec::new(),
        });
    }
    /// 이 방의 Claude 세션을 Claude 데스크톱 앱으로 넘긴다. 세션마다 한 번만 한다.
    fn link_claude_app(&mut self, id: &str) {
        let Some(room) = self.find_mut(id).filter(|room| room.link) else {
            return;
        };
        let Some(session) = room.session_id.clone().filter(|session| store::is_id(session)) else {
            return;
        };
        if room.linked.as_ref() == Some(&session) || cfg!(test) {
            return;
        }
        room.linked = Some(session.clone());
        if let Err(error) = open_native(format!("claude://resume?session={session}")) {
            self.error(trf!("Claude 앱에 세션을 넘기지 못했습니다 · {error}", "Could not hand the session to the Claude app · {error}"));
        }
    }
    fn fork(&mut self, id: &str) -> Result<()> {
        // 작업 중인 방도 포크할 수 있다. 그때는 아직 쓰이고 있는 Claude 세션을 복사하지 않고,
        // 지금까지 끝난 OCM 기록을 새 세션의 문맥으로 넘긴다.
        let busy = self.busy(id);
        let source = self.find(id).ok_or(tr("채팅방을 찾을 수 없습니다.", "Chat not found."))?;
        let mut branch = store::branch_shell(source, None)?;
        branch.recipient = source.recipient.clone();
        if source.session_id.is_some() && !busy {
            let _ = context::fork_native(source, &mut branch);
        }
        let replay = branch.fork_replays_history;
        let new_id = branch.id.clone();
        self.state.rooms.insert(0, branch);
        self.select(new_id);
        if replay {
            self.notice(tr("이 분기점의 OCM 기록을 새 Claude 세션의 문맥으로 사용합니다.", "The OCM history up to this fork point becomes the context of the new Claude session."));
        }
        Ok(())
    }
    fn erase(&mut self, id: &str, permanent: bool) -> Result<()> {
        if self.busy(id) {
            return Err(tr("작업을 중지한 뒤 채팅방을 삭제해 주세요.", "Stop the current work before deleting the chat.").into());
        }
        self.sync_codex(id, if permanent { "delete" } else { "archive" });
        if permanent {
            self.state
                .rooms
                .retain(|room| room.id != id || room.deleted_at.is_none());
            self.state.collapsed_forks.remove(id);
            self.drafts.remove(id);
            self.attachments.remove(id);
        } else if let Some(room) = self.find_mut(id) {
            room.deleted_at = Some(store::now());
        }
        self.refresh_selection();
        self.save();
        Ok(())
    }

    /// 방의 Codex 세션을 Codex에서도 보관(archive), 보관 해제(unarchive), 삭제(delete)한다.
    /// 다른 방이 같은 세션을 쓰고 있으면 건드리지 않는다.
    fn sync_codex(&mut self, id: &str, action: &'static str) {
        let Some(room) = self.find(id) else { return };
        let ids: Vec<String> = room
            .codex_sessions
            .iter()
            // 일이 끝나 이미 보관한 것은 방을 지우거나 되살려도 그대로 둔다.
            .filter(|session| action == "delete" || !room.codex_archived.contains(session))
            .filter(|session| {
                !self.state.rooms.iter().any(|other| {
                    other.id != id && other.codex_sessions.contains(session)
                })
            })
            .cloned()
            .collect();
        let Some(codex) = self
            .agents
            .iter()
            .find(|agent| agent.id == "codex" && agent.executable.is_some())
            .cloned()
        else {
            return;
        };
        if ids.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let failed = agents::codex_sessions(&codex, &ids, action);
            if !failed.is_empty() {
                let verb = match action {
                    "delete" => tr("삭제하지", "delete"),
                    "unarchive" => tr("복원하지", "restore"),
                    _ => tr("보관하지", "archive"),
                };
                let _ = tx.send(trf!(
                    "Codex 세션 {}개를 {verb} 못했습니다. Codex 앱에서 직접 정리해 주세요.\n{}", "Could not {verb} Codex sessions ({}). Please tidy them up in the Codex app.\n{}",
                    failed.len(),
                    failed.join("\n")
                ));
            }
        });
        self.codex_jobs.push(rx);
    }

    fn refresh_selection(&mut self) {
        if self.room().is_none() {
            let next = self
                .state
                .rooms
                .iter()
                .find(|room| room.deleted_at.is_none())
                .map(|room| room.id.clone());
            if let Some(next) = next {
                self.select(next);
            } else {
                self.state.selected_room = None;
                self.draft.clear();
            }
        }
    }
    fn open_sessions(&mut self, reference: bool) {
        // 세션 기록이 수백 개일 수 있어 목록은 별도 스레드에서 읽는다.
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(context::native_sessions());
        });
        self.sessions_rx = Some(rx);
        self.dialog = Some(Dialog::Sessions {
            query: String::new(),
            native: Vec::new(),
            reference,
            loading: true,
        });
    }
    fn resume(&mut self, key: &str) -> Result<()> {
        let active = |room: &&Room| room.deleted_at.is_none();
        if let Some(room) = self
            .state
            .rooms
            .iter()
            .filter(active)
            .find(|room| room.id == key || room.session_id.as_deref() == Some(key))
        {
            self.select(room.id.clone());
            return Ok(());
        }
        let matching: Vec<_> = self
            .state
            .rooms
            .iter()
            .filter(active)
            .filter(|room| room.title.eq_ignore_ascii_case(key))
            .collect();
        if matching.len() > 1 {
            return Err(tr("이름이 같은 방이 있습니다. 세션 목록에서 선택해 주세요.", "Several chats share that name. Choose one from the session list.").into());
        }
        if let Some(room) = matching.first() {
            self.select(room.id.clone());
            return Ok(());
        }
        let session = context::find_native(key)?;
        if self.state.rooms.iter().any(|room| {
            room.session_id.as_deref() == Some(&session.id) && room.deleted_at.is_some()
        }) {
            return Err(tr("휴지통의 채팅방을 복원한 뒤 이 세션을 열어 주세요.", "Restore this chat from the trash before opening the session.").into());
        }
        let mut room = Room::new(
            session.title.clone(),
            session
                .cwd
                .clone()
                .unwrap_or_else(|| self.location.root.clone()),
        );
        room.messages = context::read_native(&session)?;
        room.session_id = Some(session.id);
        let id = room.id.clone();
        self.state.rooms.insert(0, room);
        self.select(id);
        Ok(())
    }
    fn local_command(&mut self, ctx: &Context, room: &Room, text: &str) -> Result<bool> {
        let (command, tail) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let tail = tail.trim().trim_matches('"');
        match command {
            "/help" => self.dialog = Some(Dialog::Help),
            "/new" => {
                self.room_form(false);
                if let Some(Dialog::Room(form)) = &mut self.dialog {
                    form.title = tail.into();
                }
            }
            "/rename" if tail.is_empty() => self.rename_dialog(&room.id),
            "/rename" => self.rename_room(&room.id, tail)?,
            "/cd" => {
                self.room_form(true);
                if !tail.is_empty() {
                    if let Some(Dialog::Room(mut form)) = self.dialog.take() {
                        form.cwd = tail.into();
                        self.save_room(&form)?;
                    }
                }
            }
            "/fork" => self.fork(&room.id)?,
            "/resume" if tail.is_empty() => self.open_sessions(false),
            "/resume" => self.resume(tail)?,
            "/clear" => {
                if self.busy(&room.id) {
                    return Err(tr("작업 중에는 문맥을 초기화할 수 없습니다.", "The context cannot be cleared while work is running.").into());
                }
                if let Some(room) = self.find_mut(&room.id) {
                    room.session_id = None;
                    room.codex_main = None;
                    room.context_start = room.messages.len();
                    room.messages.push(Message::new(
                        "system",
                        tr("여기서부터 새 Claude 문맥으로 시작합니다.", "A new Claude context starts here."),
                    ));
                }
                self.save();
            }
            "/theme" => {
                let dark = match tail {
                    "dark" | "다크" => true,
                    "light" | "화이트" => false,
                    "" => !self.state.dark,
                    _ => return Err(tr("/theme dark 또는 /theme light를 사용하세요.", "Use /theme dark or /theme light.").into()),
                };
                self.theme(ctx, dark);
            }
            "/browse" => {
                let url = media::web_url(tail)
                    .ok_or(tr("/browse 뒤에 http 또는 https 주소를 입력해 주세요.", "Enter an http or https address after /browse."))?;
                Target::Web(url).open()?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    /// `attachments`가 None이면 입력창에 붙인 첨부를 보내고, 성공하면 입력창 첨부를 비운다.
    fn send(&mut self, request: BridgeRequest, attachments: Option<Vec<Attachment>>) -> Result<()> {
        if self.busy(&request.room_id) {
            return Err(tr("이 방의 작업을 마치거나 중지한 뒤 다시 보내 주세요.", "Finish or stop the work in this chat, then send again.").into());
        }
        let use_draft_attachments = attachments.is_none();
        let owned = attachments.unwrap_or_else(|| {
            self.attachments
                .get(&request.room_id)
                .cloned()
                .unwrap_or_default()
        });
        let attachments = owned.as_slice();
        let raw = request.text.trim();
        let raw = if raw.is_empty() && !attachments.is_empty() {
            tr("첨부 파일을 확인해 주세요.", "Please review the attached files.")
        } else {
            raw
        };
        if raw.is_empty() || raw.chars().count() > 8000 {
            return Err(tr("메시지를 1~8,000자로 입력해 주세요.", "Messages must be 1 to 8,000 characters.").into());
        }
        let mut room = self
            .find(&request.room_id)
            .filter(|room| room.deleted_at.is_none())
            .cloned()
            .ok_or(tr("채팅방을 찾을 수 없습니다.", "Chat not found."))?;
        if room.mode == "live" {
            if !self
                .agents
                .iter()
                .any(|agent| agent.id == "claude" && agent.executable.is_some())
            {
                return Err(tr("연결 설정에서 Claude Code CLI를 지정해 주세요.", "Set the Claude Code CLI under Connection settings.").into());
            }
            let codex = room.recipient() == "codex" || room.duo.on;
            if codex && cfg!(windows) && ocm::is_drive_root(&room.cwd) {
                return Err(trf!(
                    "작업 폴더가 드라이브 전체({})라 Codex가 명령을 실행할 수 없습니다. 채팅방 설정에서 프로젝트 폴더를 작업 폴더로 골라 주세요.", "The working folder is a whole drive ({}), so Codex cannot run commands. Choose the project folder as the working folder in the chat settings.",
                    room.cwd.display()
                )
                .into());
            }
            if self.login_process.is_some() && self.auth != "ready" {
                return Err(
                    tr("열려 있는 터미널에서 Claude Code 로그인을 마친 뒤 다시 보내 주세요.", "Finish signing in to Claude Code in the open terminal, then send again.").into(),
                );
            }
        }
        let mut compiled = context::compile(raw, &room, &self.state.rooms)?;
        if room.mode == "live" && room.messages.is_empty() && ["새 작업", "New task"].contains(&room.title.as_str()) {
            room.title = shorten(raw.lines().next().unwrap_or(raw), 36);
        }
        let mut user = Message::new("user", raw);
        if room.mode == "live" && room.recipient() == "codex" {
            user.to = Some("codex".into());
        }
        user.refs = compiled.refs.clone();
        user.run_id = Some(request.id.clone());
        user.source = request
            .source
            .filter(|source| ["dot", "codex_app"].contains(&source.as_str()));
        let user_id = user.id.clone();
        let room_id = room.id.clone();
        let staged = media::stage(
            &self.location.data.join("attachments"),
            &user_id,
            attachments,
        )?;
        if room.mode == "live" && self.auth == "login" {
            // The request checks credentials even if the displayed status is stale.
            self.refresh_auth();
        }
        if !staged.is_empty() {
            compiled.prompt.push_str(tr("\n\n사용자가 첨부한 파일\n", "\n\nFiles attached by the user\n"));
            for file in &staged {
                compiled
                    .prompt
                    .push_str(&format!("- {} · {}\n", file.name, file.path.display()));
            }
        }
        room.files.extend(staged.iter().cloned());
        room.messages.push(user);
        room.run = Some(Run {
            id: request.id.clone(),
            status: "running".into(),
            agent: Some(if room.duo.on { "claude" } else { room.recipient() }.into()),
        });
        let slot = self.find_mut(&room_id).expect("room");
        let previous = std::mem::replace(slot, room.clone());
        if !self.save() {
            *self.find_mut(&room_id).expect("room") = previous;
            self.visible_room = None;
            media::discard_staged(&staged);
            return Err(
                tr("기록을 저장한 뒤 작업을 시작할 수 있습니다. 데이터 폴더를 확인해 주세요.", "Work can start only after the history is saved. Check the data folder.").into(),
            );
        }
        if use_draft_attachments {
            self.attachments.remove(&room_id);
        }
        let prompt_dir = self.location.data.join("prompts");
        let stop = Arc::new(AtomicBool::new(false));
        let notes = (room.duo.on && room.mode == "live")
            .then(|| Arc::new(std::sync::Mutex::new(Vec::new())));
        let cut = notes.as_ref().map(|_| Arc::new(AtomicBool::new(false)));
        let duo = notes.clone().map(|notes| ocm::agents::Duo {
            notes,
            cut: cut.clone().unwrap_or_default(),
            claude_limits: self.state.claude_limits.clone(),
        });
        let (tx, rx) = mpsc::channel();
        let job = Job {
            room,
            agents: self.agents.clone(),
            compiled,
            id: request.id.clone(),
            user_id,
            prompt_dir,
            stop: stop.clone(),
            tx,
            tasks: self.state.tasks.clone(),
            duo,
            setup: false,
        };
        let shared = self.runs.iter().any(|running| {
            self.find(&running.room_id).is_some_and(|other| other.cwd == job.room.cwd)
        });
        if shared {
            self.notice(tr("같은 폴더에서 다른 방도 일하고 있습니다. 같은 파일을 고치면 서로 덮어쓸 수 있으니, 맡은 파일을 나눠 주세요.", "Another chat is working in the same folder. If both edit the same file, one can overwrite the other, so split the files between them."));
        }
        thread::spawn(move || job.execute());
        self.runs.push(Running {
            room_id,
            id: request.id,
            stop,
            rx,
            preview: Preview::default(),
            notes,
            cut,
            steps: Vec::new(),
            ask: None,
            picks: Vec::new(),
        });
        Ok(())
    }
    /// 작업 중이면 대기열에 넣고, 아니면 바로 보낸다.
    fn queue_draft(&mut self, room: &Room) {
        let text = self.draft.trim().to_owned();
        let attachments = self.attachments.get(&room.id).cloned().unwrap_or_default();
        if text.is_empty() && attachments.is_empty() {
            return;
        }
        self.queue.push(Queued {
            id: store::id(),
            room_id: room.id.clone(),
            text,
            attachments,
        });
        self.attachments.remove(&room.id);
        self.draft.clear();
        self.suggestions = Default::default();
        self.focus_composer = true;
    }

    /// 대기 항목을 바로 보낸다. 작업 중이면 그 작업을 멈추고, 끝나는 즉시 이 항목을 보낸다.
    fn send_queued_now(&mut self, id: &str) {
        let Some(index) = self.queue.iter().position(|item| item.id == id) else {
            return;
        };
        let item = self.queue.remove(index);
        let room = item.room_id.clone();
        self.queue.insert(0, item);
        self.queue_paused = false;
        if let Some(running) = self.run_in(&room) {
            running.stop.store(true, Ordering::Release);
        }
    }

    /// 작업이 없을 때 대기열 맨 앞 항목을 보낸다.
    fn dispatch_queue(&mut self, ctx: &Context) {
        if self.queue_paused || self.closing {
            return;
        }
        // 방마다 따로 돈다. 일이 없는 방의 첫 요청을 보낸다.
        let Some(index) = self.queue.iter().position(|item| !self.busy(&item.room_id)) else {
            return;
        };
        let item = self.queue.remove(index);
        let Some(room) = self
            .find(&item.room_id)
            .filter(|room| room.deleted_at.is_none())
            .cloned()
        else {
            return;
        };
        self.message = None;
        let result = self.submit(ctx, &room, item.text, Some(item.attachments));
        if let Err(error) = result {
            self.error(trf!("대기 중이던 요청을 보내지 못했습니다 · {error}", "Could not send the queued request · {error}"));
        }
    }

    fn submit(
        &mut self,
        ctx: &Context,
        room: &Room,
        text: String,
        attachments: Option<Vec<Attachment>>,
    ) -> Result<()> {
        if self.local_command(ctx, room, &text)? {
            return Ok(());
        }
        self.send(
            BridgeRequest {
                id: store::id(),
                room_id: room.id.clone(),
                text,
                source: None,
            },
            attachments,
        )
    }

    fn send_draft(&mut self, ctx: &Context, room: &Room) {
        let text = self.draft.trim().to_owned();
        let attached = self
            .attachments
            .get(&room.id)
            .is_some_and(|files| !files.is_empty());
        if text.is_empty() && !attached {
            return;
        }
        self.message = None;
        self.queue_paused = false;
        let result = self.submit(ctx, room, text, None);
        match result {
            Ok(()) => {
                if self.state.selected_room.as_deref() == Some(&room.id) {
                    self.draft.clear();
                } else {
                    self.drafts.remove(&room.id);
                }
                self.suggestions = Default::default();
                self.focus_composer = self.dialog.is_none();
            }
            Err(error) => self.error(error),
        }
    }
    fn poll(&mut self) {
        if let Some(result) = self.login_process.as_mut().map(Child::try_wait) {
            match result {
                Ok(None) => {}
                Ok(Some(status)) => {
                    self.login_process = None;
                    self.refresh_auth();
                    if !status.success() {
                        self.error(tr("Claude Code 로그인 터미널이 오류로 종료되었습니다. 다시 로그인할 때 터미널에 표시되는 오류를 확인해 주세요.", "The Claude Code sign-in terminal closed with an error. Sign in again and check the error shown there."));
                    }
                }
                Err(error) => {
                    self.login_process = None;
                    self.refresh_auth();
                    self.error(trf!(
                        "로그인 터미널의 상태를 확인할 수 없습니다 · {error}", "Could not check the sign-in terminal · {error}"
                    ));
                }
            }
        }
        if let Some(result) = self.auth_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.auth = result;
            self.auth_rx = None;
        }
        self.poll_usage();
        let mut notes = Vec::new();
        self.codex_jobs.retain(|rx| match rx.try_recv() {
            Ok(note) => {
                notes.push(note);
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => false,
        });
        for note in notes {
            self.error(note);
        }
        if let Some(found) = self.sessions_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.sessions_rx = None;
            if let Some(Dialog::Sessions { native, loading, .. }) = &mut self.dialog {
                *native = found;
                *loading = false;
            }
        }
        let mut updates = Vec::new();
        let mut lost = Vec::new();
        for running in &self.runs {
            loop {
                match running.rx.try_recv() {
                    Ok(update) => updates.push((running.room_id.clone(), update)),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        lost.push(running.room_id.clone());
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        for (room_id, update) in updates {
            match update {
                Event::Preview { agent, label, text } => {
                    if let Some(running) = self.run_in_mut(&room_id) {
                        running.preview.agent = agent;
                        running.preview.label = label;
                        running.preview.text = text;
                    }
                }
                Event::Work { model, helpers } => {
                    if let Some(running) = self.run_in_mut(&room_id) {
                        running.preview.model = model;
                        running.preview.helpers = helpers;
                    }
                }
                Event::Stored(room) => {
                    if let Some(slot) = self.find_mut(&room.id) {
                        slot.update(*room);
                    }
                    if let Some(running) = self.run_in_mut(&room_id) {
                        running.steps.clear();
                    }
                    self.save();
                }
                Event::Step(step) => {
                    if let Some(running) = self.run_in_mut(&room_id) {
                        running.steps.push(step);
                    }
                }
                Event::Ask(ask) => {
                    if let Some(running) = self.run_in_mut(&room_id) {
                        running.picks.clear();
                        running.ask = Some(ask);
                    }
                }
                Event::Limits(info) => {
                    ocm::usage::claude_event(
                        &mut self.state.claude_limits,
                        &info,
                        chrono::Utc::now().timestamp(),
                    );
                }
                Event::Done(room) => {
                    let id = room.id.clone();
                    if let Some(slot) = self.find_mut(&room.id) {
                        slot.update(*room);
                        slot.unread = true;
                    }
                    self.refresh_usage();
                    self.keep_notes(&id);
                    self.link_claude_app(&id);
                    self.runs.retain(|running| running.room_id != room_id);
                    self.suggestions = Default::default();
                    self.save();
                }
            }
        }
        for room_id in lost {
            let Some(index) = self.runs.iter().position(|running| running.room_id == room_id) else {
                continue;
            };
            let running = self.runs.remove(index);
            if let Some(room) = self.find_mut(&running.room_id) {
                room.finish(running.id, "failed");
                room.messages
                    .push(Message::new("system", tr("작업 실행이 중단되었습니다.", "The work was interrupted.")));
            }
            self.save();
        }
    }
    fn poll_bridge(&mut self) {
        if self.last_bridge.elapsed() < Duration::from_millis(330) {
            return;
        }
        self.last_bridge = Instant::now();
        let Ok(entries) = fs::read_dir(self.location.inbox()) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let Ok(request) = store::read_json::<BridgeRequest>(&path) else {
                continue;
            };
            if !store::is_id(&request.id)
                || path
                    .file_stem()
                    .is_none_or(|stem| stem != request.id.as_str())
            {
                continue;
            }
            let id = request.id.clone();
            let room = request.room_id.clone();
            if self.busy(&room) {
                // 이 방이 일을 마치면 다시 읽는다.
                continue;
            }
            let processed = self.find(&room).is_some_and(|room| {
                room.completed_runs.iter().any(|run| run.id == id)
                    || room.run.as_ref().is_some_and(|run| run.id == id)
            });
            if !processed {
                if let Err(error) = self.send(request, Some(Vec::new())) {
                    let _ = store::write_json(
                        &self.location.inbox().join(format!("{id}.error")),
                        &error.to_string(),
                    );
                }
            }
            let _ = fs::remove_file(&path);
            break;
        }
    }

    fn sidebar(&mut self, ctx: &Context, p: Palette, width: f32) {
        let frame = Frame::new()
            .fill(p.rail)
            .inner_margin(Margin::symmetric(12, 12));
        egui::SidePanel::left("navigation")
            .exact_width(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(frame)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if nav_item(ui, p, workspace::Icon::Session, tr("세션 열기", "Open session"))
                    .on_hover_text(tr("기존 Claude 세션 열기", "Open an existing Claude session"))
                    .clicked()
                {
                    self.open_sessions(false);
                }
                self.shortcut_buttons(ui, p);
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(tr("프로젝트", "Projects")).size(12.0).color(p.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if workspace::icon_button(
                            ui,
                            p,
                            workspace::Icon::Plus,
                            tr("프로젝트 폴더 추가", "Add a project folder"),
                            [28.0, 28.0],
                            false,
                        )
                        .clicked()
                        {
                            self.add_project();
                        }
                    });
                });
                ui.add_space(4.0);
                egui::TopBottomPanel::bottom("sidebar-footer")
                    .exact_height(hud::HEIGHT + 60.0 + self.update_rows() as f32 * 34.0)
                    .show_separator_line(false)
                    .frame(Frame::NONE)
                    .show_inside(ui, |ui| {
                        ui.add_space(8.0);
                        self.update_list(ui, p);
                        ui.allocate_ui(egui::vec2(ui.available_width(), hud::HEIGHT), |ui| {
                            self.usage_hud(ui, p);
                        });
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let trash = self
                                .state
                                .rooms
                                .iter()
                                .filter(|room| room.deleted_at.is_some())
                                .count();
                            let label = if trash == 0 {
                                tr("휴지통", "Trash").into()
                            } else {
                                trf!("휴지통 · {trash}개", "Trash · {trash}")
                            };
                            if ui
                                .add_sized(
                                    [ui.available_width() - 40.0, 36.0],
                                    Button::new(
                                        RichText::new(tr("새 채팅방", "New chat")).family(bold()).color(p.action_ink),
                                    )
                                    .fill(p.action)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(10.0),
                                )
                                .clicked()
                            {
                                self.room_form(false);
                            }
                            if workspace::icon_button(
                                ui,
                                p,
                                workspace::Icon::Trash,
                                &label,
                                [36.0, 36.0],
                                false,
                            )
                            .clicked()
                            {
                                self.dialog = Some(Dialog::Trash);
                            }
                        });
                    });
                let mut action = None;
                ScrollArea::vertical()
                    .id_salt("room-list")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for group in navigation::tree(&self.state) {
                            self.project_tree(ui, p, &group, &mut action);
                        }
                    });
                if let Some(action) = action {
                    self.apply_sidebar(action);
                }
            });
    }

    fn shortcut_buttons(&mut self, ui: &mut Ui, p: Palette) {
        let dot = nav_item(ui, p, workspace::Icon::Open, tr("DOT 대화", "DOT chat"))
            .on_hover_text(tr("내 DOT을 ChatGPT에서 엽니다", "Open your DOT in ChatGPT"));
        let space = nav_item(ui, p, workspace::Icon::Open, tr("스페이스", "Spaces"))
            .on_hover_text(tr("ChatGPT 스페이스를 엽니다", "Open ChatGPT Spaces"));
        for (response, address) in [
            (&dot, self.state.shortcuts.dot()),
            (&space, self.state.shortcuts.space()),
        ] {
            if response.clicked() {
                if let Err(error) = open_native(address) {
                    self.message = Some((error.to_string(), true));
                }
            }
            response.context_menu(|ui| {
                if ui.button(tr("바로가기 설정", "Shortcut settings")).clicked() {
                    self.dialog = Some(Dialog::Shortcuts {
                        dot: self.state.shortcuts.dot.clone().unwrap_or_default(),
                        space: self.state.shortcuts.space.clone().unwrap_or_default(),
                    });
                    ui.close();
                }
            });
        }
    }

    fn project_tree(
        &self,
        ui: &mut Ui,
        p: Palette,
        group: &ProjectTree<'_>,
        action: &mut Option<SidebarAction>,
    ) {
        let project = &group.project;
        let closed = self.state.collapsed_projects.contains(&project.key);
        ui.add_space(5.0);
        let row = navigation_row(
            ui,
            p,
            &project.key,
            &project.title,
            0,
            NavMark::Folder(!closed),
            false,
        );
        if row.clicked() {
            *action = Some(SidebarAction::ToggleProject(project.key.clone()));
        }
        if let Some(cwd) = &project.cwd {
            let cwd_text = cwd.display().to_string();
            row.clone().on_hover_text(trf!(
                "{}\n{cwd_text}\n우클릭해 프로젝트 관리", "{}\n{cwd_text}\nRight-click to manage the project",
                project.title
            ));
            row.context_menu(|ui| self.project_menu(ui, p, group, action));
        }
        if closed {
            return;
        }
        let mut hidden_below = None;
        for session in &group.sessions {
            if hidden_below.is_some_and(|depth| session.depth > depth) {
                continue;
            }
            hidden_below = None;
            let room = session.room;
            let folded = self.state.collapsed_forks.contains(&room.id);
            let selected = self.state.selected_room.as_ref() == Some(&room.id);
            let mark = if session.has_forks {
                NavMark::ForkParent(!folded)
            } else if room.forked_from.is_some() {
                NavMark::Fork
            } else {
                NavMark::Chat
            };
            let status = self.status(room);
            let row = navigation_row(ui, p, &room.id, &room.title, session.depth + 1, mark, selected);
            if status != chat::Status::Idle && ui.is_rect_visible(row.rect) {
                let center = egui::pos2(row.rect.right() - 13.0, row.rect.center().y);
                ui.painter().circle_filled(center, 8.0, status.color().gamma_multiply(0.18));
                ui.painter().circle_filled(center, 4.0, status.color());
            }
            if row.clicked() {
                let caret = row
                    .interact_pointer_pos()
                    .is_some_and(|point| point.x < row.rect.min.x + 24.0);
                *action = Some(if session.has_forks && caret {
                    SidebarAction::ToggleForks(room.id.clone())
                } else {
                    SidebarAction::Select(room.id.clone())
                });
            }
            let mut help = trf!(
                "{}\n{}\n우클릭해 채팅방 관리", "{}\n{}\nRight-click to manage the chat",
                room.title,
                room.cwd.display()
            );
            if session.has_forks {
                help.push_str(tr("\n왼쪽 화살표로 포크 접기·펼치기", "\nUse the left arrow to fold or unfold forks"));
            }
            if status != chat::Status::Idle {
                help = format!("{} · {help}", status.label());
            }
            row.clone().on_hover_text(help);
            row.context_menu(|ui| self.session_menu(ui, p, room, action));
            if session.has_forks && folded {
                hidden_below = Some(session.depth);
            }
        }
    }

    fn session_menu(
        &self,
        ui: &mut Ui,
        p: Palette,
        room: &Room,
        action: &mut Option<SidebarAction>,
    ) {
        let idle = !self.busy(&room.id);
        for (label, event) in [
            (tr("포크", "Fork"), SidebarAction::Fork(room.id.clone())),
            (tr("이름 변경", "Rename"), SidebarAction::Rename(room.id.clone())),
            (
                tr("프로젝트 · 참여자 설정", "Project and participants"),
                SidebarAction::Settings(room.id.clone()),
            ),
        ] {
            if ui.add_enabled(idle, Button::new(label)).clicked() {
                *action = Some(event);
                ui.close();
            }
        }
        ui.separator();
        if ui
            .add_enabled(
                idle,
                Button::new(RichText::new(tr("채팅방 제거", "Remove chat")).color(p.error)),
            )
            .clicked()
        {
            *action = Some(SidebarAction::Remove(room.id.clone()));
            ui.close();
        }
    }

    fn project_menu(
        &self,
        ui: &mut Ui,
        p: Palette,
        group: &ProjectTree<'_>,
        action: &mut Option<SidebarAction>,
    ) {
        let project = &group.project;
        let Some(cwd) = &project.cwd else { return };
        if ui.button(tr("이 프로젝트에서 새 채팅방", "New chat in this project")).clicked() {
            *action = Some(SidebarAction::NewRoom(cwd.clone()));
            ui.close();
        }
        for (label, fork) in [(tr("채팅방 포크", "Fork a chat"), true), (tr("채팅방 이름 변경", "Rename a chat"), false)] {
            ui.add_enabled_ui(!group.sessions.is_empty(), |ui| {
                ui.menu_button(label, |ui| {
                    ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for session in &group.sessions {
                            let room = session.room;
                            ui.push_id(&room.id, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_space(session.depth.min(5) as f32 * 10.0);
                                    if ui
                                        .add_enabled(
                                            !self.busy(&room.id),
                                            Button::new(shorten(&room.title, 46)),
                                        )
                                        .on_hover_text(room.cwd.display().to_string())
                                        .clicked()
                                    {
                                        *action = Some(if fork {
                                            SidebarAction::Fork(room.id.clone())
                                        } else {
                                            SidebarAction::Rename(room.id.clone())
                                        });
                                        ui.close();
                                    }
                                });
                            });
                        }
                    });
                });
            });
        }
        ui.separator();
        if ui.button(tr("프로젝트 이름 변경", "Rename project")).clicked() {
            *action = Some(SidebarAction::RenameProject(project.clone()));
            ui.close();
        }
        if ui.button(tr("폴더 열기", "Open folder")).clicked() {
            *action = Some(SidebarAction::OpenFolder(cwd.clone()));
            ui.close();
        }
        let idle = group
            .sessions
            .iter()
            .all(|session| !self.busy(&session.room.id));
        if ui
            .add_enabled(
                idle,
                Button::new(RichText::new(tr("프로젝트 제거", "Remove project")).color(p.error)),
            )
            .clicked()
        {
            *action = Some(SidebarAction::RemoveProject(project.clone()));
            ui.close();
        }
    }

    fn apply_sidebar(&mut self, action: SidebarAction) {
        self.message = None;
        match action {
            SidebarAction::Select(id) => self.select(id),
            SidebarAction::Fork(id) => {
                if let Err(error) = self.fork(&id) {
                    self.error(error);
                }
            }
            SidebarAction::Rename(id) => self.rename_dialog(&id),
            SidebarAction::Settings(id) => self.room_form_at(Some(&id), None),
            SidebarAction::Remove(id) => self.dialog = Some(Dialog::Delete(id, false)),
            SidebarAction::ToggleProject(key) => {
                if !self.state.collapsed_projects.remove(&key) {
                    self.state.collapsed_projects.insert(key);
                }
                self.save();
            }
            SidebarAction::ToggleForks(id) => {
                if !self.state.collapsed_forks.remove(&id) {
                    self.state.collapsed_forks.insert(id);
                }
                self.save();
            }
            SidebarAction::NewRoom(cwd) => self.room_form_at(None, Some(cwd)),
            SidebarAction::RenameProject(project) => {
                self.dialog = Some(Dialog::RenameProject {
                    title: project.title.clone(),
                    project,
                })
            }
            SidebarAction::RemoveProject(project) => {
                self.dialog = Some(Dialog::RemoveProject(project))
            }
            SidebarAction::OpenFolder(cwd) => {
                if let Err(error) = open_native(cwd) {
                    self.error(error);
                }
            }
        }
    }

    fn inspector_body(&mut self, ui: &mut Ui, room: &Room, p: Palette) {
                ScrollArea::vertical()
                    .id_salt("room-details")
                    .show(ui, |ui| {
                        ui.add_space(10.0);
                        ui.label(RichText::new(tr("참여자", "Participants")).family(bold()));
                        ui.add_space(8.0);
                        self.actor_summary(ui, p, tr("나", "You"), tr("작업 요청", "Requester"), tr("참여 중", "Active"), "user");
                        for agent in &self.agents {
                            if room.mode == "demo"
                                && !["claude", "codex"].contains(&agent.id.as_str())
                            {
                                continue;
                            }
                            let status = if room.mode == "demo" {
                                tr("데모", "Demo")
                            } else if agent.id == "claude" && self.auth == "login" {
                                tr("로그인 필요", "Sign-in needed")
                            } else if agent.executable.is_some() {
                                tr("CLI 연결", "CLI connected")
                            } else {
                                tr("연결 필요", "Setup needed")
                            };
                            self.actor_summary(
                                ui,
                                p,
                                agents::agent_display(room, agent),
                                &agent.role,
                                status,
                                &agent.id,
                            );
                        }
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(10.0);
                        let requests: Vec<_> = room
                            .messages
                            .iter()
                            .filter(|message| message.kind.as_deref() == Some("request"))
                            .collect();
                        ui.label(
                            RichText::new(trf!("작업 위임 · {}건", "Delegated tasks · {}", requests.len())).family(bold()),
                        );
                        ui.add_space(5.0);
                        if requests.is_empty() {
                            ui.label(
                                RichText::new(tr("위임된 작업이 없습니다.", "No delegated tasks yet."))
                                    .small()
                                    .color(p.muted),
                            );
                        }
                        for request in requests.into_iter().rev() {
                            let reply = room.messages.iter().find(|message| {
                                message.handoff == request.handoff
                                    && ["result", "failure"]
                                        .contains(&message.kind.as_deref().unwrap_or_default())
                            });
                            let status = match reply.and_then(|reply| reply.kind.as_deref()) {
                                Some("result") => tr("완료", "Done"),
                                Some("failure") => tr("실패", "Failed"),
                                _ if self.busy(&room.id) => tr("진행 중", "Running"),
                                _ => tr("중단됨", "Interrupted"),
                            };
                            ui.label(agent_route(
                                p,
                                room,
                                &request.from,
                                request.to.as_deref().unwrap_or("codex"),
                                "",
                                &format!("  ·  {status}"),
                                p.muted,
                            ));
                            if ui.link(shorten(&request.text, 86)).clicked() {
                                self.jump = Some(request.id.clone());
                            }
                            ui.add_space(8.0);
                        }
                        if !room.files.is_empty() {
                            ui.add_space(8.0);
                            ui.separator();
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(trf!("채팅 파일 · {}개", "Chat files · {}", room.files.len()))
                                    .family(bold()),
                            );
                            for file in &room.files {
                                if ui.link(&file.name).clicked() {
                                    match file.open_path() {
                                        Ok(path) => self.open_preview(ui.ctx(), &path),
                                        Err(error) => self.error(error),
                                    }
                                }
                            }
                        }
                    });
    }

    fn show_file(&mut self, file: &Output) {
        if let Err(error) = file.open_path().and_then(|path| media::open_local(&path)) {
            self.error(error);
        }
    }

    fn transcript_view(&mut self, ctx: &Context, room: Option<&Room>, p: Palette) {
        egui::CentralPanel::default().frame(Frame::new().inner_margin(Margin::symmetric(20, 10))).show(ctx, |ui| {
            let Some(room) = room else {
                ui.add_space(105.0);
                ui.label(RichText::new(tr("시작할 채팅방을 선택하세요", "Choose a chat to start")).family(bold()).size(22.0));
                return;
            };
            let mut next_room = None;
            ScrollArea::vertical().id_salt((&room.id, "messages")).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                centered(ui, COLUMN, |ui| {
                    ui.add_space(7.0);
                    if room.messages.is_empty() {
                        ui.add_space(55.0);
                        ui.label(RichText::new(trf!("{}에게 작업을 요청하세요", "Ask {} to do something", room.name(room.recipient()))).size(23.0).family(bold()));
                        ui.add_space(5.0);
                        ui.label(RichText::new(tr("파일이나 이전 대화는 @로, Claude 명령과 스킬은 /로 찾습니다.", "Use @ for files and past chats, / for Claude commands and skills.")).color(p.muted));
                        if self.auth == "login" || self.auth == "missing" {
                            ui.add_space(9.0);
                            if ui.button(if self.auth == "login" { tr("Claude 로그인 안내", "How to sign in to Claude") } else { tr("Claude 연결하기", "Connect Claude") }).clicked() {
                                self.dialog = Some(Dialog::Settings { claude: self.state.commands.get("claude").cloned().unwrap_or_default(),
                                    codex: self.state.commands.get("codex").cloned().unwrap_or_default() });
                            }
                        }
                    }
                    // 긴 세션은 최근 메시지만 그리고, 필요할 때 앞부분을 더 펼친다.
                    if let Some(index) = self.jump.as_ref().and_then(|id| room.messages.iter().position(|message| &message.id == id)) {
                        self.history = self.history.max(room.messages.len() - index + 20);
                    }
                    let hidden = room.messages.len().saturating_sub(self.history);
                    if hidden > 0 {
                        ui.vertical_centered(|ui| {
                            if ui.button(trf!("이전 메시지 {hidden}개 더 보기", "Show {hidden} earlier messages")).clicked() { self.history += PAGE; }
                        });
                        ui.add_space(10.0);
                    }
                    let mut day = String::new();
                    let messages = &room.messages[hidden..];
                    let mut index = 0;
                    while index < messages.len() {
                        let message = &messages[index];
                        let (date, time) = formatted_time(&message.time);
                        if date != day {
                            day.clone_from(&date);
                            ui.add_space(4.0);
                            ui.vertical_centered(|ui| { ui.label(RichText::new(&date).size(11.0).color(p.muted)); });
                            ui.add_space(14.0);
                        }
                        if message.is_tool() {
                            // 이어진 도구 기록은 한 줄로 묶고, 눌러서 펼친다.
                            let end = index + messages[index..].iter().take_while(|item| item.is_tool()).count();
                            let group = &messages[index..end];
                            let steps: Vec<&str> = group.iter().map(|item| item.text.as_str()).collect();
                            let wanted = self.jump.as_ref().is_some_and(|id| group.iter().any(|item| &item.id == id));
                            if wanted {
                                self.expanded_tools.insert(message.id.clone());
                            }
                            let row = self.steps_row(ui, p, &message.id, &steps, &room.cwd);
                            if wanted {
                                row.scroll_to_me(Some(Align::Center));
                                self.jump = None;
                            }
                            ui.add_space(12.0);
                            index = end;
                            continue;
                        }
                        index += 1;
                        let mine = message.from == "user";
                        let system = message.from == "system";
                        let response = ui.scope(|ui| {
                            let content = self.links.entry((message.id.clone(), room.cwd.clone()))
                                .or_insert_with(|| Arc::new(media::content(&room.cwd, &message.text))).clone();
                            let mut text = content.text.clone();
                            for reference in &message.refs {
                                if reference.kind == "session" {
                                    if let Some(token) = &reference.token { text = text.replace(token, &format!("@{}", reference.title)); }
                                }
                            }
                            let handoff = message.kind.as_deref().or(message.work.as_deref().map(|_| "letter"))
                                .filter(|_| message.to.is_some());
                            if mine && handoff.is_none() {
                                // 내 말은 오른쪽 말풍선으로.
                                let source = match message.source.as_deref() {
                                    Some("dot") => tr(" · DOT 경유", " · via DOT"),
                                    Some(_) => tr(" · Codex 앱 경유", " · via Codex app"),
                                    None => "",
                                };
                                chat::bubble(ui, p, &text).on_hover_text(format!("{date} {time}{source}"));
                            } else if system {
                                ui.add(egui::Label::new(RichText::new(text).size(12.5)
                                    .color(if message.kind.as_deref() == Some("failure") { p.error } else { p.muted })).wrap().selectable(true));
                            } else {
                                // AI의 말은 왼쪽에, 이름 한 줄 아래 본문을 그대로 둔다.
                                let agent = p.agent(&message.from);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    let name = room.name(&message.from);
                                    avatar(ui, p, &message.from, name, 20.0);
                                    ui.add(egui::Label::new(RichText::new(name).family(bold()).size(13.0).color(agent.accent))
                                        .truncate()).on_hover_text(name);
                                    ui.label(RichText::new(&time).size(11.0).color(p.muted));
                                    if let Some(source) = &message.source {
                                        ui.label(RichText::new(if source == "dot" { tr("DOT 경유", "via DOT") } else { tr("Codex 앱 경유", "via Codex app") }).size(11.0).color(p.muted));
                                    }
                                });
                                if !message.steps.is_empty() {
                                    self.steps_row(ui, p, &message.id, &message.steps, &room.cwd);
                                } else {
                                    ui.add_space(4.0);
                                }
                                let fill = if handoff.is_some() { agent.panel } else { Color32::TRANSPARENT };
                                Frame::new().fill(fill).corner_radius(12.0)
                                    .inner_margin(if handoff.is_some() { Margin::symmetric(14, 10) } else { Margin::ZERO })
                                    .stroke(if handoff.is_some() { Stroke::new(1.0_f32, agent.border) } else { Stroke::NONE }).show(ui, |ui| {
                                    if let Some(kind) = handoff {
                                        ui.set_width(ui.available_width());
                                        let label = match kind { "request" => tr("작업 요청", "Request"), "failure" => tr("작업 실패", "Failed"), "letter" => tr("편지", "Letter"), _ => tr("결과 전달", "Result") };
                                        let work = message.work.as_deref().map(|work| format!("   {work}")).unwrap_or_default();
                                        ui.label(agent_route(p, room, &message.from, message.to.as_deref().unwrap_or_default(),
                                            &format!("{label}  ·  "), &work, if kind == "failure" { p.error } else { p.muted }));
                                        ui.add_space(4.0);
                                    }
                                    self.rich_text(ui, p, &text, &content.spans);
                                });
                            }
                            // 첨부와 결과 파일. 내 말에 딸린 것은 말풍선처럼 오른쪽에 붙인다.
                            let indent = if mine { (ui.available_width() - 420.0).max(0.0) } else { 0.0 };
                            if mine {
                                ui.add_space(6.0);
                            }
                            ui.horizontal_top(|ui| {
                                ui.add_space(indent);
                                ui.vertical(|ui| {
                                    if mine {
                                        ui.set_max_width(420.0);
                                    }
                                    let mut cards: Vec<(Link, Option<Output>)> = Vec::new();
                                    let sessions: Vec<_> = message.refs.iter().filter(|reference| reference.path.is_none()).collect();
                                    if !sessions.is_empty() {
                                        ui.horizontal_wrapped(|ui| {
                                            for reference in sessions {
                                                if ui.small_button(&reference.title).on_hover_text(if reference.kind == "session" { tr("참조 세션", "Referenced session") } else { tr("참조 파일 또는 폴더", "Referenced file or folder") }).clicked() {
                                                    if let Some(id) = &reference.room_id { next_room = Some(id.clone()); }
                                                }
                                            }
                                        });
                                    }
                                    for reference in &message.refs {
                                        if let Some(path) = &reference.path {
                                            cards.push((Link {
                                                caption: reference.title.clone(),
                                                target: Target::Local(path.clone()),
                                                kind: media::kind(path),
                                            }, None));
                                        }
                                    }
                                    for link in content.links.iter().filter(|link| {
                                        !matches!(&link.target, Target::Local(path) if message.refs.iter().any(|item| item.path.as_ref() == Some(path))
                                            || room.files.iter().any(|file| file.message_id == message.id && file.path == *path))
                                    }) {
                                        cards.push((Link { caption: link.caption.clone(), target: link.target.clone(), kind: link.kind }, None));
                                    }
                                    for file in room.files.iter().filter(|file| file.message_id == message.id) {
                                        cards.push((Link {
                                            caption: file.name.clone(),
                                            target: Target::Local(file.path.clone()),
                                            kind: if file.image { Kind::Image } else { media::kind(&file.path) },
                                        }, Some(file.clone())));
                                    }
                                    self.link_cards(ui, p, cards);
                                });
                            });
                        });
                        if self.jump.as_deref() == Some(&message.id) {
                            response.response.scroll_to_me(Some(Align::Center));
                            self.jump = None;
                        }
                        ui.add_space(if system { 10.0 } else { 20.0 });
                    }
                    if let Some(running) = self.run_in(&room.id) {
                        let agent = if running.preview.agent.is_empty() { "claude".to_owned() } else { running.preview.agent.clone() };
                        let label = if running.preview.label.is_empty() { tr("작업 중", "Working").to_owned() } else { running.preview.label.clone() };
                        let text = running.preview.text.clone();
                        let steps = running.steps.clone();
                        let model = composer::work_label(&running.preview.model);
                        let helpers = running.preview.helpers.clone();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            avatar(ui, p, &agent, room.name(&agent), 20.0);
                            ui.label(RichText::new(room.name(&agent)).family(bold()).size(13.0).color(p.agent(&agent).accent));
                            ui.add(egui::Spinner::new().size(12.0).color(self.status(room).color()));
                            ui.label(RichText::new(label).size(12.0).color(p.muted));
                            if !model.is_empty() {
                                ui.label(RichText::new(format!("· {model}")).size(12.0).color(p.muted));
                            }
                        });
                        if !helpers.is_empty() {
                            let list = helpers.iter().filter(|item| !item.is_empty()).cloned().collect::<Vec<_>>().join(", ");
                            let head = trf!("하위 에이전트 {}개 실행 중", "{} sub-agents running", helpers.len());
                            let line = if list.is_empty() { head } else { format!("{head} · {list}") };
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(27.0);
                                ui.label(RichText::new(line).size(12.0).color(p.agent(&agent).accent));
                            });
                        }
                        if !steps.is_empty() {
                            // 여러 방이 동시에 일하므로 방마다 따로 기억한다.
                            self.steps_row(ui, p, &format!("live-{}", room.id), &steps, &room.cwd);
                        } else {
                            ui.add_space(4.0);
                        }
                        if !text.is_empty() {
                            let job = chat::markdown(&text, p, 14.5, ui.available_width());
                            ui.add(egui::Label::new(job).selectable(true));
                        }
                        self.ask_card(ui, room, p);
                    }
                    let cut = self.run_in(&room.id).and_then(|running| running.cut.clone());
                    for (index, note) in self.waiting_notes(&room.id).into_iter().enumerate() {
                        ui.add_space(8.0);
                        Frame::new().fill(p.user).corner_radius(12.0).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let cutting = cut.as_ref().is_some_and(|cut| cut.load(Ordering::Acquire));
                                ui.label(RichText::new(if cutting {
                                    tr("지금 차례를 끊고 바로 전달하는 중", "Cutting the current turn to deliver this now")
                                } else {
                                    tr("다음 차례에 전달합니다", "Delivered on the next turn")
                                }).size(11.5).color(p.muted));
                                // 첫 말에만 단추를 단다. 끊으면 기다리던 말이 모두 함께 간다.
                                if let (0, Some(cut), false) = (index, &cut, cutting) {
                                    if ui.small_button(tr("지금 보내기", "Send now"))
                                        .on_hover_text(tr("지금 일하는 AI의 차례를 끊고, 같은 AI가 이 말을 바로 받아 하던 일을 이어 갑니다", "Cut the working AI's turn; the same AI gets this note right away and carries on"))
                                        .clicked()
                                    {
                                        cut.store(true, Ordering::Release);
                                    }
                                }
                            });
                            ui.label(note);
                        });
                    }
                    ui.add_space(8.0);
                });
            });
            if let Some(selected) = next_room {
                if self.find(&selected).is_some_and(|room| room.deleted_at.is_none()) { self.select(selected); }
                else { self.notice(tr("참조한 채팅방을 현재 열 수 없습니다.", "The referenced chat cannot be opened right now.")); }
            }
        });
    }

    fn suggestions(&mut self, room: &Room) -> Vec<(String, String, String)> {
        let input = self.draft.trim_end_matches('\r');
        let command = input.starts_with('/') && !input[1..].contains(char::is_whitespace);
        let token = input.split_whitespace().next_back().unwrap_or_default();
        let file = token
            .strip_prefix(".@파일")
            .or_else(|| token.strip_prefix(".@file"))
            .or_else(|| token.strip_prefix('@'));
        let session = token
            .strip_prefix(".@세션")
            .or_else(|| token.strip_prefix(".@session"));
        let key = if command || file.is_some() || session.is_some() {
            format!("{}:{input}", room.id)
        } else {
            String::new()
        };
        if self.suggestions.0 == key {
            return self.suggestions.1.clone();
        }
        let mut results = Vec::new();
        if command {
            let query = input[1..].to_lowercase();
            let mut options = context::commands(room);
            for (name, detail) in [
                ("help", tr("명령과 참조 사용법", "Commands and references")),
                ("new", tr("새 채팅방", "New chat")),
                ("resume", tr("기존 세션 열기", "Open an existing session")),
                ("rename", tr("채팅방 이름 변경", "Rename chat")),
                ("fork", tr("채팅방 포크", "Fork chat")),
                ("cd", tr("프로젝트 폴더 지정", "Set the project folder")),
                ("clear", tr("Claude 문맥 초기화", "Clear the Claude context")),
                ("theme", tr("화이트·다크 전환", "Switch light or dark theme")),
                ("browse", tr("기본 브라우저에서 주소 열기", "Open an address in the default browser")),
                ("context", tr("Claude 문맥 사용량", "Claude context usage")),
                ("compact", tr("Claude 문맥 요약", "Summarize the Claude context")),
                ("usage", tr("Claude 사용량", "Claude usage")),
            ] {
                options.entry(name.into()).or_insert(detail.into());
            }
            results = options
                .into_iter()
                .filter(|(name, _)| name.to_lowercase().contains(&query))
                .map(|(name, detail)| (format!("/{name}"), detail, format!("/{name} ")))
                .collect();
        } else if let Some(query) = session.or(file) {
            let query = query.trim_matches(['(', ':', '"']).to_lowercase();
            let prefix: String = input
                .chars()
                .take(input.chars().count() - token.chars().count())
                .collect();
            for other in self
                .state
                .rooms
                .iter()
                .filter(|candidate| candidate.id != room.id && candidate.deleted_at.is_none())
            {
                if other.title.to_lowercase().contains(&query) {
                    results.push((
                        other.title.clone(),
                        tr("채팅방 참조", "Chat reference").into(),
                        trf!("{prefix}.@세션(\"{}\") ", "{prefix}.@session(\"{}\")", other.id),
                    ));
                }
                if results.len() >= 4 {
                    break;
                }
            }
            if file.is_some() {
                for path in context::files(&room.cwd, &query) {
                    results.push((
                        path.clone(),
                        tr("프로젝트 경로", "Project path").into(),
                        format!("{prefix}@\"{path}\" "),
                    ));
                }
            }
        }
        results.truncate(18);
        self.suggestions = (key, results.clone());
        results
    }
}

#[derive(Clone, Copy)]
enum NavMark {
    Folder(bool),
    ForkParent(bool),
    Fork,
    Chat,
}

/// 사이드바 위쪽의 한 줄짜리 항목. 아이콘과 글자가 한 줄에 맞춰진다.
fn nav_item(ui: &mut Ui, p: Palette, icon: workspace::Icon, label: &str) -> egui::Response {
    let (rect, row) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
    row.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if row.hovered() || row.has_focus() {
        ui.painter().rect_filled(rect, 8.0, p.selection);
    }
    workspace::draw_icon(
        ui.painter(),
        egui::pos2(rect.left() + 16.0, rect.center().y),
        icon,
        p.muted,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 34.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.5),
        p.ink,
    );
    row
}

fn navigation_row(
    ui: &mut Ui,
    p: Palette,
    key: &str,
    title: &str,
    depth: usize,
    mark: NavMark,
    selected: bool,
) -> egui::Response {
    let project = matches!(mark, NavMark::Folder(_));
    let (slot, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 32.0),
        egui::Sense::hover(),
    );
    let rect = egui::Rect::from_min_max(
        slot.min + egui::vec2(depth.min(7) as f32 * 11.0, 0.0),
        slot.max,
    );
    let row = ui.interact(
        rect,
        ui.id().with(("project-tree", key)),
        egui::Sense::click(),
    );
    row.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    if !ui.is_rect_visible(rect) {
        return row;
    }
    let painter = ui.painter();
    if selected || row.hovered() {
        painter.rect_filled(rect, 8.0, p.selection);
    }
    if row.has_focus() {
        painter.rect_stroke(
            rect.shrink(0.5),
            8.0,
            Stroke::new(1.0_f32, p.muted),
            egui::StrokeKind::Inside,
        );
    }
    let point = |x: f32, y: f32| egui::pos2(rect.left() + x, rect.center().y + y);
    let stroke = Stroke::new(1.2_f32, if selected { p.ink } else { p.muted });
    let chevron = |open| {
        let points = if open {
            vec![point(6.0, -2.0), point(9.0, 1.0), point(12.0, -2.0)]
        } else {
            vec![point(8.0, -3.0), point(11.0, 0.0), point(8.0, 3.0)]
        };
        painter.add(egui::Shape::line(points, stroke));
    };
    match mark {
        NavMark::Folder(open) => {
            chevron(open);
            painter.add(egui::Shape::line(
                vec![
                    point(18.0, 5.0),
                    point(18.0, -5.0),
                    point(23.0, -5.0),
                    point(25.0, -3.0),
                    point(31.0, -3.0),
                    point(31.0, 5.0),
                    point(18.0, 5.0),
                ],
                stroke,
            ));
        }
        NavMark::ForkParent(open) => chevron(open),
        NavMark::Fork => {
            painter.add(egui::Shape::line(
                vec![point(6.0, -5.0), point(6.0, 1.0), point(13.0, 1.0)],
                stroke,
            ));
            painter.circle_filled(point(13.0, 1.0), 1.4, stroke.color);
        }
        NavMark::Chat => {
            painter.rect_stroke(
                egui::Rect::from_min_max(point(5.0, -4.0), point(15.0, 3.0)),
                2.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([point(8.0, 2.0), point(7.0, 5.0)], stroke);
        }
    }
    let x = if project { 38.0 } else { 23.0 };
    // 오른쪽 끝은 상태 점이 놓이는 자리다.
    let width = (rect.width() - x - if project { 6.0 } else { 26.0 }).max(1.0);
    let mut layout = egui::text::LayoutJob::simple(
        title.to_owned(),
        egui::FontId::proportional(13.5),
        p.ink,
        width,
    );
    layout.wrap.max_rows = 1;
    layout.wrap.break_anywhere = true;
    let text = painter.layout_job(layout);
    painter
        .with_clip_rect(rect)
        .galley(point(x, -text.size().y / 2.0), text, p.ink);
    row
}

fn required_title<'a>(value: &'a str, kind: &str) -> Result<&'a str> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > 80
        || value.contains(|character: char| character.is_control())
    {
        return Err(trf!("{kind} 이름을 한 줄, 1~80자로 입력해 주세요.", "Enter a {kind} name: one line, 1 to 80 characters.").into());
    }
    Ok(value)
}

fn centered(ui: &mut Ui, width: f32, contents: impl FnOnce(&mut Ui)) {
    let width = ui.available_width().min(width).max(1.0);
    let pad = ((ui.available_width() - width) * 0.5).max(0.0);
    ui.horizontal_top(|ui| {
        let spacing = ui.spacing().item_spacing.x;
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            ui.set_width(width);
            ui.set_max_width(width);
            contents(ui);
        });
    });
}

fn formatted_time(timestamp: &str) -> (String, String) {
    if let Ok(time) = chrono::DateTime::parse_from_rfc3339(timestamp) {
        let local = time.with_timezone(&chrono::Local);
        (
            local.format(tr("%m월 %d일", "%b %-d")).to_string(),
            local.format("%H:%M").to_string(),
        )
    } else {
        (String::new(), String::new())
    }
}

fn avatar(ui: &mut Ui, p: Palette, author: &str, name: &str, tile: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(tile), egui::Sense::hover());
    paint_avatar(ui, p, author, name, rect);
}

fn paint_avatar(
    ui: &Ui,
    p: Palette,
    author: &str,
    name: &str,
    rect: egui::Rect,
) {
    let colors = p.agent(author);
    let tile = rect.width();
    let painter = ui.painter();
    painter.rect(
        rect,
        (tile / 4.0).round(),
        colors.panel,
        Stroke::new(1.0_f32, colors.border),
        egui::StrokeKind::Inside,
    );
    if matches!(author, "claude" | "codex") {
        ocm::brand::agent_mark(painter, rect.center(), tile * 0.25, author == "codex");
    } else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            shorten(name, 1),
            egui::FontId::proportional(13.0),
            p.ink,
        );
    }
}

fn agent_route(
    p: Palette,
    room: &Room,
    from: &str,
    to: &str,
    prefix: &str,
    suffix: &str,
    label_color: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for (text, color) in [
        (prefix, label_color),
        (room.name(from), p.agent(from).accent),
        ("  →  ", p.muted),
        (room.name(to), p.agent(to).accent),
        (suffix, p.muted),
    ] {
        job.append(
            text,
            0.0,
            egui::TextFormat::simple(egui::FontId::proportional(11.5), color),
        );
    }
    job
}

impl Desktop {
    fn actor_summary(
        &self,
        ui: &mut Ui,
        p: Palette,
        name: &str,
        role: &str,
        status: &str,
        id: &str,
    ) {
        let (row, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::hover());
        response.on_hover_text(format!("{name} · {role} · {status}"));
        let midpoint = row.center().y;
        let icon = egui::Rect::from_center_size(
            egui::pos2(row.left() + 16.0, midpoint),
            Vec2::splat(32.0),
        );
        paint_avatar(ui, p, id, name, icon);
        let status_color = if status.ends_with(tr("필요", "needed")) {
            p.error
        } else {
            p.muted
        };
        let status_text = ui.painter().layout_no_wrap(
            status.to_owned(),
            egui::FontId::proportional(10.5),
            status_color,
        );
        let status_x = row.right() - status_text.size().x;
        let name_x = row.left() + 42.0;
        let name_end = (status_x - 8.0).max(name_x + 1.0);
        let name_line = egui::Rect::from_min_max(
            egui::pos2(name_x, midpoint - 15.0),
            egui::pos2(name_end, midpoint + 1.0),
        );
        let role_line = egui::Rect::from_min_max(
            egui::pos2(name_x, midpoint + 1.0),
            egui::pos2(row.right(), midpoint + 15.0),
        );
        workspace::single_line(ui, name_line, name, 13.0, p.agent(id).accent);
        workspace::single_line(ui, role_line, role, 11.0, p.muted);
        ui.painter().galley(
            egui::pos2(status_x, name_line.center().y - status_text.size().y / 2.0),
            status_text,
            status_color,
        );
    }

    fn launch_cli(&mut self, args: &[&str]) {
        if let Err(error) = self.spawn_cli(args) {
            self.error(error);
        }
    }

    fn spawn_cli(&self, args: &[&str]) -> Result<Child> {
        let mut command = Command::new(ocm::platform::cli(&self.location.root));
        command
            .args(args)
            .current_dir(&self.location.root)
            .env("OCM_ROOT", &self.location.root)
            .env("OCM_DATA_DIR", &self.location.data);
        ocm::platform::terminal(&mut command, &self.location.data.join("terminal"))
            .map_err(|error| trf!("CLI를 열 수 없습니다 · {error}", "Could not open the CLI · {error}").into())
    }

    fn bridge_guide(&self, room: &Room, source: &str) -> String {
        let cli = ocm::platform::cli_call(&self.location.root);
        let qualifier = if source == "dot" {
            tr("이 PC의 연결된 로컬 Codex 작업에서 실행하세요. ", "Run this from the local Codex task connected to this PC.")
        } else {
            ""
        };
        trf!(
            "{qualifier}OCM의 “{}” 방과 협업합니다.\n방 기록 읽기\n{} read {}\n새 작업 전달\n{} send {} --source {} \"작업 내용\"\n사용자가 요청할 때 작업을 전달하고 반환된 결과를 알려 주세요.", "{qualifier}Collaborate with the “{}” chat in OCM.\nRead the chat\n{} read {}\nSend new work\n{} send {} --source {} \"what to do\"\nSend work when the user asks for it, and report the result that comes back.",
            room.title,
            cli,
            room.id,
            cli,
            room.id,
            source
        )
    }

    fn export(&mut self, room: &Room) {
        let name: String = room
            .title
            .chars()
            .map(|character| {
                if "<>:\"/\\|?*".contains(character) {
                    '_'
                } else {
                    character
                }
            })
            .collect();
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr("채팅 기록 내려받기", "Export chat history"))
            .add_filter("Markdown", &["md"])
            .set_file_name(format!("{name}.md"))
            .save_file()
        else {
            return;
        };
        match fs::write(
            path,
            format!("# {}\n\n{}\n", room.title, room.transcript(&room.messages)),
        ) {
            Ok(()) => self.notice(tr("대화 기록을 저장했습니다.", "Chat history saved.")),
            Err(error) => self.error(error),
        }
    }

    fn draw_dialog(&mut self, ctx: &Context, p: Palette) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut close = false;
        let frame = Frame::window(&ctx.style())
            .fill(p.surface)
            .inner_margin(Margin::same(24))
            .corner_radius(16.0);
        let shown = egui::Modal::new(egui::Id::new("ocm-dialog")).frame(frame).show(ctx, |ui| {
            let (least, most): (f32, f32) = match dialog {
                Dialog::Tasks => (650.0, 650.0),
                Dialog::Sessions { .. } => (560.0, 640.0),
                _ => (420.0, 500.0),
            };
            let room = (ctx.screen_rect().width() - 60.0).max(300.0);
            ui.set_min_width(least.min(room));
            ui.set_max_width(most.min(room));
            let title = match &dialog {
                Dialog::Room(form) if form.id.is_none() => tr("새 채팅방", "New chat"),
                Dialog::Room(_) => tr("채팅방 설정", "Chat settings"),
                Dialog::RenameRoom { .. } => tr("채팅방 이름 변경", "Rename chat"),
                Dialog::RenameProject { .. } => tr("프로젝트 이름 변경", "Rename project"),
                Dialog::RemoveProject(_) => tr("프로젝트를 제거할까요?", "Remove this project?"),
                Dialog::Trash => tr("휴지통", "Trash"),
                Dialog::Delete(_, true) => tr("채팅 기록을 영구 삭제할까요?", "Permanently delete this chat history?"),
                Dialog::Delete(_, false) => tr("채팅방을 삭제할까요?", "Delete this chat?"),
                Dialog::Sessions { reference: true, .. } => tr("세션 참조", "Reference a session"),
                Dialog::Sessions { .. } => tr("기존 Claude 세션 열기", "Open an existing Claude session"),
                Dialog::Settings { .. } => tr("CLI 연결 설정", "CLI connection"),
                Dialog::RoomTools(_) => tr("연결 · 내보내기", "Connect and export"),
                Dialog::Tasks => tr("작업 종류별 모델", "Models by task type"),
                Dialog::Shortcuts { .. } => tr("바로가기 설정", "Shortcut settings"),
                Dialog::Help => tr("명령과 참조", "Commands and references"),
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).family(bold()).size(19.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Button::new(tr("닫기", "Close")).min_size(egui::vec2(68.0, 34.0)).corner_radius(10.0)).clicked() { close = true; }
                });
            });
            ui.add_space(8.0);
            ui.add_space(6.0);
            if let Some((message, error)) = &self.message {
                ui.label(RichText::new(message).small().color(if *error { p.error } else { p.success }));
            }
            match &mut dialog {
                Dialog::Room(form) => {
                    field(ui, tr("채팅방 이름", "Chat name"), &mut form.title, tr("새 작업", "New task"));
                    ui.add_space(6.0);
                    ui.label(tr("프로젝트 폴더", "Project folder"));
                    ui.horizontal(|ui| {
                        ui.add(TextEdit::singleline(&mut form.cwd).desired_width(315.0));
                        if ui.button(tr("찾아보기", "Browse")).clicked() {
                            if let Some(path) = rfd::FileDialog::new().set_title(tr("프로젝트 폴더 선택", "Choose the project folder"))
                                .set_directory(&form.cwd).pick_folder() { form.cwd = path.display().to_string(); }
                        }
                    });
                    ui.add_space(6.0);
                    field(ui, tr("Claude 표시 이름", "Display name for Claude"), &mut form.claude, "Claude");
                    ui.add_space(6.0);
                    field(ui, tr("Codex 표시 이름", "Display name for Codex"), &mut form.codex, "Codex");
                    ui.add_space(8.0);
                    ui.checkbox(&mut form.link, tr("Claude·Codex 데스크톱 앱에도 세션 만들기", "Also create sessions in the Claude and Codex desktop apps"));
                    ui.label(RichText::new(tr("방을 만들면 두 AI에 짧은 인사를 한 번씩 보내 세션을 만들고, 이 폴더의 세션으로 각 앱에 보이게 합니다. Claude 앱이 앞으로 나옵니다.", "When the chat is created, each AI gets one short greeting so a session exists, and the sessions appear under this folder in both apps. The Claude app comes to the front.")).small().color(p.muted));
                    ui.add_space(12.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(if form.id.is_some() { tr("저장", "Save") } else { tr("채팅방 만들기", "Create chat") }).clicked() {
                            match self.save_room(form) { Ok(()) => close = true, Err(error) => self.error(error) }
                        }
                    });
                }
                Dialog::RenameRoom { id, title } => {
                    let name = field(ui, tr("채팅방 이름", "Chat name"), title, "");
                    ui.add_space(8.0);
                    if ui.button(tr("이름 저장", "Save name")).clicked() || name.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
                        match self.rename_room(id, title) { Ok(()) => close = true, Err(error) => self.error(error) }
                    }
                }
                Dialog::RenameProject { project, title } => {
                    let name = field(ui, tr("프로젝트 이름", "Project name"), title, "");
                    ui.add_space(8.0);
                    if ui.button(tr("이름 저장", "Save name")).clicked() || name.lost_focus() && ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
                        match self.rename_project(project, title) { Ok(()) => close = true, Err(error) => self.error(error) }
                    }
                }
                Dialog::RemoveProject(project) => {
                    let count = navigation::tree(&self.state).into_iter().find(|group| group.project.key == project.key)
                        .map_or(0, |group| group.sessions.len());
                    ui.label(RichText::new(&project.title).family(bold()));
                    ui.label(trf!("프로젝트를 사이드바에서 제거하고 소속 채팅방 {count}개를 휴지통으로 옮깁니다. 디스크의 폴더와 파일은 보존됩니다.", "Removes the project from the sidebar and moves its chats ({count}) to the trash. Folders and files on disk are kept."));
                    ui.add_space(10.0);
                    if ui.button(RichText::new(tr("프로젝트 제거", "Remove project")).color(p.error)).clicked() {
                        match self.remove_project(project) { Ok(()) => close = true, Err(error) => self.error(error) }
                    }
                }
                Dialog::Trash => {
                    let rooms: Vec<_> = self.state.rooms.iter().filter(|room| room.deleted_at.is_some())
                        .map(|room| (room.id.clone(), room.title.clone())).collect();
                    if rooms.is_empty() { ui.label(RichText::new(tr("삭제한 채팅방이 없습니다.", "No deleted chats.")).color(p.muted)); }
                    ScrollArea::vertical().max_height(345.0).show(ui, |ui| for (id, title) in rooms {
                        ui.horizontal(|ui| {
                            ui.label(shorten(&title, 26)).on_hover_text(title);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(RichText::new(tr("영구 삭제", "Delete permanently")).color(p.error)).clicked() { self.dialog = Some(Dialog::Delete(id.clone(), true)); }
                                if ui.button(tr("복원", "Restore")).clicked() {
                                    self.restore_room(id);
                                    close = true;
                                }
                            });
                        });
                        ui.separator();
                    });
                }
                Dialog::Delete(id, permanent) => {
                    if let Some(room) = self.find(id) {
                        ui.label(format!("“{}”", room.title));
                        ui.label(if *permanent { tr("OCM 대화와 결과 목록을 삭제합니다. Claude의 원본 세션과 프로젝트 결과 파일은 보존됩니다.", "Deletes the OCM conversation and its list of results. The original Claude session and project files are kept.") }
                            else { tr("휴지통에서 이 채팅방을 복원할 수 있습니다.", "You can restore this chat from the trash.") });
                        ui.add_space(10.0);
                        if ui.button(RichText::new(if *permanent { tr("영구 삭제", "Delete permanently") } else { tr("휴지통으로 이동", "Move to trash") }).color(p.error)).clicked() {
                            match self.erase(id, *permanent) { Ok(()) => { close = true; if *permanent { self.dialog = Some(Dialog::Trash); } }, Err(error) => self.error(error) }
                        }
                    } else { close = true; }
                }
                Dialog::Sessions { query, native, reference, loading } => {
                    field(ui, tr("세션 이름, 폴더 또는 ID", "Session name, folder or ID"), query, "");
                    let needle = query.trim().to_lowercase();
                    let linked: Vec<&str> = self.state.rooms.iter().filter_map(|room| room.session_id.as_deref()).collect();
                    let mut options: Vec<(String, String, String)> = self.state.rooms.iter().filter(|room| {
                        room.deleted_at.is_none() && (!*reference || Some(&room.id) != self.state.selected_room.as_ref())
                    }).map(|room| (room.id.clone(), room.title.clone(), "OCM".into())).collect();
                    options.extend(native.iter().filter(|session| !linked.contains(&session.id.as_str()))
                        .map(|session| (session.id.clone(), session.title.clone(), session.label())));
                    options.retain(|(id, title, kind)| title.to_lowercase().contains(&needle) || id.contains(&needle)
                        || kind.to_lowercase().contains(&needle));
                    if *loading {
                        ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new(tr("Claude Code 세션 목록을 읽는 중", "Reading Claude Code sessions")).small().color(p.muted)); });
                    } else {
                        ui.label(RichText::new(trf!("{}개", "{} sessions", options.len())).small().color(p.muted));
                    }
                    ui.add_space(5.0);
                    // 창 높이에 맞춰 목록을 길게 보여 준다.
                    let list_height = (ctx.screen_rect().height() - 230.0).max(220.0);
                    ScrollArea::vertical().max_height(list_height).min_scrolled_height(list_height).auto_shrink([false, false]).show(ui, |ui| {
                        if options.is_empty() && !*loading { ui.label(tr("표시할 세션이 없습니다.", "No sessions to show.")); }
                        for (id, title, kind) in options {
                            if ui.add(Button::new(format!("{}  ·  {kind}", shorten(&title, 60))).frame(false))
                                .on_hover_text(format!("{title}\n{id}")).clicked() {
                                if *reference {
                                    if !self.draft.is_empty() && !self.draft.ends_with(char::is_whitespace) { self.draft.push(' '); }
                                    self.draft.push_str(&trf!(".@세션(\"{id}\") ", ".@session(\"{id}\")"));
                                    self.focus_composer = true;
                                    close = true;
                                } else {
                                    match self.resume(&id) { Ok(()) => close = true, Err(error) => self.error(error) }
                                }
                            }
                        }
                    });
                }
                Dialog::Settings { claude, codex } => {
                    let logging_in = self.login_process.is_some();
                    let claude_status = if logging_in { tr("터미널에서 로그인 진행 중", "Signing in through the terminal") } else { match self.auth {
                        "ready" => tr("로그인 확인됨", "Signed in"), "login" => tr("로그인 필요", "Sign-in needed"), "missing" => tr("실행 파일 연결 필요", "Executable needed"),
                        "checking" => tr("확인 중", "Checking"), _ => tr("상태를 확인할 수 없음", "Status unknown"),
                    }};
                    ui.add_enabled_ui(!logging_in, |ui| {
                        field(ui, &format!("Claude Code CLI · {claude_status}"), claude, tr("자동 검색", "Detect automatically"));
                        ui.add_space(6.0);
                        field(ui, "Codex CLI", codex, tr("자동 검색", "Detect automatically"));
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!logging_in, Button::new(tr("Claude 로그인", "Sign in to Claude"))).clicked()
                            && self.save_cli_settings(claude, codex) {
                            match self.spawn_cli(&["login", "--wait-on-error"]) {
                                Ok(process) => self.login_process = Some(process),
                                Err(error) => self.error(error),
                            }
                        }
                        if ui.add_enabled(!logging_in, Button::new(tr("저장하고 연결 확인", "Save and check connection"))).clicked() {
                            self.save_cli_settings(claude, codex);
                        }
                    });
                    if logging_in || self.auth == "login" {
                        ui.label(RichText::new(tr("브라우저에 인증 코드가 나오면 로그인 터미널에 붙여넣고 Enter를 누르세요. 종료 후 연결 상태를 자동으로 확인합니다.", "If the browser shows a code, paste it into the sign-in terminal and press Enter. The connection is checked automatically when the terminal closes.")).small().color(p.muted));
                    }
                    ui.label(RichText::new(tr("실행 파일 경로를 비우면 설치된 CLI를 자동으로 검색합니다.", "Leave the path empty to find the installed CLI automatically.")).small().color(p.muted));
                    ui.add_space(8.0);
                    ui.separator();
                    self.billing_settings(ui, p);
                }
                Dialog::RoomTools(id) => {
                    let Some(room) = self.find(id).cloned() else { return };
                    ui.label(RichText::new(tr("Codex 데스크톱", "Codex desktop")).family(bold()));
                    if ui.button(tr("Codex에서 열기", "Open in Codex")).clicked() {
                        let target = format!("codex://new?path={}&prompt={}", encode(&room.cwd.display().to_string()), encode(&self.bridge_guide(&room, "codex_app")));
                        if let Err(error) = open_native(target) { self.error(error); }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if let Some(address) = room.space_url.as_deref().and_then(|address| Shortcuts::parse(address).ok().flatten()) {
                            if ui.button(tr("방에 저장된 스페이스 열기", "Open the Space saved in this chat")).clicked() {
                                if let Err(error) = open_native(address) { self.error(error); }
                            }
                        }
                        if ui.button(tr("대화 내려받기", "Export chat")).clicked() { self.export(&room); }
                    });
                    ui.separator();
                    ui.label(RichText::new("DOT").family(bold()));
                    ui.label(RichText::new(tr("이 PC가 연결된 DOT에 안내를 붙여넣어 로컬 작업을 전달합니다.", "Paste these instructions into a DOT connected to this PC to hand over local work.")).small().color(p.muted));
                    if ui.button(tr("DOT용 안내 복사", "Copy instructions for DOT")).clicked() {
                        ctx.copy_text(self.bridge_guide(&room, "dot"));
                        self.notice(tr("DOT에 붙여넣을 안내를 복사했습니다.", "Copied the instructions for DOT."));
                    }
                    ui.separator();
                    if ui.add_enabled(!self.busy(id), Button::new(tr("Claude 터미널 열기", "Open Claude terminal"))).clicked() { self.launch_cli(&["terminal", id]); }
                }
                Dialog::Tasks => self.tasks_dialog(ui, p),
                Dialog::Shortcuts { dot, space } => {
                    field(ui, tr("DOT 대화 링크", "DOT chat link"), dot, "https://chatgpt.com/dots");
                    field(ui, tr("스페이스 링크", "Space link"), space, "https://chatgpt.com/space");
                    ui.label(RichText::new(tr("비워 두면 ChatGPT 기본 주소를 엽니다. 이 설정은 모든 채팅방에 적용됩니다.", "Leave empty to open the default ChatGPT pages. Applies to every chat.")).small().color(p.muted));
                    ui.add_space(8.0);
                    if ui.button(tr("바로가기 저장", "Save shortcuts")).clicked() {
                        match Shortcuts::parse(dot).and_then(|dot| Ok(Shortcuts { dot, space: Shortcuts::parse(space)? })) {
                            Ok(shortcuts) => {
                                self.state.shortcuts = shortcuts;
                                if self.save() { close = true; }
                            }
                            Err(error) => self.error(error),
                        }
                    }
                }
                Dialog::Help => {
                    for (name, detail) in [
                        ("/", tr("설치된 Claude 명령과 스킬을 찾습니다.", "Find installed Claude commands and skills.")),
                        ("/new · /rename · /fork", tr("채팅방을 만들고 이름을 바꾸거나 포크합니다.", "Create, rename or fork a chat.")),
                        ("/resume · /cd · /clear", tr("기존 세션을 열고 폴더 또는 문맥을 설정합니다.", "Open a session, set the folder or clear the context.")),
                        (tr("@\"프로젝트/파일 이름.md\"", "@\"project/file name.md\""), tr("파일이나 폴더 경로를 참조합니다.", "Reference a file or folder path.")),
                        (tr(".@세션(\"이름 또는 ID\")", ".@session(\"name or ID\")"), tr("다른 방이나 로컬 Claude 세션을 참조합니다.", "Reference another chat or a local Claude session.")),
                        ("/theme light · /theme dark", tr("화이트와 다크 테마를 바꿉니다.", "Switch between light and dark themes.")),
                        ("/browse https://example.com", tr("기본 브라우저에서 주소를 엽니다.", "Open an address in the default browser.")),
                    ] {
                        ui.label(RichText::new(name).family(bold()));
                        ui.label(RichText::new(detail).small().color(p.muted));
                        ui.add_space(5.0);
                    }
                }
            }
        });
        if !close && !shown.should_close() && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }
}

fn field(ui: &mut Ui, label: &str, text: &mut String, hint: &str) -> egui::Response {
    let caption = ui.label(label);
    ui.add(
        TextEdit::singleline(text)
            .desired_width(420.0)
            .hint_text(hint),
    )
    .labelled_by(caption.id)
}

fn encode(text: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

impl eframe::App for Desktop {
    /// 메뉴의 종료(Cmd+Q)처럼 창 닫기를 거치지 않고 꺼질 때도 하던 작업을 멈추고 기록한다.
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.closing = true;
        let until = Instant::now() + Duration::from_secs(5);
        while !self.runs.is_empty() && Instant::now() < until {
            for running in &self.runs {
                running.stop.store(true, Ordering::Release);
            }
            thread::sleep(Duration::from_millis(50));
            self.poll();
        }
    }
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.poll_previews(ctx);
        self.poll_updates(ctx);
        if ctx.input(|input| input.viewport().close_requested()) {
            if !self.runs.is_empty() {
                for running in &self.runs {
                    running.stop.store(true, Ordering::Release);
                }
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        if self.closing && self.runs.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if !self.closing {
            self.poll_bridge();
            self.dispatch_queue(ctx);
        }
        if !ocm::platform::NATIVE_TITLE {
            workspace::resize_edges(ctx);
        }
        self.draw_workspace(ctx);
        self.draw_splash(ctx);
        let line = if self.state.dark || self.splash.is_some() {
            ocm::brand::glass(0x1c)
        } else {
            Palette::get(false).line
        };
        if !ocm::platform::NATIVE_TITLE {
            ocm::brand::round_window(ctx, line);
        }
        ctx.request_repaint_after(Duration::from_millis(if !self.runs.is_empty() {
            65
        } else {
            360
        }));
    }
}

/// 로딩 화면이 온전히 보이는 시간과 걷히는 시간(초).
const SPLASH_HOLD: f32 = 1.2;
const SPLASH_FADE: f32 = 0.32;

impl Desktop {
    /// 켤 때 잠깐 보이는 화면. MUE:DESK처럼 유리 카드 하나에 이름, 버전, 지나가는 빛 줄, 스튜디오 서명을 담는다.
    fn draw_splash(&mut self, ctx: &Context) {
        use ocm::{brand, theme};
        let Some((started, sky)) = &self.splash else {
            return;
        };
        let age = started.elapsed().as_secs_f32();
        // 화면을 찍어 확인할 때만 쓰는 값: 로딩 화면을 이 시간(초)만큼 붙잡아 둔다.
        let hold = std::env::var("OCM_SPLASH_SECONDS")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(SPLASH_HOLD);
        if age >= hold + SPLASH_FADE {
            self.splash = None;
            return;
        }
        let alpha = 1.0 - ((age - hold) / SPLASH_FADE).clamp(0.0, 1.0);
        let shown = alpha * (age / 0.32).clamp(0.0, 1.0);
        let scale = 0.86 + 0.14 * brand::pop(age / 0.52);
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("splash"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                // 걷히는 동안 아래 화면이 눌리지 않게 입력을 받아 둔다.
                ui.allocate_rect(screen, egui::Sense::click_and_drag());
                ui.painter()
                    .rect_filled(screen, 0.0, brand::hex(theme::BG).gamma_multiply(alpha));
                brand::paint_sky(ui, sky, screen, 0.0, alpha);
                let painter = ui.painter();
                brand::starlight(painter, screen, Color32::WHITE, alpha);
                let card = egui::Rect::from_center_size(screen.center(), egui::vec2(288.0, 236.0) * scale);
                painter.rect_filled(card, 34.0 * scale, brand::glass((20.0 * shown) as u8));
                painter.rect_stroke(
                    card,
                    34.0 * scale,
                    Stroke::new(1.0_f32, brand::glass((28.0 * shown) as u8)),
                    egui::StrokeKind::Inside,
                );
                let at = |y: f32| egui::pos2(card.center().x, card.top() + y * scale);
                brand::mark(painter, at(57.0), 22.0 * scale, shown);
                let name = painter.layout_no_wrap(
                    "OCM".into(),
                    egui::FontId::new(24.0 * scale, brand::heavy()),
                    brand::hex(theme::INK).gamma_multiply(shown),
                );
                let version = env!("CARGO_PKG_VERSION").rsplit_once('.').map_or("", |(short, _)| short);
                let badge = painter
                    .layout_no_wrap(version.to_owned(), egui::FontId::new(12.5 * scale, brand::bold()), Color32::WHITE)
                    .size()
                    .x
                    + 12.5 * scale * 1.2;
                let left = card.center().x - (name.size().x + 8.0 + badge) / 2.0;
                let line = at(125.0).y;
                let name_width = name.size().x;
                painter.galley(
                    egui::pos2(left, line - name.size().y / 2.0),
                    name,
                    brand::hex(theme::INK),
                );
                brand::badge(painter, egui::pos2(left + name_width + 8.0, line + 1.0), version, 12.5 * scale, shown);
                let track = egui::Rect::from_center_size(at(161.0), egui::vec2(112.0, 3.0) * scale);
                painter.rect_filled(track, 1.5, brand::glass((26.0 * shown) as u8));
                let travel = (age / 1.1).fract() * (track.width() + 44.0 * scale) - 44.0 * scale;
                let glow = egui::Rect::from_min_size(
                    egui::pos2(track.left() + travel, track.top()),
                    egui::vec2(44.0 * scale, track.height()),
                )
                .intersect(track);
                if glow.width() > 0.0 {
                    painter.rect_filled(glow, 1.5, brand::hex(theme::MUE).gamma_multiply(shown));
                }
                brand::sign(painter, at(193.0), Align2::CENTER_CENTER, 28.0, shown);
            });
        ctx.request_repaint();
    }

    fn draw_workspace(&mut self, ctx: &Context) {
        let p = Palette::get(self.state.dark);
        if self.visible_room.is_none() {
            self.visible_room = self.room().cloned().map(Arc::new);
        }
        let title_room = self.visible_room.clone();
        self.title_bar(ctx, title_room.as_deref(), p);
        let p = Palette::get(self.state.dark);
        let details = self.state.layout.details_open && self.room().is_some();
        let (left, right) =
            workspace::panel_widths(ctx.screen_rect().width(), &self.state.layout, details);
        if left > 0.0 {
            self.sidebar(ctx, p, left);
            self.side_splitter(ctx, p, true, left, right);
        }
        if self.visible_room.is_none() {
            self.visible_room = self.room().cloned().map(Arc::new);
        }
        let room = self.visible_room.clone();
        if let Some(room) = room.as_deref().filter(|_| right > 0.0) {
            self.right_panel(ctx, room, p, right);
            self.side_splitter(ctx, p, false, right, left);
        }
        if let Some(room) = room.as_deref().filter(|_| std::mem::take(&mut self.terminal_demo)) {
            self.terminal_rooms.insert(room.id.clone());
            self.start_terminal(ctx, room, false);
        }
        match room.as_deref() {
            Some(room) if self.terminal_rooms.contains(&room.id) => {
                self.terminal_view(ctx, room, p);
            }
            _ => {
                self.ambient(ctx, room.as_deref(), p);
                if let Some(room) = room.as_deref() {
                    self.composer(ctx, room, p);
                }
                self.transcript_view(ctx, room.as_deref(), p);
                // 채팅 화면을 보는 동안에도 터미널 출력은 계속 받아 둔다.
                for term in self.terminals.values_mut() {
                    term.pump();
                }
            }
        }
        self.markup_window(ctx, p);
        self.draw_dialog(ctx, p);
    }
}

#[cfg(test)]
mod sidebar_tests {
    use super::*;

    #[test]
    fn workspace_splitters_and_panel_buttons_change_saved_geometry() {
        const WIDTH: f32 = 1220.0;
        let root = std::env::temp_dir().join(format!("ocm-layout-{}", store::id()));
        let location = Location {
            data: root.join("state"),
            root,
        };
        let ctx = Context::default();
        let mut app = Desktop::new(location.clone(), &ctx).unwrap();
        let mut time = 0.0;
        let mut draw = |app: &mut Desktop, events: Vec<egui::Event>| {
            time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(WIDTH, 740.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| app.draw_workspace(ctx));
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::StartDrag))
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(&mut app, vec![]);
        draw(&mut app, vec![]);
        for (id, delta) in [
            ("project-splitter", egui::vec2(42.0, 0.0)),
            ("details-splitter", egui::vec2(-28.0, 0.0)),
            ("composer-splitter", egui::vec2(0.0, -64.0)),
        ] {
            let start = egui::containers::panel::PanelState::load(&ctx, egui::Id::new(id))
                .unwrap()
                .rect
                .center();
            let end = start + delta;
            draw(&mut app, vec![egui::Event::PointerMoved(start)]);
            draw(&mut app, vec![button(start, true)]);
            draw(&mut app, vec![egui::Event::PointerMoved(end)]);
            draw(&mut app, vec![button(end, false)]);
        }
        let defaults = store::WorkspaceLayout::default();
        let layout = location.read().unwrap().layout;
        assert_eq!(layout.navigation_width, defaults.navigation_width + 42.0);
        assert_eq!(layout.details_width, defaults.details_width + 28.0);
        assert_eq!(layout.composer_height, defaults.composer_height + 64.0);
        // macOS는 왼쪽에 신호등 버튼 자리가 있고 오른쪽에 창 버튼이 없다.
        let (left, right) = if ocm::platform::NATIVE_TITLE { (68.0, 134.0) } else { (0.0, 0.0) };
        for pos in [egui::pos2(24.0 + left, 21.0), egui::pos2(WIDTH - 185.0 + right, 21.0)] {
            draw(&mut app, vec![egui::Event::PointerMoved(pos)]);
            draw(&mut app, vec![button(pos, true)]);
            draw(&mut app, vec![button(pos, false)]);
        }
        let folded = location.read().unwrap().layout;
        assert!(!folded.navigation_open && !folded.details_open);
        let settings = egui::pos2(WIDTH - 151.0 + right, 21.0);
        draw(&mut app, vec![egui::Event::PointerMoved(settings)]);
        draw(&mut app, vec![button(settings, true)]);
        draw(&mut app, vec![button(settings, false)]);
        assert!(egui::Popup::is_any_open(&ctx));
        egui::Popup::close_all(&ctx);
        draw(&mut app, vec![]);
        let composer = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("composer"))
            .unwrap()
            .rect;
        let edit = egui::pos2(composer.center().x, composer.top() + 32.0);
        draw(&mut app, vec![egui::Event::PointerMoved(edit)]);
        draw(&mut app, vec![button(edit, true)]);
        draw(&mut app, vec![button(edit, false)]);
        draw(&mut app, vec![egui::Event::Text("입력 위치 확인".into())]);
        assert_eq!(app.draft, "입력 위치 확인");
        let top = egui::pos2(WIDTH / 2.0, 21.0);
        draw(&mut app, vec![egui::Event::PointerMoved(top)]);
        draw(&mut app, vec![button(top, true)]);
        assert!(draw(
            &mut app,
            vec![egui::Event::PointerMoved(top + egui::vec2(48.0, 10.0))]
        ));
        drop(app);
        fs::remove_file(location.file()).unwrap();
        fs::remove_file(location.data.join("desktop.lock")).unwrap();
        fs::remove_dir(location.data.join("desktop-inbox")).unwrap();
        fs::remove_dir(location.data.join("prompts")).unwrap();
        fs::remove_dir(location.data).unwrap();
        fs::remove_dir(location.root).unwrap();
    }

    #[test]
    fn both_themes_keep_provider_names_and_text_readable() {
        fn luminance(color: Color32) -> f32 {
            let linear = |channel| {
                let srgb = f32::from(channel) / 255.0;
                if srgb <= 0.04045 {
                    srgb / 12.92
                } else {
                    ((srgb + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
        }
        fn readable(text: Color32, background: Color32) -> bool {
            let text = luminance(text);
            let background = luminance(background);
            (text.max(background) + 0.05) / (text.min(background) + 0.05) >= 4.5
        }
        for dark in [false, true] {
            let p = Palette::get(dark);
            if dark {
                assert!(luminance(p.main) < 0.01, "어두운 바탕은 밤하늘처럼 거의 검정이어야 한다");
            }
            assert!(p.claude.accent.r() > p.claude.accent.b());
            assert!(p.codex.accent.b() > p.codex.accent.r());
            for background in [
                p.main,
                p.surface,
                p.rail,
                p.user,
                p.claude.panel,
                p.codex.panel,
            ] {
                for text in [p.ink, p.muted, p.claude.accent, p.codex.accent] {
                    assert!(readable(text, background), "{text:?} on {background:?}");
                }
            }
            assert!(readable(p.action_ink, p.action));
        }
    }

    #[test]
    fn fork_rows_are_indented_and_accept_secondary_clicks() {
        let ctx = Context::default();
        let draw = |events| {
            let mut parent = egui::Rect::NOTHING;
            let mut fork = egui::Rect::NOTHING;
            let mut menu_opened = false;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(450.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let palette = Palette::get(false);
                        parent = navigation_row(
                            ui,
                            palette,
                            "parent",
                            "원본",
                            1,
                            NavMark::ForkParent(true),
                            true,
                        )
                        .rect;
                        let response =
                            navigation_row(ui, palette, "fork", "포크", 2, NavMark::Fork, false);
                        fork = response.rect;
                        response.context_menu(|ui| {
                            menu_opened = true;
                            ui.label("포크");
                        });
                    });
                },
            );
            (parent, fork, menu_opened)
        };
        let (parent, fork, _) = draw(Vec::new());
        assert!(fork.left() > parent.left() && fork.top() > parent.top());
        let point = fork.center();
        let click = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(vec![egui::Event::PointerMoved(point), click(true)]);
        assert!(draw(vec![click(false)]).2);
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    pub(super) fn app_with_long_room() -> (Context, Desktop) {
        let root = std::env::temp_dir().join(format!("ocm-wrap-{}", store::id()));
        let location = Location {
            data: root.join("state"),
            root: root.clone(),
        };
        let ctx = Context::default();
        let mut app = Desktop::new(location, &ctx).unwrap();
        let mut room = Room::new("긴 메시지".into(), root.clone());
        let long = "창 외곽을 잡아서 드래그로 사이즈 조절이 가능했으면 하고 클로드와 GPT 어떤 모델과 추론 수준을 사용할지 선택 가능하면 좋겠어 ".repeat(6);
        room.messages.push(Message::new("user", long.clone()));
        // 불러온 세션의 도구 기록: 한 줄짜리 긴 제목이 채팅 열을 넓히던 원인.
        let mut tool = Message::new(
            "claude",
            format!("PowerShell · $src=\"C:\\Users\\me\\Documents\\긴 이름의 프로젝트 폴더\"; {}\nGet-ChildItem", "x".repeat(400)),
        );
        tool.kind = Some("tool".into());
        room.messages.push(tool);
        room.messages.push(Message::new(
            "claude",
            format!("## 제목\n- {long}\n`C:\\Users\\me\\AppData\\Local\\Temp\\claude\\0123456789abcdef\\01234567-89ab-cdef-0123-456789abcdef\\scratchpad\\moved2.png`"),
        ));
        let id = room.id.clone();
        app.state.rooms.insert(0, room);
        app.select(id);
        (ctx, app)
    }

    fn frame(ctx: &Context, app: &mut Desktop, width: f32, events: Vec<egui::Event>) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 860.0))),
                events,
                ..Default::default()
            },
            |ctx| app.draw_workspace(ctx),
        )
    }

    /// 입력창의 받는 사람을 눌러 Codex로 바꾸면 안내 문구와 저장값이 따라 바뀐다.
    #[test]
    fn recipient_can_be_switched_to_codex_in_the_input_box() {
        ocm::lang::set_for_thread(Some(false));
        let (ctx, mut app) = app_with_long_room();
        for agent in &mut app.agents {
            agent.executable.get_or_insert_with(|| PathBuf::from("ocm-test-cli"));
        }
        fn find(output: &egui::FullOutput, wanted: &str) -> Option<egui::Rect> {
            fn walk(shape: &egui::epaint::Shape, wanted: &str, out: &mut Option<egui::Rect>) {
                match shape {
                    egui::epaint::Shape::Text(text) if text.galley.text() == wanted => {
                        *out = Some(text.galley.rect.translate(text.pos.to_vec2()));
                    }
                    egui::epaint::Shape::Vec(list) => list.iter().for_each(|shape| walk(shape, wanted, out)),
                    _ => {}
                }
            }
            let mut out = None;
            output.shapes.iter().for_each(|clipped| walk(&clipped.shape, wanted, &mut out));
            out
        }
        let click = |pos| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
            ]
        };
        frame(&ctx, &mut app, 1400.0, Vec::new());
        let output = frame(&ctx, &mut app, 1400.0, Vec::new());
        let label = find(&output, "Claude에게").expect("recipient label");
        assert!(find(&output, "Claude에게 작업을 요청하세요").is_some());
        frame(&ctx, &mut app, 1400.0, click(label.center()));
        let output = frame(&ctx, &mut app, 1400.0, Vec::new());
        let choice = find(&output, "Codex에게").expect("menu choice");
        frame(&ctx, &mut app, 1400.0, click(choice.center()));
        frame(&ctx, &mut app, 1400.0, Vec::new());
        let output = frame(&ctx, &mut app, 1400.0, Vec::new());
        assert_eq!(app.state.rooms[0].recipient(), "codex");
        assert!(find(&output, "Codex에게 작업을 요청하세요").is_some());
        assert!(find(&output, "Codex에게").is_some());
        ocm::lang::set_for_thread(None);
    }

    /// 일하는 중에는 이름 옆에 모델과 추론 수준을, 아래에 돌고 있는 하위 에이전트를 보여 준다.
    #[test]
    fn working_header_shows_the_model_and_sub_agents() {
        ocm::lang::set_for_thread(Some(false));
        assert_eq!(composer::work_label("claude-opus-5-5 · high"), "Opus 5.5 · 높음");
        assert_eq!(composer::work_label("gpt-6.3-astra · xhigh"), "GPT-6.3 Astra · 매우 높음");
        assert_eq!(composer::work_label(""), "");
        let (ctx, mut app) = app_with_long_room();
        let room = app.room().unwrap().id.clone();
        let (_tx, rx) = mpsc::channel();
        app.runs.push(Running {
            room_id: room,
            id: "run".into(),
            stop: Arc::new(AtomicBool::new(false)),
            rx,
            preview: Preview {
                agent: "codex".into(),
                label: "파일 편집 중".into(),
                text: String::new(),
                model: "gpt-6.3-astra · high".into(),
                helpers: vec!["장비 규칙 조사".into(), "Fab 후보 비교".into()],
            },
            notes: None,
            cut: None,
            steps: Vec::new(),
            ask: None,
            picks: Vec::new(),
        });
        fn texts(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::epaint::Shape::Vec(list) => list.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        frame(&ctx, &mut app, 1400.0, Vec::new());
        let output = frame(&ctx, &mut app, 1400.0, Vec::new());
        let mut list = Vec::new();
        output.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut list));
        assert!(list.iter().any(|text| text == "· GPT-6.3 Astra · 높음"), "{list:?}");
        assert!(list.iter().any(|text| text == "하위 에이전트 2개 실행 중 · 장비 규칙 조사, Fab 후보 비교"), "{list:?}");
        ocm::lang::set_for_thread(None);
    }

    /// 개발 확인용: 실제 채팅 기록 복사본으로 방을 옮기고 창 폭을 바꿀 때 한 장면을 그리는 시간을 잰다.
    /// `OCM_BENCH_DATA`에 rooms.json이 든 폴더를 준다.
    #[test]
    #[ignore]
    fn timing_with_real_history() {
        let Some(data) = std::env::var_os("OCM_BENCH_DATA") else { return };
        let data = PathBuf::from(data);
        let location = Location { data: data.clone(), root: data.parent().unwrap().to_owned() };
        let ctx = Context::default();
        let mut app = Desktop::new(location, &ctx).unwrap();
        let rooms: Vec<String> = app.state.rooms.iter().filter(|room| room.deleted_at.is_none()).map(|room| room.id.clone()).collect();
        let twice: Vec<String> = rooms.iter().chain(rooms.iter()).cloned().collect();
        for id in twice {
            let name = app.find(&id).map(|room| (room.title.clone(), room.messages.len())).unwrap();
            let start = Instant::now();
            app.select(id.clone());
            let selected = start.elapsed();
            let start = Instant::now();
            frame(&ctx, &mut app, 1400.0, Vec::new());
            let first = start.elapsed();
            let start = Instant::now();
            frame(&ctx, &mut app, 1400.0, Vec::new());
            let steady = start.elapsed();
            let start = Instant::now();
            for step in 0..10 {
                frame(&ctx, &mut app, 1400.0 - step as f32 * 7.0, Vec::new());
            }
            let resize = start.elapsed() / 10;
            println!("{:<24} 메시지 {:>4} · 고르기 {selected:>9.1?} · 첫 장면 {first:>9.1?} · 평소 {steady:>8.1?} · 폭 바꾸는 중 {resize:>8.1?}", name.0, name.1);
        }
    }

    /// 답에 나온 파일·폴더는 한 줄에 여러 장의 카드로 놓이고, 카드에 위치가 함께 보인다.
    #[test]
    fn result_files_sit_side_by_side_as_cards() {
        ocm::lang::set_for_thread(Some(false));
        let root = std::env::temp_dir().join(format!("ocm-cards-{}", store::id()));
        fs::create_dir_all(root.join("fx_shots")).unwrap();
        fs::write(root.join("AtlasLOD.json"), b"{}").unwrap();
        fs::write(root.join("notes.md"), b"x").unwrap();
        let location = Location { data: root.join("state"), root: root.clone() };
        let ctx = Context::default();
        let mut app = Desktop::new(location, &ctx).unwrap();
        let mut room = Room::new("카드".into(), root.clone());
        room.messages.push(Message::new("codex", "- 캡처: `fx_shots`\n- 근거: `AtlasLOD.json`\n- 메모: `notes.md`"));
        let id = room.id.clone();
        app.state.rooms.insert(0, room);
        app.select(id);
        fn texts(shape: &egui::epaint::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::epaint::Shape::Text(text) => out.push((text.galley.text().to_owned(), text.pos)),
                egui::epaint::Shape::Vec(list) => list.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        frame(&ctx, &mut app, 1400.0, Vec::new());
        let output = frame(&ctx, &mut app, 1400.0, Vec::new());
        let mut list = Vec::new();
        output.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut list));
        let at = |name: &str| list.iter().find(|(text, _)| text == name).map(|(_, pos)| *pos).unwrap_or_else(|| panic!("{name} 없음: {list:?}"));
        let (first, second, third) = (at("fx_shots"), at("AtlasLOD.json"), at("notes.md"));
        assert!((first.y - second.y).abs() < 1.0 && (second.y - third.y).abs() < 1.0, "{first:?} {second:?} {third:?}");
        assert!(first.x < second.x && second.x < third.x);
        // 카드는 실제 경로를 보여 준다. 임시 폴더는 짧은 이름이나 링크로 시작할 수 있다.
        let place = ocm::usable_path(&root).unwrap().display().to_string();
        assert!(list.iter().filter(|(text, _)| *text == place).count() >= 3, "{list:?}");
        let _ = fs::remove_dir_all(&root);
        ocm::lang::set_for_thread(None);
    }

    /// 두 방이 동시에 일하고, 일하는 방을 포크해 그 포크에서도 바로 보낼 수 있다.
    #[test]
    fn chats_work_in_parallel_and_a_busy_chat_can_be_forked() {
        ocm::lang::set_for_thread(Some(false));
        let (_ctx, mut app) = app_with_long_room();
        let mut rooms = Vec::new();
        for title in ["첫째", "둘째"] {
            let mut room = Room::new(title.into(), app.location.root.clone());
            room.mode = "demo".into();
            rooms.push(room.id.clone());
            app.state.rooms.insert(0, room);
        }
        let send = |app: &mut Desktop, room: &str, text: &str| {
            app.send(
                BridgeRequest { id: store::id(), room_id: room.into(), text: text.into(), source: None },
                Some(Vec::new()),
            )
        };
        send(&mut app, &rooms[0], "하나").unwrap();
        send(&mut app, &rooms[1], "둘").unwrap();
        assert!(app.busy(&rooms[0]) && app.busy(&rooms[1]));
        // 같은 방에는 끝나기 전에 또 보낼 수 없다.
        assert!(send(&mut app, &rooms[0], "또").is_err());
        app.fork(&rooms[0]).unwrap();
        let fork = app.state.selected_room.clone().unwrap();
        assert_ne!(fork, rooms[0]);
        send(&mut app, &fork, "포크에서").unwrap();
        assert_eq!(app.runs.len(), 3);
        let until = Instant::now() + Duration::from_secs(20);
        while !app.runs.is_empty() && Instant::now() < until {
            app.poll();
            thread::sleep(Duration::from_millis(20));
        }
        assert!(app.runs.is_empty());
        for id in rooms.iter().chain([&fork]) {
            let room = app.find(id).unwrap();
            assert_eq!(room.completed_runs.last().map(|run| run.status.as_str()), Some("completed"), "{}", room.title);
            assert!(room.messages.iter().any(|message| message.from == "claude"));
        }
        ocm::lang::set_for_thread(None);
    }

    /// 영어로 켜면 앱이 그리는 글에 한글이 하나도 없어야 한다.
    #[test]
    fn english_screens_have_no_korean() {
        ocm::lang::set_for_thread(Some(true));
        let (ctx, mut app) = app_with_long_room();
        let id = app.state.rooms[0].id.clone();
        app.state.rooms.truncate(1);
        app.state.rooms[0].title = "Room".into();
        app.state.rooms[0].messages = vec![Message::new("user", "Hello"), Message::new("claude", "Hi")];
        app.state.rooms[0].messages[1].steps = vec!["Bash · ls\nfiles".into(), "Approved · Write".into()];
        app.agents.iter_mut().for_each(|agent| agent.role = String::new());
        let hangul = |text: &str| text.chars().any(|c| ('가'..='힣').contains(&c));
        fn texts(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
            match shape {
                egui::epaint::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::epaint::Shape::Vec(list) => list.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        type Open = fn(String) -> Option<Dialog>;
        let dialogs: [Open; 11] = [
            |_| None,
            |_| Some(Dialog::Tasks),
            |_| Some(Dialog::Help),
            |_| Some(Dialog::Trash),
            |id| Some(Dialog::Delete(id, true)),
            |id| Some(Dialog::Delete(id, false)),
            |id| Some(Dialog::RoomTools(id)),
            |id| Some(Dialog::RenameRoom { id, title: "Room".into() }),
            |_| Some(Dialog::Settings { claude: String::new(), codex: String::new() }),
            |_| Some(Dialog::Shortcuts { dot: String::new(), space: String::new() }),
            |_| Some(Dialog::Sessions { query: String::new(), native: Vec::new(), reference: false, loading: true }),
        ];
        let mut seen = 0;
        for open in dialogs {
            app.dialog = open(id.clone());
            frame(&ctx, &mut app, 1400.0, Vec::new());
            let output = frame(&ctx, &mut app, 1400.0, Vec::new());
            let mut list = Vec::new();
            output.shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut list));
            seen += list.len();
            let left: Vec<_> = list.into_iter().filter(|text| hangul(text)).collect();
            assert!(left.is_empty(), "{left:?}");
        }
        assert!(seen > 200, "{seen}");
        ocm::lang::set_for_thread(None);
    }

    /// 긴 메시지가 채팅 영역 오른쪽 밖으로 넘치지 않는지 실제로 그려서 확인한다.
    #[test]
    fn long_messages_stay_inside_the_chat_column() {
        let (ctx, mut app) = app_with_long_room();
        for width in [1536.0_f32, 1100.0, 900.0] {
            let mut worst = 0.0_f32;
            for _ in 0..3 {
                let output = frame(&ctx, &mut app, width, Vec::new());
                worst = 0.0;
                for clipped in &output.shapes {
                    if let egui::epaint::Shape::Text(text) = &clipped.shape {
                        let rect = text.visual_bounding_rect();
                        if clipped.clip_rect.width() > 300.0 && rect.left() < clipped.clip_rect.right() {
                            worst = worst.max(rect.right() - clipped.clip_rect.right());
                        }
                    }
                }
            }
            assert!(worst <= 1.0, "폭 {width}: 글자가 {worst:.0}px 잘립니다");
        }
    }

    /// 화면에 그려진 글자 중 `needle`을 담은 글자 덩어리가 잘리지 않고 보이는지.
    fn visible_text(output: &egui::FullOutput, needle: &str) -> bool {
        output.shapes.iter().any(|clipped| match &clipped.shape {
            egui::epaint::Shape::Text(text) => {
                text.galley.text().contains(needle) && {
                    let rect = text.visual_bounding_rect();
                    clipped.clip_rect.intersects(rect) && rect.height() > 0.0
                } && text.galley.rows.iter().any(|row| {
                    let row_rect = row.rect().translate(text.pos.to_vec2());
                    row.text().contains(needle)
                        && clipped.clip_rect.contains(row_rect.center())
                })
            }
            _ => false,
        })
    }

    /// 여러 줄을 입력해도 지금 입력하는 줄이 입력창 안에 보여야 한다.
    #[test]
    fn typing_line_stays_visible_in_long_drafts() {
        let (ctx, mut app) = app_with_long_room();
        app.draft = (1..=30).map(|n| format!("{n}번째 줄")).collect::<Vec<_>>().join("\n");
        app.focus_composer = true;
        for _ in 0..3 {
            frame(&ctx, &mut app, 1200.0, Vec::new());
        }
        let end = vec![egui::Event::Key {
            key: egui::Key::End,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }];
        frame(&ctx, &mut app, 1200.0, end);
        frame(&ctx, &mut app, 1200.0, vec![egui::Event::Text("마지막입력".into())]);
        let mut output = frame(&ctx, &mut app, 1200.0, Vec::new());
        for _ in 0..3 {
            output = frame(&ctx, &mut app, 1200.0, Vec::new());
        }
        assert!(app.draft.ends_with("30번째 줄마지막입력"), "{:?}", &app.draft[app.draft.len() - 40..]);
        assert!(visible_text(&output, "마지막입력"), "입력 중인 줄이 입력창 밖에 있습니다");
    }

    /// 작업 중 적어 둔 요청은 입력창 위 대기열에 보이고 바로 보내기·빼기 버튼이 있다.
    #[test]
    fn queued_requests_are_listed_with_send_now() {
        let (ctx, mut app) = app_with_long_room();
        let room = app.room().unwrap().clone();
        app.draft = "다음 작업: 아이콘 정리".into();
        app.queue_draft(&room);
        assert!(app.draft.is_empty());
        assert_eq!(app.queue.len(), 1);
        let mut output = frame(&ctx, &mut app, 1200.0, Vec::new());
        for _ in 0..2 {
            output = frame(&ctx, &mut app, 1200.0, Vec::new());
        }
        assert!(visible_text(&output, "다음 작업: 아이콘 정리"));
        assert!(visible_text(&output, "지금 보내기"));
        // 작업이 없으면 대기열 맨 앞 항목이 바로 나간다(데모 방이 아니라 CLI가 없으면 오류로 알린다).
        app.queue_paused = true;
        app.dispatch_queue(&ctx);
        assert_eq!(app.queue.len(), 1, "멈춘 대기열은 보내지 않습니다");
    }

    /// 마커 창의 그림에 오른쪽 단추를 누르면 복사·저장 메뉴가 뜨고, 그것으로는 칠해지지 않는다. 한 번 누르면 점이 찍힌다.
    #[test]
    fn markup_image_has_a_copy_and_save_menu() {
        ocm::lang::set_for_thread(Some(true));
        let (ctx, mut app) = app_with_long_room();
        let room = app.room().unwrap().id.clone();
        let white = image::RgbaImage::from_pixel(200, 120, image::Rgba([255, 255, 255, 255]));
        app.attachments.insert(room.clone(), vec![Attachment::Clipboard(white)]);
        frame(&ctx, &mut app, 1200.0, Vec::new());
        app.open_markup(&ctx, &room, 0);
        for _ in 0..5 {
            frame(&ctx, &mut app, 1200.0, Vec::new());
        }
        let point = app.markup.as_ref().unwrap().canvas().center();
        let press = |button, pressed| egui::Event::PointerButton { pos: point, button, pressed, modifiers: Default::default() };
        frame(&ctx, &mut app, 1200.0, vec![egui::Event::PointerMoved(point)]);
        frame(&ctx, &mut app, 1200.0, vec![press(egui::PointerButton::Primary, true)]);
        frame(&ctx, &mut app, 1200.0, vec![press(egui::PointerButton::Primary, false)]);
        frame(&ctx, &mut app, 1200.0, Vec::new());
        assert_eq!(app.markup.as_ref().map(|m| m.line_count()), Some(1), "한 번 누르면 점 하나");
        frame(&ctx, &mut app, 1200.0, vec![press(egui::PointerButton::Secondary, true)]);
        frame(&ctx, &mut app, 1200.0, vec![press(egui::PointerButton::Secondary, false)]);
        let output = frame(&ctx, &mut app, 1200.0, Vec::new());
        let texts: Vec<String> = output.shapes.iter().filter_map(|clipped| match &clipped.shape {
            egui::epaint::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        }).collect();
        assert!(texts.iter().any(|text| text == "Copy image") && texts.iter().any(|text| text == "Save as"), "{texts:?}");
        assert_eq!(app.markup.as_ref().map(|m| m.line_count()), Some(1), "오른쪽 단추로는 칠하지 않습니다");
    }

    /// 첨부 이미지를 눌러 연 마커 창에서 칠하고 적용하면 첨부가 표시된 이미지로 바뀐다.
    #[test]
    fn markup_drag_and_apply_replaces_attachment() {
        let (ctx, mut app) = app_with_long_room();
        let room = app.room().unwrap().id.clone();
        let white = image::RgbaImage::from_pixel(200, 120, image::Rgba([255, 255, 255, 255]));
        app.attachments.insert(room.clone(), vec![Attachment::Clipboard(white)]);
        frame(&ctx, &mut app, 1200.0, Vec::new());
        app.open_markup(&ctx, &room, 0);
        assert!(app.markup.is_some());
        let mut output = frame(&ctx, &mut app, 1200.0, Vec::new());
        for _ in 0..4 {
            output = frame(&ctx, &mut app, 1200.0, Vec::new());
        }
        // 마커 창의 이미지 가운데를 가로로 긋는다.
        let canvas = app.markup.as_ref().unwrap().canvas();
        assert!((canvas.width() - 200.0).abs() < 1.0, "{canvas:?}");
        let _ = &output;
        let (start, end) = (
            canvas.left_center() + egui::vec2(20.0, 0.0),
            canvas.right_center() - egui::vec2(20.0, 0.0),
        );
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut app, 1200.0, vec![egui::Event::PointerMoved(start), button(start, true)]);
        for step in 1..=10 {
            let pos = start + (end - start) * (step as f32 / 10.0);
            frame(&ctx, &mut app, 1200.0, vec![egui::Event::PointerMoved(pos)]);
        }
        frame(&ctx, &mut app, 1200.0, vec![button(end, false)]);
        assert_eq!(app.markup.as_ref().map(|m| m.line_count()), Some(1), "끌기 한 번이 선 하나가 됩니다");
        let output = frame(&ctx, &mut app, 1200.0, Vec::new());
        let apply = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == "적용" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("적용 버튼");
        frame(&ctx, &mut app, 1200.0, vec![egui::Event::PointerMoved(apply), button(apply, true)]);
        frame(&ctx, &mut app, 1200.0, vec![button(apply, false)]);
        frame(&ctx, &mut app, 1200.0, Vec::new());
        assert!(app.markup.is_none(), "적용하면 창이 닫힙니다");
        match &app.attachments[&room][0] {
            Attachment::Marked { name, image } => {
                assert_eq!(name, "붙여넣은 이미지-표시.png");
                assert_eq!(image.get_pixel(100, 60).0, [255, 59, 48, 255], "가운데가 빨갛게 칠해져야 합니다");
                assert_eq!(image.get_pixel(100, 5).0, [255, 255, 255, 255]);
            }
            _ => panic!("첨부가 표시된 이미지로 바뀌지 않았습니다"),
        }
    }

    /// 입력창 아래 모델 선택을 누르면 Claude·Codex 선택지가 열리고, 고르면 방에 저장된다.
    #[test]
    fn model_picker_opens_and_saves_choice() {
        let (ctx, mut app) = app_with_long_room();
        let find = |output: &egui::FullOutput, needle: &str| {
            output.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == needle => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        let click = |ctx: &Context, app: &mut Desktop, pos: egui::Pos2| {
            for pressed in [true, false] {
                frame(ctx, app, 1200.0, vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
                ]);
            }
            frame(ctx, app, 1200.0, Vec::new())
        };
        frame(&ctx, &mut app, 1200.0, Vec::new());
        let output = frame(&ctx, &mut app, 1200.0, Vec::new());
        let picker = find(&output, "기본 모델  ▼").expect("모델 선택 버튼");
        let output = click(&ctx, &mut app, picker);
        let opus = find(&output, "Opus 5.5").expect("Claude 모델 목록");
        assert!(find(&output, "작업 종류별 모델").is_some());
        let output = click(&ctx, &mut app, opus);
        assert_eq!(app.room().unwrap().models.claude_model.as_deref(), Some("claude-opus-5-5"));
        let output = match find(&output, "작업 종류별 모델") {
            Some(_) => output,
            None => {
                let picker = find(&output, "Opus 5.5  ▼").expect("바뀐 모델 이름");
                click(&ctx, &mut app, picker)
            }
        };
        let table = find(&output, "작업 종류별 모델").expect("작업 종류별 모델 버튼");
        assert_eq!(app.room().unwrap().models.claude_model.as_deref(), Some("claude-opus-5-5"));
        click(&ctx, &mut app, table);
        let output = frame(&ctx, &mut app, 1200.0, Vec::new());
        assert!(matches!(app.dialog, Some(Dialog::Tasks)));
        assert!(find(&output, "이미지 생성").is_some() && find(&output, "최고").is_some());
        assert!(app.state.tasks.is_empty(), "고치지 않은 작업은 저장하지 않습니다");
        // 슬라이더를 왼쪽 끝으로 끌면 그 작업만 절약 단계가 된다.
        let code = find(&output, "코드 작성").expect("코드 작성 줄");
        let (from, to) = (find(&output, "최고").unwrap().x, find(&output, "절약").unwrap().x);
        for (x, pressed) in [(from, Some(true)), ((from + to) / 2.0, None), (to, None), (to, Some(false))] {
            let pos = egui::pos2(x, code.y);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if let Some(pressed) = pressed {
                events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            }
            frame(&ctx, &mut app, 1200.0, events);
        }
        assert_eq!(app.state.tasks.len(), 1);
        assert_eq!(app.state.tasks["code"].current_level(), Some(0));
    }

    /// 공동 개발 중에 적은 말은 대기열이 아니라 다음 차례로 가고, 못 전한 말은 대기열에 남는다.
    #[test]
    fn note_during_duo_goes_to_the_next_turn() {
        let (_ctx, mut app) = app_with_long_room();
        let room = app.room().unwrap().clone();
        let notes = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (_tx, rx) = mpsc::channel();
        app.runs.push(Running {
            room_id: room.id.clone(),
            id: "run".into(),
            stop: Arc::new(AtomicBool::new(false)),
            rx,
            preview: Preview::default(),
            notes: Some(notes.clone()),
            cut: None,
            steps: Vec::new(),
            ask: None,
            picks: Vec::new(),
        });
        assert!(app.duo_running(&room.id));
        app.draft = "색을 더 밝게".into();
        app.pass_note(&room);
        assert_eq!(*notes.lock().unwrap(), ["색을 더 밝게"]);
        assert!(app.draft.is_empty() && app.queue.is_empty());
        app.keep_notes(&room.id);
        assert_eq!(app.queue[0].text, "색을 더 밝게");
    }
}

