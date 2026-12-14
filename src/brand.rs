//! 앱, 로딩 화면, 설치 관리자가 같이 쓰는 그림 요소: 글꼴, 배경, 두 점 표시, STUDIO MUEIL 서명.

use crate::theme;
use eframe::egui::{self, Align2, Color32, Context, FontFamily, FontId, Pos2, Rect, Vec2};
use std::sync::Arc;

pub const CLAUDE: Color32 = Color32::from_rgb(0xff, 0x94, 0x86);
pub const CODEX: Color32 = Color32::from_rgb(0x8a, 0xb4, 0xff);

pub fn hex(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

/// 흰색에 투명도를 준 면. MUE:DESK의 유리 면 색(#AAFFFFFF)을 그대로 옮길 때 쓴다.
pub fn glass(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, alpha)
}

/// 조금 굵은 글씨(SemiBold). 제목과 이름에 쓴다.
pub fn bold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// 큰 제목용 굵은 글씨(Bold).
pub fn heavy() -> FontFamily {
    FontFamily::Name("heavy".into())
}

/// 큰 숫자용 가는 글씨(Light).
pub fn light() -> FontFamily {
    FontFamily::Name("light".into())
}

pub fn fonts(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, data) in [
        ("pretendard", theme::PRETENDARD),
        ("pretendard-semibold", theme::PRETENDARD_SEMIBOLD),
        ("pretendard-bold", theme::PRETENDARD_BOLD),
        ("pretendard-light", theme::PRETENDARD_LIGHT),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(egui::FontData::from_static(data)));
    }
    // Pretendard에 없는 글자는 운영체제의 글꼴이 받는다.
    let mut tail: Vec<String> = vec!["pretendard".into()];
    for (index, file) in crate::platform::fonts().into_iter().enumerate() {
        let name = format!("system-{index}");
        if let Ok(data) = std::fs::read(file) {
            fonts
                .font_data
                .insert(name.clone(), Arc::new(egui::FontData::from_owned(data)));
            tail.push(name);
        }
    }
    let list = fonts.families.entry(FontFamily::Proportional).or_default();
    list.insert(0, "pretendard".into());
    list.extend(tail[1..].iter().cloned());
    let list = fonts.families.entry(FontFamily::Monospace).or_default();
    list.extend(tail.iter().cloned());
    for (family, first) in [
        (bold(), "pretendard-semibold"),
        (heavy(), "pretendard-bold"),
        (light(), "pretendard-light"),
    ] {
        let mut list = vec![first.to_owned()];
        list.extend(tail.iter().cloned());
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
}

pub fn sky(ctx: &Context, width: usize, height: usize) -> egui::TextureHandle {
    ctx.load_texture(
        "mue-sky",
        egui::ColorImage::from_rgba_unmultiplied([width, height], &theme::sky(width, height)),
        egui::TextureOptions::LINEAR,
    )
}

/// 가운데가 밝고 가장자리로 사라지는 흰 빛 그림. 색은 그릴 때 입힌다.
pub fn glow(ctx: &Context) -> egui::TextureHandle {
    const SIDE: usize = 128;
    let floor = (-3.4_f32).exp();
    let mut pixels = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let dx = (x as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let dy = (y as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
            let light = (((-3.4 * (dx * dx + dy * dy)).exp() - floor) / (1.0 - floor)).max(0.0);
            pixels.extend_from_slice(&[255, 255, 255, (light * 255.0) as u8]);
        }
    }
    ctx.load_texture(
        "soft-glow",
        egui::ColorImage::from_rgba_unmultiplied([SIDE, SIDE], &pixels),
        egui::TextureOptions::LINEAR,
    )
}

