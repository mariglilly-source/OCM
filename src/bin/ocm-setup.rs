#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! OCM 설치 관리자. MUE:DESK와 같은 밤하늘 위에서 설치, 업데이트, 제거를 한다.

use ocm::{tr, trf};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Pos2, Rect, Sense, Stroke, Vec2,
    ViewportCommand,
};
use ocm::{brand, setup, theme};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    thread,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// 바깥 창(그림자 여백 포함)과 그 안의 카드. MUE:DESK 설치 관리자와 같은 크기다.
const SIZE: [f32; 2] = [880.0, 520.0];
const EDGE: f32 = 24.0;
const ART: f32 = 340.0;

enum Update {
    Progress(f32, String),
    Finished(Result<(), String>),
}

enum Step {
    Ready,
    Working(Receiver<Update>),
    Done,
    Failed(String),
    Removed(Vec<String>),
}

struct App {
    uninstall: bool,
    folder: String,
    desktop: bool,
    menu: bool,
    step: Step,
    progress: f32,
    /// 화면에 보이는 진행률. 실제 값을 부드럽게 따라간다.
    shown: f32,
    current: String,
    sky: egui::TextureHandle,
    glow: egui::TextureHandle,
}

fn ink() -> Color32 {
    brand::hex(theme::INK)
}
fn dim() -> Color32 {
    brand::hex(theme::DIM)
}
fn faint() -> Color32 {
    brand::hex(theme::FAINT)
}
fn mue() -> Color32 {
    brand::hex(theme::MUE)
}

