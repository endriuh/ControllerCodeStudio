// In the release version on Windows we do not open an additional console.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use controller_code_studio::{app::{App, Msg}, assoc, instance::{self, Start}, lang, settings::Settings, tr, ui::{MIN_WINDOW_SIZE, WINDOW_SIZE, place_window}};
use std::path::PathBuf;

fn main() -> eframe::Result {
    let project = std::env::args_os().nth(1).map(PathBuf::from);
    if let Some(a) = project.as_ref().and_then(|p| p.to_str()).filter(|a| a.starts_with('-')) {
        match a {
            "--version" | "-V" => println!("ControllerCodeStudio {}", controller_code_studio::VERSION),
            _ => {
                let dir = Settings::default_dir();
                lang::start(&dir, &mut Settings::load(&dir).language);
                println!("{}", tr!("app.usage"));
            },
        }
        return Ok(());
    }
    let server = match instance::start(&Settings::default_dir(), project.as_deref()) {
        Ok(Start::First(s)) => Some(s),
        Ok(Start::Running(delivered)) => {
            if !delivered {
                let dir = Settings::default_dir();
                lang::start(&dir, &mut Settings::load(&dir).language);
                eprintln!("{}", tr!("app.already_running"));
            }
            return Ok(());
        }
        // Without the lock (e.g. an unusual file system) it is better to start the program than to refuse.
        Err(e) => {
            eprintln!("instance.lock: {e}");
            None
        }
    };
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("the built-in icon is a valid PNG file");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ControllerCodeStudio")
            .with_app_id("ControllerCodeStudio")
            .with_icon(icon)
            .with_inner_size(WINDOW_SIZE)
            .with_min_inner_size(MIN_WINDOW_SIZE),
        centered: true,
        window_builder: Some(Box::new(place_window)),
        ..Default::default()
    };
    eframe::run_native(
        "ControllerCodeStudio",
        options,
        Box::new(move |cc| {
            let mut app = App::new(&cc.egui_ctx, &Settings::default_dir());
            // A debug version does not take over the files from the installed one.
            if !cfg!(debug_assertions) {
                app.job(|| Msg::Associated(assoc::ensure()));
            }
            if let Some(s) = server {
                app.listen(s);
            }
            if let Some(p) = project {
                app.open_project(&p);
            }
            Ok(Box::new(app))
        }),
    )
}
