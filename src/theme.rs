//! MUE:DESK 2에서 옮겨 온 색과 배경. 앱, 로딩 화면, 설치 관리자가 같이 쓴다.
//! 값의 출처는 MUE:DESK 2의 `Theme/Tokens.xaml`과 설치 관리자 `MainWindow.xaml`.

pub const PRETENDARD: &[u8] = include_bytes!("../assets/fonts/Pretendard-Regular.otf");
pub const PRETENDARD_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Pretendard-SemiBold.otf");
pub const PRETENDARD_BOLD: &[u8] = include_bytes!("../assets/fonts/Pretendard-Bold.otf");
pub const PRETENDARD_LIGHT: &[u8] = include_bytes!("../assets/fonts/Pretendard-Light.otf");

/// 0xRRGGBB 값들.
pub const BG: u32 = 0x0b0c1c;
pub const INK: u32 = 0xf5f6f8;
pub const DIM: u32 = 0xbdb8e2;
pub const FAINT: u32 = 0x9792c6;
/// 강조색 연보라와 그 위에 올리는 글자색.
pub const MUE: u32 = 0xc9b6f5;
pub const MUE_HOVER: u32 = 0xdccffa;
pub const MUE_DEEP: u32 = 0x8e79d6;
pub const ON_MUE: u32 = 0x151433;
pub const PINK: u32 = 0xffb8c6;
pub const SKY: u32 = 0x6fc8ff;

fn rgb(hex: u32) -> [f32; 3] {
    [
        ((hex >> 16) & 0xff) as f32,
        ((hex >> 8) & 0xff) as f32,
        (hex & 0xff) as f32,
    ]
}

/// 배경 그림(RGBA, 가로×세로). 왼쪽 위에서 오른쪽 아래로 어두워지는 남보라 위에
/// 흐린 빛 세 덩어리(보라, 분홍, 하늘)를 얹는다.
pub fn sky(width: usize, height: usize) -> Vec<u8> {
    let stops = [(0.0_f32, rgb(0x1b1a44)), (0.55, rgb(0x111230)), (1.0, rgb(0x0a0b1c))];
    // (가운데 x, y, 반지름 x, y, 색, 세기)
    let orbs = [
        (0.11_f32, 0.93_f32, 0.36_f32, 0.46_f32, rgb(MUE_DEEP), 0.38_f32),
        (0.84, 0.06, 0.32, 0.40, rgb(PINK), 0.22),
        (0.54, 0.93, 0.28, 0.36, rgb(SKY), 0.18),
    ];
    let mut pixels = vec![0_u8; width * height * 4];
    for y in 0..height {
        let v = y as f32 / height.max(1) as f32;
        for x in 0..width {
            let u = x as f32 / width.max(1) as f32;
            let along = (u + v) / 2.0;
            let (from, to) = if along < stops[1].0 { (stops[0], stops[1]) } else { (stops[1], stops[2]) };
            let part = ((along - from.0) / (to.0 - from.0)).clamp(0.0, 1.0);
            let mut color = [0.0_f32; 3];
            for channel in 0..3 {
                color[channel] = from.1[channel] + (to.1[channel] - from.1[channel]) * part;
            }
            for (cx, cy, rx, ry, glow, strength) in orbs {
                let distance = ((u - cx) / rx).powi(2) + ((v - cy) / ry).powi(2);
                let amount = (-distance * 2.2).exp() * strength;
                for channel in 0..3 {
                    color[channel] += (glow[channel] - color[channel]) * amount;
                }
            }
            // 색 띠가 보이지 않게 아주 약한 무늬를 섞는다.
            let grain = ((x * 7 + y * 13) % 5) as f32 * 0.25 - 0.5;
            let at = (y * width + x) * 4;
            for channel in 0..3 {
                pixels[at + channel] = (color[channel] + grain).clamp(0.0, 255.0) as u8;
            }
            pixels[at + 3] = 255;
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    #[test]
    fn background_is_lit_at_the_lower_left_and_dark_at_the_lower_right() {
        let pixels = super::sky(200, 120);
        assert_eq!(pixels.len(), 200 * 120 * 4);
        let blue = |x: usize, y: usize| pixels[(y * 200 + x) * 4 + 2] as i32;
        assert!(blue(20, 112) > blue(190, 112) + 40);
    }
}
