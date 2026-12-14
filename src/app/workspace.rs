use super::*;
use egui::{Pos2, Rect, Sense, ViewportCommand};

pub(super) const BAR: f32 = 42.0;
const HANDLE: f32 = 7.0;
const LEFT_MIN: f32 = 170.0;
const RIGHT_MIN: f32 = 200.0;
const LEFT_MAX: f32 = 376.0;
const RIGHT_MAX: f32 = 760.0;
const CHAT_MIN: f32 = 392.0;
const EDITOR_MIN: f32 = 116.0;

/// 창 테두리가 없는 대신, 가장자리 몇 픽셀을 잡아 끌면 OS 크기 조절을 시작한다.
pub(super) fn resize_edges(ctx: &Context) {
    use egui::{CursorIcon, ResizeDirection as D};
    const EDGE: f32 = 6.0;
    const CORNER: f32 = 14.0;
    let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
    let Some(pos) = ctx.input(|input| input.pointer.latest_pos()) else {
        return;
    };
    if maximized || ctx.dragged_id().is_some() {
        return;
    }
    let rect = ctx.screen_rect();
    let (left, right) = (pos.x - rect.left(), rect.right() - pos.x);
    let (top, bottom) = (pos.y - rect.top(), rect.bottom() - pos.y);
    let direction = if left < CORNER && top < CORNER {
        Some((D::NorthWest, CursorIcon::ResizeNwSe))
    } else if right < CORNER && bottom < CORNER {
        Some((D::SouthEast, CursorIcon::ResizeNwSe))
    } else if right < CORNER && top < CORNER {
        Some((D::NorthEast, CursorIcon::ResizeNeSw))
    } else if left < CORNER && bottom < CORNER {
        Some((D::SouthWest, CursorIcon::ResizeNeSw))
    } else if left < EDGE {
        Some((D::West, CursorIcon::ResizeHorizontal))
    } else if right < EDGE {
        Some((D::East, CursorIcon::ResizeHorizontal))
    } else if top < EDGE {
        Some((D::North, CursorIcon::ResizeVertical))
    } else if bottom < EDGE {
        Some((D::South, CursorIcon::ResizeVertical))
    } else {
        None
    };
    let Some((direction, cursor)) = direction.filter(|_| left >= 0.0 && right >= 0.0 && top >= 0.0 && bottom >= 0.0) else {
        return;
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|input| input.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

#[derive(Clone, Copy)]
pub(super) enum Icon {
    LeftPanel,
    RightPanel,
    Plus,
    Settings,
    Trash,
    More,
    Minimize,
    Maximize,
    Restore,
    Close,
    Sun,
    Moon,
    Attach,
    Command,
    Session,
    Send,
    Stop,
    Folder,
    File,
    Photo,
    Play,
    Open,
    Copy,
}

pub(super) fn draw_icon(painter: &egui::Painter, center: Pos2, icon: Icon, color: Color32) {
    let point = |x, y| center + egui::vec2(x, y);
    let stroke = Stroke::new(1.35_f32, color);
    let line = |from: (f32, f32), to: (f32, f32)| {
        painter.line_segment([point(from.0, from.1), point(to.0, to.1)], stroke);
    };
    let path = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| point(x, y)).collect(),
            stroke,
        ));
    };
    let outline = |x, y, w, h, radius| {
        painter.rect_stroke(
            Rect::from_min_size(point(x, y), egui::vec2(w, h)),
            radius,
            stroke,
            egui::StrokeKind::Middle,
        );
    };
    match icon {
        Icon::LeftPanel | Icon::RightPanel => {
            outline(-7.0, -5.5, 14.0, 11.0, 2.0);
            let edge = if matches!(icon, Icon::LeftPanel) {
                -2.0
            } else {
                2.0
            };
            line((edge, -5.5), (edge, 5.5));
        }
        Icon::Settings => {
            let ring = (0..=32)
                .map(|i| {
                    let angle = std::f32::consts::TAU * i as f32 / 32.0;
                    let radius = if i % 4 < 2 { 6.7 } else { 5.2 };
                    center + radius * egui::vec2(angle.cos(), angle.sin())
                })
                .collect();
            painter.add(egui::Shape::line(ring, stroke));
            painter.circle_stroke(center, 2.2, stroke);
        }
        Icon::Plus => {
            line((-5.0, 0.0), (5.0, 0.0));
            line((0.0, -5.0), (0.0, 5.0));
        }
        Icon::Trash => {
            outline(-4.6, -3.0, 9.2, 9.4, 1.5);
            line((-6.0, -3.0), (6.0, -3.0));
            line((-2.2, -6.0), (2.2, -6.0));
        }
        Icon::More => {
            for x in [-4.6, 0.0, 4.6] {
                painter.circle_filled(point(x, 0.0), 1.15, color);
            }
        }
        Icon::Minimize => line((-5.0, 2.0), (5.0, 2.0)),
        Icon::Maximize => outline(-4.7, -4.7, 9.4, 9.4, 0.6),
        Icon::Restore => {
            outline(-5.2, -2.6, 8.0, 8.0, 0.6);
            path(&[(-2.6, -4.7), (5.1, -4.7), (5.1, 2.8)]);
        }
        Icon::Close => {
            line((-4.8, -4.8), (4.8, 4.8));
            line((4.8, -4.8), (-4.8, 4.8));
        }
        Icon::Sun => {
            painter.circle_stroke(center, 3.2, stroke);
            for i in 0..8 {
                let angle = std::f32::consts::TAU * i as f32 / 8.0;
                let direction = egui::vec2(angle.cos(), angle.sin());
                painter.line_segment([center + direction * 5.3, center + direction * 7.0], stroke);
            }
        }
        Icon::Moon => path(&[
            (2.0, -6.0),
            (-1.8, -5.8),
            (-4.7, -3.7),
            (-6.0, 0.0),
            (-4.8, 3.9),
            (-1.2, 6.1),
            (2.9, 5.2),
            (5.7, 2.2),
            (2.3, 2.8),
            (-0.2, 1.0),
            (-0.6, -2.5),
            (2.0, -6.0),
        ]),
        Icon::Attach => path(&[
            (3.5, -3.5),
            (-2.5, 2.6),
            (-4.0, 2.6),
            (-4.7, 1.4),
            (-4.0, 0.1),
            (1.1, -5.2),
            (3.7, -5.8),
            (5.3, -4.1),
            (5.5, -2.0),
            (-1.6, 5.4),
            (-4.1, 6.0),
            (-6.0, 4.7),
        ]),
        Icon::Command => line((-3.5, 6.0), (3.5, -6.0)),
        Icon::Session => {
            path(&[
                (-6.0, -5.6),
                (6.0, -5.6),
                (6.0, 3.0),
                (-1.5, 3.0),
                (-5.0, 6.0),
                (-5.0, 3.0),
                (-6.0, 3.0),
                (-6.0, -5.6),
            ]);
            line((-3.0, -2.0), (3.0, -2.0));
        }
        Icon::Send => {
            path(&[(-4.5, -0.5), (0.0, -5.1), (4.5, -0.5)]);
            line((0.0, -4.9), (0.0, 5.0));
        }
        Icon::Stop => {
            painter.rect_filled(Rect::from_center_size(center, Vec2::splat(8.0)), 1.1, color);
        }
        Icon::Folder => path(&[
            (-7.0, 5.2),
            (-7.0, -5.0),
            (-1.2, -5.0),
            (0.5, -2.5),
            (7.0, -2.5),
            (7.0, 5.2),
            (-7.0, 5.2),
        ]),
        Icon::File => {
            path(&[
                (-4.7, -6.4),
                (1.3, -6.4),
                (4.7, -3.0),
                (4.7, 6.4),
                (-4.7, 6.4),
                (-4.7, -6.4),
            ]);
            path(&[(1.3, -6.4), (1.3, -3.0), (4.7, -3.0)]);
        }
        Icon::Photo => {
            outline(-6.8, -5.5, 13.6, 11.0, 1.5);
            painter.circle_filled(point(-2.5, -2.3), 1.0, color);
            path(&[(-6.0, 4.4), (0.7, -0.4), (6.0, 4.0)]);
        }
        Icon::Play => path(&[(-3.7, -5.7), (5.5, 0.0), (-3.7, 5.7), (-3.7, -5.7)]),
        Icon::Open => {
            path(&[(0.0, -5.8), (5.6, -5.8), (5.6, 0.0)]);
            line((0.2, -0.2), (5.6, -5.8));
            path(&[
                (-2.3, -4.0),
                (-5.6, -4.0),
                (-5.6, 5.6),
                (4.0, 5.6),
                (4.0, 2.3),
            ]);
        }
        Icon::Copy => {
            outline(-2.8, -2.8, 8.4, 8.4, 1.1);
            path(&[(-5.6, 2.8), (-5.6, -5.6), (2.8, -5.6)]);
        }
    }
}

