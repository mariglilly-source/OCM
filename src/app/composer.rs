use super::*;
use workspace::{Icon, icon_button};

/// 입력창 카드에서 글자 영역을 뺀 나머지(테두리·여백·아래 버튼 줄) 높이.
const CHROME: f32 = 74.0;
const QUEUE_ROW: f32 = 28.0;

pub(super) const CLAUDE_MODELS: [(&str, &str); 4] = [
    ("claude-fable-5-2", "Fable 5.2"),
    ("claude-opus-5-5", "Opus 5.5"),
    ("claude-sonnet-5-5", "Sonnet 5.5"),
    ("claude-haiku-5-5", "Haiku 5.5"),
];
pub(super) const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
fn permissions() -> [(&'static str, &'static str, &'static str); 3] {
    [
    ("acceptEdits", tr("파일 수정만", "Edit files only"), tr("명령을 실행하기 전에 묻습니다. 기본값", "Asks before running commands. Default")),
    ("auto", tr("자동 판단", "Decide automatically"), tr("Claude Code가 위험도를 보고 허용합니다", "Claude Code weighs the risk and allows actions")),
    ("bypassPermissions", tr("모두 허용", "Allow everything"), tr("명령 실행·파일 삭제까지 확인 없이 진행합니다", "Runs commands and deletes files without asking")),
    ]
}

pub(super) fn effort_label(effort: &str) -> &str {
    match effort {
        "low" => tr("낮음", "Low"),
        "medium" => tr("중간", "Medium"),
        "high" => tr("높음", "High"),
        "xhigh" => tr("매우 높음", "Very high"),
        "max" => tr("최대", "Max"),
        "ultra" => tr("울트라", "Ultra"),
        "persistent" => tr("지속", "Persistent"),
        other => other,
    }
}

/// 실행 중 표시에 쓰는 모델 이름. `claude-opus-5-5 · high` → `Opus 5.5 · 높음`.
pub(super) fn work_label(work: &str) -> String {
    let mut parts = work.split(" · ").filter(|part| !part.is_empty());
    let Some(first) = parts.next() else { return String::new() };
    let name = if let Some((_, name)) = CLAUDE_MODELS.iter().find(|(id, _)| *id == first) {
        (*name).to_owned()
    } else if let Some(rest) = first.strip_prefix("gpt-") {
        // gpt-6.3-astra → GPT-6.3 Astra
        let mut words = rest.split('-');
        let version = words.next().unwrap_or_default();
        let tail: Vec<String> = words
            .map(|word| {
                let mut chars = word.chars();
                chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
            })
            .collect();
        std::iter::once(format!("GPT-{version}")).chain(tail).collect::<Vec<_>>().join(" ")
    } else if CLAUDE_EFFORTS.contains(&first) || first == "ultra" {
        return effort_label(first).to_owned();
    } else {
        first.to_owned()
    };
    std::iter::once(name)
        .chain(parts.map(|effort| effort_label(effort).to_owned()))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn claude_label(model: Option<&str>) -> String {
    match model {
        None => tr("기본 모델", "Default model").into(),
        Some(id) => CLAUDE_MODELS
            .iter()
            .find(|(value, _)| *value == id)
            .map_or_else(|| id.to_owned(), |(_, name)| (*name).to_owned()),
    }
}

impl Desktop {
    pub(super) fn composer(&mut self, ctx: &Context, room: &Room, p: Palette) {
        let (user_height, max) = self.composer_bounds(ctx);
        let busy = self.busy(&room.id);
        let paste = media_view::paste_released(ctx);
        let mut hovering = false;
        if self.dialog.is_none() && self.markup.is_none() {
            let dropped = ctx.input(|input| {
                hovering = !input.raw.hovered_files.is_empty();
                input
                    .raw
                    .dropped_files
                    .iter()
                    .filter_map(|file| file.path.clone())
                    .collect::<Vec<_>>()
            });
            self.add_files(&room.id, dropped);
        }
        // 글자 양에 맞춰 입력창을 키운다. 최대 높이를 넘으면 그 안에서 스크롤한다.
        let font = ctx.style().text_styles[&egui::TextStyle::Body].clone();
        let text_height = ctx.fonts(|fonts| {
            fonts
                .layout(
                    format!("{}\n", self.draft),
                    font,
                    p.ink,
                    self.editor_width.max(80.0),
                )
                .size()
                .y
        });
        let height = user_height.max((text_height + 8.0 + CHROME).min(max));
        let status = self
            .message
            .clone()
            .or_else(|| hovering.then(|| (tr("파일을 놓아 이 대화에 첨부하세요.", "Drop files to attach them to this chat.").to_owned(), false)));
        let files = self.attachments.get(&room.id).map_or(0, Vec::len);
        let thumbnails = self
            .attachments
            .get(&room.id)
            .is_some_and(|files| files.iter().any(Attachment::is_image));
        let attachments_height = match (files, thumbnails) {
            (0, _) => 0.0,
            (_, true) => 70.0,
            (_, false) => 36.0,
        };
        let queued = self
            .queue
            .iter()
            .filter(|item| item.room_id == room.id)
            .count();
        let queue_height = if queued == 0 {
            0.0
        } else {
            22.0 + queued.min(4) as f32 * QUEUE_ROW
        };
        let pane_height = height
            + attachments_height
            + queue_height
            + if status.is_some() { 20.0 } else { 0.0 };
        egui::TopBottomPanel::bottom("composer")
            .exact_height(pane_height)
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin::symmetric(20, 10)))
            .show(ctx, |ui| {
                centered(ui, COLUMN, |ui| {
                    if let Some((note, error)) = status {
                        ui.add(
                            egui::Label::new(RichText::new(&note).size(12.0).color(if error {
                                p.error
                            } else {
                                p.success
                            }))
                            .truncate(),
                        )
                        .on_hover_text(note);
                    }
                    if queued > 0 {
                        self.queue_list(ui, room, p, queue_height);
                    }
                    let (card, drop) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), height + attachments_height - 22.0),
                        egui::Sense::hover(),
                    );
                    // 채팅에 나온 파일을 끌어다 놓으면 첨부한다.
                    let carried = drop.dnd_hover_payload::<PathBuf>().is_some();
                    if let Some(path) = drop.dnd_release_payload::<PathBuf>() {
                        self.add_files(&room.id, vec![(*path).clone()]);
                        self.focus_composer = true;
                    }
                    let outline = if hovering || carried { p.action } else { p.line };
                    ui.painter().rect(
                        card,
                        16.0,
                        p.surface,
                        Stroke::new(1.0_f32, outline),
                        egui::StrokeKind::Inside,
                    );
                    let inner = card.shrink2(egui::vec2(14.0, 10.0));
                    let controls = egui::Rect::from_min_max(
                        egui::pos2(inner.left(), inner.bottom() - 32.0),
                        inner.right_bottom(),
                    );
                    let edit_bottom = controls.top() - 4.0 - attachments_height;
                    let editor =
                        egui::Rect::from_min_max(inner.min, egui::pos2(inner.right(), edit_bottom));
                    self.editor_width = editor.width() - 4.0;
                    let edit = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(editor), |ui| {
                            ui.set_clip_rect(editor.intersect(ui.clip_rect()));
                            let hint = if room.mode == "demo" {
                                tr("데모에서 작업 지시를 보내 보세요", "Send a request to the demo").into()
                            } else if self.status(room) == chat::Status::Waiting {
                                tr("위 질문에 직접 답하려면 여기에 적어 보내세요", "To answer in your own words, type here and send").into()
                            } else if self.duo_running(&room.id) {
                                tr("두 AI에게 할 말을 적으면 다음 차례에 전달합니다", "Type a note for both AIs; it is delivered on the next turn").into()
                            } else if busy {
                                tr("작업 중에도 다음 요청을 적어 두면 끝난 뒤 이어서 보냅니다", "You can write the next request now; it is sent when this work ends").into()
                            } else {
                                trf!("{}에게 작업을 요청하세요", "Ask {} to do something", room.name(room.recipient()))
                            };
                            let mut area = ScrollArea::vertical()
                                .id_salt("draft-scroll")
                                .max_height(editor.height())
                                .auto_shrink([false, false]);
                            if let Some(offset) = self.draft_scroll.take() {
                                area = area.vertical_scroll_offset(offset);
                            }
                            let scrolled = area.show(ui, |ui| {
                                let origin = ui.max_rect().top();
                                let output = TextEdit::multiline(&mut self.draft)
                                    .id_salt("draft")
                                    .desired_width(ui.available_width())
                                    .desired_rows(1)
                                    .min_size(egui::vec2(0.0, editor.height()))
                                    .margin(Margin::symmetric(0, 2))
                                    .frame(false)
                                    .hint_text(RichText::new(hint).color(p.muted))
                                    .return_key(egui::KeyboardShortcut::new(
                                        egui::Modifiers::SHIFT,
                                        egui::Key::Enter,
                                    ))
                                    .show(ui);
                                // 커서가 있는 줄의 위·아래(내용 맨 위 기준).
                                let cursor = output.cursor_range.map(|range| {
                                    let rect = output
                                        .galley
                                        .pos_from_cursor(range.primary)
                                        .translate(output.galley_pos.to_vec2());
                                    (rect.top() - origin, rect.bottom() - origin)
                                });
                                (output.response, cursor)
                            });
                            let (response, cursor) = scrolled.inner;
                            // 입력하거나 커서를 옮기면, 커서 줄이 보이도록 다음 프레임의 스크롤 위치를 정한다.
                            let moved = ctx.input(|input| {
                                input.events.iter().any(|event| {
                                    matches!(
                                        event,
                                        egui::Event::Key { pressed: true, .. }
                                            | egui::Event::Text(_)
                                            | egui::Event::Paste(_)
                                            | egui::Event::Ime(_)
                                    )
                                })
                            });
                            if response.has_focus() && moved {
                                if let Some((top, bottom)) = cursor {
                                    let offset = scrolled.state.offset.y;
                                    let view = scrolled.inner_rect.height();
                                    let target = if bottom + 6.0 > offset + view {
                                        Some(bottom + 6.0 - view)
                                    } else if top - 4.0 < offset {
                                        Some((top - 4.0).max(0.0))
                                    } else {
                                        None
                                    };
                                    if let Some(target) = target {
                                        self.draft_scroll = Some(target);
                                        ctx.request_repaint();
                                    }
                                }
                            }
                            response
                        })
                        .inner;
                    if self.focus_composer && self.markup.is_none() {
                        edit.request_focus();
                        self.focus_composer = false;
                    }
                    if paste && self.dialog.is_none() && edit.has_focus() {
                        let pasted_text = ctx.input(|input| {
                            input
                                .events
                                .iter()
                                .any(|event| matches!(event, egui::Event::Paste(_)))
                        });
                        if !pasted_text {
                            self.attach_clipboard(&room.id, false);
                        }
                    }
                    if attachments_height > 0.0 {
                        let attachments = egui::Rect::from_min_max(
                            egui::pos2(inner.left(), edit_bottom + 2.0),
                            egui::pos2(inner.right(), controls.top()),
                        );
                        ui.scope_builder(egui::UiBuilder::new().max_rect(attachments), |ui| {
                            ui.set_clip_rect(attachments.intersect(ui.clip_rect()));
                            self.attachment_strip(ui, &room.id, p);
                        });
                    }
                    let sent = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(controls), |ui| {
                            self.composer_actions(ui, room, p)
                        })
                        .inner;
                    let enter = edit.has_focus()
                        && self.dialog.is_none()
                        && ctx.input(|input| {
                            input.key_pressed(egui::Key::Enter)
                                && !input.modifiers.shift
                                && !input
                                    .events
                                    .iter()
                                    .any(|event| matches!(event, egui::Event::Ime(_)))
                        });
                    if sent || enter {
                        if self.answer_with_draft(room) {
                            // 떠 있는 질문의 답으로 보냈다.
                        } else if self.duo_running(&room.id) {
                            self.pass_note(room);
                        } else if self.busy(&room.id) {
                            self.queue_draft(room);
                        } else {
                            self.send_draft(ctx, room);
                        }
                    }
                });
            });
        self.composer_splitter(ctx, p, height, max);
        if self.dialog.is_none() {
            self.composer_suggestions(ctx, room, p);
        }
    }

    fn queue_list(&mut self, ui: &mut Ui, room: &Room, p: Palette, height: f32) {
        let mut send_now = None;
        let mut remove = None;
        let paused = self.queue_paused;
        ui.allocate_ui(egui::vec2(ui.available_width(), height - 4.0), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if paused {
                        tr("대기 중인 요청 · 작업을 중지해 자동 전송을 멈췄습니다", "Queued requests · sending is paused because you stopped the work")
                    } else {
                        tr("대기 중인 요청 · 지금 작업이 끝나면 순서대로 보냅니다", "Queued requests · sent in order when the current work ends")
                    })
                    .size(11.5)
                    .color(p.muted),
                );
                if paused && ui.small_button(tr("다시 시작", "Resume")).clicked() {
                    self.queue_paused = false;
                }
            });
            ScrollArea::vertical()
                .id_salt("queue")
                .max_height(height - 24.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (index, item) in self
                        .queue
                        .iter()
                        .filter(|item| item.room_id == room.id)
                        .enumerate()
                    {
                        Frame::new()
                            .fill(p.user)
                            .corner_radius(6.0)
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.set_height(QUEUE_ROW - 6.0);
                                    ui.label(
                                        RichText::new(format!("{}", index + 1))
                                            .size(11.0)
                                            .color(p.muted),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .small_button("×")
                                            .on_hover_text(tr("대기열에서 빼기", "Remove from queue"))
                                            .clicked()
                                        {
                                            remove = Some(item.id.clone());
                                        }
                                        if ui
                                            .small_button(tr("지금 보내기", "Send now"))
                                            .on_hover_text(
                                                tr("진행 중인 작업을 멈추고 이 요청을 바로 보냅니다", "Stop the current work and send this request right away"),
                                            )
                                            .clicked()
                                        {
                                            send_now = Some(item.id.clone());
                                        }
                                        let mut text = item.text.replace(['\r', '\n'], " ");
                                        if !item.attachments.is_empty() {
                                            text = trf!("[첨부 {}개] {text}", "[{} attached] {text}", item.attachments.len());
                                        }
                                        ui.add(
                                            egui::Label::new(RichText::new(&text).size(12.5))
                                                .truncate(),
                                        )
                                        .on_hover_text(&item.text);
                                    });
                                });
                            });
                        ui.add_space(2.0);
                    }
                });
        });
        if let Some(id) = remove {
            self.queue.retain(|item| item.id != id);
        }
        if let Some(id) = send_now {
            self.send_queued_now(&id);
        }
    }

    fn composer_actions(&mut self, ui: &mut Ui, room: &Room, p: Palette) -> bool {
        let mut send = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let to = room.recipient();
            let name = room.name(to);
            let codex_ready = self
                .agents
                .iter()
                .any(|agent| agent.id == "codex" && agent.executable.is_some());
            avatar(ui, p, to, name, 23.0);
            let recipient = trf!("{name}에게", "To {name}");
            let accent = p.agent(to).accent;
            let text_width = ui
                .painter()
                .layout_no_wrap(recipient.clone(), egui::FontId::proportional(12.0), accent)
                .size()
                .x;
            let arrow = if codex_ready { 12.0 } else { 0.0 };
            let width = (text_width + 2.0 + arrow).min((ui.available_width() - 330.0).clamp(30.0, 110.0));
            let sense = if codex_ready { egui::Sense::click() } else { egui::Sense::hover() };
            let (name_rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), sense);
            let text_rect = egui::Rect::from_min_max(name_rect.min, egui::pos2(name_rect.right() - arrow, name_rect.bottom()));
            workspace::single_line(ui, text_rect, &recipient, 12.0, accent);
            if codex_ready {
                let center = egui::pos2(name_rect.right() - 5.0, name_rect.center().y);
                let ink = if response.hovered() { p.ink } else { p.muted };
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![center + egui::vec2(-3.5, -2.0), center + egui::vec2(3.5, -2.0), center + egui::vec2(0.0, 2.5)],
                    ink,
                    egui::Stroke::NONE,
                ));
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }
            let response = response.on_hover_text(if codex_ready {
                tr("눌러서 받는 사람 바꾸기", "Click to change who receives it")
            } else {
                tr("Codex CLI를 연결하면 Codex에게도 보낼 수 있습니다", "Connect the Codex CLI to send to Codex too")
            });
            let mut pick = None;
            egui::Popup::menu(&response).gap(5.0).show(|ui| {
                for agent in ["claude", "codex"] {
                    if ui.selectable_label(to == agent, trf!("{}에게", "To {}", room.name(agent))).clicked() {
                        pick = Some(agent);
                        ui.close();
                    }
                }
            });
            if self.state.billing.api(to) {
                ui.label(RichText::new("API").size(10.5).family(bold()).color(p.muted))
                    .on_hover_text(trf!("{}는 구독이 아니라 API 크레딧으로 청구됩니다", "{} is billed to API credits, not the subscription", name));
            }
            if let Some(agent) = pick.filter(|agent| *agent != to) {
                if let Some(slot) = self.find_mut(&room.id) {
                    slot.recipient = agent.into();
                }
                self.save();
                self.focus_composer = true;
            }
            ui.add_space(6.0);
            let attach = icon_button(ui, p, Icon::Attach, tr("첨부", "Attach"), [30.0, 30.0], false);
            egui::Popup::menu(&attach).gap(5.0).show(|ui| {
                if ui.button(tr("파일 선택", "Choose files")).clicked() {
                    ui.close();
                    if let Some(paths) = rfd::FileDialog::new()
                        .set_title(tr("첨부할 파일 선택", "Choose files to attach"))
                        .set_directory(&room.cwd)
                        .pick_files()
                    {
                        self.add_files(&room.id, paths);
                        self.focus_composer = true;
                    }
                }
                if ui.button(tr("폴더 참조", "Reference a folder")).clicked() {
                    ui.close();
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title(tr("참조할 폴더 선택", "Choose a folder to reference"))
                        .set_directory(&room.cwd)
                        .pick_folder()
                    {
                        if !self.draft.is_empty() && !self.draft.ends_with(char::is_whitespace) {
                            self.draft.push(' ');
                        }
                        self.draft.push_str(&format!("@\"{}\" ", path.display()));
                        self.focus_composer = true;
                    }
                }
                if ui.button(tr("클립보드 붙여넣기", "Paste from clipboard")).clicked() {
                    ui.close();
                    self.attach_clipboard(&room.id, true);
                    self.focus_composer = true;
                }
            });
            if icon_button(
                ui,
                p,
                Icon::Command,
                tr("슬래시 명령과 스킬", "Slash commands and skills"),
                [30.0, 30.0],
                false,
            )
            .clicked()
            {
                if !self.draft.starts_with('/') {
                    self.draft.insert(0, '/');
                }
                self.focus_composer = true;
            }
            if ui
                .add_sized([30.0, 30.0], Button::new("@").frame(false))
                .on_hover_text(tr("프로젝트 파일 참조", "Reference project files"))
                .clicked()
            {
                if !self.draft.is_empty() && !self.draft.ends_with(char::is_whitespace) {
                    self.draft.push(' ');
                }
                self.draft.push('@');
                self.focus_composer = true;
            }
            if icon_button(ui, p, Icon::Session, tr("세션 참조", "Reference a session"), [30.0, 30.0], false).clicked() {
                self.open_sessions(true);
            }
            if room.mode != "demo" {
                self.model_picker(ui, room, p);
                ui.add_space(8.0);
                self.duo_button(ui, room, p);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let has_input = !self.draft.trim().is_empty()
                    || self
                        .attachments
                        .get(&room.id)
                        .is_some_and(|files| !files.is_empty());
                let here = self.busy(&room.id);
                if here {
                    if icon_button(ui, p, Icon::Stop, tr("작업 중지", "Stop"), [34.0, 32.0], true).clicked() {
                        if let Some(running) = self.run_in(&room.id) {
                            running.stop.store(true, Ordering::Release);
                        }
                        self.queue_paused = true;
                    }
                }
                if !here || has_input {
                    let queue = here;
                    let note = self.duo_running(&room.id);
                    let response = ui
                        .add_enabled(
                            has_input,
                            Button::new("")
                                .min_size(egui::vec2(34.0, 32.0))
                                .corner_radius(16.0)
                                .fill(if has_input { p.action } else { p.rail })
                                .stroke(Stroke::new(1.0_f32, p.line)),
                        )
                        .on_hover_text(if note {
                            tr("다음 차례에 전달 · Enter", "Deliver on the next turn · Enter")
                        } else if queue {
                            tr("대기열에 추가 · Enter\n지금 작업이 끝나면 보냅니다", "Add to queue · Enter\nSent when the current work ends")
                        } else {
                            tr("보내기 · Enter", "Send · Enter")
                        });
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            has_input,
                            if queue { tr("대기열에 추가", "Add to queue") } else { tr("보내기", "Send") },
                        )
                    });
                    workspace::draw_icon(
                        ui.painter(),
                        response.rect.center(),
                        Icon::Send,
                        if has_input { p.action_ink } else { p.muted },
                    );
                    send = response.clicked();
                }
                if ui.available_width() > 96.0 {
                    ui.add_space(6.0);
                    self.context_meter(ui, room, p);
                }
            });
        });
        send
    }

    /// 입력창 아래 줄의 모델·추론 수준 선택.
    fn model_picker(&mut self, ui: &mut Ui, room: &Room, p: Palette) {
        let choice = &room.models;
        let mut label = claude_label(choice.claude_model.as_deref());
        if let Some(effort) = &choice.claude_effort {
            label.push_str(&format!(" · {}", effort_label(effort)));
        }
        let button = ui
            .add(
                Button::new(RichText::new(format!("{label}  ▼")).size(12.0).color(p.muted))
                    .frame(false),
            )
            .on_hover_text(tr("Claude 모델과 추론 수준", "Claude model and reasoning effort"));
        let mut next = choice.clone();
        let mut open_tasks = false;
        egui::Popup::menu(&button)
            .gap(5.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(380.0);
                egui::Grid::new("room-models")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new(tr("모델", "Model")).color(p.claude.accent));
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut next.claude_model, None, tr("기본", "Default"))
                                .on_hover_text(tr("Claude Code에 설정된 모델", "The model set in Claude Code"));
                            for (id, name) in CLAUDE_MODELS {
                                ui.selectable_value(&mut next.claude_model, Some(id.to_owned()), name);
                            }
                        });
                        ui.end_row();
                        ui.label(RichText::new(tr("추론", "Effort")).color(p.claude.accent));
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut next.claude_effort, None, tr("기본", "Default"));
                            for effort in CLAUDE_EFFORTS {
                                ui.selectable_value(
                                    &mut next.claude_effort,
                                    Some(effort.to_owned()),
                                    effort_label(effort),
                                );
                            }
                        });
                        ui.end_row();
                        ui.label(RichText::new(tr("권한", "Permissions")).color(p.claude.accent));
                        ui.horizontal_wrapped(|ui| {
                            let current =
                                next.permission.clone().unwrap_or_else(|| "acceptEdits".into());
                            for (id, name, hint) in permissions() {
                                if ui
                                    .selectable_label(current == id, name)
                                    .on_hover_text(hint)
                                    .clicked()
                                {
                                    next.permission = (id != "acceptEdits").then(|| id.to_owned());
                                }
                            }
                        });
                        ui.end_row();
                    });
                ui.separator();
                if ui
                    .button(tr("작업 종류별 모델", "Models by task type"))
                    .on_hover_text(tr("Codex 모델과 공동 개발에서 쓰는 모델은 작업 종류마다 정합니다", "Codex models and the models used in joint development are set per task type"))
                    .clicked()
                {
                    open_tasks = true;
                    ui.close();
                }
            });
        if open_tasks {
            self.message = None;
            self.dialog = Some(Dialog::Tasks);
        }
        if next != room.models {
            if self.busy(&room.id) {
                self.notice(tr("바꾼 모델은 다음 요청부터 적용됩니다.", "The new model applies from the next request."));
            }
            if let Some(slot) = self.find_mut(&room.id) {
                slot.models = next;
            }
            self.save();
        }
    }

    fn composer_suggestions(&mut self, ctx: &Context, room: &Room, p: Palette) {
        let suggestions = self.suggestions(room);
        let height = (suggestions.len() as f32 * 30.0 + 12.0)
            .min((ctx.available_rect().height() - 100.0).clamp(0.0, 128.0));
        if !suggestions.is_empty() && height >= 40.0 {
            egui::TopBottomPanel::bottom("composer-suggestions")
                .exact_height(height)
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(p.surface)
                        .inner_margin(Margin::symmetric(20, 4)),
                )
                .show(ctx, |ui| {
                    centered(ui, COLUMN, |ui| {
                        ScrollArea::vertical().show(ui, |ui| {
                            for (label, kind, value) in suggestions {
                                if ui
                                    .add(Button::new(format!("{label}  ·  {kind}")).frame(false))
                                    .clicked()
                                {
                                    self.draft = value;
                                    self.focus_composer = true;
                                }
                            }
                        });
                    });
                });
        }
    }
}