/// STUDIO MUEIL 심볼(보라 원 안의 흰 얼굴)을 `side`×`side` 픽셀로 그린 RGBA.
/// 원본 `favicon.svg`의 도형을 그대로 옮겨, 큰 그림을 줄이지 않고 쓸 크기로 바로 그린다.
fn symbol(side: usize) -> Vec<u8> {
    const FINE: usize = 8;
    // 얼굴 윤곽: 시작점과 이어지는 3차 곡선들. 원본 좌표 그대로다.
    let curves: [[f32; 6]; 8] = [
        [30.0, 50.0, 56.0, 26.0, 96.0, 28.0],
        [146.0, 32.0, 194.0, 100.0, 232.0, 152.0],
        [264.0, 152.0, 296.0, 152.0, 328.0, 152.0],
        [366.0, 100.0, 414.0, 32.0, 464.0, 28.0],
        [504.0, 26.0, 530.0, 50.0, 538.0, 104.0],
        [548.0, 156.0, 556.0, 212.0, 546.0, 270.0],
        [530.0, 370.0, 410.0, 456.0, 280.0, 456.0],
        [150.0, 456.0, 30.0, 370.0, 14.0, 270.0],
    ];
    let mut outline = vec![(22.0_f32, 104.0_f32)];
    for [ax, ay, bx, by, cx, cy] in curves.into_iter().chain([[4.0, 212.0, 12.0, 156.0, 22.0, 104.0]]) {
        let (sx, sy) = *outline.last().expect("start");
        for step in 1..=16 {
            let t = step as f32 / 16.0;
            let u = 1.0 - t;
            let mix = |a: f32, b: f32, c: f32, d: f32| {
                u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
            };
            outline.push((mix(sx, ax, bx, cx), mix(sy, ay, by, cy)));
        }
    }
    let face = |x: f32, y: f32| {
        let mut inside = false;
        for pair in outline.windows(2) {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            if (y0 > y) != (y1 > y) && x < x0 + (y - y0) / (y1 - y0) * (x1 - x0) {
                inside = !inside;
            }
        }
        inside
    };
    let eye = |x: f32, y: f32, cx: f32| ((x - cx) / 30.0).powi(2) + ((y - 326.0) / 42.0).powi(2) <= 1.0;
    let stops = [[0x5b, 0x3b, 0x9b], [0x22, 0x26, 0x53], [0x10, 0x12, 0x1f]].map(|c| c.map(|v| v as f32));
    let mut rgba = Vec::with_capacity(side * side * 4);
    for py in 0..side {
        for px in 0..side {
            let (mut sum, mut hits) = ([0.0_f32; 3], 0.0_f32);
            for fy in 0..FINE {
                for fx in 0..FINE {
                    let at = |pixel: usize, fine: usize| {
                        (pixel as f32 + (fine as f32 + 0.5) / FINE as f32) / side as f32 * 48.0
                    };
                    let (x, y) = (at(px, fx), at(py, fy));
                    let far = (x - 24.0).hypot(y - 24.0);
                    if far > 23.0 {
                        continue;
                    }
                    let (u, v) = ((x - 9.4) / 0.0525, (y - 12.6) / 0.0525);
                    let color = if eye(u, v, 184.0) || eye(u, v, 376.0) {
                        [17.0; 3]
                    } else if face(u, v) {
                        [255.0; 3]
                    } else {
                        let t = (((x - 6.0) * 36.0 + (y - 4.0) * 40.0) / (36.0 * 36.0 + 40.0 * 40.0)).clamp(0.0, 1.0);
                        let (a, b, part) = if t < 0.54 {
                            (stops[0], stops[1], t / 0.54)
                        } else {
                            (stops[1], stops[2], (t - 0.54) / 0.46)
                        };
                        let ring = if far > 22.0 { 0.46 } else { 0.0 };
                        std::array::from_fn(|i| {
                            let base = a[i] + (b[i] - a[i]) * part;
                            base + (255.0 - base) * ring
                        })
                    };
                    for (total, value) in sum.iter_mut().zip(color) {
                        *total += value;
                    }
                    hits += 1.0;
                }
            }
            let shade = |value: f32| if hits > 0.0 { (value / hits).round() as u8 } else { 0 };
            let cover = hits / (FINE * FINE) as f32;
            rgba.extend_from_slice(&[shade(sum[0]), shade(sum[1]), shade(sum[2]), (cover * 255.0).round() as u8]);
        }
    }
    rgba
}

/// 화면 배율에 꼭 맞는 크기로 그린 심볼. 크기마다 한 번만 만든다.
fn symbol_texture(ctx: &Context, side: usize) -> egui::TextureHandle {
    let key = egui::Id::new(("studio-mueil", side));
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(key)) {
        return texture;
    }
    let texture = ctx.load_texture(
        "studio-mueil",
        egui::ColorImage::from_rgba_unmultiplied([side, side], &symbol(side)),
        egui::TextureOptions::NEAREST,
    );
    ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
    texture
}

/// 설정에서 애니메이션 효과를 꺼 두었으면 거짓.
fn motion() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(crate::platform::motion)
}