pub(super) fn icon_button(
    ui: &mut Ui,
    p: Palette,
    icon: Icon,
    label: &str,
    size: [f32; 2],
    selected: bool,
) -> egui::Response {
    let response = ui.add_sized(size, Button::new("").frame(false));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    let danger = matches!(icon, Icon::Close) && response.hovered();
    if danger || selected || response.hovered() || response.has_focus() {
        let fill = if danger {
            Color32::from_rgb(187, 39, 46)
        } else {
            p.selection
        };
        ui.painter().rect_filled(response.rect, 5.0, fill);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            5.0,
            Stroke::new(1.0_f32, p.muted),
            egui::StrokeKind::Inside,
        );
    }
    let color = if danger {
        Color32::WHITE
    } else if response.enabled() {
        p.ink
    } else {
        p.muted.gamma_multiply(0.55)
    };
    draw_icon(ui.painter(), response.rect.center(), icon, color);
    response.on_hover_text(label)
}

pub(super) fn single_line(ui: &Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple(
        text.into(),
        egui::FontId::proportional(size),
        color,
        rect.width().max(1.0),
    );
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    ui.painter().with_clip_rect(rect).galley(
        rect.left_center() - egui::vec2(0.0, galley.size().y / 2.0),
        galley,
        color,
    );
}

