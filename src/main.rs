// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use quickcut::{app::QuickCut, ffmpeg::Tools, store::Store};
use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("QuickCut")
            .with_inner_size([1320.0, 840.0])
            .with_min_inner_size([1060.0, 640.0])
            .with_icon(quickcut::app::icon(64)),
        ..Default::default()
    };
    quickcut::store::move_old_files();
    let store = Store::default_dir().map(Store::new);
    eframe::run_native(
        "QuickCut",
        options,
        Box::new(|cc| Ok(Box::new(QuickCut::new(&cc.egui_ctx, Tools::find(), store, true)))),
    )
}
