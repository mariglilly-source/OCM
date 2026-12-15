//! 채팅방의 상태 표시: 작업 상태 점과 배경 빛, 승인·질문 카드, 작업 과정 줄, 컨텍스트 양, CLI 업데이트.

use super::*;
use ocm::agents::Answer;

/// 채팅방이 지금 어떤 상태인지. 세션 목록의 점과 채팅방 배경 빛이 이 값을 따른다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Status {
    /// AI가 일하는 중.
    Working,
    /// 사용자의 승인이나 답을 기다리는 중.
    Waiting,
    /// 작업이 끝났고 아직 열어 보지 않았다.
    Done,
    Idle,
}

impl Status {
    pub(super) fn color(self) -> Color32 {
        match self {
            Self::Working => Color32::from_rgb(0xff, 0x62, 0x6e),
            Self::Waiting => Color32::from_rgb(0xff, 0xa2, 0x45),
            Self::Done | Self::Idle => Color32::from_rgb(0x5f, 0xa8, 0xff),
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Working => tr("작업 중", "Working"),
            Self::Waiting => tr("답을 기다리는 중", "Waiting for your answer"),
            Self::Done => tr("작업 완료", "Done"),
            Self::Idle => "",
        }
    }
}

/// 한 메시지에 딸린 작업 과정의 요약과 그 안에서 찾은 이미지.
pub(super) struct StepInfo {
    summary: String,
    images: Vec<PathBuf>,
}

fn step_name(step: &str) -> (&str, &str) {
    let title = step.lines().next().unwrap_or_default();
    title.split_once(" · ").unwrap_or((title, ""))
}

fn summarize<S: AsRef<str>>(steps: &[S]) -> String {
    let (mut commands, mut reads, mut searches, mut others) = (0, 0, 0, 0);
    let mut edits: Vec<&str> = Vec::new();
    let mut extra = Vec::new();
    for step in steps {
        let (name, rest) = step_name(step.as_ref());
        match name {
            "Bash" | "PowerShell" => commands += 1,
            "Read" => reads += 1,
            "Edit" | "Write" | "NotebookEdit" => {
                let file = rest.rsplit(['/', '\\']).next().unwrap_or(rest);
                if !edits.contains(&file) {
                    edits.push(file);
                }
            }
            "Grep" | "Glob" | "WebSearch" | "WebFetch" => searches += 1,
            "컨텍스트 자동 압축" | "질문과 답" | "승인" | "거절" | "Context auto-compacted" | "Q&A" | "Approved"
            | "Denied" => extra.push(name),
            _ => others += 1,
        }
    }
    let mut parts = Vec::new();
    match edits.as_slice() {
        [] => {}
        [file] => parts.push(trf!("편집 {file}", "Edited {file}")),
        files => parts.push(trf!("편집 파일 {}개", "Edited {} files", files.len())),
    }
    for (count, label) in [(commands, tr("명령", "Ran")), (reads, tr("읽음", "Read")), (searches, tr("검색", "Searched")), (others, tr("도구", "Tools"))] {
        if count > 0 {
            parts.push(trf!("{label} {count}개", "{label} {count}"));
        }
    }
    extra.dedup();
    parts.extend(extra.into_iter().map(str::to_owned));
    parts.join(" · ")
}

/// 작업 과정에 나온 이미지 파일. 실제로 있는 것만, 나온 순서대로.
fn step_images<S: AsRef<str>>(steps: &[S], cwd: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut consider = |text: &str| {
        let text = text.trim().trim_end_matches([',', ';', ')']);
        if text.is_empty() || text.len() > 400 || media::kind(Path::new(text)) != Kind::Image {
            return;
        }
        let path = Path::new(text);
        let path = if path.is_absolute() { path.to_owned() } else { cwd.join(path) };
        if found.len() < 12 && !found.contains(&path) && path.is_file() {
            found.push(path);
        }
    };
    for step in steps {
        let step = step.as_ref();
        let (_, rest) = step_name(step);
        consider(rest);
        for line in step.lines().take(40) {
            if !line.contains('.') {
                continue;
            }
            for piece in line.split(['"', '\'', '`']) {
                consider(piece);
                for token in piece.split_whitespace() {
                    consider(token);
                }
            }
        }
    }
    found
}

/// 알약 모양 선택 버튼.
fn choice(ui: &mut Ui, p: Palette, text: &str, primary: bool) -> egui::Response {
    let (fill, ink) = if primary { (p.action, p.action_ink) } else { (p.selection, p.ink) };
    ui.add(
        Button::new(RichText::new(text).family(bold()).size(13.0).color(ink))
            .fill(fill)
            .stroke(if primary { Stroke::NONE } else { Stroke::new(1.0_f32, p.line) })
            .corner_radius(10.0)
            .min_size(egui::vec2(0.0, 34.0)),
    )
}

/// 본문 속 링크 하나: 보이는 글자의 위치(바이트)와 대상.
pub(super) type TextLink = (std::ops::Range<usize>, Target);

/// AI의 답에 쓰인 Markdown을 읽기 좋게 옮긴다: 제목, 굵은 글씨, 코드, 글머리표.
/// 표와 링크는 글자 그대로 둔다.
pub(super) fn markdown(text: &str, p: Palette, size: f32, width: f32) -> egui::text::LayoutJob {
    markdown_links(text, p, size, width, &[]).0
}

