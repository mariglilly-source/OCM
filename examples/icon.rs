//! 앱 아이콘을 PNG로 저장한다: cargo run --example icon -- <크기> <파일.png>

fn main() {
    let mut args = std::env::args().skip(1);
    let side = args.next().and_then(|side| side.parse().ok()).expect("크기");
    let path = args.next().expect("저장할 파일");
    // macOS 아이콘은 칸 둘레를 조금 비운다.
    let icon = ocm::brand::icon_image(side, 0.86);
    image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba)
        .expect("그림")
        .save(path)
        .expect("저장");
}
