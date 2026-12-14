//! 대화형 Claude Code를 실제 터미널(Windows는 ConPTY)로 띄워 방 화면에 그대로 보여 준다. (시험판)
//!
//! `-p` 없이 실행하므로 스킬·플러그인·훅·MCP·Code Mode가 평소 터미널과 똑같이 로드된다.

use super::*;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};

/// 터미널 배경. Claude Code 기본(다크) 테마 색이 잘 보이도록 OCM 테마와 관계없이 어둡게 둔다.
const BACKGROUND: Color32 = Color32::from_rgb(0x16, 0x16, 0x18);
const FOREGROUND: Color32 = Color32::from_rgb(0xdc, 0xdc, 0xdc);
const FONT_SIZE: f32 = 14.0;
const PADDING: Vec2 = egui::vec2(10.0, 8.0);
const SCROLLBACK: usize = 5000;
const KEEP_KEYS: egui::EventFilter = egui::EventFilter {
    tab: true,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: true,
};

pub(crate) struct Term {
    parser: vt100::Parser,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    rx: Receiver<Vec<u8>>,
    /// 화면 크기(행, 열).
    size: (u16, u16),
    /// 프로세스가 끝났으면 종료 상태.
    pub(crate) exited: Option<String>,
    /// 한글 입력기가 조합 중인 글자.
    preedit: String,
    /// 위로 올려 본 줄 수. 0이면 맨 아래(실시간).
    scroll: usize,
    /// 휠 스크롤의 남은 소수 줄.
    scroll_rest: f32,
    /// 처음 띄울 때의 설명(새 세션 / 이어서).
    pub(crate) label: String,
}

impl Drop for Term {
    fn drop(&mut self) {
        if self.exited.is_none() {
            let _ = self.child.kill();
        }
    }
}

/// `.cmd`·`.js` 같은 실행 파일은 ConPTY가 직접 못 띄우므로 감싸서 실행한다.
fn builder(program: &Path) -> CommandBuilder {
    let ext = program
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "cmd" | "bat" => {
            let mut command = CommandBuilder::new("cmd.exe");
            command.arg("/c");
            command.arg(program);
            command
        }
        "js" | "mjs" | "cjs" => {
            let mut command = CommandBuilder::new("node");
            command.arg(program);
            command
        }
        _ => CommandBuilder::new(program),
    }
}