pub(super) fn panel_widths(
    width: f32,
    layout: &store::WorkspaceLayout,
    details: bool,
) -> (f32, f32) {
    let navigation = layout.navigation_open;
    let left = if navigation {
        layout.navigation_width.clamp(LEFT_MIN, LEFT_MAX)
    } else {
        0.0
    };
    let right = if details {
        layout.details_width.clamp(RIGHT_MIN, RIGHT_MAX)
    } else {
        0.0
    };
    let available = width - CHAT_MIN - HANDLE * (u8::from(navigation) + u8::from(details)) as f32;
    let left_flex = if navigation { left - LEFT_MIN } else { 0.0 };
    let right_flex = if details { right - RIGHT_MIN } else { 0.0 };
    let overflow = (left + right - available).clamp(0.0, left_flex + right_flex);
    let flex = (left_flex + right_flex).max(1.0);
    (
        left - overflow * left_flex / flex,
        right - overflow * right_flex / flex,
    )
}

fn splitter(ui: &mut Ui, p: Palette, horizontal: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::drag());
    let active = response.hovered() || response.dragged();
    let stroke = Stroke::new(
        if active { 2.0_f32 } else { 1.0_f32 },
        if active { p.muted } else { p.line },
    );
    if horizontal {
        ui.painter().hline(rect.x_range(), rect.center().y, stroke);
        ui.painter().rect_filled(
            Rect::from_center_size(rect.center(), egui::vec2(28.0, 3.0)),
            2.0,
            p.muted,
        );
        response.on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical)
    } else {
        ui.painter().vline(rect.center().x, rect.y_range(), stroke);
        response.on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal)
    }
}