/// 글 조각을 넣으면서, 그 안의 경로·주소를 링크 모양으로 따로 떼어 적는다.
fn linked(
    job: &mut egui::text::LayoutJob,
    found: &mut Vec<TextLink>,
    mut piece: &str,
    mut leading: f32,
    format: egui::TextFormat,
    spans: &[(String, Target)],
    color: Color32,
) {
    loop {
        let next = spans
            .iter()
            .filter(|(shown, _)| !shown.is_empty())
            .filter_map(|(shown, target)| piece.find(shown.as_str()).map(|at| (at, shown.len(), target)))
            .min_by_key(|(at, length, _)| (*at, usize::MAX - length));
        let Some((at, length, target)) = next else {
            job.append(piece, leading, format);
            return;
        };
        if at > 0 {
            job.append(&piece[..at], leading, format.clone());
            leading = 0.0;
        }
        let start = job.text.len();
        job.append(
            &piece[at..at + length],
            leading,
            egui::TextFormat { color, underline: Stroke::new(1.0_f32, color.gamma_multiply(0.6)), ..format.clone() },
        );
        leading = 0.0;
        found.push((start..job.text.len(), target.clone()));
        piece = &piece[at + length..];
        if piece.is_empty() {
            return;
        }
    }
}

/// `markdown`과 같되, `spans`에 적힌 경로·주소를 링크 모양으로 그리고 그 자리를 알려 준다.
pub(super) fn markdown_links(
    text: &str,
    p: Palette,
    size: f32,
    width: f32,
    spans: &[(String, Target)],
) -> (egui::text::LayoutJob, Vec<TextLink>) {
    use egui::{FontFamily, FontId, TextFormat};
    let mut found: Vec<TextLink> = Vec::new();
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    let plain = |size: f32| TextFormat { font_id: FontId::proportional(size), color: p.ink, ..Default::default() };
    let strong = |size: f32| TextFormat { font_id: FontId::new(size, bold()), color: p.ink, ..Default::default() };
    let code = TextFormat {
        font_id: FontId::new(size - 1.0, FontFamily::Monospace),
        color: p.ink,
        background: p.selection,
        ..Default::default()
    };
    let mut fenced = false;
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            job.append("\n", 0.0, plain(size));
        }
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            job.append(line, 0.0, TextFormat { background: Color32::TRANSPARENT, color: p.muted, ..code.clone() });
            continue;
        }
        let marks = line.chars().take_while(|mark| *mark == '#').count();
        if (1..=4).contains(&marks) && line[marks..].starts_with(' ') {
            let scale = [4.5, 3.0, 1.5, 0.5][marks - 1];
            job.append(line[marks..].trim().trim_matches('*'), 0.0, strong(size + scale));
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let body = line.trim_start();
        let (lead, body) = match body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
            Some(rest) => ("•  ", rest),
            None => ("", body),
        };
        let mut first = indent as f32 * 4.0;
        if !lead.is_empty() {
            job.append(lead, first, TextFormat { color: p.muted, ..plain(size) });
            first = 0.0;
        }
        // 굵은 글씨(**)와 코드(`)를 번갈아 끊어 넣는다.
        let (mut heavy, mut mono) = (false, false);
        let mut rest = body;
        loop {
            let next = if mono { rest.find('`').map(|at| (at, 1)) } else {
                match (rest.find("**"), rest.find('`')) {
                    (Some(a), Some(b)) if a < b => Some((a, 2)),
                    (_, Some(b)) => Some((b, 1)),
                    (Some(a), None) => Some((a, 2)),
                    (None, None) => None,
                }
            };
            let (piece, mark) = match next {
                Some((at, mark)) => (&rest[..at], Some((at, mark))),
                None => (rest, None),
            };
            if !piece.is_empty() {
                let format = if mono { code.clone() } else if heavy { strong(size) } else { plain(size) };
                linked(&mut job, &mut found, piece, std::mem::take(&mut first), format, spans, p.action);
            }
            let Some((at, mark)) = mark else { break };
            if mark == 2 { heavy = !heavy } else { mono = !mono }
            rest = &rest[at + mark..];
        }
    }
    (job, found)
}

/// 사용자의 말풍선. 오른쪽에 붙고, 글 길이에 맞춰 줄어든다.
pub(super) fn bubble(ui: &mut Ui, p: Palette, text: &str) -> egui::Response {
    let pad = egui::vec2(14.0, 10.0);
    let full = ui.available_width();
    let limit = (full * 0.78).max(120.0) - pad.x * 2.0;
    let font = egui::FontId::proportional(14.5);
    let galley = ui.fonts(|fonts| fonts.layout(text.to_owned(), font, p.ink, limit));
    let size = galley.size() + pad * 2.0;
    let (slot, response) = ui.allocate_exact_size(egui::vec2(full, size.y), egui::Sense::hover());
    let rect = egui::Rect::from_min_size(egui::pos2(slot.right() - size.x, slot.top()), size);
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, 16.0, p.user);
        // scope를 쓰면 다음 줄의 시작이 말풍선 안쪽으로 당겨지므로 따로 떨어진 자식에 그린다.
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(pad)));
        inner.add(egui::Label::new(RichText::new(text).size(14.5).color(p.ink)).wrap().selectable(true));
    }
    response
}