impl Term {
    pub(crate) fn spawn(
        program: &Path,
        args: &[String],
        cwd: &Path,
        label: String,
        ctx: &Context,
    ) -> Result<Self> {
        let (rows, cols) = (30, 100);
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| error.to_string())?;
        let mut command = builder(program);
        for arg in args {
            command.arg(arg);
        }
        command.cwd(cwd);
        for name in agents::host_markers() {
            command.env_remove(name);
        }
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| error.to_string())?;
        drop(pair.slave);
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| error.to_string())?;
        let writer = pair.master.take_writer().map_err(|error| error.to_string())?;
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        thread::spawn(move || {
            let mut buffer = [0u8; 16 * 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        if tx.send(buffer[..count].to_vec()).is_err() {
                            break;
                        }
                        repaint.request_repaint();
                    }
                }
            }
        });
        Ok(Self {
            parser: vt100::Parser::new(rows, cols, SCROLLBACK),
            master: pair.master,
            writer,
            child,
            rx,
            size: (rows, cols),
            exited: None,
            preedit: String::new(),
            scroll: 0,
            scroll_rest: 0.0,
            label,
        })
    }

    /// 쌓인 출력을 화면에 반영하고, 프로세스가 끝났는지 본다.
    pub(crate) fn pump(&mut self) {
        while let Ok(bytes) = self.rx.try_recv() {
            self.parser.process(&bytes);
            // 커서 위치 질의(DSR)에 답한다. vt100은 응답을 만들지 않는다.
            if bytes.windows(4).any(|window| window == b"\x1b[6n") {
                let (row, col) = self.parser.screen().cursor_position();
                self.send(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
        }
        if self.exited.is_none()
            && let Ok(Some(status)) = self.child.try_wait()
        {
            self.exited = Some(if status.success() {
                tr("정상 종료", "Exited normally").into()
            } else {
                trf!("종료 코드 {}", "Exit code {}", status.exit_code())
            });
        }
    }

    pub(crate) fn send(&mut self, bytes: &[u8]) {
        if self.exited.is_some() || bytes.is_empty() {
            return;
        }
        let _ = self.writer.write_all(bytes).and_then(|_| self.writer.flush());
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        if self.size == (rows, cols) {
            return;
        }
        self.size = (rows, cols);
        self.parser.screen_mut().set_size(rows, cols);
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    /// 화면에 보이는 글자 전체(테스트·디버그용).
    #[cfg(test)]
    pub(crate) fn contents(&self) -> String {
        self.parser.screen().contents()
    }

    /// 키보드·붙여넣기·한글 조합 입력을 터미널 바이트로 바꿔 보낸다.
    fn input(&mut self, ctx: &Context) {
        let (events, alt_only) = ctx.input(|input| {
            (
                input.events.clone(),
                // macOS의 Option은 글자를 바꿔 치는 키라 그대로 받는다.
                input.modifiers.alt && !input.modifiers.ctrl && !cfg!(target_os = "macos"),
            )
        });
        let app_cursor = self.parser.screen().application_cursor();
        let bracketed = self.parser.screen().bracketed_paste();
        let mut out = Vec::new();
        for event in events {
            match event {
                egui::Event::Text(text) if !alt_only => out.extend(text.as_bytes()),
                egui::Event::Ime(egui::ImeEvent::Preedit(text)) => self.preedit = text,
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                    self.preedit.clear();
                    if text != "\n" && text != "\r" {
                        out.extend(text.as_bytes());
                    }
                }
                egui::Event::Ime(egui::ImeEvent::Disabled) => self.preedit.clear(),
                egui::Event::Paste(text) => {
                    let text = text.replace("\r\n", "\n").replace('\n', "\r");
                    if bracketed {
                        out.extend(b"\x1b[200~");
                        out.extend(text.as_bytes());
                        out.extend(b"\x1b[201~");
                    } else {
                        out.extend(text.as_bytes());
                    }
                }
                // macOS에서는 Cmd+C·Cmd+X가 온 것이고, Ctrl+C는 보통 키로 따로 온다.
                egui::Event::Copy | egui::Event::Cut if cfg!(target_os = "macos") => {}
                // Ctrl+C·Ctrl+X는 egui가 복사·잘라내기로 바꿔 보내므로 제어 문자로 되돌린다.
                egui::Event::Copy => out.push(0x03),
                egui::Event::Cut => out.push(0x18),
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    // 조합 중인 글자를 지우는 Backspace 등은 입력기가 처리한다.
                    if !self.preedit.is_empty() {
                        continue;
                    }
                    if let Some(bytes) = key_bytes(key, modifiers, app_cursor) {
                        out.extend(bytes);
                    }
                }
                _ => {}
            }
        }
        if !out.is_empty() {
            self.scroll = 0;
            self.send(&out);
        }
    }

    /// 터미널 화면을 그리고 입력을 받는다.
    pub(crate) fn show(&mut self, ui: &mut Ui) -> egui::Response {
        let ctx = ui.ctx().clone();
        let font = egui::FontId::monospace(FONT_SIZE);
        let (cell_w, cell_h) =
            ui.fonts(|fonts| (fonts.glyph_width(&font, 'M'), fonts.row_height(&font)));
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click());
        let id = response.id;
        if response.clicked() {
            response.request_focus();
        }
        if response.has_focus() || response.clicked() {
            // Tab·화살표·Esc를 egui 포커스 이동에 쓰지 않고 터미널로 보낸다.
            ui.memory_mut(|memory| memory.set_focus_lock_filter(id, KEEP_KEYS));
        }
        let inner = rect.shrink2(PADDING);
        let cols = ((inner.width() / cell_w).floor() as u16).max(20);
        let rows = ((inner.height() / cell_h).floor() as u16).max(5);
        self.resize(rows, cols);

        let focused = response.has_focus();
        if focused {
            self.input(&ctx);
        }
        if response.hovered() {
            let delta = ui.input(|input| input.smooth_scroll_delta.y);
            if delta != 0.0 {
                self.scroll_rest += delta / cell_h;
                let lines = self.scroll_rest.trunc();
                self.scroll_rest -= lines;
                let wanted = (self.scroll as i64 + lines as i64).max(0) as usize;
                self.parser.screen_mut().set_scrollback(wanted);
                self.scroll = self.parser.screen().scrollback();
            }
        }
        if self.scroll == 0 {
            self.parser.screen_mut().set_scrollback(0);
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, BACKGROUND);
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let origin = inner.min;
        let at = |row: u16, col: u16| {
            egui::pos2(
                origin.x + col as f32 * cell_w,
                origin.y + row as f32 * cell_h,
            )
        };
        for row in 0..rows {
            let mut run = String::new();
            let mut run_start = 0u16;
            let mut run_color = FOREGROUND;
            let flush = |run: &mut String, start: u16, color: Color32| {
                let text = run.trim_end();
                if !text.is_empty() {
                    painter.text(at(row, start), Align2::LEFT_TOP, text, font.clone(), color);
                }
                run.clear();
            };
            for col in 0..cols {
                let Some(cell) = screen.cell(row, col) else {
                    break;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let (mut fg, mut bg) = (
                    color(cell.fgcolor(), FOREGROUND, cell.bold()),
                    color(cell.bgcolor(), BACKGROUND, false),
                );
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.dim() {
                    fg = fg.gamma_multiply(0.6);
                }
                let width = if cell.is_wide() { 2.0 } else { 1.0 };
                if bg != BACKGROUND {
                    painter.rect_filled(
                        egui::Rect::from_min_size(at(row, col), egui::vec2(cell_w * width, cell_h)),
                        0.0,
                        bg,
                    );
                }
                let text = cell.contents();
                let ascii = text.len() <= 1 && text.bytes().all(|byte| byte.is_ascii());
                if ascii {
                    if fg != run_color && !run.trim().is_empty() {
                        flush(&mut run, run_start, run_color);
                    }
                    if run.is_empty() {
                        run_start = col;
                    }
                    if run.trim().is_empty() {
                        run_color = fg;
                    }
                    run.push_str(if text.is_empty() { " " } else { text });
                } else {
                    // 한글·기호는 글꼴마다 폭이 달라 칸에 맞춰 한 글자씩 그린다.
                    flush(&mut run, run_start, run_color);
                    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), fg);
                    let offset = ((cell_w * width - galley.size().x) / 2.0).max(0.0);
                    painter.galley(at(row, col) + egui::vec2(offset, 0.0), galley, fg);
                    if cell.underline() {
                        let y = at(row, col).y + cell_h - 1.0;
                        painter.hline(
                            at(row, col).x..=at(row, col).x + cell_w * width,
                            y,
                            Stroke::new(1.0_f32, fg),
                        );
                    }
                }
            }
            flush(&mut run, run_start, run_color);
        }

        let (cursor_row, cursor_col) = screen.cursor_position();
        let cursor = egui::Rect::from_min_size(at(cursor_row, cursor_col), egui::vec2(cell_w, cell_h));
        if !self.preedit.is_empty() {
            // 조합 중인 한글을 커서 자리에 보여 준다.
            let galley = painter.layout_no_wrap(self.preedit.clone(), font.clone(), BACKGROUND);
            let area = egui::Rect::from_min_size(cursor.min, egui::vec2(galley.size().x.max(cell_w), cell_h));
            painter.rect_filled(area, 2.0, FOREGROUND);
            painter.galley(area.min, galley, BACKGROUND);
        } else if focused && self.scroll == 0 && !screen.hide_cursor() {
            painter.rect_filled(cursor, 0.0, FOREGROUND.gamma_multiply(0.7));
        }
        if self.scroll > 0 {
            let note = trf!("{}줄 위 · 입력하면 맨 아래로", "{} lines up · type to jump to the bottom", self.scroll);
            painter.text(
                rect.right_top() + egui::vec2(-12.0, 8.0),
                Align2::RIGHT_TOP,
                note,
                egui::FontId::proportional(12.0),
                Color32::from_gray(160),
            );
        }
        if !focused {
            painter.rect_stroke(
                rect,
                6.0,
                Stroke::new(1.0_f32, Color32::from_gray(60)),
                egui::StrokeKind::Inside,
            );
        }
        if focused {
            ctx.output_mut(|output| {
                output.ime = Some(egui::output::IMEOutput {
                    rect,
                    cursor_rect: cursor,
                })
            });
        }
        response
    }
}