impl Desktop {
    pub(super) fn title_bar(&mut self, ctx: &Context, room: Option<&Room>, p: Palette) {
        egui::TopBottomPanel::top("window-bar")
            .exact_height(BAR)
            .frame(Frame::new().fill(p.surface))
            .show(ctx, |ui| {
                // 둥근 모퉁이에 버튼이 닿지 않게 양옆을 조금 비운다.
                let mut bar = ui.available_rect_before_wrap().shrink2(egui::vec2(8.0, 0.0));
                let native = ocm::platform::NATIVE_TITLE;
                if native && !ctx.input(|input| input.viewport().fullscreen.unwrap_or(false)) {
                    // 신호등 버튼 자리.
                    bar.min.x += 68.0;
                }
                let width = if room.is_some() { 316.0 } else { 208.0 } - if native { 134.0 } else { 0.0 };
                let commands = Rect::from_min_max(
                    bar.right_top() - egui::vec2(width, 0.0),
                    bar.right_bottom(),
                );
                let full_name = ui.painter().layout_no_wrap(
                    ocm::brand::FULL_NAME.into(),
                    egui::FontId::proportional(12.5),
                    p.muted,
                );
                let left = Rect::from_min_size(
                    bar.min + egui::vec2(8.0, 0.0),
                    egui::vec2(87.0 + full_name.size().x + 12.0, BAR),
                );
                let drag = Rect::from_min_max(
                    Pos2::new(left.right(), bar.top()),
                    Pos2::new(commands.left(), bar.bottom()),
                );
                let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
                let grip = ui.interact(drag, ui.id().with("move-window"), Sense::click_and_drag());
                if grip.double_clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                } else if grip.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                ui.painter().vline(
                    drag.left(),
                    bar.top() + 10.0..=bar.bottom() - 10.0,
                    Stroke::new(1.0_f32, p.line),
                );
                if let Some(room) = room {
                    let text = Rect::from_min_max(
                        drag.min + egui::vec2(14.0, 0.0),
                        drag.max - egui::vec2(14.0, 0.0),
                    );
                    single_line(ui, text, &room.title, 14.0, p.ink);
                    grip.on_hover_text(if room.mode == "demo" {
                        tr("예시 대화", "Sample chat").into()
                    } else {
                        room.cwd.display().to_string()
                    });
                }
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(left)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        let open = self.state.layout.navigation_open;
                        let label = if open {
                            tr("프로젝트 패널 접기", "Collapse project panel")
                        } else {
                            tr("프로젝트 패널 펼치기", "Expand project panel")
                        };
                        if icon_button(ui, p, Icon::LeftPanel, label, [32.0, 30.0], open).clicked()
                        {
                            self.state.layout.navigation_open = !open;
                            self.save();
                        }
                        ui.add(
                            egui::Label::new(RichText::new("OCM").size(15.0).family(super::bold()))
                                .selectable(false),
                        );
                        ui.add(egui::Label::new(full_name).selectable(false));
                    },
                );
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(commands)
                        .layout(Layout::right_to_left(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if !native {
                            if icon_button(ui, p, Icon::Close, tr("창 닫기", "Close window"), [42.0, 36.0], false).clicked()
                            {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                            let (icon, hint) = if maximized {
                                (Icon::Restore, tr("창 크기 복원", "Restore window"))
                            } else {
                                (Icon::Maximize, tr("창 최대화", "Maximize"))
                            };
                            if icon_button(ui, p, icon, hint, [42.0, 36.0], false).clicked() {
                                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                            }
                            if icon_button(ui, p, Icon::Minimize, tr("창 최소화", "Minimize"), [42.0, 36.0], false)
                                .clicked()
                            {
                                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                            }
                            ui.add_space(8.0);
                        }
                        let more = icon_button(ui, p, Icon::Settings, tr("설정", "Settings"), [34.0, 30.0], false);
                        #[cfg(debug_assertions)]
                        if std::env::var("OCM_SHOW").is_ok_and(|view| view == "settings") {
                            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&more));
                        }
                        egui::Popup::menu(&more)
                            .gap(5.0)
                            .show(|ui| self.settings_menu(ui, p));
                        let open = self.state.layout.details_open;
                        let label = if open {
                            tr("방 정보 패널 접기", "Collapse chat info panel")
                        } else {
                            tr("방 정보 패널 펼치기", "Expand chat info panel")
                        };
                        ui.add_enabled_ui(room.is_some(), |ui| {
                            if icon_button(
                                ui,
                                p,
                                Icon::RightPanel,
                                label,
                                [34.0, 30.0],
                                open && room.is_some(),
                            )
                            .clicked()
                            {
                                self.state.layout.details_open = !open;
                                self.save();
                            }
                        });
                        if let Some(room) = room {
                            let more =
                                icon_button(ui, p, Icon::More, tr("방 관리", "Manage chat"), [34.0, 30.0], false);
                            egui::Popup::menu(&more)
                                .gap(5.0)
                                .show(|ui| self.room_menu(ui, room, p));
                            ui.add_space(6.0);
                            let on = self.terminal_rooms.contains(&room.id);
                            let running = self
                                .terminals
                                .get(&room.id)
                                .is_some_and(|term| term.exited.is_none());
                            let label = match (on, running) {
                                (true, _) => tr("채팅", "Chat"),
                                (false, true) => tr("터미널 ●", "Terminal ●"),
                                (false, false) => tr("터미널", "Terminal"),
                            };
                            let hint = if on {
                                tr("채팅 화면으로 돌아갑니다", "Back to the chat view")
                            } else {
                                tr("Claude Code를 실제 터미널로 띄워 봅니다(시험판)", "Run Claude Code in a real terminal (beta)")
                            };
                            if ui
                                .add(Button::new(RichText::new(label).size(13.0)).selected(on))
                                .on_hover_text(hint)
                                .clicked()
                            {
                                if on {
                                    self.terminal_rooms.remove(&room.id);
                                } else {
                                    self.terminal_rooms.insert(room.id.clone());
                                    self.focus_terminal = true;
                                }
                            }
                        }
                    },
                );
            });
    }

    fn settings_menu(&mut self, ui: &mut Ui, p: Palette) {
        ui.set_width(216.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("테마", "Theme")).color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (dark, icon, label) in [
                    (true, Icon::Moon, tr("다크 테마", "Dark theme")),
                    (false, Icon::Sun, tr("화이트 테마", "Light theme")),
                ] {
                    if icon_button(ui, p, icon, label, [30.0, 28.0], self.state.dark == dark)
                        .clicked()
                    {
                        self.theme(ui.ctx(), dark);
                        ui.close();
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("언어", "Language")).color(p.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (english, label, name) in [(false, "KOR", "한국어"), (true, "ENG", "English")] {
                    let on = ocm::lang::english() == english;
                    if ui.selectable_label(on, label).on_hover_text(name).clicked() && !on {
                        self.language(english);
                        ui.close();
                    }
                }
            });
        });
        ui.separator();
        if ui.button(tr("연결 설정", "Connection settings")).clicked() {
            self.dialog = Some(Dialog::Settings {
                claude: self
                    .state
                    .commands
                    .get("claude")
                    .cloned()
                    .unwrap_or_default(),
                codex: self
                    .state
                    .commands
                    .get("codex")
                    .cloned()
                    .unwrap_or_default(),
            });
            ui.close();
        }
        if ui.button(tr("바로가기 설정", "Shortcut settings")).clicked() {
            self.dialog = Some(Dialog::Shortcuts {
                dot: self.state.shortcuts.dot.clone().unwrap_or_default(),
                space: self.state.shortcuts.space.clone().unwrap_or_default(),
            });
            ui.close();
        }
        if ui.button(tr("휴지통", "Trash")).clicked() {
            self.dialog = Some(Dialog::Trash);
            ui.close();
        }
    }

    fn room_menu(&mut self, ui: &mut Ui, room: &Room, p: Palette) {
        let idle = !self.busy(&room.id);
        if ui
            .add_enabled(idle, Button::new(tr("이름 · 프로젝트 · 에이전트 설정", "Name, project and agents")))
            .clicked()
        {
            self.room_form(true);
            ui.close();
        }
        if ui.button(tr("연결 · 내보내기", "Connect and export")).clicked() {
            self.dialog = Some(Dialog::RoomTools(room.id.clone()));
            ui.close();
        }
        if ui
            .add_enabled(
                idle,
                Button::new(RichText::new(tr("채팅방 삭제", "Delete chat")).color(p.error)),
            )
            .clicked()
        {
            self.dialog = Some(Dialog::Delete(room.id.clone(), false));
            ui.close();
        }
    }

    pub(super) fn side_splitter(
        &mut self,
        ctx: &Context,
        p: Palette,
        left: bool,
        width: f32,
        other_width: f32,
    ) {
        let panel = if left {
            egui::SidePanel::left("project-splitter")
        } else {
            egui::SidePanel::right("details-splitter")
        };
        let response = panel
            .exact_width(HANDLE)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(p.main))
            .show(ctx, |ui| splitter(ui, p, false))
            .inner;
        let delta = response.drag_delta().x;
        if delta != 0.0 {
            let (min, max) = if left {
                (LEFT_MIN, LEFT_MAX)
            } else {
                (RIGHT_MIN, RIGHT_MAX)
            };
            let available = ctx.screen_rect().width()
                - CHAT_MIN
                - HANDLE
                - other_width
                - if other_width > 0.0 { HANDLE } else { 0.0 };
            let next =
                (width + if left { delta } else { -delta }).clamp(min, max.min(available).max(min));
            if left {
                self.state.layout.navigation_width = next;
                if other_width > 0.0 {
                    self.state.layout.details_width = other_width;
                }
            } else {
                self.state.layout.details_width = next;
                if other_width > 0.0 {
                    self.state.layout.navigation_width = other_width;
                }
            }
            ctx.request_repaint();
        }
        if response.drag_stopped() {
            self.save();
        }
    }

    pub(super) fn composer_bounds(&self, ctx: &Context) -> (f32, f32) {
        let max = ((ctx.screen_rect().height() - BAR - 170.0) * 0.82).clamp(EDITOR_MIN, 360.0);
        (
            self.state.layout.composer_height.clamp(EDITOR_MIN, max),
            max,
        )
    }

    pub(super) fn composer_splitter(&mut self, ctx: &Context, p: Palette, height: f32, max: f32) {
        let response = egui::TopBottomPanel::bottom("composer-splitter")
            .exact_height(10.0)
            .show_separator_line(false)
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                // 채팅과 입력창 사이에는 선을 긋지 않는다. 마우스를 올리면 손잡이만 보인다.
                let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::drag());
                let response = response.on_hover_cursor(egui::CursorIcon::ResizeVertical);
                if response.hovered() || response.dragged() {
                    let grip = Rect::from_center_size(rect.center(), egui::vec2(36.0, 3.0));
                    ui.painter().rect_filled(grip, 1.5, p.muted);
                }
                response
            })
            .inner;
        let delta = response.drag_delta().y;
        if delta != 0.0 {
            self.state.layout.composer_height = (height - delta).clamp(EDITOR_MIN, max);
            ctx.request_repaint();
        }
        if response.drag_stopped() {
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimum_window_preserves_chat_width_with_both_panels_open() {
        let mut settings = store::WorkspaceLayout {
            navigation_width: LEFT_MAX,
            details_width: RIGHT_MAX,
            ..Default::default()
        };
        let (left, right) = panel_widths(790.0, &settings, true);
        assert!(left >= LEFT_MIN && right >= RIGHT_MIN);
        assert!(790.0 - left - right - 2.0 * HANDLE >= CHAT_MIN - 0.01);
        settings.navigation_open = false;
        let (left, right) = panel_widths(790.0, &settings, true);
        assert_eq!(left, 0.0);
        assert!(right > RIGHT_MIN);
        assert_eq!(panel_widths(790.0, &settings, false), (0.0, 0.0));
    }
}
