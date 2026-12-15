//! 첨부 이미지에 마커로 표시하는 편집 창.

use super::*;
use image::RgbaImage;

#[derive(Clone)]
pub(crate) struct Line {
    color: Color32,
    /// 이미지 픽셀 단위 굵기.
    width: f32,
    /// 이미지 픽셀 좌표.
    points: Vec<egui::Pos2>,
}

pub(crate) struct Markup {
    room: String,
    index: usize,
    name: String,
    base: RgbaImage,
    texture: egui::TextureHandle,
    lines: Vec<Line>,
    color: Color32,
    /// 화면에 보이는 굵기(픽셀).
    width: f32,
    highlighter: bool,
    /// 지난 프레임에 이미지를 그린 화면 위치.
    canvas: egui::Rect,
}

fn colors() -> [(u32, &'static str); 6] {
    [
    (0xff3b30, tr("빨강", "Red")),
    (0xffcc00, tr("노랑", "Yellow")),
    (0x34c759, tr("초록", "Green")),
    (0x0a84ff, tr("파랑", "Blue")),
    (0x111111, tr("검정", "Black")),
    (0xffffff, tr("흰색", "White")),
    ]
}

/// 선을 이미지에 그린다. 한 선 안에서 겹친 부분은 한 번만 칠해 형광펜 농도가 고르다.
pub(crate) fn rasterize(base: &RgbaImage, lines: &[Line]) -> RgbaImage {
    let mut image = base.clone();
    let (w, h) = image.dimensions();
    let mut mask = vec![false; (w * h) as usize];
    for line in lines {
        mask.fill(false);
        let radius = (line.width / 2.0).max(0.5);
        let stamp = |mask: &mut [bool], center: egui::Pos2| {
            let x0 = (center.x - radius).floor().max(0.0) as u32;
            let y0 = (center.y - radius).floor().max(0.0) as u32;
            let x1 = ((center.x + radius).ceil() as u32).min(w.saturating_sub(1));
            let y1 = ((center.y + radius).ceil() as u32).min(h.saturating_sub(1));
            if center.x + radius < 0.0 || center.y + radius < 0.0 {
                return;
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let dx = x as f32 + 0.5 - center.x;
                    let dy = y as f32 + 0.5 - center.y;
                    if dx * dx + dy * dy <= radius * radius {
                        mask[(y * w + x) as usize] = true;
                    }
                }
            }
        };
        let step = (radius / 2.0).max(0.5);
        for pair in line.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let count = ((b - a).length() / step).ceil().max(1.0) as usize;
            for i in 0..=count {
                stamp(&mut mask, a + (b - a) * (i as f32 / count as f32));
            }
        }
        if let [only] = line.points.as_slice() {
            stamp(&mut mask, *only);
        }
        let alpha = line.color.a() as f32 / 255.0;
        let [r, g, b, _] = line.color.to_srgba_unmultiplied();
        for (index, hit) in mask.iter().enumerate() {
            if !*hit {
                continue;
            }
            let pixel = image.get_pixel_mut(index as u32 % w, index as u32 / w);
            for (channel, value) in [r, g, b].into_iter().enumerate() {
                pixel[channel] =
                    (value as f32 * alpha + pixel[channel] as f32 * (1.0 - alpha)).round() as u8;
            }
            pixel[3] = pixel[3].max((alpha * 255.0) as u8);
        }
    }
    image
}

impl Markup {
    #[cfg(test)]
    pub(crate) fn line_count(&self) -> usize {
        self.lines.len()
    }

    #[cfg(test)]
    pub(crate) fn canvas(&self) -> egui::Rect {
        self.canvas
    }
}

impl Desktop {
    pub(super) fn open_markup(&mut self, ctx: &Context, room: &str, index: usize) {
        let Some(file) = self.attachments.get(room).and_then(|files| files.get(index)) else {
            return;
        };
        let name = file.name();
        match file.image() {
            Ok(base) => {
                let size = [base.width() as usize, base.height() as usize];
                let texture = ctx.load_texture(
                    "markup-base",
                    egui::ColorImage::from_rgba_unmultiplied(size, base.as_raw()),
                    egui::TextureOptions::LINEAR,
                );
                self.markup = Some(Markup {
                    room: room.into(),
                    index,
                    name,
                    base,
                    texture,
                    lines: Vec::new(),
                    color: Color32::from_rgb(0xff, 0x3b, 0x30),
                    width: 8.0,
                    highlighter: false,
                    canvas: egui::Rect::NOTHING,
                });
            }
            Err(error) => self.error(trf!("이미지를 열 수 없습니다 · {error}", "Could not open the image · {error}")),
        }
    }