/// STUDIO MUEIL의 별빛: 작은 점들이 천천히 떠오르며 깜빡이고, 가끔 네 갈래 별이 섞인다.
/// 사이트의 `.k-sky`(점 1~1.6px, 7초 깜빡임)와 `.k-spark`를 따른다.
pub fn starlight(painter: &egui::Painter, rect: Rect, color: Color32, alpha: f32) {
    let ctx = painter.ctx();
    // 다른 창을 쓰는 동안에는 멈춰 두어 컴퓨터를 쉬게 한다.
    // `OCM_NO_FOCUS`는 화면을 찍어 확인할 때 쓰는 값이라, 그때는 뒤에 있어도 움직인다.
    let moving = motion()
        && (ctx.input(|input| input.focused) || std::env::var_os("OCM_NO_FOCUS").is_some());
    let clock = egui::Id::new("starlight-clock");
    let mut time = ctx.data(|data| data.get_temp::<f32>(clock)).unwrap_or(0.0);
    if moving {
        time += ctx.input(|input| input.unstable_dt).min(0.1);
        ctx.data_mut(|data| data.insert_temp(clock, time));
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    let count = ((rect.area() / 9000.0) as usize).clamp(24, 130);
    let noise = |index: usize, salt: u32| {
        let mut n = (index as u32).wrapping_mul(0x9e37_79b1) ^ salt.wrapping_mul(0x85eb_ca77);
        n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
        n = (n ^ (n >> 12)).wrapping_mul(0x297a_2d39);
        ((n ^ (n >> 15)) & 0xffff) as f32 / 65536.0
    };
    for index in 0..count {
        let speed = 2.0 + 5.0 * noise(index, 3);
        let sway = (time * 0.25 + noise(index, 4) * 6.28).sin() * 5.0;
        let x = rect.left() + noise(index, 1) * rect.width() + sway;
        let y = rect.bottom() - (noise(index, 2) * rect.height() + time * speed).rem_euclid(rect.height());
        let center = Pos2::new(x, y);
        // 위아래 끝에서 갑자기 생기거나 사라지지 않게 한다.
        let edge = ((y - rect.top()).min(rect.bottom() - y) / 40.0).clamp(0.0, 1.0);
        let beat = 0.5 + 0.5 * (time * 6.28 / (5.0 + 4.0 * noise(index, 5)) + noise(index, 6) * 6.28).sin();
        let light = color.gamma_multiply(alpha * edge * (0.16 + 0.44 * beat) * (0.5 + 0.5 * noise(index, 7)));
        if index % 17 == 5 {
            let (long, thin) = (4.5 + 2.0 * noise(index, 8), 0.9);
            for (w, h) in [(long, thin), (thin, long)] {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        center + Vec2::new(0.0, -h),
                        center + Vec2::new(w, 0.0),
                        center + Vec2::new(0.0, h),
                        center + Vec2::new(-w, 0.0),
                    ],
                    light,
                    egui::Stroke::NONE,
                ));
            }
        } else {
            painter.circle_filled(center, 0.7 + 0.7 * noise(index, 8), light);
        }
    }
}

/// OCM의 전체 이름. 창 위쪽, 설치 관리자, 작업 표시줄에 같은 이름을 쓴다.
pub const FULL_NAME: &str = "Open Collaboration Manager";

/// 창의 네 모퉁이 반경. 설치 관리자의 카드와 같다.
pub const CORNER: f32 = 28.0;

