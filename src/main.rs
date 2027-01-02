#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod engine;
mod icons;
mod mpv_ffi;
mod playlist;
mod shortcuts;
mod win32_host;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let startup_files: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect();

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_title("PotRust 播放器")
            .with_inner_size([1240.0, 720.0])
            .with_min_inner_size([680.0, 420.0])
            .with_transparent(true)
            .with_drag_and_drop(true),
        ..Default::default()
    };

    eframe::run_native(
        "PotRust",
        options,
        Box::new(move |cc| Ok(Box::new(app::PotRustApp::new(cc, startup_files)))),
    )
}
