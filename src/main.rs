#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ocm::tr;
mod app;

fn main() {
    // 업데이트 뒤 다시 켠 것이면 옛 OCM이 기록을 저장하고 닫힐 때까지 잠깐 기다린다.
    if std::env::var_os("OCM_AFTER_UPDATE").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    if let Some(folder) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(std::path::Path::to_path_buf)) {
        ocm::update::clean(&folder);
    }
    ocm::platform::prepare();
    let window = eframe::egui::ViewportBuilder::default();
    let window = if ocm::platform::NATIVE_TITLE {
        // 신호등 버튼, 둥근 모퉁이, 그림자는 macOS가 그리고 제목줄 자리는 OCM이 쓴다.
        window
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
    } else {
        // 둥근 모퉁이 바깥이 비쳐 보이게 한다.
        window.with_decorations(false).with_transparent(true)
    };
    let options = eframe::NativeOptions {
        viewport: window
            .with_icon(ocm::brand::icon())
            // 화면을 찍어 확인할 때 쓰는 값: 창이 떠도 키보드 입력을 가져가지 않는다.
            .with_active(std::env::var_os("OCM_NO_FOCUS").is_none())
            .with_inner_size(ocm::platform::window_size())
            .with_min_inner_size([790.0, 520.0]),
        ..Default::default()
    };
    let location = ocm::store::Location::new(ocm::desktop_root());
    ocm::lang::set(ocm::lang::choose(None, &location.root));
    if let Err(error) = eframe::run_native(
        &format!("OCM · {}", ocm::brand::FULL_NAME),
        options,
        Box::new(move |context| Ok(Box::new(app::Desktop::new(location, &context.egui_ctx)?))),
    ) {
        rfd::MessageDialog::new()
            .set_title(tr("OCM 실행 실패", "OCM could not start"))
            .set_description(error.to_string())
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