fn copy_image(path: &Path) -> Result<()> {
    copy_pixels(image::open(path)?.to_rgba8())
}

fn copy_pixels(image: image::RgbaImage) -> Result<()> {
    arboard::Clipboard::new()?.set_image(arboard::ImageData {
        width: image.width() as usize,
        height: image.height() as usize,
        bytes: image.into_raw().into(),
    })?;
    Ok(())
}

impl Desktop {
    pub(super) fn status(&self, room: &Room) -> Status {
        match self.run_in(&room.id) {
            Some(running) => {
                if running.ask.is_some() { Status::Waiting } else { Status::Working }
            }
            _ if room.unread => Status::Done,
            _ => Status::Idle,
        }
    }

    /// 채팅 영역의 바탕과 은은한 빛. 작업 중이면 붉게, 답을 기다리면 주황으로, 그 밖에는 푸르게.
    pub(super) fn ambient(&mut self, ctx: &Context, room: Option<&Room>, p: Palette) {
        let area = ctx.available_rect();
        let painter = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(area);
        painter.rect_filled(area, 0.0, p.main);
        let target = room.map_or(Status::Idle, |room| self.status(room)).color();
        let channel = |index: usize, value: u8| {
            ctx.animate_value_with_time(egui::Id::new(("ambient", index)), value as f32, 0.7) as u8
        };
        let color = Color32::from_rgb(channel(0, target.r()), channel(1, target.g()), channel(2, target.b()));
        let glow = self.glow.get_or_insert_with(|| ocm::brand::glow(ctx));
        let strength = if self.state.dark { 0.26 } else { 0.13 };
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        let below = egui::Rect::from_center_size(
            egui::pos2(area.center().x, area.bottom() + 10.0),
            egui::vec2((area.width() * 1.35).max(760.0), 680.0),
        );
        painter.image(glow.id(), below, uv, color.gamma_multiply(strength));
        let corner = egui::Rect::from_center_size(area.right_top(), egui::vec2(640.0, 460.0));
        painter.image(glow.id(), corner, uv, color.gamma_multiply(strength * 0.4));
        let star = if self.state.dark { Color32::WHITE } else { p.action };
        ocm::brand::starlight(&painter, area, star, 0.8);
    }

    pub(super) fn answer(&mut self, room: &str, answer: Answer) {
        if let Some(running) = self.run_in_mut(room) {
            if let Some(ask) = running.ask.take() {
                let _ = ask.reply.send(answer);
            }
            running.picks.clear();
        }
    }

    /// 선택지가 있는 질문이 떠 있으면, 입력창에 적은 글을 그 답으로 보낸다.
    pub(super) fn answer_with_draft(&mut self, room: &Room) -> bool {
        let Some(count) = self
            .run_in(&room.id)
            .and_then(|running| running.ask.as_ref())
            .map(|ask| ask.questions.len())
            .filter(|count| *count > 0)
        else {
            return false;
        };
        let text = self.draft.trim().to_owned();
        if text.is_empty() {
            return false;
        }
        self.draft.clear();
        self.answer(&room.id, Answer::Answers(vec![text; count]));
        true
    }

