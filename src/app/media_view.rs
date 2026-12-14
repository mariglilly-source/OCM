use super::*;

pub(super) fn paste_released(ctx: &Context) -> bool {
    // egui-winit converts the press to a text-paste event but forwards the key release.
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event,
                egui::Event::Key { key: egui::Key::V, pressed: false, modifiers, .. }
                if modifiers.ctrl && !modifiers.alt && !modifiers.shift
            )
        })
    })
}

impl Desktop {
    pub(super) fn add_files(&mut self, room: &str, paths: Vec<PathBuf>) {
        let mut error = None;
        for path in paths {
            let files = self.attachments.entry(room.into()).or_default();
            if files
                .iter()
                .any(|file| matches!(file, Attachment::File(old) if old == &path))
            {
                continue;
            }
            if files.len() >= media::MAX_ATTACHMENTS {
                error = Some(tr("첨부 파일은 한 번에 최대 8개까지 보낼 수 있습니다.", "You can attach up to 8 files at a time."));
                break;
            }
            if path.is_file() {
                files.push(Attachment::File(path));
            } else {
                error = Some(tr("첨부할 파일을 선택해 주세요. 폴더는 @로 참조할 수 있습니다.", "Choose files to attach. Folders can be referenced with @."));
            }
        }
        if let Some(error) = error {
            self.error(error);
        }
    }