/// 높이 52의 알약 버튼. 주 버튼은 연보라, 보조 버튼은 옅은 유리. 누르면 0.97로 줄어든다.
fn pill(ui: &mut egui::Ui, at: Pos2, text: &str, primary: bool) -> egui::Response {
    let font = FontId::new(16.0, brand::bold());
    let color = if primary { brand::hex(theme::ON_MUE) } else { ink() };
    let pad = if primary { 30.0 } else { 26.0 };
    let width = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), color).size().x + pad * 2.0;
    let rect = Rect::from_min_size(at, Vec2::new(width, 52.0));
    let response = ui.interact(rect, ui.id().with(("pill", text)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let shape = if response.is_pointer_button_down_on() {
        Rect::from_center_size(rect.center(), rect.size() * 0.97)
    } else {
        rect
    };
    let fill = match (primary, response.hovered()) {
        (true, false) => mue(),
        (true, true) => brand::hex(theme::MUE_HOVER),
        (false, false) => brand::glass(0x22),
        (false, true) => brand::glass(0x30),
    };
    ui.painter().rect_filled(shape, 26.0, fill);
    if !primary {
        ui.painter().rect_stroke(
            shape,
            26.0,
            Stroke::new(1.0_f32, brand::glass(0x1f)),
            egui::StrokeKind::Inside,
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            shape.expand(3.0),
            29.0,
            Stroke::new(1.5_f32, brand::hex(theme::MUE_HOVER)),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().text(shape.center(), Align2::CENTER_CENTER, text, font, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 켜고 끄는 스위치와 그 설명.
fn toggle(ui: &mut egui::Ui, at: Pos2, value: &mut bool, text: &str) {
    let font = FontId::proportional(13.0);
    let width = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), dim()).size().x + 46.0;
    let rect = Rect::from_min_size(at, Vec2::new(width, 20.0));
    let response = ui.interact(rect, ui.id().with(("toggle", text)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *value, text));
    if response.clicked() {
        *value = !*value;
    }
    let slide = ui.ctx().animate_bool_with_time(response.id, *value, 0.14);
    let track = Rect::from_min_size(at, Vec2::new(36.0, 20.0));
    let off = brand::glass(0x33);
    let on = mue();
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * slide) as u8;
    ui.painter().rect_filled(
        track,
        10.0,
        Color32::from_rgba_premultiplied(mix(off.r(), on.r()), mix(off.g(), on.g()), mix(off.b(), on.b()), mix(off.a(), on.a())),
    );
    let knob = Pos2::new(track.left() + 10.0 + 16.0 * slide, track.center().y);
    ui.painter().circle_filled(knob, 7.0, Color32::WHITE);
    if response.has_focus() {
        ui.painter().rect_stroke(
            track.expand(2.0),
            12.0,
            Stroke::new(1.5_f32, brand::hex(theme::MUE_HOVER)),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().text(
        Pos2::new(track.right() + 10.0, track.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        dim(),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

impl App {
    fn new(ctx: &Context, uninstall: bool) -> Self {
        brand::fonts(ctx);
        let mut visuals = egui::Visuals::dark();
        visuals.override_text_color = Some(ink());
        visuals.panel_fill = Color32::TRANSPARENT;
        ctx.set_visuals(visuals);
        let folder = if uninstall {
            std::env::current_exe()
                .ok()
                .and_then(|path| path.parent().map(PathBuf::from))
                .unwrap_or_else(setup::default_folder)
        } else {
            setup::default_folder()
        };
        let mut app = Self {
            uninstall,
            folder: folder.display().to_string(),
            desktop: true,
            menu: true,
            step: Step::Ready,
            progress: 0.0,
            shown: 0.0,
            current: String::new(),
            sky: brand::sky(ctx, 832, 472),
            glow: brand::glow(ctx),
        };
        // 화면을 찍어 확인할 때 쓰는 값. 실제 설치는 하지 않고 그 단계의 모습만 띄운다.
        match std::env::var("OCM_SETUP_SHOW").as_deref() {
            Ok("working") => {
                app.step = Step::Working(mpsc::channel().1);
                app.progress = 0.62;
                app.shown = 0.62;
                app.current = setup::MAIN.into();
            }
            Ok("done") => app.step = Step::Done,
            Ok("failed") => {
                app.step = Step::Failed(
                    tr("OCM.exe을(를) 바꾸지 못했습니다. OCM이 켜져 있으면 끄고 다시 해 보세요.", "Could not replace OCM.exe. If OCM is running, close it and try again.").into(),
                )
            }
            _ => {}
        }
        app
    }

    fn start(&mut self, ctx: &Context) {
        let (tx, rx) = mpsc::channel();
        let plan = setup::Plan {
            folder: PathBuf::from(self.folder.trim()),
            desktop: self.desktop,
            menu: self.menu,
            system: true,
            language: ocm::lang::code().into(),
        };
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = std::env::current_exe()
                .map_err(|error| error.to_string())
                .and_then(|source| {
                    setup::install(&source, &plan, VERSION, |part, name| {
                        let _ = tx.send(Update::Progress(part, name.to_owned()));
                        ctx.request_repaint();
                    })
                    .map_err(|error| error.to_string())
                });
            let _ = tx.send(Update::Finished(result));
            ctx.request_repaint();
        });
        self.progress = 0.0;
        self.shown = 0.0;
        self.current.clear();
        self.step = Step::Working(rx);
    }

    fn poll(&mut self) {
        let Step::Working(rx) = &self.step else {
            return;
        };
        let mut next = None;
        for update in rx.try_iter() {
            match update {
                Update::Progress(part, name) => {
                    self.progress = part;
                    self.current = name;
                }
                Update::Finished(Ok(())) => next = Some(Step::Done),
                Update::Finished(Err(error)) => next = Some(Step::Failed(error)),
            }
        }
        if let Some(step) = next {
            self.step = step;
        }
    }

    fn close(&self, ctx: &Context) {
        if let (true, Step::Removed(_)) = (self.uninstall, &self.step) {
            setup::remove_self_later(&PathBuf::from(&self.folder));
        }
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// 왼쪽 그림 칸: 은은한 빛 위에 Claude와 Codex 두 점.
    fn art(&self, painter: &egui::Painter, card: Rect) {
        let center = card.min + Vec2::new(ART / 2.0, card.height() / 2.0 - 8.0);
        painter.image(
            self.glow.id(),
            Rect::from_center_size(center + Vec2::new(0.0, 96.0), Vec2::new(300.0, 64.0)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::from_rgba_unmultiplied(0xc9, 0xb6, 0xf5, 84),
        );
        brand::mark(painter, center, 46.0, 1.0);
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let card = ui.max_rect().shrink(EDGE);
                let grip = ui.interact(card, ui.id().with("move"), Sense::drag());
                if grip.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                let painter = ui.painter().clone();
                painter.add(
                    egui::epaint::Shadow {
                        offset: [0, 10],
                        blur: 22,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    }
                    .as_shape(card, 28.0),
                );
                painter.rect_filled(card, 28.0, brand::hex(theme::BG));
                brand::paint_sky(ui, &self.sky, card, 28.0, 1.0);
                brand::starlight(&painter, card.shrink(8.0), Color32::WHITE, 1.0);
                painter.rect_stroke(
                    card,
                    28.0,
                    Stroke::new(1.0_f32, brand::glass(0x1c)),
                    egui::StrokeKind::Inside,
                );
                self.art(&painter, card);

                let cross = Rect::from_min_size(
                    Pos2::new(card.right() - 52.0, card.top() + 18.0),
                    Vec2::splat(34.0),
                );
                let quit = ui
                    .interact(cross, ui.id().with("close"), Sense::click())
                    .on_hover_text(tr("닫기", "Close"));
                quit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tr("닫기", "Close")));
                if quit.hovered() {
                    painter.rect_filled(cross, 17.0, brand::glass(0x22));
                }
                let stroke = Stroke::new(1.4_f32, if quit.hovered() { ink() } else { faint() });
                let c = cross.center();
                painter.line_segment([c + Vec2::new(-5.0, -5.0), c + Vec2::new(5.0, 5.0)], stroke);
                painter.line_segment([c + Vec2::new(5.0, -5.0), c + Vec2::new(-5.0, 5.0)], stroke);
                // 언어는 여기서 고른 대로 OCM에도 이어진다.
                if !matches!(self.step, Step::Working(_)) {
                    let mut right = cross.left() - 10.0;
                    for (english, label, name) in [(true, "ENG", "English"), (false, "KOR", "한국어")] {
                        let cell = Rect::from_min_size(Pos2::new(right - 44.0, cross.top() + 3.0), Vec2::new(44.0, 28.0));
                        let pick = ui.interact(cell, ui.id().with(label), Sense::click()).on_hover_text(name);
                        let on = ocm::lang::english() == english;
                        pick.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name));
                        if on || pick.hovered() {
                            painter.rect_filled(cell, 14.0, brand::glass(if on { 0x2c } else { 0x14 }));
                        }
                        painter.text(
                            cell.center(),
                            Align2::CENTER_CENTER,
                            label,
                            FontId::new(11.5, brand::bold()),
                            if on { ink() } else { faint() },
                        );
                        if pick.clicked() {
                            ocm::lang::set(english);
                        }
                        right = cell.left() - 4.0;
                    }
                }
                if quit.clicked() && !matches!(self.step, Step::Working(_)) {
                    self.close(ctx);
                }
                painter.text(
                    Pos2::new(card.left() + 30.0, card.bottom() - 22.0),
                    Align2::LEFT_BOTTOM,
                    VERSION,
                    FontId::proportional(11.0),
                    faint().gamma_multiply(0.8),
                );

                // 오른쪽 내용 칸. 높이를 미리 알고 세로 가운데에 놓는다.
                let left = card.left() + ART;
                let width = card.width() - ART - 64.0;
                let text = |at: Pos2, value: &str, font: FontId, color: Color32| {
                    let galley = painter.layout(value.to_owned(), font, color, width);
                    let height = galley.size().y;
                    painter.galley(at, galley, color);
                    height
                };
                let header = |top: f32, subtitle: &str| {
                    // 전체 이름 한 줄이 들어간 만큼 위로 올려 세로 가운데를 지킨다.
                    let top = top - 13.0;
                    brand::sign(&painter, Pos2::new(left, top), Align2::LEFT_TOP, 22.0, 1.0);
                    let name = painter.layout_no_wrap("OCM".into(), FontId::new(50.0, brand::heavy()), ink());
                    let name_size = name.size();
                    painter.galley(Pos2::new(left - 2.0, top + 22.0), name, ink());
                    brand::badge(
                        &painter,
                        Pos2::new(left + name_size.x + 12.0, top + 22.0 + name_size.y / 2.0 + 4.0),
                        VERSION.rsplit_once('.').map_or(VERSION, |(short, _)| short),
                        16.0,
                        1.0,
                    );
                    text(
                        Pos2::new(left + 2.0, top + 22.0 + name_size.y + 2.0),
                        brand::FULL_NAME,
                        FontId::new(18.0, brand::bold()),
                        ink(),
                    );
                    text(
                        Pos2::new(left + 2.0, top + 22.0 + name_size.y + 32.0),
                        subtitle,
                        FontId::proportional(16.0),
                        dim(),
                    );
                    top + 22.0 + name_size.y + 32.0 + 22.0
                };
                let middle = card.center().y;
                match &self.step {
                    Step::Ready if self.uninstall => {
                        let below = header(middle - 130.0, tr("이 PC에서 OCM을 지웁니다", "Remove OCM from this PC"));
                        let remove = pill(ui, Pos2::new(left, below + 40.0), tr("지우기", "Remove"), true);
                        if remove.clicked() {
                            self.step = match setup::uninstall(&PathBuf::from(&self.folder), true) {
                                Ok(left) => Step::Removed(left),
                                Err(error) => Step::Failed(error.to_string()),
                            };
                        }
                        if pill(ui, Pos2::new(remove.rect.right() + 10.0, remove.rect.top()), tr("취소", "Cancel"), false).clicked() {
                            self.close(ctx);
                        }
                        let glass = Rect::from_min_size(Pos2::new(left, below + 122.0), Vec2::new(width, 72.0));
                        painter.rect_filled(glass, 18.0, brand::glass(0x14));
                        painter.rect_stroke(glass, 18.0, Stroke::new(1.0_f32, brand::glass(0x12)), egui::StrokeKind::Inside);
                        painter.text(
                            glass.min + Vec2::new(18.0, 24.0),
                            Align2::LEFT_CENTER,
                            &self.folder,
                            FontId::proportional(12.5),
                            dim(),
                        );
                        painter.text(
                            glass.min + Vec2::new(18.0, 48.0),
                            Align2::LEFT_CENTER,
                            tr("대화 기록과 설정이 든 .orchestra 폴더는 남깁니다", "The .orchestra folder with your chats and settings is kept"),
                            FontId::proportional(12.5),
                            faint(),
                        );
                    }
                    Step::Ready => {
                        let below = header(middle - 170.0, tr("Claude와 Codex를 한 창에서 함께 씁니다", "Use Claude and Codex together in one window"));
                        let existing = setup::installed_version(&PathBuf::from(self.folder.trim()));
                        let label = if existing.is_some() { tr("업데이트하기", "Update") } else { tr("설치하기", "Install") };
                        let button = pill(ui, Pos2::new(left, below + 40.0), label, true);
                        if let Some(version) = &existing {
                            painter.text(
                                Pos2::new(button.rect.right() + 16.0, button.rect.center().y),
                                Align2::LEFT_CENTER,
                                trf!("{version} 버전이 있습니다. 대화 기록은 그대로 둡니다", "Version {version} is installed. Your chats are kept"),
                                FontId::proportional(12.5),
                                faint(),
                            );
                        }
                        if button.clicked() && !self.folder.trim().is_empty() {
                            self.start(ctx);
                        }
                        let glass = Rect::from_min_size(Pos2::new(left, below + 122.0), Vec2::new(width, 112.0));
                        painter.rect_filled(glass, 18.0, brand::glass(0x14));
                        painter.rect_stroke(glass, 18.0, Stroke::new(1.0_f32, brand::glass(0x12)), egui::StrokeKind::Inside);
                        let row = glass.top() + 26.0;
                        painter.text(
                            Pos2::new(glass.left() + 18.0, row),
                            Align2::LEFT_CENTER,
                            tr("설치 위치", "Location"),
                            FontId::proportional(12.5),
                            faint(),
                        );
                        let change = Rect::from_min_size(Pos2::new(glass.right() - 66.0, row - 13.0), Vec2::new(56.0, 26.0));
                        let path = Rect::from_min_max(
                            Pos2::new(glass.left() + 84.0, row - 10.0),
                            Pos2::new(change.left() - 6.0, row + 10.0),
                        );
                        let mut job = egui::text::LayoutJob::simple(
                            self.folder.clone(),
                            FontId::proportional(12.5),
                            dim(),
                            path.width(),
                        );
                        job.wrap.max_rows = 1;
                        job.wrap.break_anywhere = true;
                        let galley = painter.layout_job(job);
                        painter.galley(Pos2::new(path.left(), row - galley.size().y / 2.0), galley, dim());
                        let pick = ui
                            .interact(change, ui.id().with("change"), Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        pick.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tr("설치 위치 바꾸기", "Change install location")));
                        if pick.hovered() || pick.has_focus() {
                            painter.rect_filled(change, 10.0, brand::glass(0x1a));
                        }
                        painter.text(change.center(), Align2::CENTER_CENTER, tr("바꾸기", "Change"), FontId::new(12.5, brand::bold()), mue());
                        if pick.clicked() {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                let named = folder.file_name().is_some_and(|name| name == setup::APP);
                                let folder = if named { folder } else { folder.join(setup::APP) };
                                self.folder = folder.display().to_string();
                            }
                        }
                        toggle(ui, Pos2::new(glass.left() + 18.0, glass.top() + 48.0), &mut self.desktop, tr("바탕 화면에 바로 가기 만들기", "Create a desktop shortcut"));
                        toggle(ui, Pos2::new(glass.left() + 18.0, glass.top() + 78.0), &mut self.menu, tr("시작 메뉴에 추가", "Add to the Start menu"));
                    }
                    Step::Working(_) => {
                        self.shown += (self.progress - self.shown) * 0.18;
                        let top = middle - 110.0;
                        painter.text(
                            Pos2::new(left, top),
                            Align2::LEFT_TOP,
                            tr("설치하는 중", "Installing"),
                            FontId::new(15.0, brand::bold()),
                            mue(),
                        );
                        let number = painter.layout_no_wrap(
                            format!("{:.0}", self.shown * 100.0),
                            FontId::new(96.0, brand::light()),
                            ink(),
                        );
                        let size = number.size();
                        painter.galley(Pos2::new(left - 4.0, top + 20.0), number, ink());
                        painter.text(
                            Pos2::new(left + size.x + 4.0, top + 20.0 + size.y - 22.0),
                            Align2::LEFT_BOTTOM,
                            "%",
                            FontId::new(34.0, brand::light()),
                            dim(),
                        );
                        let track = Rect::from_min_size(Pos2::new(left, top + 26.0 + size.y), Vec2::new(380.0, 8.0));
                        painter.rect_filled(track, 4.0, brand::glass(0x22));
                        let filled = track.width() * self.shown.clamp(0.0, 1.0);
                        if filled > 8.0 {
                            let stops = [theme::MUE_DEEP, theme::MUE, theme::PINK].map(brand::hex);
                            let slices = 48;
                            for slice in 0..slices {
                                let from = slice as f32 / slices as f32;
                                let color = if from < 0.6 {
                                    stops[0].lerp_to_gamma(stops[1], from / 0.6)
                                } else {
                                    stops[1].lerp_to_gamma(stops[2], (from - 0.6) / 0.4)
                                };
                                let part = Rect::from_min_max(
                                    Pos2::new(track.left() + filled * from, track.top()),
                                    Pos2::new(track.left() + filled * (slice + 1) as f32 / slices as f32 + 0.5, track.bottom()),
                                );
                                let radius = egui::CornerRadius {
                                    nw: if slice == 0 { 4 } else { 0 },
                                    sw: if slice == 0 { 4 } else { 0 },
                                    ne: if slice == slices - 1 { 4 } else { 0 },
                                    se: if slice == slices - 1 { 4 } else { 0 },
                                };
                                painter.rect_filled(part, radius, color);
                            }
                        }
                        let status = if self.current.is_empty() {
                            tr("파일을 푸는 중", "Unpacking files").to_owned()
                        } else {
                            trf!("{} 푸는 중", "Unpacking {}", self.current)
                        };
                        painter.text(
                            Pos2::new(left, track.bottom() + 18.0),
                            Align2::LEFT_TOP,
                            status,
                            FontId::proportional(14.0),
                            dim(),
                        );
                        ctx.request_repaint_after(std::time::Duration::from_millis(16));
                    }
                    Step::Done | Step::Failed(_) | Step::Removed(_) => {
                        let (title, first, second, warn) = match &self.step {
                            Step::Done => (
                                tr("설치가 끝났습니다", "Installation complete"),
                                tr("켜면 Claude와 Codex가 같은 채팅방에 들어옵니다", "Open it and Claude and Codex join the same chat").to_owned(),
                                self.folder.clone(),
                                false,
                            ),
                            Step::Failed(reason) => (
                                if self.uninstall { tr("지우지 못했습니다", "Could not remove OCM") } else { tr("설치하지 못했습니다", "Could not install OCM") },
                                reason.clone(),
                                String::new(),
                                true,
                            ),
                            Step::Removed(left) if left.is_empty() => (
                                tr("OCM을 지웠습니다", "OCM was removed"),
                                tr("대화 기록 폴더는 그대로 있습니다", "Your chat history folder is still there").to_owned(),
                                String::new(),
                                false,
                            ),
                            Step::Removed(left) => (
                                tr("일부를 지우지 못했습니다", "Some files could not be removed"),
                                trf!("{} · OCM을 끄고 다시 해 보세요", "{} · Close OCM and try again", left.join(", ")),
                                String::new(),
                                true,
                            ),
                            _ => unreachable!(),
                        };
                        let top = middle - 100.0;
                        let mut y = top + text(Pos2::new(left, top), title, FontId::new(40.0, brand::heavy()), ink()) + 10.0;
                        y += text(
                            Pos2::new(left + 2.0, y),
                            &first,
                            FontId::proportional(15.0),
                            if warn { brand::hex(theme::PINK) } else { dim() },
                        ) + 8.0;
                        if !second.is_empty() {
                            y += text(Pos2::new(left + 2.0, y), &second, FontId::proportional(13.0), faint());
                        }
                        let at = Pos2::new(left, y + 36.0);
                        match &self.step {
                            Step::Done => {
                                let open = pill(ui, at, tr("OCM 켜기", "Open OCM"), true);
                                if open.clicked() {
                                    let _ = ocm::open_native(PathBuf::from(self.folder.trim()).join(setup::MAIN));
                                    self.close(ctx);
                                }
                                if pill(ui, Pos2::new(open.rect.right() + 10.0, at.y), tr("닫기", "Close"), false).clicked() {
                                    self.close(ctx);
                                }
                            }
                            Step::Failed(_) => {
                                let retry = pill(ui, at, tr("다시 시도", "Try again"), true);
                                if retry.clicked() {
                                    self.step = Step::Ready;
                                }
                                if pill(ui, Pos2::new(retry.rect.right() + 10.0, at.y), tr("닫기", "Close"), false).clicked() {
                                    self.close(ctx);
                                }
                            }
                            _ => {
                                if pill(ui, at, tr("닫기", "Close"), true).clicked() {
                                    self.close(ctx);
                                }
                            }
                        }
                    }
                }
            });
    }
}