    /// 승인 요청이나 질문을 선택 버튼과 함께 보여 준다.
    pub(super) fn ask_card(&mut self, ui: &mut Ui, room: &Room, p: Palette) {
        let Some(running) = self.run_in_mut(&room.id) else {
            return;
        };
        let Running { ask: Some(ask), picks, .. } = running else {
            return;
        };
        picks.resize(ask.questions.len(), Vec::new());
        let mut answer = None;
        ui.add_space(10.0);
        Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, Status::Waiting.color().gamma_multiply(0.6)))
            .corner_radius(14.0)
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if ask.questions.is_empty() {
                    ui.label(
                        RichText::new(trf!("{}의 작업에 승인이 필요합니다", "{} needs your approval", room.name(&ask.agent)))
                            .size(12.0)
                            .color(p.muted),
                    );
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(RichText::new(&ask.title).family(bold()).size(14.0)).wrap());
                    if !ask.detail.is_empty() {
                        ui.add_space(6.0);
                        ScrollArea::vertical().id_salt("ask-detail").max_height(132.0).show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(&ask.detail).monospace().size(12.0).color(p.muted))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if choice(ui, p, tr("허용", "Allow"), true).clicked() {
                            answer = Some(Answer::Allow);
                        }
                        if ask.always
                            && choice(ui, p, tr("앞으로 묻지 않기", "Don't ask again"), false)
                                .on_hover_text(tr("이 대화에서는 같은 종류의 작업을 다시 묻지 않습니다", "Similar actions in this conversation will no longer ask"))
                                .clicked()
                        {
                            answer = Some(Answer::Always);
                        }
                        if choice(ui, p, tr("거절", "Deny"), false).clicked() {
                            answer = Some(Answer::Deny);
                        }
                    });
                    return;
                }
                let single = ask.questions.len() == 1 && !ask.questions[0].multi;
                for (index, question) in ask.questions.iter().enumerate() {
                    if index > 0 {
                        ui.add_space(14.0);
                    }
                    ui.add(egui::Label::new(RichText::new(&question.text).family(bold()).size(14.0)).wrap());
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                        for (option, (label, about)) in question.options.iter().enumerate() {
                            let picked = picks[index].contains(&option);
                            let mut button = choice(ui, p, label, if single { option == 0 } else { picked });
                            if !about.is_empty() {
                                button = button.on_hover_text(about);
                            }
                            if button.clicked() {
                                if single {
                                    answer = Some(Answer::Answers(vec![label.clone()]));
                                } else if picked {
                                    picks[index].retain(|item| *item != option);
                                } else {
                                    if !question.multi {
                                        picks[index].clear();
                                    }
                                    picks[index].push(option);
                                }
                            }
                        }
                    });
                }
                if !single {
                    ui.add_space(14.0);
                    let ready = picks.iter().all(|picked| !picked.is_empty());
                    if ui.add_enabled_ui(ready, |ui| choice(ui, p, tr("답 보내기", "Send answer"), true)).inner.clicked() {
                        answer = Some(Answer::Answers(
                            ask.questions
                                .iter()
                                .zip(picks.iter())
                                .map(|(question, picked)| {
                                    picked
                                        .iter()
                                        .filter_map(|option| question.options.get(*option))
                                        .map(|(label, _)| label.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                })
                                .collect(),
                        ));
                    }
                }
                ui.add_space(8.0);
                ui.label(RichText::new(tr("다른 답은 아래 입력창에 적어 보내면 됩니다", "For a different answer, type it in the box below")).size(11.5).color(p.muted));
            });
        if let Some(answer) = answer {
            self.answer(&room.id, answer);
        }
    }

    /// 작업 과정 한 줄: "편집 app.rs · 명령 2개 ›"와 그 안에 나온 이미지의 작은 그림.
    /// 누르면 과정 하나하나가 펼쳐진다.
    pub(super) fn steps_row<S: AsRef<str>>(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        key: &str,
        steps: &[S],
        cwd: &Path,
    ) -> egui::Response {
        let info = self
            .step_info
            .entry((key.to_owned(), steps.len()))
            .or_insert_with(|| {
                Arc::new(StepInfo {
                    summary: summarize(steps),
                    images: step_images(steps, cwd),
                })
            })
            .clone();
        let open = self.expanded_tools.contains(key);
        let shown = info.images.len().min(3);
        let more = info.images.len() - shown;
        let thumbs = shown as f32 * 46.0 + if more > 0 { 30.0 } else { 0.0 };
        let row = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let width = (ui.available_width() - thumbs - 4.0).max(60.0);
                let text = format!("{}  {}", info.summary, if open { "⌄" } else { "›" });
                let wanted = ui
                    .painter()
                    .layout_no_wrap(text.clone(), egui::FontId::proportional(12.5), p.muted)
                    .size()
                    .x;
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(wanted.min(width), 28.0), egui::Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &info.summary));
                let color = if response.hovered() { p.ink } else { p.muted };
                workspace::single_line(ui, rect, &text, 12.5, color);
                if response.clone().on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    if open {
                        self.expanded_tools.remove(key);
                    } else {
                        self.expanded_tools.insert(key.to_owned());
                    }
                }
                if shown > 0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if more > 0 {
                            ui.label(RichText::new(format!("+{more}")).size(11.5).color(p.muted));
                        }
                        for path in info.images[..shown].iter().rev() {
                            self.thumb(ui, p, path, egui::vec2(40.0, 28.0));
                        }
                    });
                }
                response
            })
            .inner;
        if open {
            Frame::new()
                .inner_margin(Margin { left: 12, right: 0, top: 2, bottom: 6 })
                .show(ui, |ui| {
                    for (index, step) in steps.iter().enumerate() {
                        let step = step.as_ref();
                        let (title, detail) = step.split_once('\n').unwrap_or((step, ""));
                        let detail = detail.trim();
                        let id = format!("{key}#{index}");
                        let unfolded = self.expanded_tools.contains(&id);
                        let failed = title.ends_with("· 오류") || title.ends_with("· Error");
                        let line = ui.add(
                            egui::Label::new(
                                RichText::new(title).size(12.5).color(if failed { p.error } else { p.muted }),
                            )
                            .truncate()
                            .sense(if detail.is_empty() { egui::Sense::hover() } else { egui::Sense::click() }),
                        );
                        if !detail.is_empty() && line.on_hover_text(title).clicked() {
                            if unfolded {
                                self.expanded_tools.remove(&id);
                            } else {
                                self.expanded_tools.insert(id);
                            }
                        }
                        if unfolded && !detail.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new(detail).monospace().size(12.0).color(p.ink))
                                    .wrap()
                                    .selectable(true),
                            );
                            ui.add_space(4.0);
                        }
                    }
                });
        }
        row
    }

    /// AI가 쓴 본문. 그 안의 파일·폴더 경로와 웹 주소는 눌러서 연다.
    /// 파일은 오른쪽 미리보기로, 폴더는 탐색기로, 웹 주소는 브라우저로 열린다.
    pub(super) fn rich_text(&mut self, ui: &mut Ui, p: Palette, text: &str, spans: &[(String, Target)]) {
        let (job, links) = markdown_links(text, p, 14.5, ui.available_width(), spans);
        if links.is_empty() {
            ui.add(egui::Label::new(job).selectable(true));
            return;
        }
        let chars: Vec<(usize, usize)> = links
            .iter()
            .map(|(range, _)| (job.text[..range.start].chars().count(), job.text[..range.end].chars().count()))
            .collect();
        let galley = ui.fonts(|fonts| fonts.layout_job(job));
        let response = ui.add(egui::Label::new(egui::WidgetText::Galley(galley.clone())).selectable(true));
        let origin = response.rect.min.to_vec2();
        // 글자 하나가 그림 글자 하나다. 줄바꿈 글자만 그림이 없다.
        let mut boxes: Vec<Vec<egui::Rect>> = vec![Vec::new(); links.len()];
        let mut index = 0;
        for row in &galley.rows {
            let mut line: Vec<Option<egui::Rect>> = vec![None; links.len()];
            for glyph in &row.glyphs {
                for (slot, (start, end)) in chars.iter().enumerate() {
                    if (*start..*end).contains(&index) {
                        let rect = glyph.logical_rect().translate(row.pos.to_vec2() + origin);
                        line[slot] = Some(line[slot].map_or(rect, |previous| previous.union(rect)));
                    }
                }
                index += 1;
            }
            if row.ends_with_newline {
                index += 1;
            }
            for (slot, rect) in line.into_iter().enumerate() {
                boxes[slot].extend(rect);
            }
        }
        for (slot, ((_, target), rects)) in links.iter().zip(boxes).enumerate() {
            for (part, rect) in rects.into_iter().enumerate() {
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let hit = ui.interact(rect, response.id.with(("link", slot, part)), egui::Sense::click());
                if let Target::Local(path) = target {
                    self.file_actions(ui.ctx(), &hit, path);
                }
                let hit = if hit.hovered() {
                    let hint = match target {
                        Target::Web(_) => tr("누르면 브라우저에서 엽니다", "Click to open in the browser"),
                        Target::Local(path) if self.path_kind(path) == Some(true) => tr("누르면 폴더를 엽니다", "Click to open the folder"),
                        Target::Local(_) => tr("누르면 오른쪽에서 미리봅니다", "Click to preview on the right"),
                    };
                    hit.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("{}\n{hint}", target.address()))
                } else {
                    hit
                };
                if hit.clicked() {
                    match target {
                        Target::Local(path) if path.is_file() => self.open_preview(ui.ctx(), path),
                        Target::Local(path) if !path.exists() => {
                            self.error(trf!("찾을 수 없습니다 · {}", "Not found · {}", path.display()))
                        }
                        _ => {
                            if let Err(error) = target.open() {
                                self.error(error);
                            }
                        }
                    }
                }
            }
        }
    }

    /// 이미지 파일의 작은 그림. 누르면 오른쪽 미리보기로 열리고, 끌어서 입력창에 놓으면 첨부된다.
    fn thumb(&mut self, ui: &mut Ui, p: Palette, path: &Path, size: Vec2) {
        let link = Link {
            caption: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            target: Target::Local(path.to_owned()),
            kind: Kind::Image,
        };
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        if !ui.is_rect_visible(rect) {
            return;
        }
        if !self.previews.contains_key(&link.target) {
            self.start_preview(ui.ctx(), &link, None);
        }
        ui.painter().rect_filled(rect, 5.0, p.surface);
        if let Some(PreviewImage::Ready(anim, used)) = self.previews.get_mut(&link.target) {
            *used = ui.ctx().cumulative_frame_nr();
            let image = anim.size();
            // 칸을 꽉 채우도록 가운데를 잘라 쓴다.
            let scale = (rect.width() / image.x).max(rect.height() / image.y);
            let (u, v) = (rect.width() / (image.x * scale), rect.height() / (image.y * scale));
            egui::Image::new(&anim.frames[0].0)
                .uv(egui::Rect::from_min_max(
                    egui::pos2((1.0 - u) / 2.0, (1.0 - v) / 2.0),
                    egui::pos2((1.0 + u) / 2.0, (1.0 + v) / 2.0),
                ))
                .corner_radius(5.0)
                .paint_at(ui, rect);
        }
        ui.painter().rect_stroke(
            rect,
            5.0,
            Stroke::new(1.0_f32, if response.hovered() { p.muted } else { p.line }),
            egui::StrokeKind::Inside,
        );
        self.file_actions(ui.ctx(), &response, path);
        if response.on_hover_text(&link.caption).clicked() {
            self.open_preview(ui.ctx(), path);
        }
    }

    /// 파일을 나타내는 곳에 공통으로 붙이는 동작: 끌어서 첨부하기와 오른쪽 클릭 메뉴.
    pub(super) fn file_actions(&mut self, ctx: &Context, response: &egui::Response, path: &Path) {
        if self.path_kind(path) != Some(false) {
            return;
        }
        response.dnd_set_drag_payload(path.to_owned());
        if response.dragged() {
            if let Some(pointer) = ctx.pointer_interact_pos() {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                egui::Area::new(egui::Id::new("drag-file"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(pointer + egui::vec2(14.0, 14.0))
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.label(RichText::new(trf!("{name} · 입력창에 놓으면 첨부", "{name} · drop on the input box to attach")).size(12.0));
                        });
                    });
            }
        }
        response.context_menu(|ui| self.file_menu(ui, path));
    }

    /// 이미지에 오른쪽 단추를 누르면 복사·저장 메뉴를 연다.
    /// `file`이 있으면 그 파일을 그대로 저장하고, 없으면 `pixels`로 그린 그림을 PNG로 저장한다.
    pub(super) fn image_menu(
        &mut self,
        response: &egui::Response,
        name: &str,
        file: Option<&Path>,
        pixels: &dyn Fn() -> Result<image::RgbaImage>,
    ) {
        let mut chosen = None;
        response.context_menu(|ui| {
            ui.set_min_width(170.0);
            if ui.button(tr("이미지 복사", "Copy image")).clicked() {
                chosen = Some(true);
                ui.close();
            }
            if ui.button(tr("다른 이름으로 저장", "Save as")).clicked() {
                chosen = Some(false);
                ui.close();
            }
        });
        match chosen {
            Some(true) => match pixels().and_then(copy_pixels) {
                Ok(()) => self.notice(tr("이미지를 복사했습니다.", "Image copied.")),
                Err(error) => self.error(trf!("이미지를 복사하지 못했습니다 · {error}", "Could not copy the image · {error}")),
            },
            Some(false) => {
                let mut suggested = name.to_owned();
                if file.is_none() && !suggested.to_lowercase().ends_with(".png") {
                    suggested = format!("{}.png", Path::new(&suggested).file_stem().unwrap_or_default().to_string_lossy());
                }
                let Some(target) = rfd::FileDialog::new().set_title(tr("저장할 위치", "Save to")).set_file_name(suggested).save_file() else {
                    return;
                };
                let result: Result<()> = match file {
                    Some(path) => fs::copy(path, &target).map(|_| ()).map_err(Into::into),
                    None => pixels().and_then(|image| {
                        let target = if target.extension().is_none() { target.with_extension("png") } else { target.clone() };
                        image.save(&target).map_err(Into::into)
                    }),
                };
                match result {
                    Ok(()) => self.notice(trf!("{}에 저장했습니다.", "Saved to {}.", target.display())),
                    Err(error) => self.error(trf!("저장하지 못했습니다 · {error}", "Could not save · {error}")),
                }
            }
            None => {}
        }
    }

    fn file_menu(&mut self, ui: &mut Ui, path: &Path) {
        ui.set_min_width(190.0);
        if ui.button(tr("오른쪽에서 미리보기", "Preview on the right")).clicked() {
            ui.close();
            self.open_preview(ui.ctx(), path);
        }
        if ui.button(tr("이 대화에 첨부", "Attach to this chat")).clicked() {
            ui.close();
            if let Some(room) = self.state.selected_room.clone() {
                self.add_files(&room, vec![path.to_owned()]);
                self.focus_composer = true;
            }
        }
        if media::kind(path) == Kind::Image && ui.button(tr("이미지 복사", "Copy image")).clicked() {
            ui.close();
            match copy_image(path) {
                Ok(()) => self.notice(tr("이미지를 복사했습니다.", "Image copied.")),
                Err(error) => self.error(trf!("이미지를 복사하지 못했습니다 · {error}", "Could not copy the image · {error}")),
            }
        }
        if ui.button(tr("다른 이름으로 저장", "Save as")).clicked() {
            ui.close();
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if let Some(target) = rfd::FileDialog::new().set_title(tr("저장할 위치", "Save to")).set_file_name(name).save_file() {
                match fs::copy(path, &target) {
                    Ok(_) => self.notice(trf!("{}에 저장했습니다.", "Saved to {}.", target.display())),
                    Err(error) => self.error(trf!("저장하지 못했습니다 · {error}", "Could not save · {error}")),
                }
            }
        }
        ui.separator();
        if ui.button(ocm::platform::show_in_folder()).clicked() {
            ui.close();
            if let Err(error) = media::reveal(path) {
                self.error(error);
            }
        }
        if ui.button(tr("경로 복사", "Copy path")).clicked() {
            ui.close();
            ui.ctx().copy_text(path.display().to_string());
            self.notice(tr("클립보드에 복사했습니다.", "Copied to the clipboard."));
        }
    }

    /// 입력창 아래 줄에 보이는 컨텍스트 사용량. 가득 차면 각 CLI가 앞부분을 스스로 요약한다.
    pub(super) fn context_meter(&self, ui: &mut Ui, room: &Room, p: Palette) {
        let share = |agent: &str| {
            room.context
                .get(agent)
                .filter(|value| value[1] > 0)
                .map(|value| (value[0] as f32 / value[1] as f32).clamp(0.0, 1.0))
        };
        let Some(used) = share("claude").or_else(|| share("codex")) else {
            return;
        };
        let text = trf!("컨텍스트 {:.0}%", "Context {:.0}%", used * 100.0);
        let font = egui::FontId::proportional(11.5);
        let width = ui.painter().layout_no_wrap(text.clone(), font.clone(), p.muted).size().x;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width + 38.0, 28.0), egui::Sense::hover());
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.right() - 30.0, rect.center().y - 3.0),
            egui::vec2(28.0, 6.0),
        );
        let tone = if used >= 0.92 {
            Status::Working.color()
        } else if used >= 0.75 {
            Status::Waiting.color()
        } else {
            p.muted
        };
        ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, text, font, p.muted);
        ui.painter().rect_filled(bar, 3.0, p.line);
        ui.painter().rect_filled(
            egui::Rect::from_min_size(bar.min, egui::vec2((bar.width() * used).max(3.0), bar.height())),
            3.0,
            tone,
        );
        let mut help = String::new();
        for agent in ["claude", "codex"] {
            if let Some([used, window]) = room.context.get(agent).filter(|value| value[1] > 0) {
                help.push_str(&trf!(
                    "{} · {:.0}% ({}천 / {}천 토큰)\n", "{} · {:.0}% ({}k / {}k tokens)\n",
                    room.name(agent),
                    *used as f32 / *window as f32 * 100.0,
                    used / 1000,
                    window / 1000
                ));
            }
        }
        help.push_str(tr("가득 차면 앞부분을 자동으로 요약해 이어 갑니다.", "When it fills up, the earlier part is summarized automatically."));
        response.on_hover_text(help);
    }
}

