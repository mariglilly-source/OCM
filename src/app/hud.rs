use super::*;
use ocm::usage::{self, Limits, Window};

/// 사이드바 아래에 고정되는 사용량 영역의 높이.
pub(super) const HEIGHT: f32 = 64.0;
const REFRESH: Duration = Duration::from_secs(30);

fn clock(at: i64, now: i64) -> String {
    let Some(time) = chrono::DateTime::from_timestamp(at, 0) else {
        return String::new();
    };
    let local = time.with_timezone(&chrono::Local);
    let pattern = if (at - now).abs() < 20 * 3600 {
        "%H:%M"
    } else {
        tr("%m월 %d일 %H:%M", "%b %-d %H:%M")
    };
    local.format(pattern).to_string()
}

fn reset_line(label: &str, window: Option<Window>, now: i64) -> String {
    let Some(window) = window else {
        return trf!("{label} · 기록 없음", "{label} · no data");
    };
    let left = window
        .remaining(now)
        .map_or(tr("사용률 없음", "usage unknown").into(), |left| trf!("{left:.0}% 남음", "{left:.0}% left"));
    match window.resets_at {
        Some(at) if at > now => trf!("{label} · {left} · {} 초기화", "{label} · {left} · resets {}", clock(at, now)),
        Some(_) => trf!("{label} · {left} · 초기화 시각 지남", "{label} · {left} · reset time passed"),
        None => format!("{label} · {left}"),
    }
}

/// 한 AI에 한 줄. 5시간과 주간 가운데 더 적게 남은 쪽을 보여 주고, 둘 다는 풍선말에 적는다.
fn meter(ui: &mut Ui, p: Palette, accent: Color32, name: &str, limits: Option<&Limits>, empty: &str, now: i64) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::hover());
    let windows = [
        (tr("5시간", "5h"), limits.and_then(|limits| limits.short)),
        (tr("주간", "Week"), limits.and_then(|limits| limits.week)),
    ];
    let tight = windows
        .iter()
        .filter_map(|(label, window)| Some((*label, window.as_ref()?.remaining(now)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let painter = ui.painter();
    let font = egui::FontId::proportional(12.0);
    painter.text(rect.left_center(), Align2::LEFT_CENTER, name, font.clone(), p.ink);
    let track = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 52.0, rect.center().y - 2.0),
        egui::pos2(rect.right() - 84.0, rect.center().y + 2.0),
    );
    painter.rect_filled(track, 2.0, p.line);
    let low = tight.is_some_and(|(_, left)| left < 15.0);
    if let Some((_, left)) = tight.filter(|(_, left)| *left > 0.0) {
        let mut fill = track;
        fill.set_width((track.width() * left / 100.0).max(4.0));
        painter.rect_filled(fill, 2.0, if low { p.error } else { accent });
    }
    painter.text(
        egui::pos2(rect.right() - 40.0, rect.center().y),
        Align2::RIGHT_CENTER,
        tight.map_or("–".into(), |(_, left)| format!("{left:.0}%")),
        font,
        if low { p.error } else { p.ink },
    );
    painter.text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        tight.map_or("", |(label, _)| label),
        egui::FontId::proportional(11.5),
        p.muted,
    );
    let mut hint = match limits {
        Some(limits) => {
            let mut text = name.to_owned();
            if let Some(plan) = &limits.plan {
                text.push_str(&format!(" · {plan}"));
            }
            for (label, window) in windows {
                text.push('\n');
                text.push_str(&reset_line(label, window, now));
            }
            text
        }
        None => format!("{name} · {empty}"),
    };
    if let Some(seen) = limits.and_then(|limits| limits.seen_at) {
        hint.push_str(&trf!("\n{} 기준, 마지막으로 호출했을 때의 값", "\nAs of {}, from the last call", clock(seen, now)));
    }
    response.on_hover_text(hint);
}

impl Desktop {
    /// Codex 세션 기록을 주기적으로 다시 읽는다. 파일 읽기는 별도 스레드에서 한다.
    pub(super) fn poll_usage(&mut self) {
        if let Some(rx) = &self.usage_rx {
            match rx.try_recv() {
                Ok(limits) => {
                    self.codex_limits = limits;
                    self.usage_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.usage_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            return;
        }
        if self
            .usage_checked
            .is_some_and(|checked| checked.elapsed() < REFRESH)
        {
            return;
        }
        self.usage_checked = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(usage::codex());
        });
        self.usage_rx = Some(rx);
    }

    pub(super) fn refresh_usage(&mut self) {
        self.usage_checked = None;
    }

    pub(super) fn usage_hud(&self, ui: &mut Ui, p: Palette) {
        let now = chrono::Utc::now().timestamp();
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(tr("남은 사용량", "Usage left")).size(12.0).color(p.muted));
        ui.add_space(2.0);
        let claude = (!self.state.claude_limits.is_empty()).then_some(&self.state.claude_limits);
        let empty = match self.auth {
            "ready" => tr("다음 응답부터 표시", "Shown after next reply"),
            "login" => tr("로그인 필요", "Sign-in needed"),
            "missing" => tr("연결 필요", "Setup needed"),
            _ => tr("확인 중", "Checking"),
        };
        meter(ui, p, p.claude.accent, "Claude", claude, empty, now);
        meter(ui, p, p.codex.accent, "Codex", self.codex_limits.as_ref(), tr("기록 없음", "No data"), now);
    }
}
