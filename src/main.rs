#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use ocm::tr;
mod app;

fn initial_size() -> [f32; 2] {
    use windows_sys::Win32::{
        Foundation::RECT,
        UI::{
            HiDpi::GetDpiForSystem,
            WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW},
        },
    };
    let mut area = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut size = [1350.0_f32, 860.0_f32];
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) } != 0
    {
        let scale = (unsafe { GetDpiForSystem() }.max(96)) as f32 / 96.0;
        size[0] = size[0].min(((area.right - area.left) as f32 / scale - 28.0).max(790.0));
        size[1] = size[1].min(((area.bottom - area.top) as f32 / scale - 50.0).max(520.0));
    }
    size
}

fn main() {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_decorations(false)
            // 둥근 모퉁이 바깥이 비쳐 보이게 한다.
            .with_transparent(true)
            .with_icon(ocm::brand::icon())
            // 화면을 찍어 확인할 때 쓰는 값: 창이 떠도 키보드 입력을 가져가지 않는다.
            .with_active(std::env::var_os("OCM_NO_FOCUS").is_none())
            .with_inner_size(initial_size())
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