/// `--pack <만들 파일> <이름=경로>...`: 이 프로그램 뒤에 설치할 파일을 붙여 배포용 설치 관리자를 만든다.
fn pack(args: &[String]) -> ocm::Result<()> {
    let out = args.first().ok_or(tr("만들 파일 이름이 필요합니다.", "An output file name is required."))?;
    let files = args[1..]
        .iter()
        .map(|item| {
            let (name, path) = item.split_once('=').ok_or(tr("이름=경로 꼴로 적어 주세요.", "Write each file as name=path."))?;
            Ok((name.to_owned(), PathBuf::from(path)))
        })
        .collect::<ocm::Result<Vec<_>>>()?;
    setup::build(&std::env::current_exe()?, &PathBuf::from(out), &files)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ocm::lang::set(ocm::lang::choose(None, &setup::default_folder()));
    if args.first().is_some_and(|flag| flag == "--pack") {
        if let Err(error) = pack(&args[1..]) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    // `--extract-to <폴더>`: 바로가기와 앱 목록은 건드리지 않고 파일만 푼다.
    if let [flag, folder] = args.as_slice() {
        if flag == "--extract-to" {
            let plan = setup::Plan {
                folder: PathBuf::from(folder),
                desktop: false,
                menu: false,
                system: false,
                language: ocm::lang::code().into(),
            };
            let result = std::env::current_exe()
                .map_err(Into::into)
                .and_then(|source| setup::install(&source, &plan, VERSION, |_, _| {}));
            std::process::exit(i32::from(result.is_err()));
        }
    }
    // 화면을 찍어 확인할 때는 OCM_LANG으로 언어를 정한다.
    let wanted = std::env::var("OCM_LANG").ok();
    ocm::lang::set(ocm::lang::choose(wanted.as_deref(), &setup::default_folder()));
    let uninstall = args.iter().any(|flag| flag == "--uninstall");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_resizable(false)
            .with_icon(brand::icon())
            .with_transparent(true)
            .with_active(std::env::var_os("OCM_NO_FOCUS").is_none())
            .with_inner_size(SIZE),
        centered: true,
        ..Default::default()
    };
    let _ = eframe::run_native(
        if uninstall { tr("OCM 제거", "Uninstall OCM") } else { tr("OCM 설치", "OCM Setup") },
        options,
        Box::new(move |context| Ok(Box::new(App::new(&context.egui_ctx, uninstall)))),
    );
}
