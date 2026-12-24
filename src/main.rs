// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cutdesk::{app::CutDesk, ffmpeg::Tools, store::Store};
use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CutDesk")
            .with_inner_size([1320.0, 840.0])
            .with_min_inner_size([1060.0, 640.0])
            .with_icon(cutdesk::app::icon(64)),
        ..Default::default()
    };
    let store = Store::default_dir().map(Store::new);
    eframe::run_native(
        "CutDesk",
        options,
        Box::new(|cc| Ok(Box::new(CutDesk::new(&cc.egui_ctx, Tools::find(), store, true)))),
    )
}
