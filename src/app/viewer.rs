//! 오른쪽 미리보기 패널. 결과 파일을 탭으로 열어 그 자리에서 본다.

use super::*;
use ocm::preview::{self, Doc};
use std::{io::Read, process::Stdio, sync::mpsc::SyncSender};

/// 한 번에 열어 둘 수 있는 미리보기 탭 수.
pub(super) const MAX_TABS: usize = 10;
const STRIP: f32 = 40.0;

enum Body {
    Loading(Receiver<Result<Doc>>),
    Image(Anim),
    Pages(Vec<egui::TextureHandle>, usize),
    Slides {
        cover: Option<egui::TextureHandle>,
        slides: Vec<Vec<String>>,
    },
    Text(String, bool),
    Media(Player),
    Other,
    Failed(String),
}

pub(super) struct Tab {
    pub(super) path: PathBuf,
    title: String,
    body: Body,
    /// 이미지를 볼 때 좌우 방향키로 넘겨 볼 같은 폴더의 이미지들. 처음 볼 때 한 번 읽는다.
    album: Option<Arc<Vec<PathBuf>>>,
}

/// 같은 폴더의 이미지를 이름 순서로. 숫자는 크기대로 세어 `2`가 `10`보다 앞에 온다.
pub(super) fn album(path: &Path) -> Vec<PathBuf> {
    let Some(folder) = path.parent() else { return vec![path.to_owned()] };
    let mut found: Vec<PathBuf> = fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .take(5_000)
                .map(|entry| entry.path())
                .filter(|item| media::kind(item) == Kind::Image && item.is_file())
                .collect()
        })
        .unwrap_or_default();
    let key = |item: &PathBuf| {
        let name = media::file_name(item).to_lowercase();
        let mut parts: Vec<(u8, u64, String)> = Vec::new();
        let mut rest = name.as_str();
        while !rest.is_empty() {
            let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            if digits > 0 {
                parts.push((0, rest[..digits].parse().unwrap_or(u64::MAX), String::new()));
                rest = &rest[digits..];
            } else {
                let end = rest.find(|c: char| c.is_ascii_digit()).unwrap_or(rest.len());
                parts.push((1, 0, rest[..end].to_owned()));
                rest = &rest[end..];
            }
        }
        parts
    };
    found.sort_by_cached_key(key);
    if !found.iter().any(|item| item == path) {
        found.push(path.to_owned());
    }
    found
}

/// 파일을 다른 스레드에서 읽기 시작한다.
fn load(ctx: &Context, cache: PathBuf, path: PathBuf) -> Receiver<Result<Doc>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    thread::spawn(move || {
        let _ = fs::create_dir_all(&cache);
        let _ = tx.send(preview::load(&path, &cache));
        ctx.request_repaint();
    });
    rx
}

#[derive(Default)]
pub(super) struct Viewer {
    pub(super) tabs: Vec<Tab>,
    /// 보고 있는 탭. 없으면 방 정보.
    pub(super) active: Option<usize>,
}

struct Live {
    started: Instant,
    from: f32,
    audio: Option<Child>,
    video: Option<Child>,
    frames: Option<Receiver<Vec<u8>>>,
}