/// Claude·Codex CLI의 새 버전 확인과 설치.
#[derive(Default)]
pub(super) struct Updates {
    checked: Option<Instant>,
    rx: Option<Receiver<(Vec<agents::NewVersion>, Option<ocm::update::Release>)>>,
    pub(super) found: Vec<agents::NewVersion>,
    /// OCM 자신의 새 버전.
    ocm: Option<ocm::update::Release>,
    job: Option<(String, Receiver<std::result::Result<String, String>>)>,
}

/// 새 버전은 여섯 시간마다 확인한다.
const UPDATE_EVERY: Duration = Duration::from_secs(6 * 3600);

impl Desktop {
    pub(super) fn poll_updates(&mut self, ctx: &Context) {
        if let Some((id, rx)) = &self.updates.job {
            match rx.try_recv() {
                Ok(result) => {
                    let id = id.clone();
                    self.updates.job = None;
                    match result {
                        Ok(version) if id == "ocm" => {
                            self.updates.found.retain(|item| item.id != id);
                            self.restart_after_update(ctx, &version);
                        }
                        Ok(version) => {
                            self.updates.found.retain(|item| item.id != id);
                            self.reload_agents();
                            self.notice(trf!("{version} 버전으로 업데이트했습니다.", "Updated to version {version}."));
                        }
                        Err(error) => self.error(trf!("업데이트하지 못했습니다 · {error}", "Update failed · {error}")),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.updates.job = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.updates.rx {
            match rx.try_recv() {
                Ok((mut found, ocm)) => {
                    if let Some(release) = &ocm {
                        found.insert(0, agents::NewVersion {
                            id: "ocm".into(),
                            name: "OCM".into(),
                            current: ocm::update::CURRENT.into(),
                            latest: release.version.clone(),
                        });
                    }
                    self.updates.ocm = ocm;
                    self.updates.found = found;
                    self.updates.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.updates.rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            return;
        }
        let due = self.updates.checked.is_none_or(|checked| checked.elapsed() > UPDATE_EVERY);
        if !due || cfg!(test) || std::env::var_os("OCM_NO_UPDATE_CHECK").is_some() {
            return;
        }
        self.updates.checked = Some(Instant::now());
        let agents = self.agents.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let found = agents.iter().filter_map(agents::new_version).collect();
            let _ = tx.send((found, ocm::update::check()));
            ctx.request_repaint();
        });
        self.updates.rx = Some(rx);
    }

    /// 새 OCM으로 바꿨으면 기록을 저장하고 새 OCM을 켠 뒤 이 창을 닫는다. 맥은 디스크 이미지를 연 것까지 한다.
    fn restart_after_update(&mut self, ctx: &Context, version: &str) {
        if cfg!(not(windows)) {
            self.notice(trf!(
                "OCM {version} 디스크 이미지를 열었습니다. OCM을 끄고, 새 OCM을 응용 프로그램 폴더로 옮긴 뒤 다시 켜 주세요.", "Opened the OCM {version} disk image. Quit OCM, move the new OCM into Applications, then open it again."
            ));
            return;
        }
        self.save();
        let started = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe).env("OCM_AFTER_UPDATE", "1").spawn()
        });
        match started {
            Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(error) => self.error(trf!(
                "OCM {version}(으)로 바꿨지만 새로 켜지 못했습니다. 직접 다시 켜 주세요 · {error}", "Updated to OCM {version} but could not restart it. Open OCM again yourself · {error}"
            )),
        }
    }

    pub(super) fn update_rows(&self) -> usize {
        self.updates.found.len()
    }

    /// 새 버전이 있으면 사이드바 아래에 한 줄씩 보여 준다. 누를 때만 설치한다.
    pub(super) fn update_list(&mut self, ui: &mut Ui, p: Palette) {
        let mut start = None;
        for item in &self.updates.found {
            let working = self.updates.job.as_ref().is_some_and(|(id, _)| *id == item.id);
            let text = if working {
                trf!("{} 업데이트하는 중", "Updating {}", item.name)
            } else {
                trf!("{} {} 업데이트", "Update {} {}", item.name, item.latest)
            };
            let button = ui
                .add_enabled(
                    self.updates.job.is_none(),
                    Button::new(RichText::new(text).size(12.0).color(p.ink))
                        .fill(p.selection)
                        .stroke(Stroke::new(1.0_f32, p.line))
                        .corner_radius(8.0)
                        .min_size(egui::vec2(ui.available_width(), 28.0)),
                )
                .on_hover_text(trf!("지금 {} · 누르면 {}(으)로 올립니다", "Now {} · click to update to {}", item.current, item.latest));
            if button.clicked() {
                start = Some(item.clone());
            }
            ui.add_space(4.0);
        }
        let Some(item) = start else {
            return;
        };
        if !self.runs.is_empty() {
            self.notice(tr("돌고 있는 작업이 모두 끝난 뒤에 업데이트해 주세요.", "Update after all running work finishes."));
            return;
        }
        if item.id == "ocm" {
            let Some(release) = self.updates.ocm.clone() else {
                return;
            };
            let folder = self.location.data.join("updates");
            let install = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
            let Some(install) = install else {
                return;
            };
            let (tx, rx) = mpsc::channel();
            let ctx = ui.ctx().clone();
            thread::spawn(move || {
                let result = ocm::update::download(&release, &folder)
                    .and_then(|setup| ocm::update::apply(&setup, &install))
                    .map(|()| release.version.clone())
                    .map_err(|error| error.to_string());
                let _ = tx.send(result);
                ctx.request_repaint();
            });
            self.updates.job = Some((item.id, rx));
            return;
        }
        let Some(agent) = self.agents.iter().find(|agent| agent.id == item.id).cloned() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ui.ctx().clone();
        thread::spawn(move || {
            let _ = tx.send(agents::update(&agent).map_err(|error| error.to_string()));
            ctx.request_repaint();
        });
        self.updates.job = Some((item.id, rx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_in_text_become_links_where_they_are_shown() {
        let target = Target::Local(PathBuf::from(r"F:\shots\fx"));
        let spans = vec![(r"F:\shots\fx\".to_owned(), target.clone())];
        let (job, links) = markdown_links("- 캡처: `F:\\shots\\fx\\` 에 있습니다", Palette::get(true), 14.0, 400.0, &spans);
        assert_eq!(links.len(), 1);
        assert_eq!(&job.text[links[0].0.clone()], r"F:\shots\fx\");
        assert!(links[0].1 == target);
    }

    #[test]
    fn markdown_drops_marks_and_keeps_words() {
        let job = markdown("## 방법 2\n- **굵게** 그리고 `코드`\n```\nlet a = 1;\n```\n끝", Palette::get(true), 14.0, 400.0);
        assert_eq!(job.text, "방법 2\n•  굵게 그리고 코드\n\nlet a = 1;\n\n끝");
    }

    #[test]
    fn steps_are_summarized_by_kind() {
        let steps = [
            "Bash · cargo build\ncargo build",
            "Read · E:/x/a.rs",
            "Read · E:/x/b.rs",
            "Edit · E:/x/src/app.rs\n변경 전",
            "Edit · E:/x/src/app.rs\n변경 전",
            "Skill · impeccable",
        ];
        assert_eq!(summarize(&steps), "편집 app.rs · 명령 1개 · 읽음 2개 · 도구 1개");
    }

    #[test]
    fn step_images_are_found_in_titles_and_commands() {
        let folder = std::env::temp_dir().join(format!("ocm-steps-{}", store::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("shot one.png"), b"x").unwrap();
        fs::write(folder.join("b.jpg"), b"x").unwrap();
        let steps = [
            format!("Read · {}", folder.join("shot one.png").display()),
            "Bash · magick in.bmp b.jpg\nmagick in.bmp b.jpg".to_owned(),
            "Read · missing.png".to_owned(),
        ];
        let found = step_images(&steps, &folder);
        assert_eq!(found, vec![folder.join("shot one.png"), folder.join("b.jpg")]);
        let _ = fs::remove_file(folder.join("shot one.png"));
        let _ = fs::remove_file(folder.join("b.jpg"));
        let _ = fs::remove_dir(&folder);
    }

    #[test]
    fn room_status_follows_the_run_and_the_unread_mark() {
        let (_ctx, mut app) = layout_tests::app_with_long_room();
        let mut room = app.room().unwrap().clone();
        assert_eq!(app.status(&room), Status::Idle);
        room.unread = true;
        assert_eq!(app.status(&room), Status::Done);
        let (_tx, rx) = mpsc::channel();
        app.runs.push(Running {
            room_id: room.id.clone(),
            id: "run".into(),
            stop: Arc::new(AtomicBool::new(false)),
            rx,
            preview: Preview::default(),
            notes: None,
            cut: None,
            steps: Vec::new(),
            ask: None,
            picks: Vec::new(),
        });
        assert_eq!(app.status(&room), Status::Working);
        let (reply, answers) = mpsc::channel();
        app.runs[0].ask = Some(agents::Ask {
            agent: "claude".into(),
            title: String::new(),
            detail: String::new(),
            questions: vec![agents::Question {
                text: "어느 쪽?".into(),
                options: vec![("가".into(), String::new()), ("나".into(), String::new())],
                multi: false,
            }],
            always: false,
            reply,
        });
        assert_eq!(app.status(&room), Status::Waiting);
        app.draft = "다".into();
        assert!(app.answer_with_draft(&room));
        assert!(matches!(answers.try_recv(), Ok(Answer::Answers(list)) if list == ["다"]));
        assert_eq!(app.status(&room), Status::Working);
    }
}
