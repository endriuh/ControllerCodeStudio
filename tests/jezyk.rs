//! Changing the program's language. A separate file, because the language is shared by the whole process.

use controller_code_studio::{app::App, settings::Settings};
use egui_kittest::{Harness, kittest::Queryable};
use std::path::PathBuf;

/// A text of the Polish translation.
fn polish(key: &str) -> String {
    let texts: serde_json::Value = serde_json::from_str(include_str!("../lang/pl.ccsl")).unwrap();
    texts[key].as_str().unwrap().to_owned()
}

fn shot(h: &mut Harness<'static, App>, name: &str) {
    if let Some(dir) = std::env::var_os("CCS_SHOTS") {
        h.run_steps(4);
        h.render().unwrap().save(PathBuf::from(dir).join(format!("{name}.png"))).unwrap();
    }
}

#[test]
fn language_changes_after_save() {
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join("cfg");
    std::fs::create_dir_all(cfg.join("lang")).unwrap();
    std::fs::write(cfg.join("settings.json"), "{}").unwrap();
    std::fs::write(cfg.join("lang/de.ccsl"), r#"{"language.name": "Deutsch", "settings.title": "Einstellungen"}"#).unwrap();
    let open = || {
        let dir = cfg.clone();
        let mut b = Harness::builder().with_size(controller_code_studio::ui::WINDOW_SIZE).with_step_dt(1.0 / 30.0);
        if std::env::var_os("CCS_SHOTS").is_some() {
            b = b.wgpu();
        }
        b.build_eframe(move |cc| App::new(&cc.egui_ctx, &dir))
    };
    let mut h = open();
    h.run_steps(3);

    // Polish texts are longer, and the toolbar must fit in the smallest window too.
    let p = t.path().join("sample");
    std::fs::create_dir_all(p.join("main")).unwrap();
    std::fs::write(p.join("CMakeLists.txt"), "project(sample)\n").unwrap();
    std::fs::write(p.join("main/main.c"), "void app_main(void) {}\n").unwrap();
    assert!(h.state_mut().open_project(&p));
    h.state_mut().project.as_mut().unwrap().target = "esp32c61".into();
    h.state_mut().ports = vec!["/dev/ttyACM0".into()];
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.run_steps(4);
    shot(&mut h, "language-toolbar");
    let (first, last) = (h.get_by_label(&polish("toolbar.run")).rect(), h.get_by_value("Auto (ttyACM0)").rect());
    assert!((first.center().y - last.center().y).abs() < 4.0, "{first:?} {last:?}");
    assert!(last.right() <= controller_code_studio::ui::MIN_WINDOW_SIZE[0], "{last:?}");
    // AVR projects have the programmer there in place of some buttons.
    let project = h.state_mut().project.as_mut().unwrap();
    project.target = "atmega2560".into();
    project.avr = Some(controller_code_studio::avr::BOARDS.iter().find(|b| b.target == "atmega2560").unwrap().options());
    h.run_steps(4);
    shot(&mut h, "language-toolbar-avr");
    let (first, last) = (h.get_by_label(&polish("toolbar.run")).rect(), h.get_by_value("Arduino Mega (USB)").rect());
    assert!((first.center().y - last.center().y).abs() < 4.0, "{first:?} {last:?}");
    assert!(last.right() <= controller_code_studio::ui::MIN_WINDOW_SIZE[0], "{last:?}");
    assert!(h.state_mut().close_project());
    h.set_size(controller_code_studio::ui::WINDOW_SIZE.into());
    h.run_steps(3);
    h.get_by_label_contains(&polish("settings.title")).click();
    h.run_steps(3);
    h.get_by_value(&polish("language.name")).click();
    h.run_steps(3);
    shot(&mut h, "language-list");
    assert!(h.query_by_label("Deutsch").is_some(), "a language from the user's directory");
    h.get_by_label("English").click();
    h.run_steps(3);
    assert!(h.query_all_by_label(&polish("settings.code_font")).next().is_some());
    h.get_by_label(&polish("common.save")).click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("New project").is_some());
    assert_eq!(Settings::load(&cfg).language, "en");
    shot(&mut h, "language-start");
    h.state_mut().settings_dialog();
    h.run_steps(3);
    shot(&mut h, "language-settings");
    h.state_mut().dialog = None;

    // The toolbar must fit in English too.
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let (first, last) = (h.get_by_label("Run").rect(), h.get_by_label("Port:").rect());
    assert!((first.center().y - last.center().y).abs() < 4.0, "{first:?} {last:?}");
    shot(&mut h, "language-project");

    // Import: a bad file changes nothing, a good one goes to the list and is selected in the settings.
    let file = t.path().join("cs.ccsl");
    h.state_mut().settings_dialog();
    std::fs::write(&file, "{").unwrap();
    h.state_mut().import_language(&file);
    assert!(h.state().toasts.iter().any(|t| t.error));
    assert!(!cfg.join("lang/cs.ccsl").exists());
    std::fs::write(&file, r#"{"language.name": "Čeština", "common.save": "Uložit"}"#).unwrap();
    h.state_mut().import_language(&file);
    h.run_steps(3);
    assert!(h.query_by_label("Import").is_some());
    assert!(h.query_by_value("Čeština").is_some());
    shot(&mut h, "language-import");
    h.state_mut().dialog = None;

    // A new start: the language is remembered, and gaps in the translation are filled in by English.
    let mut s = Settings::load(&cfg);
    s.language = "de".into();
    s.save().unwrap();
    let mut h = open();
    h.state_mut().settings_dialog();
    h.run_steps(3);
    assert!(h.query_by_label("Einstellungen").is_some());
    assert!(h.query_by_label("Save").is_some());
}
