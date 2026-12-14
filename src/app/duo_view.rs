//! 공동 개발 설정, 작업 종류별 모델 표, 실행 중 끼어들기.

use super::*;
use composer::{CLAUDE_EFFORTS, CLAUDE_MODELS, effort_label};
use ocm::store::{DuoSettings, tasks, TaskModel, TaskRule, task_rule};

/// 품질 단계: 이름, Claude 모델, Codex 모델, 추론 수준.
fn levels() -> [(&'static str, &'static str, &'static str, &'static str); 3] {
    [
    (tr("절약", "Economy"), "Haiku 5.5", "GPT-5.6 Luna", tr("추론 중간", "medium effort")),
    (tr("균형", "Balanced"), "Sonnet 5.5", "GPT-6.2 Sol", tr("추론 중간", "medium effort")),
    (tr("최고", "Best"), "Opus 5.5", "GPT-6.3 Astra", tr("추론 높음", "high effort")),
    ]
}

const SLIDER: f32 = 148.0;
/// 슬라이더가 시작하는 자리. 작업 이름 칸과 담당 칸 다음이다.
const SLIDER_LEFT: f32 = 252.0;

/// 세 칸에 딱 맞춰 서는 품질 슬라이더. 누르거나 끌거나 방향키로 옮기고, 옮긴 단계를 돌려준다.
/// `level`이 없으면(모델을 직접 고른 줄) 손잡이 없이 흐리게 그린다.
fn level_slider(ui: &mut Ui, id: &str, level: Option<usize>, p: Palette) -> Option<usize> {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(SLIDER, 28.0), egui::Sense::click_and_drag());
    let last = levels().len() - 1;
    let (left, right) = (rect.left() + 9.0, rect.right() - 9.0);
    let at = |step: f32| left + (right - left) * step / last as f32;
    let mut next = None;
    if response.is_pointer_button_down_on() || response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let step = ((pos.x - left) / (right - left) * last as f32).round();
            next = Some(step.clamp(0.0, last as f32) as usize);
        }
    }
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    if response.has_focus() {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter { horizontal_arrows: true, ..Default::default() },
            )
        });
        let (back, forward) = ui.input(|input| {
            (input.key_pressed(egui::Key::ArrowLeft), input.key_pressed(egui::Key::ArrowRight))
        });
        let now = level.unwrap_or(1);
        if back {
            next = Some(now.saturating_sub(1));
        } else if forward {
            next = Some((now + 1).min(last));
        }
    }
    let shown = next.or(level);
    let painter = ui.painter();
    let line = |from: f32, to: f32, color: Color32| {
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(from, rect.center().y - 2.0), egui::pos2(to, rect.center().y + 2.0)),
            2.0,
            color,
        );
    };
    // 빈 쪽도 또렷이 보이게 테두리 색보다 밝게 한다.
    let rest = p.muted.gamma_multiply(0.45);
    line(left, right, rest);
    let step = shown.map(|step| {
        ui.ctx().animate_value_with_time(egui::Id::new((id, "level")), step as f32, 0.12)
    });
    if let Some(step) = step {
        line(left, at(step), p.action);
    }
    for index in 0..=last {
        let passed = step.is_some_and(|step| index as f32 <= step);
        painter.circle_filled(egui::pos2(at(index as f32), rect.center().y), 3.5, if passed { p.action } else { rest });
    }
    if let Some(step) = step {
        let knob = egui::pos2(at(step), rect.center().y);
        if response.hovered() || response.has_focus() {
            painter.circle_filled(knob, 13.0, p.action.gamma_multiply(0.22));
        }
        painter.circle_filled(knob, 8.0, p.action);
    }
    response.widget_info(|| {
        egui::WidgetInfo::slider(true, shown.unwrap_or(1) as f64, shown.map_or(tr("직접 고름", "Custom"), |step| levels()[step].0))
    });
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(shown.map_or(tr("모델을 직접 고른 작업입니다", "Models for this task were picked by hand").to_owned(), |step| {
            let (name, claude, codex, effort) = levels()[step];
            format!("{name} · {claude} · {codex} · {effort}")
        }));
    next
}

fn owners() -> [(&'static str, &'static str); 3] {
    [
    ("both", tr("둘이 정함", "Both")),
    ("claude", "Claude"),
    ("codex", "Codex"),
    ]
}