/// 창의 네 모퉁이를 둥글게 도려내고 가는 테두리를 두른다. 다른 것을 모두 그린 위에 얹으므로
/// 패널, 로딩 화면, 대화상자의 어두운 막까지 함께 깎인다. 최대화한 창은 그대로 둔다.
pub fn round_window(ctx: &Context, line: Color32) {
    use eframe::{egui_glow, glow::{self, HasContext as _}};
    if ctx.input(|input| input.viewport().maximized.unwrap_or(false) || input.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    type Program = Option<(glow::Program, glow::VertexArray)>;
    static PROGRAM: std::sync::OnceLock<Program> = std::sync::OnceLock::new();
    unsafe fn build(gl: &glow::Context) -> Program {
        let version = egui_glow::ShaderVersion::get(gl);
        if !version.is_new_shader_interface() {
            return None;
        }
        let head = version.version_declaration();
        let vertex = "void main() {
            vec2 at = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
            gl_Position = vec4(at * 2.0 - 1.0, 0.0, 1.0);
        }";
        let fragment = "precision highp float;
        uniform vec2 size;
        uniform float radius;
        out vec4 color;
        void main() {
            vec2 q = abs(gl_FragCoord.xy - size * 0.5) - size * 0.5 + radius;
            float far = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
            color = vec4(clamp(0.5 - far, 0.0, 1.0));
        }";
        unsafe {
            let program = gl.create_program().ok()?;
            for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
                let shader = gl.create_shader(kind).ok()?;
                gl.shader_source(shader, &format!("{head}\n{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    eprintln!("corner shader: {}", gl.get_shader_info_log(shader));
                    return None;
                }
                gl.attach_shader(program, shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return None;
            }
            Some((program, gl.create_vertex_array().ok()?))
        }
    }
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::new("window-corners")));
    painter.rect_stroke(screen, CORNER, egui::Stroke::new(1.0_f32, line), egui::StrokeKind::Inside);
    painter.add(egui::PaintCallback {
        rect: screen,
        callback: Arc::new(egui_glow::CallbackFn::new(|info, painter| {
            let gl = painter.gl();
            let Some((program, array)) = PROGRAM.get_or_init(|| unsafe { build(gl) }) else {
                return;
            };
            let [width, height] = info.screen_size_px;
            unsafe {
                gl.use_program(Some(*program));
                gl.bind_vertex_array(Some(*array));
                // 이미 그린 색과 투명도에 모퉁이 모양만 곱한다.
                gl.blend_func_separate(glow::ZERO, glow::SRC_ALPHA, glow::ZERO, glow::SRC_ALPHA);
                gl.uniform_2_f32(gl.get_uniform_location(*program, "size").as_ref(), width as f32, height as f32);
                gl.uniform_1_f32(
                    gl.get_uniform_location(*program, "radius").as_ref(),
                    CORNER * info.pixels_per_point,
                );
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.bind_vertex_array(None);
            }
        })),
    });
}

/// 배경을 칸에 맞춰 그린다. 비율이 달라도 찌그러지지 않게 가운데를 잘라 쓴다.
pub fn paint_sky(ui: &egui::Ui, sky: &egui::TextureHandle, rect: Rect, radius: f32, alpha: f32) {
    let size = sky.size_vec2();
    let (wide, tall) = (rect.width() / size.x, rect.height() / size.y);
    let scale = wide.max(tall);
    let (u, v) = (wide / scale, tall / scale);
    let uv = Rect::from_min_max(
        Pos2::new((1.0 - u) / 2.0, (1.0 - v) / 2.0),
        Pos2::new((1.0 + u) / 2.0, (1.0 + v) / 2.0),
    );
    egui::Image::new(sky)
        .uv(uv)
        .corner_radius(radius)
        .tint(Color32::WHITE.gamma_multiply(alpha))
        .paint_at(ui, rect);
}

/// Claude와 Codex 두 점이 겹친 표시.
pub fn mark(painter: &egui::Painter, center: Pos2, radius: f32, alpha: f32) {
    let shift = Vec2::new(radius * 0.58, 0.0);
    painter.circle_filled(center - shift, radius, CLAUDE.gamma_multiply(alpha));
    painter.circle_filled(center + shift, radius, CODEX.gamma_multiply(0.86 * alpha));
}

/// 한 AI만 나타내는 표시. 두 점 표시에서 자기 점만 채우고 상대는 테두리로 둔다.
pub fn agent_mark(painter: &egui::Painter, center: Pos2, radius: f32, codex: bool) {
    let shift = Vec2::new(radius * 0.58, 0.0);
    let (own, other, color) = if codex {
        (center + shift, center - shift, CODEX)
    } else {
        (center - shift, center + shift, CLAUDE)
    };
    let width = (radius * 0.2).max(1.0);
    painter.circle_stroke(other, radius - width / 2.0, egui::Stroke::new(width, color.gamma_multiply(0.6)));
    painter.circle_filled(own, radius, color);
}

/// 버전 배지: 옅은 연보라 바탕에 연보라 글자. 돌려주는 값은 그린 칸.
pub fn badge(painter: &egui::Painter, left_center: Pos2, text: &str, size: f32, alpha: f32) -> Rect {
    let font = FontId::new(size, bold());
    let ink = hex(theme::MUE).gamma_multiply(alpha);
    let galley = painter.layout_no_wrap(text.to_owned(), font, ink);
    let pad = Vec2::new(size * 0.6, size * 0.22);
    let rect = Rect::from_min_size(
        Pos2::new(left_center.x, left_center.y - galley.size().y / 2.0 - pad.y),
        galley.size() + pad * 2.0,
    );
    painter.rect_filled(
        rect,
        rect.height() * 0.42,
        Color32::from_rgba_unmultiplied(0xc9, 0xb6, 0xf5, (51.0 * alpha) as u8),
    );
    painter.galley(rect.min + pad, galley, ink);
    rect
}