    pub(super) fn attach_clipboard(&mut self, room: &str, report_empty: bool) {
        // 탐색기에서 복사한 파일(CF_HDROP)은 파일 첨부로 붙인다.
        if let Ok(paths) = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get().file_list()) {
            if !paths.is_empty() {
                let (folders, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| path.is_dir());
                self.add_files(room, files);
                if !folders.is_empty() {
                    for folder in folders {
                        if !self.draft.is_empty() && !self.draft.ends_with(char::is_whitespace) {
                            self.draft.push(' ');
                        }
                        self.draft.push_str(&format!("@\"{}\" ", folder.display()));
                    }
                    self.notice(tr("폴더는 @ 참조로 넣었습니다.", "Folders were added as @ references."));
                }
                return;
            }
        }
        let image = arboard::Clipboard::new().and_then(|mut clipboard| {
            if !report_empty && clipboard.get_text().is_ok_and(|text| !text.is_empty()) {
                return Err(arboard::Error::ContentNotAvailable);
            }
            clipboard.get_image()
        });
        match image {
            Ok(image) => {
                let files = self.attachments.entry(room.into()).or_default();
                let dimensions = (u32::try_from(image.width), u32::try_from(image.height));
                if files.len() >= media::MAX_ATTACHMENTS {
                    self.error(tr("첨부 파일은 한 번에 최대 8개까지 보낼 수 있습니다.", "You can attach up to 8 files at a time."));
                } else if image.bytes.len() > 64 * 1024 * 1024 {
                    self.error(tr("클립보드 이미지가 너무 큽니다.", "The clipboard image is too large."));
                } else if let (Ok(width), Ok(height)) = dimensions {
                    if let Some(image) =
                        image::RgbaImage::from_raw(width, height, image.bytes.into_owned())
                    {
                        files.push(Attachment::Clipboard(image));
                    }
                }
            }
            Err(_) if report_empty => self.error(tr("클립보드에 이미지나 파일이 없습니다.", "The clipboard has no image or file.")),
            Err(_) => {}
        }
    }

    /// 첨부 썸네일. 같은 첨부는 한 번만 디코딩한다.
    fn thumbnail(&mut self, ctx: &Context, file: &Attachment) -> Option<Anim> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        match file {
            Attachment::File(path) => {
                path.hash(&mut hasher);
                fs::metadata(path).and_then(|meta| meta.modified()).ok().hash(&mut hasher);
            }
            Attachment::Clipboard(image) | Attachment::Marked { image, .. } => {
                image.dimensions().hash(&mut hasher);
                let raw = image.as_raw();
                raw[..raw.len().min(4096)].hash(&mut hasher);
                raw[raw.len().saturating_sub(4096)..].hash(&mut hasher);
            }
        }
        let key = hasher.finish();
        if let Some(anim) = self.thumbs.get(&key) {
            return Some(anim.clone());
        }
        let frames = match file {
            Attachment::File(path) if media::kind(path) == Kind::Image => {
                let gif = path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"));
                if gif {
                    media::gif_frames(path, 160, 120).ok().filter(|frames| !frames.is_empty())
                } else {
                    file.image().ok().map(|image| vec![(image::imageops::thumbnail(&image, 160.min(image.width()), 120.min(image.height())), 0)])
                }
            }
            Attachment::File(_) => None,
            _ => file.image().ok().map(|image| {
                let scale = (160.0 / image.width() as f32).min(120.0 / image.height() as f32).min(1.0);
                let (w, h) = (((image.width() as f32 * scale) as u32).max(1), ((image.height() as f32 * scale) as u32).max(1));
                vec![(image::imageops::thumbnail(&image, w, h), 0)]
            }),
        }?;
        if self.thumbs.len() > 64 {
            self.thumbs.clear();
        }
        let anim = Anim::new(ctx, &format!("thumb-{key}"), frames);
        self.thumbs.insert(key, anim.clone());
        Some(anim)
    }

    pub(super) fn attachment_strip(&mut self, ui: &mut Ui, room: &str, p: Palette) {
        let Some(files) = self.attachments.get(room).filter(|files| !files.is_empty()).cloned() else {
            return;
        };
        let mut remove = None;
        let mut mark = None;
        ScrollArea::horizontal()
            .id_salt("draft-attachments")
            .max_height(ui.available_height())
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (index, file) in files.iter().enumerate() {
                        let name = file.name();
                        let thumb = if file.is_image() { self.thumbnail(ui.ctx(), file) } else { None };
                        if let Some(anim) = thumb {
                            let (rect, response) = ui.allocate_exact_size(egui::vec2(78.0, 62.0), egui::Sense::click());
                            ui.painter().rect_filled(rect, 6.0, p.main);
                            let texture = anim.frame(ui.ctx());
                            let size = texture.size_vec2();
                            let scale = (rect.width() / size.x).min(rect.height() / size.y);
                            egui::Image::new(texture).corner_radius(4.0)
                                .paint_at(ui, egui::Rect::from_center_size(rect.center(), size * scale));
                            let hovered = response.hovered();
                            let close = egui::Rect::from_min_size(rect.right_top() + egui::vec2(-18.0, 2.0), egui::vec2(16.0, 16.0));
                            if hovered {
                                ui.painter().rect_filled(close, 8.0, Color32::from_black_alpha(190));
                                ui.painter().text(close.center(), Align2::CENTER_CENTER, "×", egui::FontId::proportional(12.0), Color32::WHITE);
                            }
                            let clicked_close = response.clicked() && response.interact_pointer_pos().is_some_and(|pos| close.contains(pos));
                            let response = response.on_hover_text(trf!("{name}\n누르면 마커로 표시할 수 있습니다", "{name}\nClick to mark it up"));
                            if clicked_close {
                                remove = Some(index);
                            } else if response.clicked() {
                                mark = Some(index);
                            }
                        } else if ui
                            .add(Button::new(format!("{}  ×", shorten(&name, 24))))
                            .on_hover_text(trf!("첨부에서 제거 · {name}", "Remove attachment · {name}"))
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    }
                });
            });
        if let Some(index) = remove {
            if let Some(files) = self.attachments.get_mut(room) {
                if index < files.len() {
                    files.remove(index);
                }
            }
        } else if let Some(index) = mark {
            self.open_markup(ui.ctx(), room, index);
        }
    }

    pub(super) fn start_preview(&mut self, ctx: &Context, link: &Link, output: Option<&Output>) {
        if self.preview_jobs.len() >= 4
            || self
                .preview_jobs
                .iter()
                .any(|(item, _)| item == &link.target)
        {
            return;
        }
        self.previews.remove(&link.target);
        let (tx, rx) = mpsc::channel();
        let request = link.target.clone();
        let kind = link.kind;
        let output = output.cloned();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let image = match output {
                Some(file) => file
                    .open_path()
                    .and_then(|path| media::preview_frames(&Target::Local(path), kind)),
                None => media::preview_frames(&request, kind),
            };
            let _ = tx.send(image);
            ctx.request_repaint();
        });
        self.preview_jobs.push((link.target.clone(), rx));
    }

    pub(super) fn poll_previews(&mut self, ctx: &Context) {
        self.preview_jobs.retain(|(target, rx)| {
            let result = match rx.try_recv() {
                Ok(Ok(frames)) if !frames.is_empty() => PreviewImage::Ready(
                    Anim::new(ctx, &target.address(), frames),
                    ctx.cumulative_frame_nr(),
                ),
                Ok(Ok(_)) | Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => PreviewImage::Failed,
                Err(mpsc::TryRecvError::Empty) => return true,
            };
            self.previews.insert(target.clone(), result);
            false
        });
        while self
            .previews
            .values()
            .filter(|value| matches!(value, PreviewImage::Ready(..)))
            .count()
            > 32
        {
            let oldest = self
                .previews
                .iter()
                .filter_map(|(target, value)| match value {
                    PreviewImage::Ready(_, used) => Some((target, *used)),
                    PreviewImage::Failed => None,
                })
                .min_by_key(|(_, used)| *used)
                .map(|(target, _)| target.clone());
            if let Some(target) = oldest {
                self.previews.remove(&target);
            }
        }
    }

    pub(super) fn render_link(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        link: &Link,
        output: Option<&Output>,
    ) {
        use workspace::{Icon, draw_icon, icon_button};
        let position = ui.next_widget_position().y;
        let visible = position < ui.clip_rect().bottom() && position + 265.0 > ui.clip_rect().top();
        let is_media = matches!(link.kind, Kind::Image | Kind::Video);
        let external_video = link.kind == Kind::Video && matches!(link.target, Target::Web(_));
        let has_stage = is_media && !external_video;
        let requires_click = link.target.preview_on_request();
        if visible && has_stage && !requires_click && !self.previews.contains_key(&link.target) {
            self.start_preview(ui.ctx(), link, output);
        }
        let texture = self
            .previews
            .get_mut(&link.target)
            .and_then(|preview| match preview {
                PreviewImage::Ready(anim, used) => {
                    if visible {
                        *used = ui.ctx().cumulative_frame_nr();
                    }
                    Some(anim.clone())
                }
                PreviewImage::Failed => None,
            });
        let address = link.target.address();
        // 끌어서 첨부하거나 오른쪽 클릭 메뉴에 쓸 실제 파일 위치.
        let file_path = match (output, &link.target) {
            (Some(file), _) => file.open_path().ok(),
            (None, Target::Local(path)) => Some(path.clone()),
            _ => None,
        };
        let width = ui
            .available_width()
            .min(if has_stage { 420.0 } else { 346.0 });
        let local = matches!(link.target, Target::Local(_));
        let (action, hint) = match (local, link.kind) {
            (true, Kind::Video) => (Icon::Play, tr("플레이어에서 재생", "Play in player")),
            (false, Kind::Video) => (Icon::Play, tr("브라우저에서 재생", "Play in browser")),
            (false, _) => (Icon::Open, tr("브라우저에서 열기", "Open in browser")),
            (true, _) => (Icon::Open, tr("열기", "Open")),
        };
        ui.add_space(2.0);
        Frame::new()
            .fill(p.surface)
            .corner_radius(12.0)
            .stroke(Stroke::new(1.0_f32, p.line))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width((width - 18.0).max(1.0));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let (symbol, _) =
                        ui.allocate_exact_size(egui::vec2(22.0, 30.0), egui::Sense::hover());
                    let glyph = match link.kind {
                        Kind::Image => Icon::Photo,
                        Kind::Video => Icon::Play,
                        Kind::Web => Icon::Open,
                        Kind::File => Icon::File,
                    };
                    draw_icon(ui.painter(), symbol.center(), glyph, p.muted);
                    let actions_width = if local { 96.0 } else { 64.0 };
                    let (title, response) = ui.allocate_exact_size(
                        egui::vec2((ui.available_width() - actions_width).max(1.0), 30.0),
                        if local { egui::Sense::click_and_drag() } else { egui::Sense::hover() },
                    );
                    if response.clicked() {
                        self.preview_link(ui.ctx(), link, output);
                    }
                    if let Some(path) = &file_path {
                        self.file_actions(ui.ctx(), &response, path);
                    }
                    let response = if local {
                        response.on_hover_cursor(egui::CursorIcon::PointingHand)
                    } else {
                        response
                    };
                    response.on_hover_text(format!("{}\n{address}", link.caption));
                    workspace::single_line(ui, title, &link.caption, 12.8, p.ink);
                    if icon_button(ui, p, action, hint, [30.0, 30.0], false).clicked() {
                        self.open_link(link, output);
                    }
                    if let Target::Local(path) = &link.target {
                        if icon_button(ui, p, Icon::Folder, tr("탐색기에서 보기", "Show in File Explorer"), [30.0, 30.0], false)
                            .clicked()
                        {
                            let result = match output {
                                Some(file) => {
                                    file.open_path().and_then(|path| media::reveal(&path))
                                }
                                None => media::reveal(path),
                            };
                            if let Err(error) = result {
                                self.error(error);
                            }
                        }
                    }
                    let copy = if local {
                        tr("경로 복사", "Copy path")
                    } else {
                        tr("주소 복사", "Copy address")
                    };
                    if icon_button(ui, p, Icon::Copy, copy, [30.0, 30.0], false).clicked() {
                        ui.ctx().copy_text(address);
                        self.notice(tr("클립보드에 복사했습니다.", "Copied to the clipboard."));
                    }
                });
                if let Some(anim) = &texture {
                    let size = anim.size();
                    let scale = (ui.available_width() / size.x).min(222.0 / size.y).min(1.0);
                    let image_size = size * scale;
                    let (stage, hit) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), image_size.y.max(76.0)),
                        if local { egui::Sense::click_and_drag() } else { egui::Sense::click() },
                    );
                    if let Some(path) = &file_path {
                        self.file_actions(ui.ctx(), &hit, path);
                    }
                    ui.painter().rect_filled(stage, 5.0, p.main);
                    let media_rect = egui::Rect::from_center_size(stage.center(), image_size);
                    let frame = if visible { anim.frame(ui.ctx()) } else { &anim.frames[0].0 };
                    egui::Image::new(frame)
                        .corner_radius(5.0)
                        .paint_at(ui, media_rect);
                    if link.kind == Kind::Video {
                        let play = egui::Rect::from_center_size(stage.center(), Vec2::splat(32.0));
                        ui.painter()
                            .rect_filled(play, 16.0, Color32::from_black_alpha(186));
                        draw_icon(ui.painter(), play.center(), Icon::Play, Color32::WHITE);
                    }
                    let title = if local { tr("누르면 오른쪽에서 미리보기 · 끌어서 입력창에 놓으면 첨부", "Click to preview on the right · drag to the input box to attach") } else { hint };
                    if hit.on_hover_text(title).clicked() {
                        if local {
                            self.preview_link(ui.ctx(), link, output);
                        } else {
                            self.open_link(link, output);
                        }
                    }
                } else if has_stage {
                    let pending = self
                        .preview_jobs
                        .iter()
                        .any(|(item, _)| item == &link.target);
                    let failed =
                        matches!(self.previews.get(&link.target), Some(PreviewImage::Failed));
                    ui.vertical_centered(|ui| {
                        if pending {
                            ui.label(RichText::new(tr("미리보기 불러오는 중", "Loading preview")).small().color(p.muted));
                        } else if (requires_click || failed)
                            && ui
                                .add(
                                    Button::new(if failed {
                                        tr("미리보기 다시 시도", "Retry preview")
                                    } else {
                                        tr("미리보기 불러오기", "Load preview")
                                    })
                                    .frame(false),
                                )
                                .clicked()
                        {
                            self.start_preview(ui.ctx(), link, output);
                        }
                    });
                }
            });
    }

    /// 내 PC의 파일이면 오른쪽 미리보기 탭으로 연다.
    fn preview_link(&mut self, ctx: &Context, link: &Link, output: Option<&Output>) {
        let path = match (output, &link.target) {
            (Some(file), _) => file.open_path(),
            (None, Target::Local(path)) => Ok(path.clone()),
            _ => return,
        };
        match path {
            Ok(path) if path.is_dir() => {
                if let Err(error) = media::open_local(&path) {
                    self.error(error);
                }
            }
            Ok(path) => self.open_preview(ctx, &path),
            Err(error) => self.error(error),
        }
    }

    fn open_link(&mut self, link: &Link, output: Option<&Output>) {
        if let Some(file) = output {
            self.show_file(file);
        } else if let Err(error) = link.target.open() {
            self.error(error);
        }
    }
}