impl Desktop {
    /// 입력창 아래 줄의 공동 개발 버튼과 설정.
    pub(super) fn duo_button(&mut self, ui: &mut Ui, room: &Room, p: Palette) {
        let on = room.duo.on;
        let button = ui
            .add(
                Button::new(
                    RichText::new(if on { tr("공동 개발 켜짐  ▼", "Joint development on  ▼") } else { tr("공동 개발  ▼", "Joint development  ▼") })
                        .size(12.0)
                        .color(if on { p.codex.accent } else { p.muted }),
                )
                .frame(on)
                .corner_radius(6.0),
            )
            .on_hover_text(tr("Claude와 Codex가 편지를 주고받으며 이어서 개발합니다", "Claude and Codex keep developing by writing letters to each other"));
        #[cfg(debug_assertions)]
        if std::env::var("OCM_SHOW").is_ok_and(|view| view == "duo") {
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&button));
        }
        let mut next = room.duo.clone();
        let mut open_tasks = false;
        egui::Popup::menu(&button)
            // 메뉴 모양은 입력 칸과 체크 상자의 테두리를 지우므로 보통 모양을 쓴다.
            .style(egui::style::StyleModifier::default())
            .gap(5.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(330.0);
                ui.checkbox(
                    &mut next.on,
                    RichText::new(tr("이 방의 요청을 공동 개발로 진행", "Run this chat's requests as joint development")).family(super::bold()),
                );
                ui.label(
                    RichText::new(tr("목표를 보내면 두 AI가 번갈아 일하고, 서로에게 보내는 편지가 이 방에 표시됩니다.", "Send a goal and the two AIs take turns working. Their letters to each other appear in this chat."))
                        .size(11.5)
                        .color(p.muted),
                );
                ui.add_space(6.0);
                egui::Grid::new("duo-settings")
                    .num_columns(2)
                    .spacing([12.0, 7.0])
                    .show(ui, |ui| {
                        ui.label(tr("먼저 시작", "Goes first"));
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut next.first, "codex".into(), room.name("codex"));
                            ui.selectable_value(&mut next.first, "claude".into(), room.name("claude"));
                        });
                        ui.end_row();
                        ui.label(tr("최대 차례", "Max turns"));
                        ui.add(egui::DragValue::new(&mut next.turns).range(2..=200).suffix(tr("차례", " turns")));
                        ui.end_row();
                        ui.label(tr("한 차례 최대 시간", "Max time per turn"));
                        ui.add(egui::DragValue::new(&mut next.minutes).range(5..=1440).suffix(tr("분", " min")));
                        ui.end_row();
                        ui.label(tr("사용량 기준", "Usage floor"));
                        ui.add(
                            egui::DragValue::new(&mut next.floor)
                                .range(0..=90)
                                .suffix(tr("% 남으면 멈춤", "% left: stop")),
                        )
                        .on_hover_text(tr("두 AI 중 한쪽이라도 남은 사용량이 이보다 적으면 멈춥니다. 0이면 확인하지 않습니다.", "Stops when either AI has less usage left than this. 0 turns the check off."));
                        ui.end_row();
                    });
                ui.add_space(6.0);
                ui.label(tr("완료 확인 명령", "Completion check command"));
                ui.add(
                    TextEdit::singleline(&mut next.check)
                        .desired_width(f32::INFINITY)
                        .hint_text(tr("예: cargo test", "e.g. cargo test")),
                )
                .on_hover_text(tr("두 AI가 완료라고 하면 작업 폴더에서 실행합니다. 성공해야 끝납니다.", "Runs in the working folder once both AIs say the work is done. It must succeed to finish."));
                ui.checkbox(&mut next.snapshot, tr("차례마다 Git에 되돌리기 지점 남기기", "Save a Git restore point every turn"))
                    .on_hover_text(tr("브랜치와 커밋 목록은 바꾸지 않습니다. Git 저장소가 아닌 폴더에서는 건너뜁니다.", "Branches and commit history are not changed. Skipped in folders that are not Git repositories."));
                ui.separator();
                if ui.button(tr("작업 종류별 모델", "Models by task type")).clicked() {
                    open_tasks = true;
                    ui.close();
                }
                let preset = DuoSettings {
                    on: next.on,
                    ..Default::default()
                };
                if next != preset && ui.small_button(tr("기본값으로 되돌리기", "Reset to defaults")).clicked() {
                    next = preset;
                }
            });
        if open_tasks {
            self.message = None;
            self.dialog = Some(Dialog::Tasks);
        }
        if next != room.duo {
            if self.busy(&room.id) {
                self.notice(tr("바꾼 설정은 다음 공동 개발부터 적용됩니다.", "The new settings apply from the next joint development run."));
            }
            if let Some(slot) = self.find_mut(&room.id) {
                slot.duo = next;
            }
            self.save();
        }
    }

    /// 작업 종류별 담당 AI와 모델 표.
    pub(super) fn tasks_dialog(&mut self, ui: &mut Ui, p: Palette) {
        let models = self
            .codex_models
            .get_or_insert_with(agents::codex_models)
            .clone();
        let before = self.state.tasks.clone();
        ui.label(
            RichText::new(tr("작업 종류마다 맡을 AI와 품질을 정합니다. 공동 개발과 Codex 위임에 적용되고, 모든 방에서 같이 씁니다.", "Choose which AI handles each type of task and at what quality. Applies to joint development and Codex delegation in every chat."))
                .size(12.0)
                .color(p.muted),
        );
        ui.label(
            RichText::new(tr("일반 대화에서 Claude가 직접 하는 일에는 입력창에서 고른 모델을 씁니다.", "Work Claude does itself in a normal chat uses the model picked in the input box."))
                .size(12.0)
                .color(p.muted),
        );
        ui.add_space(12.0);
        // 슬라이더 양 끝의 뜻은 표 위에 한 번만 적는다.
        let (head, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
        for (x, align, text) in [
            (SLIDER_LEFT, egui::Align2::LEFT_CENTER, levels()[0].0),
            (SLIDER_LEFT + SLIDER, egui::Align2::RIGHT_CENTER, levels()[2].0),
        ] {
            ui.painter().text(
                egui::pos2(head.left() + x, head.center().y),
                align,
                text,
                egui::FontId::proportional(12.0),
                p.muted,
            );
        }
        ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
            for (id, name, about) in tasks() {
                let mut rule = task_rule(&self.state.tasks, id);
                let level = rule.current_level();
                let mut custom = self.custom_tasks.contains(id) || level.is_none();
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(96.0, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(104.0);
                            ui.label(name).on_hover_text(about)
                        },
                    );
                    // 담당 칸의 폭을 고정해 품질 단추가 줄마다 같은 자리에 오게 한다.
                    ui.allocate_ui_with_layout(
                        egui::vec2(116.0, 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(124.0);
                    egui::ComboBox::from_id_salt((id, "owner"))
                        .width(100.0)
                        .selected_text(
                            owners()
                                .into_iter()
                                .find(|(value, _)| *value == rule.owner)
                                .map_or(tr("둘이 정함", "Both"), |(_, name)| name),
                        )
                        .show_ui(ui, |ui| {
                            for (value, name) in owners() {
                                ui.selectable_value(&mut rule.owner, value.into(), name);
                            }
                        });
                        },
                    );
                    ui.add_space((ui.max_rect().left() + SLIDER_LEFT - ui.cursor().left()).max(0.0));
                    let shown = if custom { None } else { level };
                    if let Some(next) = level_slider(ui, id, shown, p) {
                        (rule.claude, rule.codex) = TaskRule::level(next);
                        custom = false;
                    }
                    ui.add_space(6.0);
                    // 고른 단계에서 실제로 일할 모델. 담당이 한쪽이면 그쪽만 적는다.
                    let models = match rule.current_level().filter(|_| !custom).map(|step| levels()[step]) {
                        None => tr("직접 고름", "Custom").to_owned(),
                        Some((_, claude, codex, _)) => match rule.owner.as_str() {
                            "claude" => claude.to_owned(),
                            "codex" => codex.to_owned(),
                            _ => format!("{claude} · {codex}"),
                        },
                    };
                    ui.label(RichText::new(models).size(12.0).color(p.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .selectable_label(custom, tr("직접", "Custom"))
                            .on_hover_text(tr("모델과 추론 수준을 하나씩 고릅니다", "Pick the model and effort one by one"))
                            .clicked()
                        {
                            custom = true;
                        }
                    });
                });
                if custom {
                    self.custom_tasks.insert(id.into());
                    ui.horizontal(|ui| {
                        ui.add_space(104.0);
                        ui.add_enabled_ui(rule.owner != "codex", |ui| {
                            let options: Vec<_> = CLAUDE_MODELS
                                .iter()
                                .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
                                .collect();
                            model_box(ui, (id, "claude-model"), &mut rule.claude, &options);
                            let efforts = CLAUDE_EFFORTS.map(String::from);
                            effort_box(ui, (id, "claude-effort"), &mut rule.claude, &efforts);
                        });
                        ui.add_enabled_ui(rule.owner != "claude", |ui| {
                            let options: Vec<_> = models
                                .iter()
                                .map(|model| (model.slug.clone(), model.name.clone()))
                                .collect();
                            model_box(ui, (id, "codex-model"), &mut rule.codex, &options);
                            let efforts = models
                                .iter()
                                .find(|model| Some(&model.slug) == rule.codex.model.as_ref())
                                .map_or_else(
                                    || ["low", "medium", "high"].map(String::from).to_vec(),
                                    |model| model.efforts.clone(),
                                );
                            effort_box(ui, (id, "codex-effort"), &mut rule.codex, &efforts);
                        });
                    });
                } else {
                    self.custom_tasks.remove(id);
                }
                if rule == TaskRule::preset(id) {
                    self.state.tasks.remove(id);
                } else {
                    self.state.tasks.insert(id.into(), rule);
                }
                ui.add_space(5.0);
            }
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(tr("이미지 생성과 웹사이트 문구는 새 대화에서 따로 처리해 긴 대화를 다시 읽는 데 사용량을 쓰지 않습니다.", "Images and website copy run in a fresh conversation, so no usage is spent rereading a long chat."))
                .size(12.0)
                .color(p.muted),
        );
        if self.state.tasks != before {
            self.save();
        }
    }

    /// 이 방에서 공동 개발이 돌고 있으면 true.
    pub(super) fn duo_running(&self, room: &str) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.room_id == room && running.notes.is_some())
    }

    /// 실행 중인 공동 개발에 사용자의 말을 건넨다. 다음 차례의 AI가 받는다.
    pub(super) fn pass_note(&mut self, room: &Room) {
        let mut text = self.draft.trim().to_owned();
        let attachments = self.attachments.get(&room.id).cloned().unwrap_or_default();
        if text.is_empty() && attachments.is_empty() {
            return;
        }
        match media::stage(
            &self.location.data.join("attachments"),
            &store::id(),
            &attachments,
        ) {
            Ok(files) if !files.is_empty() => {
                text.push_str(tr("\n\n첨부 파일", "\n\nAttached files"));
                for file in files {
                    text.push_str(&format!("\n- {}", file.path.display()));
                }
            }
            Ok(_) => {}
            Err(error) => {
                self.error(error);
                return;
            }
        }
        if let Some(mut notes) = self
            .running
            .as_ref()
            .and_then(|running| running.notes.as_ref())
            .and_then(|notes| notes.lock().ok())
        {
            notes.push(text);
        }
        self.attachments.remove(&room.id);
        self.draft.clear();
        self.suggestions = Default::default();
        self.focus_composer = true;
    }

    /// 아직 AI가 받지 않은 말. 채팅 맨 아래에 보여 준다.
    pub(super) fn waiting_notes(&self, room: &str) -> Vec<String> {
        self.running
            .as_ref()
            .filter(|running| running.room_id == room)
            .and_then(|running| running.notes.as_ref())
            .and_then(|notes| notes.lock().ok().map(|notes| notes.clone()))
            .unwrap_or_default()
    }

    /// 공동 개발이 끝날 때까지 전달하지 못한 말을 대기열 맨 앞으로 옮긴다.
    pub(super) fn keep_notes(&mut self, room: &str) {
        for text in self.waiting_notes(room).into_iter().rev() {
            self.queue.insert(
                0,
                Queued {
                    id: store::id(),
                    room_id: room.into(),
                    text,
                    attachments: Vec::new(),
                },
            );
        }
    }
}