/// 터미널 색을 화면 색으로 바꾼다.
fn color(value: vt100::Color, default: Color32, bold: bool) -> Color32 {
    const BASE: [u32; 16] = [
        0x1e1e1e, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8c8c8, //
        0x5c6370, 0xff7b85, 0xb5e890, 0xffd88a, 0x7cc3ff, 0xdd95f0, 0x6fd3df, 0xffffff,
    ];
    let hex = |value: u32| Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8);
    match value {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        vt100::Color::Idx(index) if index < 16 => {
            let index = if bold && index < 8 { index + 8 } else { index };
            hex(BASE[index as usize])
        }
        vt100::Color::Idx(index) if index < 232 => {
            let index = index - 16;
            let level = |value: u8| if value == 0 { 0 } else { 55 + value * 40 };
            Color32::from_rgb(level(index / 36), level((index / 6) % 6), level(index % 6))
        }
        vt100::Color::Idx(index) => {
            let gray = 8 + (index - 232) * 10;
            Color32::from_gray(gray)
        }
    }
}

/// 특수 키를 터미널 입력 바이트로 바꾼다. 일반 글자는 Text 이벤트로 따로 들어온다.
fn key_bytes(key: egui::Key, modifiers: egui::Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    use egui::Key;
    let arrow = |code: u8| {
        if modifiers.ctrl {
            vec![0x1b, b'[', b'1', b';', b'5', code]
        } else if app_cursor {
            vec![0x1b, b'O', code]
        } else {
            vec![0x1b, b'[', code]
        }
    };
    let bytes = match key {
        // Shift+Enter와 Alt+Enter는 Claude Code에서 줄바꿈이다.
        Key::Enter if modifiers.shift || modifiers.alt => b"\x1b\r".to_vec(),
        Key::Enter => b"\r".to_vec(),
        Key::Backspace if modifiers.ctrl => vec![0x17],
        Key::Backspace => vec![0x7f],
        Key::Tab if modifiers.shift => b"\x1b[Z".to_vec(),
        Key::Tab => b"\t".to_vec(),
        // ConPTY는 홀로 온 ESC 바이트를 다음 입력이 올 때까지 붙잡아 둔다.
        // win32-input-mode 형식(누름·뗌)으로 보내면 바로 Esc 키로 전달된다.
        Key::Escape if cfg!(not(windows)) => vec![0x1b],
        Key::Escape => b"\x1b[27;1;27;1;0;1_\x1b[27;1;27;0;0;1_".to_vec(),
        Key::ArrowUp => arrow(b'A'),
        Key::ArrowDown => arrow(b'B'),
        Key::ArrowRight => arrow(b'C'),
        Key::ArrowLeft => arrow(b'D'),
        Key::Home => b"\x1b[H".to_vec(),
        Key::End => b"\x1b[F".to_vec(),
        Key::PageUp => b"\x1b[5~".to_vec(),
        Key::PageDown => b"\x1b[6~".to_vec(),
        Key::Delete => b"\x1b[3~".to_vec(),
        Key::Insert => b"\x1b[2~".to_vec(),
        // Alt+V는 Claude Code의 이미지 붙여넣기다.
        Key::V if modifiers.alt && !modifiers.ctrl => b"\x1bv".to_vec(),
        _ if modifiers.ctrl && !modifiers.alt => {
            let name = key.name();
            let letter = name.bytes().next().filter(|_| name.len() == 1)?;
            if letter.is_ascii_alphabetic() {
                vec![letter.to_ascii_uppercase() - b'@']
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(bytes)
}

impl Desktop {
    /// 방의 Claude를 터미널로 띄운다. `resume`이면 이 방의 Claude 세션을 이어서 연다.
    pub(super) fn start_terminal(&mut self, ctx: &Context, room: &Room, resume: bool) {
        let Some(program) = self
            .agents
            .iter()
            .find(|agent| agent.id == "claude")
            .and_then(|agent| agent.executable.clone())
        else {
            self.error(tr("Claude CLI를 찾을 수 없습니다.", "Claude CLI not found.").to_string());
            return;
        };
        let mut args = Vec::new();
        let session = room.session_id.as_deref().filter(|_| resume);
        if let Some(id) = session {
            args.extend(["--resume".to_string(), id.to_string()]);
        }
        let models = &room.models;
        if let Some(model) = &models.claude_model {
            args.extend(["--model".to_string(), model.clone()]);
        }
        if let Some(effort) = &models.claude_effort {
            args.extend(["--effort".to_string(), effort.clone()]);
        }
        if let Some(permission) = &models.permission {
            args.extend(["--permission-mode".to_string(), permission.clone()]);
        }
        let label = if session.is_some() {
            tr("이 방 세션 이어서", "Continuing this chat's session").to_string()
        } else {
            tr("새 세션", "New session").to_string()
        };
        let cwd = if room.cwd.is_dir() {
            room.cwd.clone()
        } else {
            self.location.root.clone()
        };
        match Term::spawn(&program, &args, &cwd, label, ctx) {
            Ok(term) => {
                self.terminals.insert(room.id.clone(), term);
                self.focus_terminal = true;
            }
            Err(error) => self.error(trf!("터미널을 열 수 없습니다 · {error}", "Could not open the terminal · {error}")),
        }
    }

    pub(super) fn terminal_view(&mut self, ctx: &Context, room: &Room, p: Palette) {
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.main).inner_margin(Margin::symmetric(14, 10)))
            .show(ctx, |ui| {
                let mut start = None;
                let mut stop = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Claude 터미널", "Claude terminal")).family(super::bold()).size(15.0));
                    ui.label(RichText::new(tr("시험판", "Beta")).small().color(p.muted));
                    if let Some(term) = self.terminals.get(&room.id) {
                        let state = match &term.exited {
                            Some(reason) => format!("{} · {reason}", term.label),
                            None => trf!("{} · 실행 중", "{} · running", term.label),
                        };
                        ui.label(RichText::new(state).small().color(p.muted));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(tr("채팅으로", "Back to chat")).on_hover_text(tr("터미널은 계속 실행됩니다", "The terminal keeps running")).clicked() {
                            self.terminal_rooms.remove(&room.id);
                        }
                        if let Some(term) = self.terminals.get(&room.id) {
                            if term.exited.is_some() {
                                if ui.button(tr("다시 시작", "Restart")).clicked() {
                                    start = Some(!["새 세션", "New session"].contains(&term.label.as_str()));
                                }
                            } else if ui.button(tr("끝내기", "End")).on_hover_text(tr("Claude 프로세스를 종료합니다", "Stops the Claude process")).clicked() {
                                stop = true;
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                if stop {
                    self.terminals.remove(&room.id);
                }
                if let Some(resume) = start {
                    self.start_terminal(ctx, room, resume);
                }
                let focus = std::mem::take(&mut self.focus_terminal);
                match self.terminals.get_mut(&room.id) {
                    Some(term) => {
                        term.pump();
                        let response = term.show(ui);
                        if focus {
                            response.request_focus();
                            // 포커스를 새로 잡으면 키 필터가 초기화되므로 다시 건다.
                            ui.memory_mut(|memory| {
                                memory.set_focus_lock_filter(response.id, KEEP_KEYS)
                            });
                        }
                    }
                    None => {
                        ui.add_space(60.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new(tr("Claude Code를 터미널 그대로 띄웁니다", "Run Claude Code in a real terminal")).family(super::bold()).size(20.0));
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(tr("스킬·플러그인·훅·MCP·Code Mode가 평소 터미널과 똑같이 켜집니다. 한글은 화면을 누른 뒤 바로 입력하면 됩니다.", "Skills, plugins, hooks, MCP and Code Mode work exactly as in your usual terminal. Click the screen and start typing."))
                                    .color(p.muted),
                            );
                            ui.add_space(16.0);
                            if room.session_id.is_some()
                                && ui.button(tr("이 방 세션 이어서 시작", "Continue this chat's session")).clicked()
                            {
                                self.start_terminal(ctx, room, true);
                            }
                            ui.add_space(4.0);
                            if ui.button(tr("새 세션으로 시작", "Start a new session")).clicked() {
                                self.start_terminal(ctx, room, false);
                            }
                            ui.add_space(14.0);
                            ui.label(
                                RichText::new(tr("같은 세션을 채팅 화면과 터미널에서 동시에 이어 쓰면 대화가 갈라질 수 있습니다.", "If you continue the same session in both the chat and the terminal, the conversation can split."))
                                    .small()
                                    .color(p.muted),
                            );
                        });
                    }
                }
            });
        // 다른 방의 터미널도 출력을 계속 받아 둔다.
        for (id, term) in self.terminals.iter_mut() {
            if id != &room.id {
                term.pump();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pty_runs_command_and_shows_korean_output() {
        let ctx = Context::default();
        let cwd = std::env::temp_dir();
        let mut term = Term::spawn(
            Path::new(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }),
            &[if cfg!(windows) { "/c" } else { "-c" }.into(), "echo 한글 출력 확인".into()],
            &cwd,
            "테스트".into(),
            &ctx,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !term.contents().contains("한글 출력 확인") {
            term.pump();
            thread::sleep(Duration::from_millis(50));
        }
        assert!(term.contents().contains("한글 출력 확인"), "{}", term.contents());
    }

    /// 실제 Claude Code를 대화형으로 띄워 첫 화면을 출력한다. 수동 확인용:
    /// `cargo test --bin ocm real_claude -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_claude_starts_interactively() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let program = root.join(
            ".orchestra/cli/node_modules/@anthropic-ai/claude-code-win32-x64/claude.exe",
        );
        let ctx = Context::default();
        let mut term = Term::spawn(&program, &[], root, "테스트".into(), &ctx).unwrap();
        term.resize(40, 110);
        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline && term.contents().lines().count() < 10 {
            term.pump();
            thread::sleep(Duration::from_millis(100));
        }
        thread::sleep(Duration::from_secs(4));
        term.pump();
        println!("===== 첫 화면 =====\n{}", term.contents());
        println!("===== 종료 상태: {:?}", term.exited);
    }

    /// 화면 그리기와 입력 처리까지 포함해 실제 Claude를 조작해 본다. 첫 설정 화면은 기본값으로 넘긴다.
    /// `cargo test --bin ocm real_claude_through_ui -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_claude_through_ui() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let program = root.join(
            ".orchestra/cli/node_modules/@anthropic-ai/claude-code-win32-x64/claude.exe",
        );
        let ctx = Context::default();
        fonts(&ctx);
        let mut term = Term::spawn(&program, &[], root, "테스트".into(), &ctx).unwrap();
        let mut time = 0.0;
        let mut frame = |term: &mut Term, events: Vec<egui::Event>| {
            time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 760.0),
                )),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    term.pump();
                    let response = term.show(ui);
                    if !response.has_focus() {
                        response.request_focus();
                    }
                });
            })
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let settle = |term: &mut Term, frame: &mut dyn FnMut(&mut Term, Vec<egui::Event>) -> egui::FullOutput| {
            let mut last = String::new();
            let mut stable = Instant::now();
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                frame(term, vec![]);
                let now = term.contents();
                if now != last {
                    last = now;
                    stable = Instant::now();
                } else if stable.elapsed() > Duration::from_millis(2500) && last.trim().len() > 20 {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            last
        };
        frame(&mut term, vec![]);
        let mut screen = String::new();
        for step in 0..8 {
            screen = settle(&mut term, &mut frame);
            println!("===== 화면 {step} ({}x{}) =====\n{screen}", term.size.1, term.size.0);
            let known = ["Choose the text style", "Press Enter to continue", "trust", "Security notes"];
            if screen.contains("· Esc to ") {
                // Code Mode·브라우저 도구처럼 사용자가 고를 질문은 기본(끄기)으로 넘긴다.
                frame(&mut term, vec![key(egui::Key::Escape)]);
            } else if known.iter().any(|text| screen.contains(text)) {
                frame(&mut term, vec![key(egui::Key::Enter)]);
            } else {
                break;
            }
        }
        // 한글 조합 입력과 일반 글자 입력.
        frame(&mut term, vec![egui::Event::Ime(egui::ImeEvent::Preedit("하".into()))]);
        frame(&mut term, vec![egui::Event::Ime(egui::ImeEvent::Preedit("한".into()))]);
        frame(&mut term, vec![egui::Event::Ime(egui::ImeEvent::Commit("한글 입력 확인".into()))]);
        frame(&mut term, vec![egui::Event::Text(" abc".into())]);
        let typed = settle(&mut term, &mut frame);
        println!("===== 입력 후 =====\n{typed}");
        let ok = typed.contains("한글 입력 확인 abc");
        assert!(!typed.contains("Transcript saving is off"), "호스트 세션 표시가 새어 들어갔습니다");
        // 보내지 않고 지운 뒤 종료한다.
        for _ in 0..2 {
            frame(&mut term, vec![egui::Event::Copy]);
            thread::sleep(Duration::from_millis(400));
            frame(&mut term, vec![]);
        }
        let _ = screen;
        assert!(ok, "입력한 글자가 화면에 없습니다");
    }

    #[test]
    fn keys_map_to_terminal_bytes() {
        let none = egui::Modifiers::NONE;
        assert_eq!(key_bytes(egui::Key::Enter, none, false).unwrap(), b"\r");
        assert_eq!(key_bytes(egui::Key::Enter, egui::Modifiers::SHIFT, false).unwrap(), b"\x1b\r");
        assert_eq!(key_bytes(egui::Key::Tab, egui::Modifiers::SHIFT, false).unwrap(), b"\x1b[Z");
        assert_eq!(key_bytes(egui::Key::ArrowUp, none, true).unwrap(), b"\x1bOA");
        assert_eq!(key_bytes(egui::Key::D, egui::Modifiers::CTRL, false).unwrap(), vec![4]);
        assert!(key_bytes(egui::Key::A, none, false).is_none());
        assert_eq!(color(vt100::Color::Idx(196), FOREGROUND, false), Color32::from_rgb(255, 0, 0));
    }
}