    pub(super) fn markup_window(&mut self, ctx: &Context, p: Palette) {
        let Some(mut markup) = self.markup.take() else {
            return;
        };
        let mut done: Option<bool> = None;
        egui::Modal::new(egui::Id::new("markup")).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(trf!("마커 · {}", "Marker · {}", markup.name)).family(super::bold()).size(16.0));
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (hex, name) in colors() {
                    let color = Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::click());
                    let selected = markup.color.to_opaque() == color;
                    ui.painter().circle_filled(rect.center(), 9.0, color);
                    ui.painter().circle_stroke(
                        rect.center(),
                        11.0,
                        Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, if selected { p.ink } else { p.line }),
                    );
                    if response.on_hover_text(name).clicked() {
                        markup.color = color;
                    }
                }
                ui.add_space(8.0);
                ui.label(tr("굵기", "Width"));
                ui.add(egui::Slider::new(&mut markup.width, 2.0..=40.0).show_value(false));
                ui.checkbox(&mut markup.highlighter, tr("형광펜", "Highlighter"))
                    .on_hover_text(tr("반투명하게 칠해 밑의 글씨가 보입니다", "Paints see-through so the text below stays readable"));
                if ui
                    .add_enabled(!markup.lines.is_empty(), Button::new(tr("되돌리기", "Undo")))
                    .clicked()
                {
                    markup.lines.pop();
                }
                if ui
                    .add_enabled(!markup.lines.is_empty(), Button::new(tr("모두 지우기", "Clear all")))
                    .clicked()
                {
                    markup.lines.clear();
                }
            });
            ui.add_space(6.0);
            let bounds = ctx.screen_rect().size() - egui::vec2(140.0, 230.0);
            let size = egui::vec2(markup.base.width() as f32, markup.base.height() as f32);
            let scale = (bounds.x / size.x).min(bounds.y / size.y).min(1.0).max(0.05);
            // 오른쪽 단추 메뉴를 받으려고 누르기도 감지한다. 끌지 않고 한 번 누르면 점을 찍는다.
            let (rect, response) = ui.allocate_exact_size(size * scale, egui::Sense::click_and_drag());
            markup.canvas = rect;
            egui::Image::new(&markup.texture).paint_at(ui, rect);
            let to_image = |pos: egui::Pos2| ((pos - rect.min) / scale).to_pos2();
            let color = if markup.highlighter {
                markup.color.gamma_multiply(0.45)
            } else {
                markup.color
            };
            if response.drag_started() {
                // 끌기는 조금 움직인 뒤에 시작되므로 처음 누른 자리부터 긋는다.
                let origin = ui.input(|input| input.pointer.press_origin());
                if let Some(pos) = origin.or_else(|| response.interact_pointer_pos()) {
                    markup.lines.push(Line {
                        color,
                        width: markup.width / scale,
                        points: vec![to_image(pos)],
                    });
                }
            } else if response.dragged() {
                if let (Some(pos), Some(line)) =
                    (response.interact_pointer_pos(), markup.lines.last_mut())
                {
                    let point = to_image(pos);
                    if line.points.last().is_none_or(|last| last.distance(point) * scale >= 1.5) {
                        line.points.push(point);
                    }
                }
            }
            if response.clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    markup.lines.push(Line { color, width: markup.width / scale, points: vec![to_image(pos)] });
                }
            }
            if response.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            // 지금까지 칠한 표시를 얹은 그림을 복사하거나 저장한다.
            let marked = &markup;
            self.image_menu(&response, &marked.name, None, &|| Ok(rasterize(&marked.base, &marked.lines)));
            let painter = ui.painter_at(rect);
            for line in &markup.lines {
                let points: Vec<_> = line
                    .points
                    .iter()
                    .map(|point| rect.min + point.to_vec2() * scale)
                    .collect();
                let stroke = Stroke::new(line.width * scale, line.color);
                if points.len() == 1 {
                    painter.circle_filled(points[0], line.width * scale / 2.0, line.color);
                } else {
                    painter.add(egui::Shape::line(points.clone(), stroke));
                    for point in [points[0], points[points.len() - 1]] {
                        painter.circle_filled(point, line.width * scale / 2.0, line.color);
                    }
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        Button::new(RichText::new(tr("적용", "Apply")).family(super::bold()).color(p.action_ink))
                            .fill(p.action),
                    )
                    .on_hover_text(tr("표시한 이미지로 첨부를 바꿉니다", "Replace the attachment with the marked image"))
                    .clicked()
                {
                    done = Some(true);
                }
                if ui.button(tr("취소", "Cancel")).clicked() {
                    done = Some(false);
                }
                ui.label(
                    RichText::new(tr("이미지 위를 끌어서 칠합니다", "Drag on the image to draw"))
                        .small()
                        .color(p.muted),
                );
            });
        });
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            done = Some(false);
        }
        match done {
            None => self.markup = Some(markup),
            Some(false) => self.focus_composer = true,
            Some(true) => {
                if !markup.lines.is_empty() {
                    let image = rasterize(&markup.base, &markup.lines);
                    if let Some(slot) = self
                        .attachments
                        .get_mut(&markup.room)
                        .and_then(|files| files.get_mut(markup.index))
                    {
                        *slot = Attachment::Marked {
                            name: media::marked_name(&markup.name),
                            image,
                        };
                    }
                }
                self.focus_composer = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterize_paints_line_and_blends_highlighter_once() {
        let base = RgbaImage::from_pixel(40, 20, image::Rgba([255, 255, 255, 255]));
        let solid = Line {
            color: Color32::from_rgb(255, 0, 0),
            width: 4.0,
            points: vec![egui::pos2(5.0, 10.0), egui::pos2(35.0, 10.0)],
        };
        let out = rasterize(&base, &[solid]);
        assert_eq!(out.get_pixel(20, 10).0, [255, 0, 0, 255]);
        assert_eq!(out.get_pixel(20, 2).0, [255, 255, 255, 255]);

        // 같은 자리를 여러 번 지나가도 형광펜 농도는 한 번만 적용된다.
        let pen = Line {
            color: Color32::from_rgb(0, 0, 255).gamma_multiply(0.5),
            width: 6.0,
            points: vec![
                egui::pos2(5.0, 10.0),
                egui::pos2(30.0, 10.0),
                egui::pos2(5.0, 10.0),
            ],
        };
        let out = rasterize(&base, &[pen]);
        let pixel = out.get_pixel(15, 10).0;
        assert!(pixel[0] > 100 && pixel[0] < 160, "{pixel:?}");
        assert_eq!(media::marked_name("화면.png"), "화면-표시.png");
        assert_eq!(media::marked_name("화면-표시.png"), "화면-표시.png");
    }
}