impl Drop for Live {
    fn drop(&mut self) {
        for child in [&mut self.audio, &mut self.video].into_iter().flatten() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// FFmpeg으로 장면을 받아 그리고, 소리는 ffplay에 맡기는 재생기.
struct Player {
    path: PathBuf,
    duration: f32,
    video: Option<(u32, u32)>,
    picture: Option<egui::TextureHandle>,
    position: f32,
    live: Option<Live>,
    problem: Option<String>,
}

impl Player {
    fn position(&self) -> f32 {
        let at = match &self.live {
            Some(live) => live.from + live.started.elapsed().as_secs_f32(),
            None => self.position,
        };
        if self.duration > 0.0 { at.min(self.duration) } else { at }
    }

    fn pause(&mut self) {
        if self.live.is_some() {
            self.position = self.position();
            self.live = None;
        }
    }

    fn play(&mut self, ctx: &Context) {
        self.live = None;
        if self.duration > 0.0 && self.position >= self.duration - 0.05 {
            self.position = 0.0;
        }
        let from = format!("{:.2}", self.position);
        let audio = preview::tool("ffplay").and_then(|ffplay| {
            let mut command = Command::new(ffplay);
            command
                .args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-ss", &from])
                .arg(&self.path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            ocm::quiet(&mut command).spawn().ok()
        });
        let mut video = None;
        let mut frames = None;
        if let (Some((width, height)), Some(ffmpeg)) = (self.video, preview::tool("ffmpeg")) {
            let mut command = Command::new(ffmpeg);
            command
                .args(["-nostdin", "-v", "error", "-re", "-ss", &from, "-i"])
                .arg(&self.path)
                .args(["-an", "-sn", "-vf"])
                .arg(format!("fps=24,scale={width}:{height}"))
                .args(["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if let Ok(mut child) = ocm::quiet(&mut command).spawn() {
                if let Some(mut pipe) = child.stdout.take() {
                    let (tx, rx): (SyncSender<Vec<u8>>, _) = mpsc::sync_channel(2);
                    let ctx = ctx.clone();
                    let size = (width * height * 4) as usize;
                    thread::spawn(move || {
                        loop {
                            let mut frame = vec![0; size];
                            if pipe.read_exact(&mut frame).is_err() || tx.send(frame).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                        }
                    });
                    frames = Some(rx);
                }
                video = Some(child);
            }
        }
        if audio.is_none() && video.is_none() {
            self.problem = Some(tr("FFmpeg(ffplay)을 찾지 못해 재생할 수 없습니다", "FFmpeg (ffplay) was not found, so this cannot be played").into());
            return;
        }
        self.problem = None;
        self.live = Some(Live {
            started: Instant::now(),
            from: self.position,
            audio,
            video,
            frames,
        });
    }

    fn seek(&mut self, ctx: &Context, to: f32) {
        let playing = self.live.is_some();
        self.live = None;
        self.position = to.clamp(0.0, self.duration.max(0.0));
        if playing {
            self.play(ctx);
        }
    }

    /// 새 장면을 받아 그림을 바꾸고, 끝에 닿으면 멈춘다.
    fn tick(&mut self, ctx: &Context) {
        let Some(live) = &self.live else {
            return;
        };
        if let (Some(rx), Some((width, height))) = (&live.frames, self.video) {
            if let Some(frame) = rx.try_iter().last() {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [width as usize, height as usize],
                    &frame,
                );
                match &mut self.picture {
                    Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                    None => {
                        self.picture = Some(ctx.load_texture(
                            format!("player-{}", self.path.display()),
                            image,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
            }
        }
        if self.duration > 0.0 && self.position() >= self.duration {
            self.live = None;
            self.position = 0.0;
        }
        ctx.request_repaint_after(Duration::from_millis(40));
    }
}

fn clock(seconds: f32) -> String {
    let total = seconds.max(0.0) as u32;
    format!("{}:{:02}", total / 60, total % 60)
}

fn texture(ctx: &Context, name: String, image: image::RgbaImage) -> egui::TextureHandle {
    let size = [image.width() as usize, image.height() as usize];
    ctx.load_texture(
        name,
        egui::ColorImage::from_rgba_unmultiplied(size, &image),
        egui::TextureOptions::LINEAR,
    )
}

/// 그림을 주어진 폭에 맞춰 한 장 그린다.
fn fitted(ui: &mut Ui, image: &egui::TextureHandle, limit: Vec2) -> egui::Response {
    let size = image.size_vec2();
    let scale = (limit.x / size.x).min(limit.y / size.y).min(1.0);
    ui.add(egui::Image::new(image).fit_to_exact_size(size * scale).corner_radius(6.0).sense(egui::Sense::click()))
}

impl Viewer {
    /// 보이지 않는 탭의 재생을 멈춘다.
    pub(super) fn quiet_except(&mut self, visible: Option<usize>) {
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if Some(index) != visible {
                if let Body::Media(player) = &mut tab.body {
                    player.pause();
                }
            }
        }
    }

    pub(super) fn close(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.active = match self.active {
            Some(active) if active > index => Some(active - 1),
            Some(active) if active == index => {
                if self.tabs.is_empty() { None } else { Some(index.min(self.tabs.len() - 1)) }
            }
            other => other,
        };
    }
}

impl Desktop {
    /// 파일을 미리보기 탭으로 연다. 이미 열려 있으면 그 탭으로 간다.
    pub(super) fn open_preview(&mut self, ctx: &Context, path: &Path) {
        let path = match usable_path(path) {
            Ok(path) if path.is_file() => path,
            _ => {
                self.error(tr("파일을 찾을 수 없습니다.", "File not found."));
                return;
            }
        };
        if !self.state.layout.details_open || self.state.layout.details_width < 440.0 {
            self.state.layout.details_open = true;
            self.state.layout.details_width = self.state.layout.details_width.max(480.0);
            self.save();
        }
        if let Some(index) = self.viewer.tabs.iter().position(|tab| tab.path == path) {
            self.viewer.active = Some(index);
            return;
        }
        if self.viewer.tabs.len() >= MAX_TABS {
            self.viewer.close(0);
            self.notice(trf!(
                "미리보기 탭은 {MAX_TABS}개까지 열립니다. 가장 먼저 연 탭을 닫았습니다.", "Up to {MAX_TABS} preview tabs can be open. The oldest tab was closed."
            ));
        }
        let rx = load(ctx, self.location.data.join("preview"), path.clone());
        self.viewer.tabs.push(Tab {
            title: media::file_name(&path),
            path,
            body: Body::Loading(rx),
            album: None,
        });
        self.viewer.active = Some(self.viewer.tabs.len() - 1);
    }

    fn finish_loading(&mut self, ctx: &Context) {
        for tab in &mut self.viewer.tabs {
            let Body::Loading(rx) = &tab.body else {
                continue;
            };
            let name = tab.path.display().to_string();
            tab.body = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => continue,
                Err(mpsc::TryRecvError::Disconnected) => Body::Failed(tr("읽는 중에 멈췄습니다", "Reading stopped partway").into()),
                Ok(Err(error)) => Body::Failed(error.to_string()),
                Ok(Ok(Doc::Frames(frames))) if frames.is_empty() => Body::Failed(tr("그림이 비어 있습니다", "The image is empty").into()),
                Ok(Ok(Doc::Frames(frames))) => Body::Image(Anim::new(ctx, &format!("view-{name}"), frames)),
                Ok(Ok(Doc::Pages(pages, total))) => Body::Pages(
                    pages
                        .into_iter()
                        .enumerate()
                        .map(|(index, page)| texture(ctx, format!("page-{index}-{name}"), page))
                        .collect(),
                    total,
                ),
                Ok(Ok(Doc::Slides { cover, slides })) => Body::Slides {
                    cover: cover.map(|image| texture(ctx, format!("cover-{name}"), image)),
                    slides,
                },
                Ok(Ok(Doc::Text(text, cut))) => Body::Text(text, cut),
                Ok(Ok(Doc::Media(info))) => Body::Media(Player {
                    path: tab.path.clone(),
                    duration: info.duration,
                    video: info.video,
                    picture: info.still.map(|image| texture(ctx, format!("still-{name}"), image)),
                    position: 0.0,
                    live: None,
                    problem: None,
                }),
                Ok(Ok(Doc::Other)) => Body::Other,
            };
            // 개발 확인용: `OCM_PREVIEW_PLAY`가 있으면 불러오자마자 재생한다.
            #[cfg(debug_assertions)]
            if let (Body::Media(player), true) = (&mut tab.body, std::env::var_os("OCM_PREVIEW_PLAY").is_some()) {
                player.play(ctx);
            }
        }
    }

    /// 방 정보와 미리보기 탭을 함께 담는 오른쪽 패널.
    pub(super) fn right_panel(&mut self, ctx: &Context, room: &Room, p: Palette, width: f32) {
        self.finish_loading(ctx);
        if self.viewer.active.is_some_and(|index| index >= self.viewer.tabs.len()) {
            self.viewer.active = None;
        }
        self.viewer.quiet_except(self.viewer.active);
        egui::SidePanel::right("room-info")
            .exact_width(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(p.rail))
            .show(ctx, |ui| {
                self.tab_strip(ui, p);
                let body = Frame::new().fill(p.main).inner_margin(Margin::same(16));
                body.show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    match self.viewer.active {
                        None => self.inspector_body(ui, room, p),
                        Some(index) => self.tab_body(ui, p, index),
                    }
                });
            });
    }

    fn tab_strip(&mut self, ui: &mut Ui, p: Palette) {
        let mut select = None;
        let mut close = None;
        ui.allocate_ui(egui::vec2(ui.available_width(), STRIP), |ui| {
            ScrollArea::horizontal()
                .id_salt("preview-tabs")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.add_space(8.0);
                        let titles: Vec<String> =
                            self.viewer.tabs.iter().map(|tab| tab.title.clone()).collect();
                        let entries = std::iter::once((None, tr("방 정보", "Chat info").to_owned()))
                            .chain(titles.into_iter().enumerate().map(|(index, title)| (Some(index), title)));
                        for (index, title) in entries {
                            let active = self.viewer.active == index;
                            let closable = index.is_some();
                            let font = egui::FontId::proportional(13.0);
                            let text_width = ui
                                .painter()
                                .layout_no_wrap(title.clone(), font.clone(), p.ink)
                                .size()
                                .x
                                .min(148.0);
                            let width = text_width + if closable { 44.0 } else { 24.0 };
                            let (slot, tab) = ui.allocate_exact_size(
                                egui::vec2(width, STRIP),
                                egui::Sense::click(),
                            );
                            let rect = slot.shrink2(egui::vec2(0.0, 6.0));
                            tab.widget_info(|| {
                                egui::WidgetInfo::selected(egui::WidgetType::Button, true, active, &title)
                            });
                            if active {
                                ui.painter().rect_filled(rect, 8.0, p.selection);
                            } else if tab.hovered() {
                                ui.painter().rect_filled(rect, 8.0, p.selection.gamma_multiply(0.6));
                            }
                            let text = egui::Rect::from_min_size(
                                rect.min + egui::vec2(12.0, 0.0),
                                egui::vec2(text_width, rect.height()),
                            );
                            workspace::single_line(ui, text, &title, 13.0, if active { p.ink } else { p.muted });
                            if let Some(index) = index {
                                let cross = egui::Rect::from_center_size(
                                    egui::pos2(rect.right() - 16.0, rect.center().y),
                                    Vec2::splat(20.0),
                                );
                                let button = ui
                                    .interact(cross, ui.id().with(("close-tab", index)), egui::Sense::click())
                                    .on_hover_text(tr("탭 닫기", "Close tab"));
                                button.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        true,
                                        trf!("{title} 탭 닫기", "Close tab {title}"),
                                    )
                                });
                                if button.hovered() {
                                    ui.painter().rect_filled(cross, 6.0, p.line);
                                }
                                let stroke = Stroke::new(
                                    1.3_f32,
                                    if button.hovered() || active { p.ink } else { p.muted },
                                );
                                let c = cross.center();
                                ui.painter().line_segment([c + egui::vec2(-3.5, -3.5), c + egui::vec2(3.5, 3.5)], stroke);
                                ui.painter().line_segment([c + egui::vec2(3.5, -3.5), c + egui::vec2(-3.5, 3.5)], stroke);
                                if button.clicked() || tab.middle_clicked() {
                                    close = Some(index);
                                } else if tab.clicked() {
                                    select = Some(Some(index));
                                }
                                tab.on_hover_text(self.viewer.tabs[index].path.display().to_string());
                            } else if tab.clicked() {
                                select = Some(None);
                            }
                        }
                        ui.add_space(8.0);
                    });
                });
        });
        if let Some(active) = select {
            self.viewer.active = active;
        }
        if let Some(index) = close {
            self.viewer.close(index);
        }
    }

    /// 보고 있는 이미지 탭을 같은 폴더의 앞(-1)이나 뒤(+1) 이미지로 바꾼다. 탭은 늘지 않는다.
    pub(super) fn step_image(&mut self, ctx: &Context, index: usize, step: isize) {
        let cache = self.location.data.join("preview");
        let Some(tab) = self.viewer.tabs.get_mut(index) else { return };
        let Some(album) = tab.album.clone() else { return };
        let Some(at) = album.iter().position(|item| *item == tab.path) else { return };
        let Some(next) = at.checked_add_signed(step).and_then(|to| album.get(to)) else { return };
        tab.path = next.clone();
        tab.title = media::file_name(next);
        tab.body = Body::Loading(load(ctx, cache, next.clone()));
    }

    fn tab_body(&mut self, ui: &mut Ui, p: Palette, index: usize) {
        use workspace::{Icon, icon_button};
        let path = self.viewer.tabs[index].path.clone();
        if media::kind(&path) == Kind::Image && self.viewer.tabs[index].album.is_none() {
            self.viewer.tabs[index].album = Some(Arc::new(album(&path)));
        }
        let pictures = self.viewer.tabs[index].album.clone().filter(|list| list.len() > 1);
        if let Some(list) = &pictures {
            let at = list.iter().position(|item| *item == path).unwrap_or(0);
            let mut step = 0;
            // 글을 쓰는 중이 아닐 때만 방향키로 넘긴다.
            if !ui.ctx().wants_keyboard_input() {
                ui.input(|input| {
                    if input.key_pressed(egui::Key::ArrowLeft) {
                        step = -1;
                    } else if input.key_pressed(egui::Key::ArrowRight) {
                        step = 1;
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ui.add_enabled(at > 0, Button::new("‹").min_size(egui::vec2(30.0, 26.0))).on_hover_text(tr("앞 이미지 (←)", "Previous image (←)")).clicked() {
                    step = -1;
                }
                ui.label(RichText::new(format!("{} / {}", at + 1, list.len())).size(12.0).color(p.muted));
                if ui.add_enabled(at + 1 < list.len(), Button::new("›").min_size(egui::vec2(30.0, 26.0))).on_hover_text(tr("다음 이미지 (→)", "Next image (→)")).clicked() {
                    step = 1;
                }
                ui.label(RichText::new(tr("같은 폴더의 이미지 · ←/→ 키로 넘기기", "Images in this folder · ←/→ to browse")).size(11.5).color(p.muted));
            });
            if step != 0 {
                self.step_image(ui.ctx(), index, step);
                ui.ctx().request_repaint();
            }
        }
        let path = self.viewer.tabs[index].path.clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let (line, hover) = ui.allocate_exact_size(
                egui::vec2((ui.available_width() - 100.0).max(1.0), 30.0),
                egui::Sense::hover(),
            );
            let folder = path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
            workspace::single_line(ui, line, &folder, 12.0, p.muted);
            hover.on_hover_text(path.display().to_string());
            if icon_button(ui, p, Icon::Open, tr("기본 앱으로 열기", "Open in default app"), [30.0, 30.0], false).clicked() {
                if let Err(error) = media::open_local(&path) {
                    self.error(error);
                }
            }
            if icon_button(ui, p, Icon::Folder, ocm::platform::show_in_folder(), [30.0, 30.0], false).clicked() {
                if let Err(error) = media::reveal(&path) {
                    self.error(error);
                }
            }
            if icon_button(ui, p, Icon::Copy, tr("경로 복사", "Copy path"), [30.0, 30.0], false).clicked() {
                ui.ctx().copy_text(path.display().to_string());
                self.notice(tr("클립보드에 복사했습니다.", "Copied to the clipboard."));
            }
        });
        ui.add_space(8.0);
        let note = |ui: &mut Ui, text: &str| {
            ui.label(RichText::new(text).size(12.0).color(p.muted));
        };
        let tab = &mut self.viewer.tabs[index];
        match &mut tab.body {
            Body::Loading(_) => {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(tr("불러오는 중", "Loading")).color(p.muted));
                });
                ui.ctx().request_repaint_after(Duration::from_millis(120));
            }
            Body::Failed(reason) => {
                ui.add_space(24.0);
                ui.label(tr("이 파일은 여기서 열지 못했습니다", "This file could not be opened here"));
                note(ui, reason);
            }
            Body::Other => {
                ui.add_space(24.0);
                ui.label(tr("미리볼 수 없는 형식입니다", "This format has no preview"));
                note(ui, tr("위의 버튼으로 기본 앱에서 열 수 있습니다", "Use the buttons above to open it in the default app"));
            }
            Body::Image(anim) => {
                let limit = ui.available_size();
                let frame = anim.frame(ui.ctx()).clone();
                let shown = ScrollArea::both().id_salt(("view", index)).show(ui, |ui| {
                    ui.vertical_centered(|ui| fitted(ui, &frame, limit)).inner
                });
                let path = self.viewer.tabs[index].path.clone();
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.image_menu(&shown.inner, &name, Some(&path), &|| Ok(image::open(&path)?.to_rgba8()));
            }
            Body::Pages(pages, total) => {
                let width = ui.available_width() - 12.0;
                ScrollArea::vertical()
                    .id_salt(("view", index))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 12.0;
                        for page in pages.iter() {
                            fitted(ui, page, egui::vec2(width, f32::INFINITY));
                        }
                        if *total > pages.len() {
                            note(ui, &trf!("{total}쪽 가운데 앞의 {}쪽만 보여 줍니다", "Showing the first {} of {total} pages", pages.len()));
                        }
                    });
            }
            Body::Slides { cover, slides } => {
                let width = ui.available_width() - 12.0;
                ScrollArea::vertical()
                    .id_salt(("view", index))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(cover) = cover {
                            fitted(ui, cover, egui::vec2(width, 320.0));
                            ui.add_space(8.0);
                        }
                        note(ui, tr("슬라이드의 글만 보여 줍니다. 배치와 그림은 PowerPoint에서 확인하세요", "Only the text of the slides is shown. Use PowerPoint to see layout and images"));
                        for (number, lines) in slides.iter().enumerate() {
                            ui.add_space(16.0);
                            note(ui, &trf!("슬라이드 {}", "Slide {}", number + 1));
                            ui.add_space(2.0);
                            for (order, line) in lines.iter().enumerate() {
                                let text = RichText::new(line);
                                ui.label(if order == 0 { text.family(bold()).size(15.0) } else { text });
                            }
                            if lines.is_empty() {
                                note(ui, tr("글 없음", "No text"));
                            }
                        }
                    });
            }
            Body::Text(text, cut) => {
                ScrollArea::both()
                    .id_salt(("view", index))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(text.as_str()).monospace().size(12.5))
                                .wrap_mode(egui::TextWrapMode::Extend)
                                .selectable(true),
                        );
                        if *cut {
                            ui.add_space(8.0);
                            note(ui, tr("파일이 길어 앞부분만 보여 줍니다", "The file is long, so only the beginning is shown"));
                        }
                    });
            }
            Body::Media(player) => {
                let ctx = ui.ctx().clone();
                player.tick(&ctx);
                // 소리 파일은 파형만 있으므로 무대를 낮게 잡는다.
                let tallest = if player.video.is_some() { 520.0 } else { 168.0 };
                let stage_height = (ui.available_height() - 72.0).clamp(80.0, tallest);
                let (stage, hit) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), stage_height),
                    egui::Sense::click(),
                );
                ui.painter().rect_filled(stage, 10.0, p.rail);
                if let Some(picture) = &player.picture {
                    let size = picture.size_vec2();
                    let scale = (stage.width() / size.x).min(stage.height() / size.y).min(1.6);
                    egui::Image::new(picture)
                        .corner_radius(8.0)
                        .paint_at(ui, egui::Rect::from_center_size(stage.center(), size * scale));
                }
                let playing = player.live.is_some();
                if hit.clicked() {
                    if playing { player.pause() } else { player.play(&ctx) }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let label = if playing { tr("일시 정지", "Pause") } else { tr("재생", "Play") };
                    let icon = if playing { Icon::Stop } else { Icon::Play };
                    if icon_button(ui, p, icon, label, [36.0, 32.0], false).clicked() {
                        if playing { player.pause() } else { player.play(&ctx) }
                    }
                    let now = player.position();
                    let (bar, drag) = ui.allocate_exact_size(
                        egui::vec2((ui.available_width() - 96.0).max(40.0), 32.0),
                        egui::Sense::click_and_drag(),
                    );
                    let track = egui::Rect::from_center_size(bar.center(), egui::vec2(bar.width(), 4.0));
                    ui.painter().rect_filled(track, 2.0, p.line);
                    if player.duration > 0.0 {
                        let mut done = track;
                        done.set_width(track.width() * (now / player.duration).clamp(0.0, 1.0));
                        ui.painter().rect_filled(done, 2.0, p.action);
                        ui.painter().circle_filled(done.right_center(), 5.0, p.ink);
                        if let Some(pointer) = drag.interact_pointer_pos().filter(|_| drag.clicked() || drag.drag_stopped()) {
                            let to = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
                            player.seek(&ctx, to * player.duration);
                        }
                    }
                    ui.label(
                        RichText::new(format!("{} / {}", clock(now), clock(player.duration)))
                            .size(12.0)
                            .color(p.muted),
                    );
                });
                if let Some(problem) = &player.problem {
                    note(ui, problem);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_walk_the_images_of_one_folder_in_name_order() {
        let folder = std::env::temp_dir().join(format!("ocm-album-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        for name in ["shot10.png", "shot2.png", "shot1.png", "notes.txt"] {
            fs::write(folder.join(name), b"x").unwrap();
        }
        let names: Vec<String> = album(&folder.join("shot2.png")).iter().map(|item| media::file_name(item)).collect();
        assert_eq!(names, ["shot1.png", "shot2.png", "shot10.png"]);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn each_chat_keeps_its_own_preview_tabs() {
        let (ctx, mut app) = super::super::layout_tests::app_with_long_room();
        let first = app.room().unwrap().id.clone();
        let other = Room::new("다른 방".into(), std::env::temp_dir());
        let second = other.id.clone();
        app.state.rooms.push(other);
        let folder = std::env::temp_dir().join(format!("ocm-own-tabs-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("note.txt");
        fs::write(&file, "내용").unwrap();
        app.open_preview(&ctx, &file);
        assert_eq!(app.viewer.tabs.len(), 1);
        app.select(second);
        assert!(app.viewer.tabs.is_empty() && app.viewer.active.is_none());
        app.select(first);
        assert_eq!(app.viewer.tabs.len(), 1);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn preview_tabs_stop_at_ten_and_close_one_by_one() {
        let (ctx, mut app) = super::super::layout_tests::app_with_long_room();
        let folder = std::env::temp_dir().join(format!("ocm-tabs-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        for number in 0..12 {
            let file = folder.join(format!("note-{number}.txt"));
            fs::write(&file, "내용").unwrap();
            app.open_preview(&ctx, &file);
        }
        assert_eq!(app.viewer.tabs.len(), MAX_TABS);
        assert_eq!(app.viewer.tabs[0].title, "note-2.txt");
        assert_eq!(app.viewer.active, Some(MAX_TABS - 1));
        app.open_preview(&ctx, &folder.join("note-5.txt"));
        assert_eq!(app.viewer.tabs.len(), MAX_TABS);
        assert_eq!(app.viewer.active, Some(3));
        app.viewer.close(3);
        assert_eq!(app.viewer.tabs.len(), MAX_TABS - 1);
        assert!(app.viewer.tabs.iter().all(|tab| tab.title != "note-5.txt"));
        assert!(app.state.layout.details_open);
    }
}