/// 스튜디오 서명: 심볼과 "STUDIO MUEIL" 글자 한 줄.
pub fn sign(painter: &egui::Painter, at: Pos2, anchor: Align2, size: f32, alpha: f32) {
    let ink = hex(theme::FAINT).gamma_multiply(alpha);
    let galley = painter.layout_no_wrap("STUDIO MUEIL".into(), FontId::new(12.0, bold()), ink);
    let lead = size + 8.0;
    let rect = anchor.anchor_size(at, Vec2::new(lead + galley.size().x, size));
    // 그림의 한 점이 화면의 한 점에 딱 맞아야 번지거나 깨지지 않는다.
    let scale = painter.ctx().pixels_per_point();
    let side = (size * scale).round().max(1.0);
    let corner = Pos2::new((rect.left() * scale).round() / scale, (rect.top() * scale).round() / scale);
    let texture = symbol_texture(painter.ctx(), side as usize);
    painter.image(
        texture.id(),
        Rect::from_min_size(corner, Vec2::splat(side / scale)),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE.gamma_multiply(alpha),
    );
    painter.galley(
        Pos2::new(rect.left() + lead, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
}

/// 창과 작업 표시줄에 쓰는 아이콘.
pub fn icon() -> egui::IconData {
    icon_image(64, 1.0)
}

/// 남보라 둥근 네모 위의 두 점을 `side`×`side` 픽셀로 그린다. `fill`은 그림이 칸을 채우는 비율이다.
pub fn icon_image(side: usize, fill: f32) -> egui::IconData {
    const FINE: usize = 4;
    let claude = CLAUDE.to_array();
    let codex = CODEX.to_array();
    let mut rgba = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let mut sum = [0.0_f32; 3];
            let mut hits = 0.0;
            for step in 0..FINE * FINE {
                let at = |pixel: usize, part: usize| {
                    let place = (pixel as f32 + (part as f32 + 0.5) / FINE as f32) / side as f32;
                    ((place - 0.5) / fill + 0.5) * 64.0
                };
                let (fx, fy) = (at(x, step % FINE), at(y, step / FINE));
                let (dx, dy) = ((fx - 32.0).abs() - 18.0, (fy - 32.0).abs() - 18.0);
                if dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) > 12.0 {
                    continue;
                }
                hits += 1.0;
                let disc = |cx: f32| ((fx - cx).hypot(fy - 32.0) <= 13.0) as u8 as f32;
                let (left, right) = (disc(24.5), disc(39.5) * 0.86);
                for (channel, base) in [27.0_f32, 26.0, 68.0].into_iter().enumerate() {
                    let value = base + (claude[channel] as f32 - base) * left;
                    sum[channel] += value + (codex[channel] as f32 - value) * right;
                }
            }
            let color = |channel: usize| if hits > 0.0 { (sum[channel] / hits).round() as u8 } else { 0 };
            rgba.extend_from_slice(&[
                color(0),
                color(1),
                color(2),
                (255.0 * hits / (FINE * FINE) as f32).round() as u8,
            ]);
        }
    }
    egui::IconData {
        rgba,
        width: side as u32,
        height: side as u32,
    }
}

/// 0에서 1로 가는 부드러운 감속.
pub fn ease(progress: f32) -> f32 {
    1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(4)
}

/// 0에서 1로 가되 끝에서 살짝 넘쳤다 돌아오는 움직임.
pub fn pop(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0) - 1.0;
    1.0 + t * t * (2.7 * t + 1.7)
}

#[cfg(test)]
mod tests {
    #[test]
    fn studio_symbol_keeps_face_eyes_and_round_edge_at_small_sizes() {
        for side in [22_usize, 33, 44] {
            let pixels = super::symbol(side);
            let at = |x: f32, y: f32| {
                let index = ((y / 48.0 * side as f32) as usize * side + (x / 48.0 * side as f32) as usize) * 4;
                [pixels[index], pixels[index + 3]]
            };
            assert_eq!(at(1.0, 1.0)[1], 0, "모퉁이는 투명");
            assert_eq!(at(24.0, 33.0), [255, 255], "얼굴은 흰색");
            assert!(at(9.4 + 184.0 * 0.0525, 12.6 + 326.0 * 0.0525)[0] < 130, "눈은 어둡다");
        }
    }
}
