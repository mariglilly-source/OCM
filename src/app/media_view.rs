use super::*;

/// 그림을 크게 보여 줄 링크인지: 이미지와 내 PC의 영상.
fn has_stage(link: &Link) -> bool {
    matches!(link.kind, Kind::Image | Kind::Video) && !(link.kind == Kind::Video && matches!(link.target, Target::Web(_)))
}

pub(super) fn paste_released(ctx: &Context) -> bool {
    // egui-winit converts the press to a text-paste event but forwards the key release.
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event,
                egui::Event::Key { key: egui::Key::V, pressed: false, modifiers, .. }
                if modifiers.command && !modifiers.alt && !modifiers.shift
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
                            let source = match file {
                                Attachment::File(path) => Some(path.as_path()),
                                _ => None,
                            };
                            self.image_menu(&response, &name, source, &|| file.image());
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

    /// 메시지에 딸린 파일·폴더·주소를 카드로 늘어놓는다. 빈 가로 공간을 써서 세로 길이를 줄인다.
    /// 이미지와 영상은 그림이 보이는 큰 카드, 나머지는 이름과 위치만 보이는 작은 카드다.
    pub(super) fn link_cards(&mut self, ui: &mut Ui, p: Palette, items: Vec<(Link, Option<Output>)>) {
        const GAP: f32 = 8.0;
        let (pictures, files): (Vec<_>, Vec<_>) = items.into_iter().partition(|(link, _)| has_stage(link));
        let full = ui.available_width();
        for (group, widest, height) in [(pictures, 236.0, 176.0), (files, 280.0, 54.0)] {
            if group.is_empty() {
                continue;
            }
            let columns = (((full + GAP) / (widest + GAP)).ceil() as usize).max(1);
            let width = ((full - GAP * (columns - 1) as f32) / columns as f32).min(widest).max(120.0);
            ui.add_space(4.0);
            for row in group.chunks(columns) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    for (link, output) in row {
                        self.link_card(ui, p, link, output.as_ref(), egui::vec2(width, height));
                    }
                });
                ui.add_space(GAP - ui.spacing().item_spacing.y);
            }
        }
    }

    fn link_card(&mut self, ui: &mut Ui, p: Palette, link: &Link, output: Option<&Output>, size: Vec2) {
        use workspace::{Icon, draw_icon, icon_button};
        let local = matches!(link.target, Target::Local(_));
        let (rect, response) =
            ui.allocate_exact_size(size, if local { egui::Sense::click_and_drag() } else { egui::Sense::click() });
        if !ui.is_rect_visible(rect) {
            return;
        }
        // 그릴 때마다 디스크를 묻지 않도록 기억해 둔 값을 쓴다. 누를 때는 다시 확인한다.
        let file_path = match (output, &link.target) {
            (Some(file), _) => (self.path_kind(&file.path) == Some(false)).then(|| file.path.clone()),
            (None, Target::Local(path)) => Some(path.clone()),
            _ => None,
        };
        let folder = match &file_path {
            Some(path) => self.path_kind(path) == Some(true),
            None => false,
        };
        let pointer = ui.rect_contains_pointer(rect);
        let painter = ui.painter().clone();
        painter.rect(
            rect,
            10.0,
            p.surface,
            Stroke::new(1.0_f32, if pointer { p.muted } else { p.line }),
            egui::StrokeKind::Inside,
        );
        let stage = has_stage(link);
        let requires_click = link.target.preview_on_request();
        let mut text_top = rect.top() + 9.0;
        let text_left;
        if stage {
            let picture = egui::Rect::from_min_max(rect.min + egui::vec2(6.0, 6.0), egui::pos2(rect.right() - 6.0, rect.bottom() - 46.0));
            painter.rect_filled(picture, 6.0, p.main);
            if !requires_click && !self.previews.contains_key(&link.target) {
                self.start_preview(ui.ctx(), link, output);
            }
            let note = match self.previews.get_mut(&link.target) {
                Some(PreviewImage::Ready(anim, used)) => {
                    *used = ui.ctx().cumulative_frame_nr();
                    let image = anim.size();
                    let scale = (picture.width() / image.x).min(picture.height() / image.y).min(2.0);
                    egui::Image::new(anim.frame(ui.ctx()))
                        .corner_radius(4.0)
                        .paint_at(ui, egui::Rect::from_center_size(picture.center(), image * scale));
                    None
                }
                Some(PreviewImage::Failed) => Some(tr("미리보기를 만들지 못했습니다", "No preview")),
                None if self.preview_jobs.iter().any(|(item, _)| item == &link.target) => {
                    Some(tr("불러오는 중", "Loading"))
                }
                None => Some(tr("눌러서 미리보기", "Click to preview")),
            };
            if let Some(note) = note {
                painter.text(picture.center(), Align2::CENTER_CENTER, note, egui::FontId::proportional(11.5), p.muted);
            }
            if link.kind == Kind::Video {
                let play = egui::Rect::from_center_size(picture.center(), Vec2::splat(32.0));
                painter.rect_filled(play, 16.0, Color32::from_black_alpha(186));
                draw_icon(&painter, play.center(), Icon::Play, Color32::WHITE);
            }
            text_top = picture.bottom() + 5.0;
            text_left = rect.left() + 8.0;
        } else {
            let glyph = match link.kind {
                _ if folder => Icon::Folder,
                Kind::Web => Icon::Open,
                Kind::Image => Icon::Photo,
                _ => Icon::File,
            };
            draw_icon(&painter, egui::pos2(rect.left() + 20.0, rect.center().y), glyph, p.muted);
            text_left = rect.left() + 36.0;
        }
        // 마우스를 올리면 오른쪽 위에 폴더 열기·경로 복사 단추가 나온다.
        let buttons = if local { 2.0 } else { 1.0 } * 28.0;
        let text_right = rect.right() - if pointer && !stage { buttons + 8.0 } else { 10.0 };
        let name = egui::Rect::from_min_max(egui::pos2(text_left, text_top), egui::pos2(text_right, text_top + 18.0));
        workspace::single_line(ui, name, &link.caption, 12.8, p.ink);
        let place = match (&link.target, &file_path) {
            (Target::Web(url), _) => format!("{}{}", url.host_str().unwrap_or_default(), url.path()),
            (_, Some(path)) => path.parent().map(|parent| parent.display().to_string()).unwrap_or_default(),
            (Target::Local(path), None) => path.display().to_string(),
        };
        let where_ = egui::Rect::from_min_max(egui::pos2(text_left, name.bottom()), egui::pos2(text_right, name.bottom() + 17.0));
        workspace::single_line(ui, where_, &place, 11.3, p.muted);
        if let Some(path) = &file_path {
            self.file_actions(ui.ctx(), &response, path);
        }
        let hint = match (local, folder) {
            (false, _) => tr("누르면 브라우저에서 엽니다", "Click to open in the browser"),
            (true, true) => tr("누르면 폴더를 엽니다", "Click to open the folder"),
            (true, false) => tr("누르면 오른쪽에서 미리봅니다 · 끌어서 입력창에 놓으면 첨부", "Click to preview on the right · drag to the input box to attach"),
        };
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("{}\n{}\n{hint}", link.caption, link.target.address()));
        if response.clicked() {
            if stage && requires_click && !self.previews.contains_key(&link.target) {
                self.start_preview(ui.ctx(), link, output);
            } else if local {
                self.preview_link(ui.ctx(), link, output);
            } else {
                self.open_link(link, output);
            }
        }
        if pointer {
            let top = if stage { rect.top() + 10.0 } else { rect.center().y - 14.0 };
            let area = egui::Rect::from_min_size(egui::pos2(rect.right() - buttons - (if stage { 10.0 } else { 6.0 }), top), egui::vec2(buttons, 28.0));
            if stage {
                painter.rect_filled(area.expand(2.0), 8.0, p.surface.gamma_multiply(0.92));
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(Layout::left_to_right(Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if local && icon_button(ui, p, Icon::Folder, ocm::platform::show_in_folder(), [28.0, 28.0], false).clicked() {
                    match &file_path {
                        Some(path) => {
                            if let Err(error) = media::reveal(path) {
                                self.error(error);
                            }
                        }
                        None => self.error(tr("찾을 수 없습니다.", "Not found.")),
                    }
                }
                let copy = if local { tr("경로 복사", "Copy path") } else { tr("주소 복사", "Copy address") };
                if icon_button(ui, p, Icon::Copy, copy, [28.0, 28.0], false).clicked() {
                    ui.ctx().copy_text(match &file_path {
                        Some(path) => path.display().to_string(),
                        None => link.target.address(),
                    });
                    self.notice(tr("클립보드에 복사했습니다.", "Copied to the clipboard."));
                }
            });
        }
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