fn model_box(
    ui: &mut Ui,
    salt: (&str, &str),
    choice: &mut TaskModel,
    options: &[(String, String)],
) {
    let label = match &choice.model {
        None => tr("기본값", "Default").to_owned(),
        Some(id) => options
            .iter()
            .find(|(value, _)| value == id)
            .map_or_else(|| id.clone(), |(_, name)| name.clone()),
    };
    egui::ComboBox::from_id_salt(salt)
        .width(124.0)
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (id, name) in options {
                ui.selectable_value(&mut choice.model, Some(id.clone()), name);
            }
        });
}

fn effort_box(ui: &mut Ui, salt: (&str, &str), choice: &mut TaskModel, efforts: &[String]) {
    // 모델을 바꿔 쓸 수 없게 된 추론 수준은 중간으로 맞춘다.
    if choice
        .effort
        .as_ref()
        .is_some_and(|effort| !efforts.is_empty() && !efforts.contains(effort))
    {
        choice.effort = Some("medium".into());
    }
    egui::ComboBox::from_id_salt(salt)
        .width(84.0)
        .selected_text(choice.effort.as_deref().map_or(tr("기본값", "Default"), effort_label))
        .show_ui(ui, |ui| {
            for effort in efforts {
                ui.selectable_value(&mut choice.effort, Some(effort.clone()), effort_label(effort));
            }
        });
}
