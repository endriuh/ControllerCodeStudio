//! Tests of the whole interface without a window (egui_kittest).
//!
//! Tests with `#[ignore]` require a real ESP-IDF or a board; CLAUDE.md describes how to run them. The variable `CCS_SHOTS=directory` saves
//! screenshots.

use controller_code_studio::app::{App, TaskKind, Tab};
use controller_code_studio::idf::{Env, Family};
use controller_code_studio::terminal::{Severity, Terminal};
use egui::{Key, Modifiers};
use egui_kittest::{Harness, kittest::Queryable};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

type H = Harness<'static, App>;

fn harness(settings: &Path) -> H {
    let dir = settings.to_owned();
    // Saved settings, so that the interface is in English regardless of the system language.
    std::fs::create_dir_all(&dir).unwrap();
    if !dir.join("settings.json").exists() {
        std::fs::write(dir.join("settings.json"), r#"{"language": "en"}"#).unwrap();
    }
    let mut b = Harness::builder().with_size(controller_code_studio::ui::WINDOW_SIZE).with_step_dt(1.0 / 30.0);
    if std::env::var_os("CCS_SHOTS").is_some() {
        b = b.wgpu();
    }
    b.build_eframe(move |cc| App::new(&cc.egui_ctx, &dir))
}

fn wait(h: &mut H, what: &str, secs: u64, mut ok: impl FnMut(&H) -> bool) {
    let start = Instant::now();
    loop {
        h.step();
        if ok(h) {
            return;
        }
        if start.elapsed() > Duration::from_secs(secs) {
            let a = h.state();
            let toasts: Vec<_> = a.toasts.iter().map(|t| &t.text).collect();
            let term = a.task.as_ref().map(|t| t.term.text()).unwrap_or_default();
            let tail: Vec<_> = term.lines().rev().take(25).collect();
            panic!("timed out: {what}\nnotifications: {toasts:?}\n{}",
                tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn shot(h: &mut H, name: &str) {
    if let Some(dir) = std::env::var_os("CCS_SHOTS") {
        h.run_steps(4);
        h.render().unwrap().save(PathBuf::from(dir).join(format!("{name}.png"))).unwrap();
    }
}

const MAIN: &str = "#include \"led.h\"\n\nstatic int counter = 0;\n\nvoid app_main(void)\n{\n    led_set(1); // led_set in a comment\n    counter = counter + 1;\n}\n";

fn sample(dir: &Path) {
    std::fs::create_dir_all(dir.join("main")).unwrap();
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::write(dir.join("CMakeLists.txt"), "project(sample)\n").unwrap();
    std::fs::write(dir.join("main/main.c"), MAIN).unwrap();
    std::fs::write(dir.join("main/led.h"), "void led_set(int on);\n").unwrap();
    std::fs::write(dir.join("main/led.c"), "#include \"led.h\"\nvoid led_set(int on)\n{\n}\n").unwrap();
    std::fs::write(dir.join("build/x.c"), "led_set(2);\n").unwrap();
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).unwrap()
}

/// Sets the cursor at `needle` in the active document.
fn cursor_at(h: &mut H, needle: &str) {
    let i = h.state().active;
    let d = &mut h.state_mut().docs[i];
    let at = d.text.find(needle).unwrap();
    d.goto(at..at);
    h.run_steps(3);
}

#[test]
fn start_screen_lists_recent_projects() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.step();
    assert!(h.query_by_label_contains("Create a new project or open").is_some());
    shot(&mut h, "theme");
    let before = h.get_by_label("Light theme").rect();
    h.get_by_label("Light theme").hover();
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(egui::accesskit::Role::Button, "Light theme").rect(), before);
    shot(&mut h, "theme-hover");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Light theme").click();
    h.run_steps(3);
    assert!(!h.state().settings.dark);
    h.hover_at(egui::pos2(500.0, 600.0));
    shot(&mut h, "theme-light");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Dark theme").click();
    h.run_steps(3);
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    assert!(p.join("sample.ccsproj").is_file());
    h.state_mut().close_project();
    h.run_steps(2);
    shot(&mut h, "start");
    // The button row is in the center of the window, also after its width changes. The narrowest window the button row fits in.
    let min = 852.0;
    for w in [1400.0, min] {
        h.set_size(egui::vec2(w, 820.0));
        h.run_steps(3);
        let first = h.get_by_label_contains("New project").rect();
        let last = h.get_by_label_contains("Settings").rect();
        assert!((first.left() - (w - last.right())).abs() <= 1.0, "{w}: {first:?} {last:?}");
        assert_eq!(first.top(), last.top());
        let theme = h.get_by_role_and_label(egui::accesskit::Role::Button, "Light theme").rect();
        assert!(w > min || last.right() == theme.right(), "{last:?} {theme:?}");
    }
    h.set_size(controller_code_studio::ui::WINDOW_SIZE.into());
    h.run_steps(3);
    // A new start of the program: the project is in the list and opens with a click.
    let mut h = harness(&t.path().join("cfg"));
    h.step();
    h.get_by_label_contains("sample\n").click();
    h.run_steps(3);
    assert_eq!(h.state().project.as_ref().unwrap().name, "sample");
    assert!(h.state().docs[0].path.ends_with("main/main.c"));
}

#[cfg(unix)]
#[test]
fn second_start_uses_the_open_window() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    sample(&a);
    sample(&b);
    let mut h = harness(&t.path().join("cfg"));
    h.step();
    // From the start screen the same window goes on to the project.
    h.state_mut().second_start(Some(a.clone()));
    h.step();
    let focus = h.output().viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::Focus));
    assert!(focus && h.state().dir().ends_with("a"));
    let sleep = |h: &mut H, kind| h.state_mut().start_task(kind, "trial", vec!["sleep".into(), "30".into()], "/".into());
    sleep(&mut h, TaskKind::Flash);
    h.run_steps(2);
    // The same project stays unchanged, and another one does not interrupt flashing.
    h.state_mut().second_start(Some(a.join("sample.ccsproj")));
    assert!(h.state().task_running() && h.state().toasts.is_empty());
    h.state_mut().second_start(Some(b.clone()));
    assert!(h.state().task_running() && h.state().dir().ends_with("a") && !h.state().toasts.is_empty());
    h.state_mut().stop_task();
    wait(&mut h, "interruption", 10, |h| !h.state().task_running());
    h.state_mut().second_start(Some(b));
    assert!(h.state().dir().ends_with("b"));
}

#[test]
fn project_row_menu() {
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    for name in ["mpa-thermometer-panel-idf", "solferno-heater-controller-idf", "deleted"] {
        let p = t.path().join(name);
        sample(&p);
        let cm = p.join("CMakeLists.txt");
        std::fs::write(&cm, read(&cm).replace("sample", name)).unwrap();
        assert!(h.state_mut().open_project(&p));
        h.state_mut().close_project();
    }
    let gone = t.path().join("deleted");
    std::fs::remove_dir_all(&gone).unwrap();
    let menu = |h: &mut H, i: usize| {
        h.get_all_by_label("Project options").nth(i).unwrap().click();
        h.run_steps(4);
    };
    h.run_steps(3);
    assert!(h.query_by_label_contains("deleted\n").is_some());
    // The newest project comes first, and its directory no longer exists.
    menu(&mut h, 0);
    use egui_kittest::kittest::NodeT;
    for (item, off) in [("Open project", true), ("Copy path", false), ("Open folder", true), ("Remove from the list", false)] {
        // The button above the list has the same text, and the menu is drawn after it.
        assert_eq!(h.get_all_by_label(item).last().unwrap().accesskit_node().is_disabled(), off, "{item}");
    }
    shot(&mut h, "project-menu-missing");
    h.get_by_label("Remove from the list").click();
    h.run_steps(4);
    assert!(h.query_by_label_contains("deleted\n").is_none());
    let saved = controller_code_studio::settings::Settings::load(&cfg);
    assert_eq!(saved.recent.len(), 2);
    assert!(h.query_by_label("Copy path").is_none());

    menu(&mut h, 1);
    shot(&mut h, "project-menu");
    h.get_by_label("Copy path").click();
    let mut copied = None;
    for _ in 0..4 {
        h.step();
        for c in &h.output().platform_output.commands {
            if let egui::OutputCommand::CopyText(x) = c {
                copied = Some(x.clone());
            }
        }
    }
    let dir = std::fs::canonicalize(t.path().join("mpa-thermometer-panel-idf")).unwrap();
    assert_eq!(copied, Some(dir.display().to_string()));
    // A click on the dots or in the menu does not open the project.
    assert!(h.state().project.is_none());

    menu(&mut h, 1);
    h.get_all_by_label("Open project").last().unwrap().click();
    h.run_steps(4);
    assert_eq!(h.state().project.as_ref().unwrap().name, "mpa-thermometer-panel-idf");
}

/// A substitute EIM: messages as in a real log, without changes in the system.
#[cfg(unix)]
#[test]
fn idf_repair_console_collapses_and_shows_progress() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let (eim, go) = (t.path().join("eim"), t.path().join("continue"));
    let script = format!(
        "#!/bin/sh\n\
         echo 'INFO - Filtered to 2 tools based on user selection for v6'\n\
         echo \"INFO - Tool 'a' is already installed with the correct version: 1\"\n\
         echo \"INFO - Tool 'gcc' is not installed. Downloading...\"\n\
         printf '\\r⠙ [00:00:01] [#####-----] 5 MiB/10 MiB\\r'\n\
         while [ ! -e '{}' ]; do sleep 0.05; done\necho 'Error executing CLI: Download failed: error sending request for url (x)'\nexit 3\n",
        go.display()
    );
    std::fs::write(&eim, script).unwrap();
    std::fs::set_permissions(&eim, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().eim = Some(eim);
    h.state_mut().eim_fix(Path::new("/missing"));
    wait(&mut h, "progress", 10, |h| h.state().task.as_ref().unwrap().term.eim_progress().fraction > 0.5);
    h.run_steps(3);
    let console = h.get_by_label("Console Repairing ESP-IDF").rect();
    assert!(console.bottom() > 780.0 && console.width() > controller_code_studio::ui::WINDOW_SIZE[0] - 80.0, "{console:?}");
    shot(&mut h, "repair-console");

    // A larger font from the settings works right away: fewer characters fit in the same width.
    let long = "INFO - Tool 'a' is already installed with the correct version: 1";
    h.state_mut().settings.console_font_size = 40.0;
    h.run_steps(3);
    assert!(!h.state().task.as_ref().unwrap().term.text().contains(long));
    h.state_mut().settings.console_font_size = 9.0;
    h.run_steps(3);
    assert!(h.state().task.as_ref().unwrap().term.text().contains(long));

    // Narrowing the window wraps the console text, and widening it joins the text back.
    let [w, height] = controller_code_studio::ui::WINDOW_SIZE;
    h.set_size(egui::vec2(300.0, height));
    h.run_steps(3);
    let text = h.state().task.as_ref().unwrap().term.text();
    assert!(!text.contains(long) && text.replace('\n', "").contains(long), "{text}");
    shot(&mut h, "repair-narrow");
    h.set_size(egui::vec2(w, height));
    h.run_steps(3);
    assert!(h.state().task.as_ref().unwrap().term.text().contains(long));

    h.get_by_label("Collapse").click();
    h.run_steps(3);
    assert!(h.query_by_label("Console Repairing ESP-IDF").is_none());
    assert!(h.query_by_label("Abort").is_some());
    shot(&mut h, "repair-collapsed");

    // The bar stays visible after a project is opened too.
    let p = t.path().join("sample");
    sample(&p);
    h.state_mut().open_project(&p);
    h.state_mut().show_bottom = false;
    h.state_mut().tab = Tab::Search;
    h.run_steps(3);
    assert!(h.query_by_label("Expand").is_some());
    shot(&mut h, "repair-project-collapsed");
    h.get_by_label("Expand").click();
    h.run_steps(3);
    assert!(h.query_by_label("Console Repairing ESP-IDF").is_some());
    shot(&mut h, "repair-project");
    h.state_mut().show_bottom = false;

    // An error expands the console by itself.
    std::fs::write(&go, "").unwrap();
    wait(&mut h, "end", 10, |h| h.state().show_bottom);
    assert_eq!(h.state().task.as_ref().unwrap().term.exit_code(), Some(3));
    h.run_steps(3);
    let note = h.get_by_label_contains("Check the internet connection").rect();
    assert!(note.right() <= controller_code_studio::ui::WINDOW_SIZE[0], "{note:?}");
    shot(&mut h, "repair-offline");
    // “Retry” runs the same command.
    std::fs::remove_file(&go).unwrap();
    h.get_by_label("Retry").click();
    h.run_steps(3);
    let term = &h.state().task.as_ref().unwrap().term;
    assert!(term.running() && term.title == "Repairing ESP-IDF");
    std::fs::write(&go, "").unwrap();
}

/// A substitute installation of ESP-IDF and EIM: the window appears when the interpreter is missing and when packages are missing.
#[cfg(unix)]
#[test]
fn broken_python_offers_repair() {
    use controller_code_studio::{dialogs::Dialog, idf::Env};
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let script = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let (venv, eim, active) = (t.path().join("venv"), t.path().join("eim"), t.path().join("activate.sh"));
    script(&eim, "#!/bin/sh\nsleep 30\n");
    script(&active, "exit 1\n");
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().eim = Some(eim);
    h.state_mut().installs = vec![controller_code_studio::idf::Installation {
        path: t.path().join("esp-idf"),
        name: "v-test".into(),
        activation: Some(active),
        tools_path: None,
        status: "finished".into(),
    }];
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 10, |h| h.state().env_error.is_some());
    let vars = [("PATH", venv.join("bin")), ("IDF_PYTHON_ENV_PATH", venv.clone())];
    h.state_mut().env = Some(Env {
        vars: vars.map(|(k, v)| (k.to_owned(), v.display().to_string())).into(),
        idf: t.path().join("esp-idf"),
    });

    h.state_mut().build();
    h.run_steps(3);
    assert!(h.state().task.is_none());
    assert!(h.query_by_label("Broken Python environment").is_some());
    shot(&mut h, "python");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());

    // The interpreter is there but packages are missing: `idf.py` ends with the known message.
    script(&venv.join("bin/xtensa-esp-elf-gcc"), "");
    script(
        &venv.join("bin/python"),
        "#!/bin/sh\necho 'the python virtual environment used by \"idf.py\" is corrupted.'\nexit 1\n",
    );
    h.state_mut().build();
    wait(&mut h, "window", 10, |h| matches!(h.state().dialog, Some(Dialog::BrokenPython)));
    h.run_steps(3);
    h.get_by_label("Repair the environment (eim fix)").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    assert_eq!(h.state().task.as_ref().unwrap().term.title, "Repairing ESP-IDF");
    h.state_mut().stop_task();
}

#[test]
fn typing_is_highlighted_indented_and_autosaved() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    cursor_at(&mut h, "\n    led_set(1)");
    h.key_press(Key::Enter);
    h.step();
    h.event(egui::Event::Text("int żółw;".into()));
    h.step();
    assert!(h.state().docs[0].text.contains("{\n    int żółw;\n    led_set(1)"));
    assert!(h.state().docs[0].dirty());
    let file = h.state().docs[0].path.clone();
    wait(&mut h, "autosave", 5, |_| read(&file).contains("int żółw;"));
    assert!(!h.state().docs[0].dirty());
    // Undo also works for our own changes (Enter with indentation).
    for _ in 0..4 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.step();
    }
    assert_eq!(h.state().docs[0].text, MAIN);
}

/// Brackets and quotes close by themselves, and the cursor stays inside.
#[test]
fn brackets_and_quotes_close_automatically() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    h.state_mut().docs[0].set_text("\n".into());
    cursor_at(&mut h, "\n");
    let write = |h: &mut H, text: &str| {
        for c in text.chars() {
            h.event(egui::Event::Text(c.into()));
            h.step();
        }
    };
    // The text with `|` at the cursor.
    let state = |h: &H| {
        let d = &h.state().docs[0];
        format!("{}|{}", &d.text[..d.cursor], &d.text[d.cursor..])
    };
    write(&mut h, "printf(");
    assert_eq!(state(&h), "printf(|)\n");
    write(&mut h, "\"");
    assert_eq!(state(&h), "printf(\"|\")\n");
    h.key_press(Key::Backspace);
    h.step();
    assert_eq!(state(&h), "printf(|)\n");
    write(&mut h, "\"zażółć\", a[0]);");
    assert_eq!(state(&h), "printf(\"zażółć\", a[0]);|\n");
    // A brace and Enter create a ready block.
    write(&mut h, " {");
    h.key_press(Key::Enter);
    h.step();
    assert_eq!(state(&h), "printf(\"zażółć\", a[0]); {\n    |\n}\n");
    for _ in 0..40 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.step();
    }
    assert_eq!(h.state().docs[0].text, "\n");
}

/// The tooltip with the description does not cover the suggestion list.
#[test]
fn hover_hides_when_list_is_open() {
    use controller_code_studio::editor::{Completion, CompletionItem, Diagnostic};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    cursor_at(&mut h, "led_set(1)");
    let at = h.state().docs[0].cursor;
    h.state_mut().docs[0].diagnostics.push(Diagnostic {
        range: at..at + 7, line: 6, severity: Severity::Error, message: "error description".into(),
    });
    // The header button stands after the end of the line, so it indicates the line's height.
    let headers = vec!["\"a.h\"".to_owned()];
    h.state_mut().docs[0].fixes.push(controller_code_studio::editor::IncludeFix { name: "led_set".into(), at, headers });
    h.run_steps(3);
    let y = h.get_by_label("+ #include \"a.h\"").rect().center().y;
    h.state_mut().docs[0].fixes.clear();
    let shown = |h: &H| h.state().hover.as_ref().is_some_and(|x| x.text.is_some());
    let mut x = 240.0;
    while !shown(&h) {
        assert!(x < 700.0, "no tooltip");
        h.event(egui::Event::PointerMoved(egui::pos2(x, y)));
        h.run_steps(20);
        x += 10.0;
    }
    let item = CompletionItem { label: "led_set".into(), detail: String::new(), insert: "led_set".into(), filter: "led_set".into(), snippet: None };
    h.state_mut().completion = Some(Completion { items: vec![item], start: at, ..Default::default() });
    h.run_steps(30);
    assert!(h.state().completion.is_some() && !shown(&h));
    h.key_press(Key::Escape);
    h.run_steps(30);
    assert!(h.state().completion.is_none() && shown(&h));
}

/// Over the missing header button there is an arrow, and over the text the text cursor.
#[test]
fn include_button_has_arrow_cursor() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    cursor_at(&mut h, "led_set(1)");
    let d = &mut h.state_mut().docs[0];
    let at = d.text.find("counter =").unwrap();
    let headers = vec!["\"a.h\"".to_owned(), "\"b.h\"".to_owned()];
    d.fixes.push(controller_code_studio::editor::IncludeFix { name: "counter".into(), at, headers });
    h.run_steps(3);
    let r = h.get_by_label("+ #include \"a.h\"").rect();
    let icon = |h: &mut H, pos| {
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(3);
        h.output().platform_output.cursor_icon
    };
    assert_eq!(icon(&mut h, r.center()), egui::CursorIcon::Default);
    // The arrow with the list of the other headers.
    assert_eq!(icon(&mut h, r.right_center() + egui::vec2(12.0, 0.0)), egui::CursorIcon::Default);
    assert_eq!(icon(&mut h, r.left_center() - egui::vec2(40.0, 0.0)), egui::CursorIcon::Text);
}

/// After a type and a space are typed the list suggests variable names.
#[test]
fn variable_name_is_suggested_after_type() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    let write = |h: &mut H, text: &str| {
        h.state_mut().docs[0].set_text("\n".into());
        h.state_mut().docs[0].goto(0..0);
        h.run_steps(3);
        for c in text.chars() {
            h.event(egui::Event::Text(c.into()));
            h.run_steps(2);
        }
    };
    write(&mut h, "Example ");
    let items: Vec<_> = h.state().completion.as_ref().unwrap().items.iter().map(|i| i.insert.clone()).collect();
    assert_eq!(items[..2], ["example", "_example"]);
    shot(&mut h, "variable-name");
    h.key_press(Key::Enter);
    h.run_steps(2);
    h.event(egui::Event::Text(";".into()));
    h.run_steps(2);
    assert_eq!(h.state().docs[0].text, "Example example;\n");
    assert!(h.state().completion.is_none());
    // The list narrows while typing, and an own name closes it.
    write(&mut h, "LedDriver dr");
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().docs[0].text, "LedDriver driver\n");
    write(&mut h, "LedDriver x");
    assert!(h.state().completion.is_none());
    write(&mut h, "counter ");
    assert!(h.state().completion.is_none());
}

/// Choosing from the suggestion list with the mouse: the list must survive pressing the button and be scrollable.
#[test]
fn completion_is_chosen_with_mouse() {
    use controller_code_studio::editor::{Completion, CompletionItem, include_at};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    let open = |h: &mut H| {
        h.state_mut().docs[0].set_text("#include esp_l\n".into());
        cursor_at(h, "\n");
        let include = include_at("#include esp_l", 14);
        let items = (10..50)
            .map(|i| format!("esp_l{i}.h"))
            .map(|n| CompletionItem { label: n.clone(), detail: String::new(), insert: format!("{n}\""), filter: n, snippet: None })
            .collect();
        h.state_mut().completion = Some(Completion { items, start: include.unwrap().start, include, ..Default::default() });
        h.run_steps(3);
        let id = h.state().docs[0].id.with("suggestions");
        h.ctx.memory(|m| m.area_rect(id)).unwrap()
    };
    let r = open(&mut h);
    // The second row of the list.
    let at = r.left_top() + egui::vec2(60.0, 36.0);
    drag(&mut h, at, at);
    assert_eq!(h.state().docs[0].text, "#include \"esp_l11.h\"\n");
    assert!(h.state().completion.is_none());
    // Typing goes on after the inserted name.
    h.event(egui::Event::Text(" ".into()));
    h.step();
    assert_eq!(h.state().docs[0].text, "#include \"esp_l11.h\" \n");

    let r = open(&mut h);
    h.event(egui::Event::PointerMoved(r.center()));
    h.step();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -5000.0),
        phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE,
    });
    h.run_steps(30);
    let at = r.left_bottom() + egui::vec2(60.0, -18.0);
    drag(&mut h, at, at);
    assert_eq!(h.state().docs[0].text, "#include \"esp_l49.h\"\n");

    // A click outside the list closes it and inserts nothing.
    let r = open(&mut h);
    let at = r.right_bottom() + egui::vec2(30.0, 30.0);
    drag(&mut h, at, at);
    assert!(h.state().completion.is_none());
    assert_eq!(h.state().docs[0].text, "#include esp_l\n");
}

/// Escape with a closed suggestion list does not take the keyboard away from the editor.
#[test]
fn escape_keeps_editor_focused() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    h.state_mut().docs[0].set_text("#include driv\n".into());
    cursor_at(&mut h, "\n");
    for _ in 0..2 {
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
    h.event(egui::Event::Text("e".into()));
    h.run_steps(2);
    assert_eq!(h.state().docs[0].text, "#include drive\n");
}

#[test]
fn definition_and_declaration_without_clangd() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    h.state_mut().close_tab(Tab::Symbols);
    h.state_mut().show_bottom = false;
    cursor_at(&mut h, "led_set(1)");
    h.key_press(Key::F12);
    h.step();
    // The tab opens right away, even when closed and in a collapsed panel.
    assert!(h.state().show_bottom && h.state().tab == Tab::Symbols && h.state_mut().tab_open(Tab::Symbols));
    wait(&mut h, "definition", 10, |h| h.state().doc().unwrap().path.ends_with("led.c"));
    h.run_steps(3);
    let l = h.state().lookup.as_ref().unwrap();
    assert_eq!((l.defs.as_ref().unwrap().len(), l.decls.as_ref().unwrap().len()), (1, 1));
    assert_eq!(h.state().tab, Tab::Symbols);
    // From the definition to the declaration and back to the starting point.
    h.key_press_modifiers(Modifiers::COMMAND, Key::F12);
    wait(&mut h, "declaration", 10, |h| h.state().doc().unwrap().path.ends_with("led.h"));
    h.state_mut().go_back();
    h.state_mut().go_back();
    h.run_steps(2);
    assert!(h.state().doc().unwrap().path.ends_with("main.c"));
}

#[test]
fn ctrl_click_opens_definition() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    h.run_steps(3);
    // The position of `led_set(1)`: line 7, after an indentation of 4 characters.
    let id = h.state().docs[0].id;
    let rect = h.ctx.read_response(id).unwrap().rect;
    let font = egui::FontId::monospace(h.state().settings.font_size);
    let (cw, rh) = h.ctx.fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
    let line = (rh * 1.15).round();
    let pos = rect.min + egui::vec2(6.0 + 6.4 * cw, 4.0 + 6.5 * line);
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        let e = egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND };
        h.event_modifiers(e, Modifiers::COMMAND);
        h.step();
    }
    wait(&mut h, "definition after a click", 10, |h| h.state().doc().unwrap().path.ends_with("led.c"));
}

#[test]
fn textual_rename_changes_whole_project() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    cursor_at(&mut h, "led_set(1)");
    h.key_press(Key::F2);
    h.run_steps(2);
    assert_eq!(h.state().rename.as_ref().unwrap().old, "led_set");
    h.state_mut().rename.as_mut().unwrap().new = "while".into();
    h.step();
    h.get_by_label("Show changes").click();
    h.run_steps(2);
    assert!(h.state().rename.as_ref().unwrap().error.is_some());
    h.state_mut().rename.as_mut().unwrap().new = "led_write".into();
    h.step();
    h.get_by_label("Show changes").click();
    wait(&mut h, "preview", 5, |h| h.state().rename.as_ref().unwrap().preview.is_some());
    h.run_steps(3);
    shot(&mut h, "rename");
    h.get_by_label("Rename").click();
    wait(&mut h, "change", 5, |h| h.state().rename.is_none());
    assert!(read(p.join("main/main.c")).contains("led_write(1); // led_set in a comment"));
    assert!(read(p.join("main/led.c")).contains("void led_write(int on)"));
    assert!(read(p.join("main/led.h")).contains("led_write"));
    assert_eq!(read(p.join("build/x.c")), "led_set(2);\n");
}

/// Queries lost together with clangd must not leave the windows waiting forever.
#[cfg(unix)]
#[test]
fn queries_end_when_clangd_crashes() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    // It never answers and ends when the file `stop` appears.
    let (bin, stop) = (t.path().join("bin"), t.path().join("stop"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("clangd"), format!("#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.1; done\n", stop.display())).unwrap();
    std::fs::set_permissions(bin.join("clangd"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    h.state_mut().env = Some(Env { vars: vec![("PATH".into(), path)], idf: t.path().join("idf") });
    h.state_mut().start_lsp();
    assert!(h.state().lsp.is_some());
    cursor_at(&mut h, "led_set(1)");
    h.key_press(Key::F12);
    h.run_steps(3);
    assert!(!h.state().lookup.as_ref().unwrap().done);
    h.key_press(Key::F2);
    h.run_steps(2);
    h.state_mut().rename.as_mut().unwrap().new = "led_write".into();
    h.state_mut().compute_rename();
    h.run_steps(3);
    assert!(h.state().rename.as_ref().unwrap().busy);

    std::fs::write(&stop, "").unwrap();
    wait(&mut h, "end of clangd", 10, |h| h.state().lsp.is_none());
    let r = h.state().rename.as_ref().unwrap();
    assert!(!r.busy && r.error.is_some());
    // The definition is then found in the text.
    wait(&mut h, "definition", 10, |h| h.state().lookup.as_ref().unwrap().done);
    assert!(h.state().doc().unwrap().path.ends_with("led.c"));
}

#[test]
fn result_in_a_deleted_file_leaves_the_open_one() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    cursor_at(&mut h, "led_set(1)");
    h.state_mut().search.query = "led_set".into();
    h.state_mut().run_search();
    wait(&mut h, "results", 10, |h| !h.state().search.running);
    let hit = h.state().search.results.iter().find(|l| l.path.ends_with("led.c")).unwrap().clone();
    std::fs::remove_file(&hit.path).unwrap();
    h.state_mut().goto_found(&hit);
    h.run_steps(3);
    let d = h.state().doc().unwrap();
    assert!(d.path.ends_with("main.c") && !h.state().toasts.is_empty());
    let range = egui::text_edit::TextEditState::load(&h.ctx, d.id).unwrap().cursor.char_range().unwrap();
    assert!(range.is_empty(), "nothing gets selected in another file");
}

#[test]
fn external_change_is_not_overwritten() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    h.run_steps(2);
    let file = p.join("main/main.c");
    h.state_mut().docs[0].set_text("int mine;\n".into());
    std::fs::write(&file, "int theirs;\n").unwrap();
    wait(&mut h, "conflict", 5, |h| h.state().docs[0].conflict.is_some());
    assert_eq!(read(&file), "int theirs;\n");
    assert!(!h.state_mut().close_project(), "a project with a conflict must not close silently");
    h.run_steps(2);
    h.get_by_label("Save my version").click();
    h.run_steps(2);
    assert_eq!(read(&file), "int mine;\n");
}

#[test]
fn tools_menu_opens_idf_versions() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = harness(&tmp.path().join("settings.json"));
    h.run_steps(5);
    assert!(h.query_by_label("ESP32").is_none(), "the list is collapsed at the beginning");
    h.get_by_label_contains("Tools").click();
    h.run_steps(5);
    shot(&mut h, "tools");
    h.get_by_label("ESP32").click();
    h.run_steps(5);
    assert!(h.query_by_label("ESP32").is_none(), "the list collapses after a choice");
    assert!(h.query_by_label("ESP-IDF versions").is_some(), "the versions window is open");
}

#[test]
fn new_project_menu_opens_dialog() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.run_steps(5);
    assert!(h.query_by_label("ESP32").is_none(), "the list is collapsed at the beginning");
    h.get_by_label_contains("New project").click();
    h.run_steps(5);
    assert!(h.state().dialog.is_none(), "only a choice from the list opens the window");
    shot(&mut h, "new-project-list");
    h.get_by_label("ESP32").click();
    h.run_steps(5);
    assert!(matches!(h.state().dialog, Some(controller_code_studio::dialogs::Dialog::NewProject(_))));

    // The same from the “File” menu with an open project.
    h.state_mut().dialog = None;
    let p = t.path().join("sample");
    sample(&p);
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    h.get_by_label("File").click();
    h.run_steps(3);
    h.get_by_label_contains("New project").click();
    h.run_steps(5);
    shot(&mut h, "new-project-menu");
    // Menu items have a place for the shortcut after a space.
    let menu = h.get_by_label_contains("New project").rect();
    let sub = h.query_all_by_label("ESP32 ").find(|n| n.rect().left() > menu.center().x && n.rect().top() > 24.0);
    sub.expect("submenu").click();
    h.run_steps(5);
    assert!(matches!(h.state().dialog, Some(controller_code_studio::dialogs::Dialog::NewProject(_))));
}

/// The list of ESP32 chips has a search field too.
#[test]
fn esp32_chips_can_be_searched() {
    use controller_code_studio::{dialogs::Dialog, idf::Installation};
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.run_steps(5);
    // An empty folder has the built-in list of chips.
    let sdk = t.path().join("esp-idf");
    std::fs::create_dir_all(&sdk).unwrap();
    h.state_mut().installs = vec![Installation { name: "v5.5".into(), path: sdk, activation: None, tools_path: None, status: Default::default() }];
    h.state_mut().new_project(Family::Esp32);
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Chip").click();
    h.run_steps(4);
    assert!(h.query_by_label("ESP32-C3").is_some() && h.query_by_label("ESP32-P4").is_some());
    shot(&mut h, "esp32-chips");
    h.event(egui::Event::Text("esp32-s".into()));
    h.run_steps(4);
    shot(&mut h, "esp32-chip-search");
    assert!(h.query_by_label("ESP32-S2").is_some() && h.query_by_label("ESP32-C3").is_none());
    h.get_by_label("ESP32-S3").click();
    h.run_steps(4);
    assert!(matches!(&h.state().dialog, Some(Dialog::NewProject(n)) if n.target == "esp32s3"));
    assert!(h.query_by_label("ESP32-S2").is_none(), "the list is closed");
}

/// Without other projects the “Recent projects” menu is inactive instead of opening an empty panel.
#[test]
fn recent_projects_menu_needs_other_projects() {
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    for (name, active) in [("first", false), ("second", true)] {
        let p = t.path().join(name);
        sample(&p);
        assert!(h.state_mut().open_project(&p));
        h.run_steps(3);
        h.get_by_label("File").click();
        h.run_steps(3);
        let item = h.get_by_label_contains("Recent projects");
        assert_eq!(item.accesskit_node().is_disabled(), !active, "{name}");
        item.hover();
        h.run_steps(20);
        shot(&mut h, &format!("recent-projects-{name}"));
        // Both projects take the name from the same CMake file.
        assert_eq!(h.query_by_label("sample ").is_some(), active, "{name}");
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
}

/// In a window of the minimum width the toolbar fits in one row, also with long names.
#[test]
fn toolbar_fits_in_one_row() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().project.as_mut().unwrap().target = "esp32c61".into();
    h.state_mut().ports = vec!["/dev/ttyACM0".into()];
    h.run_steps(3);
    shot(&mut h, "toolbar");
    let first = h.get_by_label("Run").rect();
    let last = h.get_by_value("Auto (ttyACM0)").rect();
    assert!((first.center().y - last.center().y).abs() < 4.0, "{first:?} {last:?}");
    assert!(last.right() <= controller_code_studio::ui::MIN_WINDOW_SIZE[0], "{last:?}");
}

#[test]
fn dialogs_render() {
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().new_project_dialog();
    h.run_steps(3);
    shot(&mut h, "new-project");
    h.state_mut().dialog = None;
    h.run_steps(2);
    h.get_by_label_contains("Settings").click();
    h.run_steps(3);
    assert!(h.query_all_by_label("Console font size").next().is_some());
    assert!(h.query_by_label("Save code automatically").is_some());
    shot(&mut h, "settings");
    // An installed version cannot be installed a second time.
    let release = |name: &str| controller_code_studio::idf::Release {
        name: name.into(),
        pre_release: false,
        old: false,
        supported_targets: vec!["esp32".into()],
    };
    h.state_mut().eim = Some("/usr/bin/eim".into());
    h.state_mut().installs = vec![controller_code_studio::idf::Installation {
        path: "/missing/esp-idf".into(),
        name: "v6.1.1".into(),
        activation: None,
        tools_path: None,
        status: "finished".into(),
    }];
    for (version, installed) in [("v6.1.1", true), ("v6.0.2", false)] {
        h.state_mut().releases = Some(Ok(vec![release(version)]));
        h.state_mut().dialog = Some(controller_code_studio::dialogs::Dialog::Idf(Default::default()));
        h.run_steps(3);
        // The list header has the same name.
        assert_eq!(h.query_all_by_label("Installed").count(), 1 + usize::from(installed));
        assert_eq!(h.query_by_label("Install").is_none(), installed);
        shot(&mut h, &format!("versions-{version}"));
        if !installed {
            // EIM breaks an installation in a directory with a space, so it must not be started.
            for (root, ok) in [("/missing/my versions", false), ("~/esp", false), ("/missing/versions", true)] {
                if let Some(controller_code_studio::dialogs::Dialog::Idf(m)) = &mut h.state_mut().dialog {
                    m.root = root.into();
                }
                h.run_steps(3);
                assert_eq!(h.get_by_label("Install").accesskit_node().is_disabled(), !ok, "{root}");
                assert_eq!(h.query_by_label_contains("without spaces").is_none(), ok, "{root}");
                if root.contains(' ') {
                    shot(&mut h, "versions-bad-folder");
                }
            }
        }
        h.get_by_label("✖").click();
        h.run_steps(3);
        assert!(h.state().dialog.is_none());
    }
    let error = "Cannot download the ESP-IDF version list: no internet connection. Check the network and try again.";
    h.state_mut().eim = Some("/usr/bin/eim".into());
    h.state_mut().dialog = Some(controller_code_studio::dialogs::Dialog::Idf(Default::default()));
    h.state_mut().releases = Some(Err(error.into()));
    h.run_steps(3);
    assert!(h.query_by_label(error).is_some());
    shot(&mut h, "versions-offline");
    h.get_by_label("Try again").click();
    h.step();
    h.step();
    assert!(!matches!(&h.state().releases, Some(Err(e)) if e == error) || h.query_by_label("Downloading the version list…").is_some());
}

#[test]
fn settings_change_only_after_save() {
    use controller_code_studio::{dialogs::Dialog, settings::Settings};
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    for button in ["✖", "Close", "Save"] {
        h.state_mut().settings_dialog();
        h.run_steps(3);
        // Without changes there is nothing to save.
        assert!(h.get_by_label("Save").accesskit_node().is_disabled());
        // Exactly one theme is always selected.
        for (name, dark) in [("Light", false), ("Dark", true), ("Light", false)] {
            h.get_by_label(name).click();
            h.run_steps(2);
            assert!(matches!(&h.state().dialog, Some(Dialog::Settings(w)) if w.options.dark == dark));
        }
        if let Some(Dialog::Settings(w)) = &mut h.state_mut().dialog {
            w.options.console_font_size = 7.0;
        }
        h.run_steps(3);
        assert!(h.state().settings.dark && h.state().settings.console_font_size == 9.0);
        shot(&mut h, "settings-change");
        h.get_by_label(button).click();
        h.run_steps(3);
        assert!(h.state().dialog.is_none());
        assert_eq!(h.state().settings.dark, button != "Save", "{button}");
    }
    let saved = Settings::load(&cfg);
    assert!(!saved.dark && saved.console_font_size == 7.0);

    // The default values need saving too and leave the project list alone.
    h.state_mut().settings.add_recent("sample", Path::new("/missing/sample.ccsproj"));
    h.state_mut().settings_dialog();
    h.run_steps(3);
    h.get_by_label("Set defaults").click();
    h.run_steps(3);
    assert!(!h.state().settings.dark);
    assert!(h.get_by_label("Set defaults").accesskit_node().is_disabled());
    shot(&mut h, "settings-defaults");
    h.get_by_label("Save").click();
    h.run_steps(3);
    let saved = Settings::load(&cfg);
    assert!(saved.dark && saved.console_font_size == 9.0 && saved.recent.len() == 1);
}

#[test]
fn autosave_delay_is_shown_in_seconds() {
    use controller_code_studio::dialogs::Dialog;
    use egui::accesskit::Role;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().settings_dialog();
    h.run_steps(3);
    shot(&mut h, "save-delay");
    // Without clicking: it would change the real desktop.
    assert!(h.query_by_label("Create desktop shortcut").is_some() && h.query_by_label("Create start menu shortcut").is_some());
    let delay = |h: &H| match &h.state().dialog {
        Some(Dialog::Settings(w)) => w.options.autosave_ms,
        _ => panic!("no settings window"),
    };
    assert!(delay(&h) == 1000 && h.query_by_label("1 s").is_some());
    let click = |h: &mut H, at: egui::Pos2| {
        h.drag_at(at);
        h.run_steps(2);
        h.drop_at(at);
        h.run_steps(2);
    };
    let slider = h.query_all_by_role(Role::Slider).last().unwrap().rect();
    click(&mut h, slider.right_center() - egui::vec2(2.0, 0.0));
    assert!(delay(&h) == 10_000 && h.query_by_label("10 s").is_some());
    // The value is only shown: it is not a field, and neither a click nor dragging changes it.
    assert_eq!(h.query_all_by_role(Role::SpinButton).count(), 0);
    let at = h.get_by_label("10 s").rect().center();
    h.hover_at(at);
    h.run_steps(2);
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::Default);
    h.drag_at(at);
    h.run_steps(2);
    h.drop_at(at - egui::vec2(60.0, 0.0));
    h.run_steps(2);
    assert_eq!(delay(&h), 10_000);
}

/// The choice of Debug or Release is visible in the additional options right away, and only “Save” saves it.
#[test]
fn build_mode_changes_idf_options() {
    use controller_code_studio::dialogs::Dialog;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().project.as_mut().unwrap().idf_args = "--ccache".into();
    let project = h.state().project.clone().unwrap();
    h.state_mut().dialog = Some(Dialog::Project(Box::new(project)));
    h.run_steps(3);
    for (name, args) in [("Release", "-DCMAKE_BUILD_TYPE=Release --ccache"), ("Debug", "-DCMAKE_BUILD_TYPE=Debug --ccache"), ("Release", "-DCMAKE_BUILD_TYPE=Release --ccache")] {
        // The debugger menu and button have the same name, and the window is drawn after them.
        h.get_all_by_label(name).last().unwrap().click();
        h.run_steps(3);
        assert!(h.query_all_by_value(args).next().is_some(), "{args}");
    }
    shot(&mut h, "project-settings");
    assert_eq!(h.state().project.as_ref().unwrap().idf_args, "--ccache");
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert_eq!(h.state().project.as_ref().unwrap().idf_args, "-DCMAKE_BUILD_TYPE=Release --ccache");
}

/// The “Help” menu: pages in the browser, the shortcuts, the license and information about the program.
#[test]
fn help_menu() {
    use controller_code_studio::dialogs::{Dialog, SettingsPage};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().toasts.clear();
    h.run_steps(3);
    let choose = |h: &mut H, name: &str| {
        h.get_by_label("Help").click();
        h.run_steps(3);
        shot(h, "help-menu");
        h.get_by_label_contains(name).click();
    };
    let commands = |h: &mut H| {
        let mut all = vec![];
        for _ in 0..3 {
            h.step();
            all.extend(h.output().platform_output.commands.iter().map(|c| format!("{c:?}")));
        }
        all.join("\n")
    };
    for (name, url) in [("User guide", "ControllerCodeStudio#readme"), ("Report a problem", "ControllerCodeStudio/issues")] {
        choose(&mut h, name);
        let done = commands(&mut h);
        assert!(done.contains(url), "{name}: {done}");
        assert!(h.state().dialog.is_none());
    }
    choose(&mut h, "Keyboard shortcuts");
    h.run_steps(3);
    assert!(matches!(&h.state().dialog, Some(Dialog::Settings(w)) if w.page == SettingsPage::Shortcuts));
    h.key_press(Key::Escape);
    h.run_steps(3);

    choose(&mut h, "About");
    h.run_steps(3);
    shot(&mut h, "help-about");
    assert!(h.query_by_label_contains("Copyright 2").is_some());
    h.get_by_label("Copy version details").click();
    let done = commands(&mut h);
    assert!(done.contains(&format!("ControllerCodeStudio {}", controller_code_studio::VERSION)), "{done}");
    h.get_by_label("License").click();
    h.run_steps(3);
    shot(&mut h, "help-license");
    assert!(matches!(h.state().dialog, Some(Dialog::License)));
    h.get_by_label("Close").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());

    // In the smallest window the whole license window is visible.
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    choose(&mut h, "License");
    h.run_steps(4);
    shot(&mut h, "help-license-small");
    assert!(h.get_by_label("Close").rect().bottom() < controller_code_studio::ui::MIN_WINDOW_SIZE[1]);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
}

/// The “Help” button on the start screen has the same menu, without the shortcuts, whose settings page needs a project.
#[test]
fn help_on_start_screen() {
    use controller_code_studio::dialogs::Dialog;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.run_steps(3);
    let (help, theme) = (h.get_by_label("Help").rect(), h.get_by_label("Light theme").rect());
    assert!(help.right() < theme.left() && help.height() == theme.height() && help.top() == theme.top(), "{help:?} {theme:?}");
    assert!(help.bottom() < h.get_by_label_contains("New project").rect().top(), "{help:?}");
    for (name, about) in [("License", false), ("About", true)] {
        h.get_by_label("Help").click();
        h.run_steps(3);
        shot(&mut h, "help-start");
        assert!(h.query_by_label_contains("User guide").is_some() && h.query_by_label_contains("Keyboard shortcuts").is_none());
        h.get_by_label_contains(name).click();
        h.run_steps(3);
        assert!(matches!((&h.state().dialog, about), (Some(Dialog::License), false) | (Some(Dialog::About), true)), "{name}");
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(h.state().dialog.is_none());
    }
}

/// The ESP-IDF commands are in the “Project” submenu.
#[test]
fn project_menu_lists_idf_commands() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().toasts.clear();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Project").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("MenuConfig ").is_some());
    for (group, command) in [
        ("Build part", "partition-table"), ("Flash part", "app-flash"), ("Program size", "size-files"),
        ("Export", "merge-bin"), ("Diagnostics", "efuse-summary"),
    ] {
        h.get_by_label_contains(group).hover();
        h.run_steps(15);
        assert!(h.query_by_label_contains(command).is_some(), "{group}");
        shot(&mut h, &format!("menu-project-{command}"));
    }
}

/// The title bar reaches every edge of the window, also where the window has margins, and the content below it does not move the window.
#[test]
fn windows_move_by_the_whole_title_bar() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    for name in ["Settings", "License"] {
        if name == "Settings" {
            h.state_mut().settings_dialog();
        } else {
            h.state_mut().dialog = Some(controller_code_studio::dialogs::Dialog::License);
        }
        h.run_steps(5);
        let close = |h: &H| h.get_by_label("✖").rect();
        let text = h.query_all_by_label(name).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
        let (left, right, y) = (text.left() - 12.0, close(&h).right() + 6.0, text.center().y);
        for x in [left, (left + right) / 2.0, right] {
            for (dy, moves) in [(-16.0, true), (0.0, true), (16.0, true), (26.0, false)] {
                let (before, at, by) = (close(&h).center(), egui::pos2(x, y + dy), egui::vec2(-8.0, 9.0));
                drag(&mut h, at, at + by);
                let moved = close(&h).center() - before;
                assert!((moved - if moves { by } else { egui::Vec2::ZERO }).length() < 2.0, "{name} {x} {dy}: {moved:?}");
                if moves {
                    drag(&mut h, at + by, at);
                }
            }
        }
        shot(&mut h, &format!("title-bar-{name}"));
        h.get_by_label("✖").click();
        h.run_steps(3);
    }
}

/// The close button of a window lies on the handle for moving it, but has the usual cursor.
#[test]
fn close_button_has_an_arrow_cursor() {
    use controller_code_studio::dialogs::Dialog;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().dialog = Some(Dialog::License);
    h.run_steps(4);
    let close = h.get_by_label("✖").rect().center();
    let cursor = |h: &mut H, at| {
        h.hover_at(at);
        h.run_steps(3);
        h.output().platform_output.cursor_icon
    };
    assert_eq!(cursor(&mut h, close), egui::CursorIcon::Default);
    assert_eq!(cursor(&mut h, close - egui::vec2(100.0, 0.0)), egui::CursorIcon::Grab);
}

/// The “Project” menu shows the built file and flashes a chosen one. The SDK is replaced by a script that prints its arguments.
#[cfg(unix)]
#[test]
fn output_file_is_shown_and_flashed() {
    use controller_code_studio::dialogs::Dialog;
    use egui_kittest::kittest::NodeT;
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let bin = t.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let python = "#!/bin/sh\n[ \"$1\" = -I ] && exec python3 \"$@\"\necho \"ARGS $*\"\n\
                  case \"$*\" in *esptool*bad.bin) exit 2;; *monitor*) echo 'Executing action: monitor'; echo 'Hello from the board';; esac\n";
    std::fs::write(bin.join("python"), python).unwrap();
    std::fs::set_permissions(bin.join("python"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());

    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    // A real environment that loads later would replace this one.
    wait(&mut h, "environment", 60, |h| h.state().env.is_some() || h.state().env_error.is_some());
    h.state_mut().env = Some(Env { vars: vec![("PATH".into(), path)], idf: t.path().join("idf") });
    h.state_mut().project.as_mut().unwrap().port = "/dev/trial".into();
    h.state_mut().toasts.clear();
    h.run_steps(3);
    let menu = |h: &mut H| {
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Project").click();
        h.run_steps(3);
    };
    menu(&mut h);
    assert!(h.get_by_label("Show output file").accesskit_node().is_disabled());
    // The second click closes the menu.
    menu(&mut h);

    let mut app = vec![0; 40];
    app[..2].copy_from_slice(&[0xE9, 4]);
    app[32..36].copy_from_slice(&[0x32, 0x54, 0xCD, 0xAB]);
    let file = std::fs::canonicalize(&p).unwrap().join("build/sample.bin");
    std::fs::write(&file, &app).unwrap();
    std::fs::write(p.join("build/flasher_args.json"), r#"{"app": {"offset": "0x20000", "file": "sample.bin"}}"#).unwrap();
    menu(&mut h);
    let (erase, show, flash) = ("Erase flash memory…", "Show output file", "Flash output file…");
    let tops = [erase, show, flash].map(|l| h.get_by_label_contains(l).rect().top());
    assert!(tops.is_sorted() && tops[1] - tops[0] > tops[2] - tops[1], "no separator: {tops:?}");
    h.get_by_label(show).hover();
    h.run_steps(30);
    assert!(h.query_by_label(&file.display().to_string()).is_some());
    shot(&mut h, "output-file-menu");
    h.get_by_label_contains(flash).click();
    h.run_steps(4);
    shot(&mut h, "flash-file");
    let window = |h: &H| match &h.state().dialog {
        Some(Dialog::FlashFile(w)) => Some((w.path.clone(), w.address.clone())),
        _ => None,
    };
    assert_eq!(window(&h), Some((file.display().to_string(), "0x20000".into())));
    // The address is locked until “Advanced” is on, and turning it off brings back the right one.
    let field = |h: &H| h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Address in flash").accesskit_node().is_disabled();
    assert!(field(&h) && h.get_by_label("Advanced").rect().bottom() < h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Address in flash").rect().top());
    h.get_by_label("Advanced").click();
    h.run_steps(3);
    assert!(!field(&h));
    if let Some(Dialog::FlashFile(w)) = &mut h.state_mut().dialog {
        w.address = "0x30000".into();
    }
    h.run_steps(3);
    assert!(h.query_by_label_contains("The right address: 0x20000").is_some());
    shot(&mut h, "flash-file-advanced");
    h.get_by_label("Advanced").click();
    h.run_steps(3);
    assert!(field(&h) && window(&h).unwrap().1 == "0x20000" && h.query_by_label_contains("The right address").is_none());
    // The toolbar has a button with the same text, and the window is drawn after it.
    let button = |h: &H| h.get_all_by_label("Flash").last().unwrap().rect();
    let (a, b, c) = (button(&h), h.get_by_label("Flash and monitor").rect(), h.get_by_label("Close").rect());
    assert!(a.right() < b.left() && b.right() < c.left() && a.top() == c.top(), "{a:?} {b:?} {c:?}");
    h.get_all_by_label("Flash").last().unwrap().click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && h.state().tab == Tab::Build && h.state().show_bottom);
    wait(&mut h, "flashing", 10, |h| !h.state().task_running());
    let text = |h: &H| h.state().task.as_ref().unwrap().term.text().split_whitespace().collect::<String>();
    let sent = format!("ARGS-mesptool--chipesp32-p/dev/trial-b460800write_flash0x20000{}", file.display());
    assert!(text(&h).contains(&sent), "{}", text(&h));
    assert!(!text(&h).contains("monitor"));

    // Another file: an unknown one needs an address, and a failed write does not start the monitor.
    let bad = t.path().join("bad.bin");
    std::fs::write(&bad, "text").unwrap();
    for (file, address, monitor) in [(&bad, "0x3000", false), (&file, "", true)] {
        menu(&mut h);
        h.get_by_label_contains(flash).click();
        h.run_steps(3);
        if let Some(Dialog::FlashFile(w)) = &mut h.state_mut().dialog {
            w.path = file.display().to_string();
        }
        h.run_steps(3);
        if !address.is_empty() {
            assert_eq!(window(&h).unwrap().1, "");
            assert!(h.get_by_label("Flash and monitor").accesskit_node().is_disabled());
            assert!(h.query_by_label_contains("check “Advanced”").is_some());
            shot(&mut h, "flash-file-unknown");
            h.get_by_label("Advanced").click();
            h.run_steps(3);
            for (text, off) in [("0x3001", true), (address, false)] {
                if let Some(Dialog::FlashFile(w)) = &mut h.state_mut().dialog {
                    w.address = text.into();
                }
                h.run_steps(3);
                assert_eq!(h.get_by_label("Flash and monitor").accesskit_node().is_disabled(), off, "{text}");
            }
        }
        h.get_by_label("Flash and monitor").click();
        h.run_steps(3);
        assert!(h.state().dialog.is_none());
        wait(&mut h, "flashing and the monitor", 10, |h| !h.state().task_running());
        assert!(h.state().task.as_ref().unwrap().kind == TaskKind::Monitor);
        assert_eq!(text(&h).contains("Hellofromtheboard"), monitor, "{}", text(&h));
        assert!(text(&h).contains("write_flash"));
    }

    // “Resume” runs only the monitor, and the earlier text stays above the new one.
    assert_eq!(text(&h).matches("Hellofromtheboard").count(), 1);
    h.run_steps(3);
    h.get_by_label("Resume").click();
    wait(&mut h, "resumed monitor", 10, |h| !h.state().task_running() && text(h).matches("Hellofromtheboard").count() == 2);
    assert_eq!(text(&h).matches("write_flash").count(), 1, "{}", text(&h));
    h.run_steps(3);
    assert!(h.query_by_label("Resume").is_some());

    // A program for another chip cannot be flashed, and the right one can again.
    let other = t.path().join("other.bin");
    app[12] = 5;
    std::fs::write(&other, &app).unwrap();
    menu(&mut h);
    h.get_by_label_contains(flash).click();
    h.run_steps(3);
    for (path, right) in [(&other, false), (&file, true), (&other, false)] {
        if let Some(Dialog::FlashFile(w)) = &mut h.state_mut().dialog {
            w.path = path.display().to_string();
        }
        h.run_steps(3);
        assert_eq!(window(&h).unwrap().1, "0x20000");
        assert_eq!(h.query_by_label_contains("The file is for a different chip: ESP32-C3, and the project is for the ESP32.").is_none(), right);
        assert_eq!(h.query_by_label_contains("The file is for the ESP32, the same chip").is_some(), right);
        assert_eq!(h.get_by_label("Flash and monitor").accesskit_node().is_disabled(), !right);
        assert_eq!(h.get_all_by_label("Flash").last().unwrap().accesskit_node().is_disabled(), !right);
    }
    shot(&mut h, "flash-file-other-chip");
    h.get_by_label("Close").click();
    h.run_steps(3);

    // While another task is running the window stays with the chosen file.
    h.state_mut().start_task(TaskKind::Build, "trial", vec!["sleep".into(), "30".into()], "/".into());
    menu(&mut h);
    h.get_by_label_contains(flash).click();
    h.run_steps(3);
    h.get_all_by_label("Flash").last().unwrap().click();
    h.run_steps(3);
    assert!(window(&h).is_some() && !h.state().toasts.is_empty());
    h.get_by_label("Close").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    h.state_mut().stop_task();
}

/// With an open project the settings window has pages, and ESP32 is one of them instead of a menu.
#[test]
fn project_settings_window_has_pages() {
    use egui_kittest::kittest::NodeT;
    use controller_code_studio::dialogs::Dialog;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().settings_dialog();
    h.run_steps(3);
    assert!(h.query_by_label("Editor").is_none(), "there are no pages on the start screen");
    h.state_mut().dialog = None;
    assert!(h.state_mut().open_project(&p));
    h.state_mut().releases = Some(Ok(vec![]));
    h.state_mut().toasts.clear();
    h.run_steps(3);
    assert!(h.query_by_label("ESP32").is_none(), "ESP32 is no longer on the top bar");
    for (size, name) in [(controller_code_studio::ui::MIN_WINDOW_SIZE, "small"), ([1400.0, 900.0], "large")] {
        h.set_size(size.into());
        h.state_mut().settings_dialog();
        h.run_steps(4);
        shot(&mut h, &format!("settings-general-{name}"));
        h.get_by_label("Light").click();
        h.run_steps(3);
        h.get_by_label("Editor").click();
        h.run_steps(3);
        for page in ["Colors", "Code style", "Warnings", "Shortcuts"] {
            h.query_all_by_label(page).next().unwrap().click(); // the list item, not the header
            h.run_steps(3);
            assert!(h.query_by_label("Save code automatically").is_none(), "{page}");
            // The button is on the page, above the bottom bar, and does not concern a change from another page.
            let b = h.get_by_label("Set defaults");
            assert!(b.accesskit_node().is_disabled() && b.rect().bottom() < h.get_by_label("Close").rect().top(), "{page}");
            shot(&mut h, &format!("settings-{page}-{name}"));
        }
        h.get_by_label("ESP32").click();
        h.run_steps(3);
        assert!(h.query_by_label("Installed").is_some() && h.query_by_label("Set defaults").is_none());
        shot(&mut h, &format!("settings-esp-{name}"));
        // A change from the general page is not lost after switching to another one.
        assert!(matches!(&h.state().dialog, Some(Dialog::Settings(w)) if !w.options.dark));
        for button in ["✖", "Close", "Save"] {
            let r = h.get_by_label(button).rect();
            assert!(r.left() >= 0.0 && r.right() <= size[0] && r.bottom() <= size[1], "{button}: {r:?}");
        }
        h.get_by_label("✖").click();
        h.run_steps(3);
        assert!(h.state().dialog.is_none() && h.state().settings.dark);
    }
    h.state_mut().settings_dialog();
    h.run_steps(3);
    h.get_by_label("Light").click();
    h.run_steps(3);
    h.get_by_label("ESP32").click();
    h.run_steps(3);
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && !h.state().settings.dark);
    h.state_mut().settings_dialog();
    h.run_steps(3);
    shot(&mut h, "settings-light");
}

/// Opens the settings at the indicated page; the editor pages are in the list under “Editor”.
fn open_settings(h: &mut H, page: &str) {
    h.state_mut().settings_dialog();
    h.run_steps(3);
    if page != "Shortcuts" {
        assert!(h.query_by_label(page).is_none(), "the list is collapsed");
        h.get_by_label("Editor").click();
        h.run_steps(3);
    }
    h.query_all_by_label(page).next().unwrap().click(); // the list item, not the header
    h.run_steps(3);
}

fn save_settings(h: &mut H) {
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
}

#[test]
fn shortcuts_can_be_changed() {
    use controller_code_studio::{settings::Settings, shortcuts::Command};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    open_settings(&mut h, "Shortcuts");
    assert!(h.query_by_label("F8").is_some() && h.query_by_label("F9").is_some());
    let press = |h: &mut H, now: &str, m: Modifiers, k: Key| {
        h.get_by_label(now).scroll_to_me();
        h.run_steps(8);
        h.get_by_label(now).click();
        h.run_steps(3);
        assert!(h.query_by_label("Press keys…").is_some());
        h.key_press_modifiers(m, k);
        h.run_steps(3);
    };
    // Esc only interrupts choosing a shortcut, and a letter alone cannot be a shortcut.
    press(&mut h, "Ctrl+W", Modifiers::NONE, Key::K);
    assert!(h.query_by_label("Press keys…").is_some() && h.query_by_label_contains("K cannot be used").is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().dialog.is_some() && h.query_by_label("Ctrl+W").is_some());
    let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
    press(&mut h, "Ctrl+F", ctrl, Key::Space);
    assert!(h.query_by_label_contains("This shortcut belonged to “Show suggestions”").is_some());
    shot(&mut h, "shortcuts-change");
    press(&mut h, "Ctrl+/", Modifiers::NONE, Key::Delete);
    press(&mut h, "Ctrl+W", Modifiers::NONE, Key::F10);
    // Before saving the old shortcut works.
    assert_eq!(h.state().settings.shortcuts.label(Command::Find), "Ctrl+F");
    save_settings(&mut h);
    let s = Settings::load(&cfg).shortcuts;
    assert_eq!([Command::Find, Command::Complete, Command::Comment, Command::CloseTab].map(|c| s.label(c)), ["Ctrl+Space", "", "", "F10"]);

    cursor_at(&mut h, "static");
    h.key_press_modifiers(ctrl, Key::F);
    h.key_press_modifiers(ctrl, Key::Slash);
    h.run_steps(3);
    assert!(!h.state().find.open && h.state().docs[0].text == MAIN);
    h.key_press_modifiers(ctrl, Key::Space);
    h.run_steps(3);
    assert!(h.state().find.open);
    let tabs = h.state().docs.len();
    h.key_press(Key::F10);
    h.run_steps(3);
    assert_eq!(h.state().docs.len(), tabs - 1);

    open_settings(&mut h, "Shortcuts");
    h.get_by_label("Set defaults").click();
    h.run_steps(3);
    save_settings(&mut h);
    assert_eq!(h.state().settings.shortcuts, Default::default());
}

#[test]
fn syntax_colors_can_be_changed() {
    use controller_code_studio::{dialogs::Dialog, highlight::Kind, settings::Settings};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    let before = h.state().settings.colors.clone();
    open_settings(&mut h, "Colors");
    // One “Reset” is the board reset button on the toolbar.
    let restore = |h: &H| h.query_all_by_label("Reset").count() - 1;
    assert_eq!(restore(&h), 0);
    if let Some(Dialog::Settings(w)) = &mut h.state_mut().dialog {
        w.options.colors.set(Kind::Keyword, true, Some([255, 0, 0]));
        w.options.colors.set(Kind::Comment, true, Some([0, 255, 0]));
    }
    h.run_steps(3);
    assert_eq!(restore(&h), 2);
    shot(&mut h, "colors-change");
    // Every theme has its own colors.
    h.get_by_label("Light").click();
    h.run_steps(3);
    assert_eq!(restore(&h), 0);
    h.get_by_label("Dark").click();
    h.run_steps(3);
    h.query_all_by_label("Reset").nth(1).unwrap().click();
    h.run_steps(3);
    save_settings(&mut h);
    let c = Settings::load(&cfg).colors;
    assert_eq!(c.rgb(Kind::Comment, true), [0, 255, 0]);
    assert!(c.is_default(Kind::Keyword, true) && c.is_default(Kind::Comment, false) && c != before);
    shot(&mut h, "colors-editor");
    // Braces share a restore button, and disabled code and variables have their own rows.
    use controller_code_studio::highlight::Paint;
    open_settings(&mut h, "Colors");
    for name in ["Variables and other names", "Code disabled by #if"] {
        assert!(h.query_all_by_label(name).next().is_some(), "{name}");
    }
    assert_eq!(restore(&h), 1);
    if let Some(Dialog::Settings(w)) = &mut h.state_mut().dialog {
        w.options.colors.set(Paint::Brace(0), true, Some([255, 0, 0]));
        w.options.colors.set(Paint::Brace(4), true, Some([0, 0, 255]));
        w.options.colors.set(Paint::Inactive, true, Some([90, 60, 60]));
        w.options.colors.set(Kind::Ident, true, Some([250, 200, 0]));
    }
    h.run_steps(3);
    shot(&mut h, "colors-braces");
    assert_eq!(restore(&h), 4);
    h.query_all_by_label("Reset").last().unwrap().click();
    h.run_steps(3);
    assert_eq!(restore(&h), 3);
    save_settings(&mut h);
    let c = Settings::load(&cfg).colors;
    assert!(c.is_default(Paint::Brace(0), true) && c.is_default(Paint::Brace(4), true));
    assert_eq!((c.rgb(Paint::Inactive, true), c.rgb(Kind::Ident, true)), ([90, 60, 60], [250, 200, 0]));
}

/// Braces and classes inserted while typing and the files of new classes follow the settings.
#[test]
fn code_style_is_used_while_typing() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let typed = |h: &mut H, text: &str| {
        h.state_mut().docs[0].set_text("\n".into());
        h.state_mut().docs[0].goto(0..0);
        h.run_steps(3);
        for c in text.chars() {
            if c == '\n' {
                h.key_press(Key::Enter);
            } else {
                h.event(egui::Event::Text(c.into()));
            }
            h.run_steps(2);
        }
        h.state().docs[0].text.clone()
    };
    assert_eq!(typed(&mut h, "void f() {\nx"), "void f()\n{\n    x\n}\n");
    assert_eq!(typed(&mut h, "if (a) {\nx"), "if (a) {\n    x\n}\n");
    assert_eq!(typed(&mut h, "class Led {\nx"), "class Led {\n    x\n}\n");
    assert_eq!(typed(&mut h, "int a[] = {\n1"), "int a[] = {\n    1\n}\n");
    open_settings(&mut h, "Code style");
    for name in ["Tabs instead of spaces", "Also complete while typing"] {
        h.get_by_label(name).scroll_to_me();
        h.run_steps(8);
        h.get_by_label(name).click();
        h.run_steps(3);
    }
    h.get_by_label("Close brackets and quotes").scroll_to_me();
    h.run_steps(5);
    shot(&mut h, "style-bottom");
    save_settings(&mut h);
    h.state_mut().settings.style.brace_function = false;
    h.state_mut().settings.style.brace_control = true;
    assert_eq!(typed(&mut h, "void f() {\nx"), "void f() {\n\tx\n}\n");
    assert_eq!(typed(&mut h, "if (a) {\nx"), "if (a)\n{\n\tx\n}\n");
    assert_eq!(typed(&mut h, "class Led {\nx"), "class Led {\npublic:\n\tLed() = default;\n\t~Led() = default;\n\nprivate:\n\tx\n};\n");
    h.state_mut().settings.style.auto_close = false;
    assert_eq!(typed(&mut h, "f(\""), "f(\"\n");
}

#[test]
fn default_project_folder_is_used_for_new_projects() {
    use controller_code_studio::app::{Msg, Pick};
    use controller_code_studio::dialogs::{Import, NewProject};
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    h.state_mut().settings_dialog();
    h.run_steps(3);
    let field = |h: &H| h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Default folder for new projects").rect();
    field(&h);
    // A relative path would depend on the directory the program was started from.
    if let Some(controller_code_studio::dialogs::Dialog::Settings(w)) = &mut h.state_mut().dialog {
        w.options.projects_dir = "projects".into();
    }
    h.run_steps(3);
    assert!(h.query_by_label("Enter the full path of the folder.").is_some());
    assert!(h.get_by_label("Save").accesskit_node().is_disabled());
    // The answer of the system folder selection window.
    let dir = t.path().join("projects");
    let picked = dir.clone();
    h.state().job(move || Msg::Picked(Pick::ProjectParent, picked));
    wait(&mut h, "folder selection", 5, |h| h.query_by_label("Enter the full path of the folder.").is_none());
    h.run_steps(3);
    shot(&mut h, "settings-folder");
    h.get_by_label("Save").click();
    h.run_steps(3);
    let h = harness(&cfg);
    assert_eq!(NewProject::new(h.state(), Family::Esp32).parent, dir.display().to_string());
    assert_eq!(Import::new(h.state()).parent, dir.display().to_string());
}

/// The whole title moves the window: its text and the space around it.
#[test]
fn project_settings_move_by_the_title() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    h.query_all_by_label("Project").min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap().click();
    h.run_steps(5);
    h.get_by_label_contains("Project settings").click();
    h.run_steps(5);
    for x in [0.02, 0.5, 0.98, 1.5] {
        for y in [-16.0, -10.0, 0.0, 10.0, 16.0] {
            let close = h.get_by_label("✖").rect().center();
            let text = h.get_by_label("Project settings").rect();
            let at = text.left_center() + egui::vec2(text.width() * x, y);
            let by = egui::vec2(8.0, if y > 0.0 { 9.0 } else { -9.0 });
            drag(&mut h, at, at + by);
            assert!((h.get_by_label("✖").rect().center() - close - by).length() < 2.0, "{x} {y}");
            drag(&mut h, at + by, at);
        }
    }
}

#[test]
fn every_dialog_closes_with_x() {
    use controller_code_studio::dialogs::{Dialog, Import, NewProject, Prompt, SettingsWindow};
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.step();
    let file = t.path().join("file.c");
    std::fs::write(&file, "").unwrap();
    let app = h.state();
    let dialogs = vec![
        Dialog::NewProject(Box::new(NewProject::new(app, Family::Esp32))),
        Dialog::Import(Box::new(Import::new(app))),
        Dialog::Idf(Default::default()),
        Dialog::Settings(Box::new(SettingsWindow::new(app))),
        Dialog::Project(Default::default()),
        Dialog::prompt(Prompt::NewFile(t.path().into()), "a.c"),
        Dialog::Delete(file.clone()),
        Dialog::ChangeTarget("esp32s3".into()),
        Dialog::EraseFlash,
        Dialog::MissingToolchain,
        Dialog::BrokenPython,
        Dialog::Unsaved,
    ];
    for (i, d) in dialogs.into_iter().enumerate() {
        h.state_mut().dialog = Some(d);
        h.run_steps(3);
        assert!(h.state().dialog.is_some(), "window {i}");
        shot(&mut h, &format!("window-{i}"));
        // Every window is moved by its title, and the next one opens in the center again.
        let close = |h: &H| h.get_by_label("✖").rect().center();
        let (before, by) = (close(&h), egui::vec2(-40.0, 30.0));
        let bar = before - egui::vec2(60.0, 0.0);
        drag(&mut h, bar, bar + by);
        assert!((close(&h) - before - by).length() < 2.0, "window {i}: {:?}", close(&h) - before);
        h.get_by_label("✖").click();
        h.run_steps(3);
        assert!(h.state().dialog.is_none(), "window {i}");
    }
    assert!(file.is_file() && h.state().task.is_none());
}

/// A PlatformIO project on disk: code in `src`, a header in `include` and a library in `lib`.
fn platformio_project(dir: &Path) {
    for (f, text) in [
        ("platformio.ini", "[env:x]\nboard = esp32dev\nframework = espidf\n"),
        ("src/main.c", "#include \"app.h\"\n#include \"led.h\"\n#include \"driver/gpio.h\"\nvoid app_main(void)\n{\n    led_set(PIN);\n    gpio_set_level(PIN, 1);\n}\n"),
        ("include/app.h", "#define PIN 2\n"),
        ("lib/led/src/led.h", "void led_set(int on);\n"),
        ("lib/led/src/led.c", "#include \"led.h\"\nvoid led_set(int on)\n{\n    (void)on;\n}\n"),
        (".vscode/settings.json", "{}"),
    ] {
        let p = dir.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

/// Imports a project through the dialog window.
fn import_with_dialog(h: &mut H, from: &Path, parent: &Path) {
    use controller_code_studio::dialogs::Dialog;
    h.step();
    h.get_by_label_contains("Import project").click();
    h.run_steps(3);
    if let Some(Dialog::Import(n)) = &mut h.state_mut().dialog {
        n.from = from.display().to_string();
        n.parent = parent.display().to_string();
    }
    wait(h, "import plan", 10, |h| matches!(&h.state().dialog, Some(Dialog::Import(n)) if n.plan.is_some()));
    h.run_steps(3);
    assert!(h.query_by_label_contains("Visual Studio Code, PlatformIO").is_some());
    shot(h, "import");
    if let Some(Dialog::Import(n)) = &mut h.state_mut().dialog {
        n.name = "fresh".into();
    }
    h.run_steps(2);
    h.get_by_label("Import").click();
    wait(h, "import", 10, |h| h.state().project.is_some());
}

#[test]
fn project_is_renamed_from_the_menu() {
    use controller_code_studio::dialogs::Dialog;
    let t = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(t.path()).unwrap();
    let (old, new) = (root.join("sample"), root.join("sample2"));
    sample(&old);
    std::fs::write(old.join("README.md"), "# sample\n").unwrap();
    let mut h = harness(&root.join("cfg"));
    h.step();
    assert!(h.state_mut().open_project(&old));
    let color = old.join("sample.ccsproj");
    h.state_mut().settings.icon_colors.insert(color, [1, 2, 3]);
    h.run_steps(3);
    h.get_by_label("File").click();
    h.run_steps(3);
    let (import, rename) = (h.get_by_label_contains("Import project…").rect(), h.get_by_label_contains("Rename project…").rect());
    assert!(rename.top() >= import.bottom() && rename.top() - import.bottom() < import.height(), "{import:?} {rename:?}");
    shot(&mut h, "rename-project-menu");
    h.get_by_label_contains("Rename project…").click();
    wait(&mut h, "file list", 10, |h| matches!(&h.state().dialog, Some(Dialog::RenameProject(w)) if w.found.is_some()));
    h.run_steps(3);
    // The old name is ready in the field, and typing adds to its end.
    assert!(h.query_by_label_contains("README.md  (1)").is_some());
    h.event(egui::Event::Text("2".into()));
    h.run_steps(3);
    assert!(matches!(&h.state().dialog, Some(Dialog::RenameProject(w)) if w.name == "sample2"));
    shot(&mut h, "rename-project");
    h.get_by_label("Rename").click();
    wait(&mut h, "renaming", 10, |h| h.state().project.is_some() && h.state().dialog.is_none());
    h.run_steps(3);
    let a = h.state();
    assert_eq!(a.project.as_ref().unwrap().file, new.join("sample2.ccsproj"));
    assert!(!old.exists() && a.docs[0].path == new.join("main/main.c"));
    assert_eq!(read(new.join("CMakeLists.txt")), "project(sample2)\n");
    assert_eq!(read(new.join("README.md")), "# sample2\n");
    let saved = controller_code_studio::settings::Settings::load(&root.join("cfg"));
    assert_eq!(saved.recent.iter().map(|r| (r.name.as_str(), r.path.clone())).collect::<Vec<_>>(), [("sample2", new.join("sample2.ccsproj"))]);
    assert_eq!(saved.icon_colors.keys().collect::<Vec<_>>(), [&new.join("sample2.ccsproj")]);
}

/// Without a real ESP-IDF: a substitute installation does not start the configuration.
#[test]
fn import_opens_new_project() {
    let t = tempfile::tempdir().unwrap();
    let old = t.path().join("old");
    platformio_project(&old);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().installs = vec![controller_code_studio::idf::Installation {
        path: t.path().join("esp-idf"),
        name: "v-test".into(),
        activation: Some(t.path().join("missing.sh")),
        tools_path: None,
        status: "finished".into(),
    }];
    import_with_dialog(&mut h, &old, t.path());
    h.run_steps(3);
    assert_eq!(h.state().project.as_ref().unwrap().name, "fresh");
    assert!(h.state().docs[0].path.ends_with("fresh/main/main.c"));
    assert!(h.state().dialog.is_none() && old.join("src/main.c").is_file());
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_imported_project_builds() {
    let t = tempfile::tempdir().unwrap();
    platformio_project(&t.path().join("old"));
    let mut h = harness(&t.path().join("cfg"));
    import_with_dialog(&mut h, &t.path().join("old"), t.path());
    wait(&mut h, "configuration", 90, |h| h.state().configured() && !h.state().task_running());
    h.key_press(Key::F7);
    h.run_steps(2);
    wait(&mut h, "build", 400, |h| {
        h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Build && t.term.exit_code().is_some())
    });
    assert!(h.state().dir().join("build/fresh.bin").is_file(), "{}", h.state().task.as_ref().unwrap().term.text());
}

/// The configuration runs again by itself, and the old directory does not come back.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_renamed_project_builds() {
    use controller_code_studio::dialogs::Dialog;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "before", "Empty C project");
    wait(&mut h, "analysis database", 30, |h| h.state().dir().join("build/.ccs").is_dir());
    h.state_mut().rename_project_dialog();
    wait(&mut h, "file list", 10, |h| matches!(&h.state().dialog, Some(Dialog::RenameProject(w)) if w.found.is_some()));
    if let Some(Dialog::RenameProject(w)) = &mut h.state_mut().dialog {
        w.name = "after".into();
    }
    h.run_steps(3);
    h.get_by_label("Rename").click();
    wait(&mut h, "renaming", 30, |h| h.state().project.is_some() && h.state().dialog.is_none());
    assert!(!h.state().dir().join("build/CMakeCache.txt").exists());
    wait(&mut h, "configuration", 90, |h| h.state().configured() && !h.state().task_running());
    wait(&mut h, "clangd", 30, |h| h.state().lsp.is_some());
    h.key_press(Key::F7);
    h.run_steps(2);
    wait(&mut h, "build", 400, |h| {
        h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Build && t.term.exit_code().is_some())
    });
    assert!(h.state().dir().join("build/after.bin").is_file(), "{}", h.state().task.as_ref().unwrap().term.text());
    assert!(!t.path().join("before").exists());
}

/// Creates a project through the wizard window and waits for working code analysis.
fn create_with_wizard(h: &mut H, parent: &Path, name: &str, kind: &str) {
    create_for_target(h, parent, name, kind, "esp32");
}

fn create_for_target(h: &mut H, parent: &Path, name: &str, kind: &str, target: &str) {
    h.step();
    h.get_by_label_contains("New project").click();
    h.run_steps(3);
    h.get_by_label("ESP32").click();
    h.run_steps(3);
    h.get_by_label(kind).click();
    h.run_steps(2);
    if let Some(controller_code_studio::dialogs::Dialog::NewProject(n)) = &mut h.state_mut().dialog {
        n.name = name.into();
        n.parent = parent.display().to_string();
        n.target = target.into();
    }
    h.step();
    h.get_by_label("Create project").click();
    h.run_steps(2);
    assert!(h.state().project.is_some());
    wait(h, "configuration", 90, |h| h.state().configured() && !h.state().task_running());
    assert!(read(h.state().dir().join("sdkconfig")).contains("CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y"));
    wait(h, "clangd", 30, |h| h.state().lsp.is_some());
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_cpp_project_analysis_and_semantic_rename() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "analysis", "Empty C++ project");
    let main = h.state().docs[0].path.clone();
    assert!(main.ends_with("main/main.cpp"), "{main:?}");
    let code = "#include \"driver/gpio.h\"\n#include \"freertos/FreeRTOS.h\"\n#include \"freertos/task.h\"\n#include <string>\n\nclass Led {\npublic:\n    void set(int on) { level = on; }\n    int level = 0;\n};\n\nextern \"C\" void app_main(void)\n{\n    Led led;\n    int set = 1; // another “set”\n    led.set(set);\n    std::string s = \"a\";\n    vTaskDelay(10);\n    unknown_name();\n}\n";
    h.state_mut().docs[0].set_text(code.into());
    wait(&mut h, "diagnostics", 60, |h| !h.state().docs[0].diagnostics.is_empty());
    let d: Vec<_> = h.state().docs[0].diagnostics.clone();
    assert!(
        d.iter().filter(|d| d.severity == Severity::Error).all(|d| d.message.contains("unknown_name")),
        "false errors: {d:?}"
    );
    shot(&mut h, "editor");

    // Suggestions after a dot.
    cursor_at(&mut h, "set(set)");
    h.key_press_modifiers(Modifiers::CTRL, Key::Space);
    wait(&mut h, "suggestions", 20, |h| h.state().completion.is_some());
    assert!(h.state().completion.as_ref().unwrap().items.iter().any(|i| i.insert == "set"));
    shot(&mut h, "suggestions");
    h.key_press(Key::Escape);
    h.run_steps(2);

    // The variable name after a type comes first among the clangd suggestions too.
    let before = h.state().docs[0].text.clone();
    h.state_mut().docs[0].set_text(before.replace("Led led;", "Led l;"));
    cursor_at(&mut h, "l;\n    int set");
    let at = h.state().docs[0].cursor + 1;
    h.state_mut().docs[0].goto(at..at);
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::CTRL, Key::Space);
    wait(&mut h, "variable name", 20, |h| h.state().completion.is_some());
    let items = &h.state().completion.as_ref().unwrap().items;
    assert!(items[0].insert == "led", "{:?}", items[0]);
    h.key_press(Key::Escape);
    h.state_mut().docs[0].set_text(before);
    h.run_steps(2);

    // Renaming a method leaves a variable with the same name alone.
    cursor_at(&mut h, "set(set)");
    h.key_press(Key::F2);
    h.run_steps(2);
    assert!(h.state().rename.as_ref().unwrap().semantic);
    h.state_mut().rename.as_mut().unwrap().new = "write".into();
    h.step();
    h.get_by_label("Show changes").click();
    wait(&mut h, "preview", 30, |h| {
        let r = h.state().rename.as_ref().unwrap();
        r.preview.is_some() || r.error.is_some()
    });
    assert_eq!(h.state().rename.as_ref().unwrap().error, None);
    h.run_steps(3); // the window grows after the list of changes is shown
    shot(&mut h, "rename-clangd");
    h.get_by_label("Rename").click();
    wait(&mut h, "change", 5, |h| h.state().rename.is_none());
    let text = read(&main);
    assert!(text.contains("led.write(set);") && text.contains("int set = 1;") && text.contains("void write(int on)"),
        "{text}\n{:?}", h.state().toasts.iter().map(|t| &t.text).collect::<Vec<_>>());

    // An ESP-IDF symbol: the definition or declaration opens read-only.
    cursor_at(&mut h, "vTaskDelay(10)");
    h.key_press(Key::F12);
    let start = Instant::now();
    wait(&mut h, "definition of vTaskDelay", 60, |h| h.state().doc().unwrap().path != main);
    println!("definition after {:?}: {}", start.elapsed(), h.state().doc().unwrap().path.display());
    assert!(h.state().doc().unwrap().path.ends_with("FreeRTOS-Kernel/tasks.c"));
    assert!(h.state().lookup.as_ref().unwrap().decls.as_ref().unwrap()[0].path.ends_with("task.h"));
    assert!(h.state().doc().unwrap().readonly);
    h.run_steps(3);
    shot(&mut h, "definition");

    // Everything about a method and an ESP-IDF function, according to clangd.
    for (needle, defs, refs) in [("write(set)", 1, 1), ("vTaskDelay(10)", 1, 1)] {
        h.state_mut().active = 0;
        cursor_at(&mut h, needle);
        h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F12);
        h.step();
        wait(&mut h, needle, 60, |h| h.state().lookup.as_ref().is_some_and(|l| needle.starts_with(&l.name) && l.done));
        let l = h.state().lookup.as_ref().unwrap().lists().map(|l| l.unwrap().clone());
        println!("{needle}: {:?}", l.each_ref().map(Vec::len));
        assert_eq!(l[0].len(), defs, "{:?}", l[0]);
        assert!(l[2].len() >= refs && l[2].iter().any(|r| r.path == main), "{:?}", l[2]);
        assert!(l[2].iter().all(|r| !l[0].contains(r) && !l[1].contains(r)));
        assert_eq!(l[1].is_empty(), needle.starts_with("write"), "{:?}", l[1]);
        assert!(h.state().doc().unwrap().path == main);
    }
}

const INCLUDE_REST: &str = "\n#include <stdio.h>\n\nvoid app_main(void)\n{\n    unknown_name();\n}\n";

/// A project with ESP-IDF in which clangd has already analyzed `main.c`.
fn include_project(dir: &Path) -> H {
    let mut h = harness(&dir.join("cfg"));
    create_with_wizard(&mut h, dir, "headers", "Empty C project");
    h.state_mut().docs[0].set_text(INCLUDE_REST.into());
    wait(&mut h, "analysis", 60, |h| !h.state().docs[0].diagnostics.is_empty());
    h
}

fn has(h: &H, name: &str) -> bool {
    h.state().completion.as_ref().is_some_and(|c| c.items.iter().any(|i| i.insert.trim_end_matches(['"', '>']) == name))
}

/// Types at the beginning of the file character by character, waiting for answers as with ordinary typing.
fn write_include(h: &mut H, after: &str, text: &str) {
    h.state_mut().completion = None;
    h.state_mut().docs[0].set_text(format!("{after}{INCLUDE_REST}"));
    h.state_mut().docs[0].goto(0..0);
    h.run_steps(3);
    for c in text.chars() {
        h.event(egui::Event::Text(c.into()));
        for _ in 0..12 {
            h.step();
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

fn first_line(h: &H) -> String {
    h.state().docs[0].text.lines().next().unwrap().to_owned()
}

/// Headers in `#include`: the full list, a closed quote and suggestions also without a quote.
fn include_cases(cases: &[(&str, &str, &str)]) {
    let t = tempfile::tempdir().unwrap();
    let mut h = include_project(t.path());
    for &(after, typed, done) in cases {
        write_include(&mut h, after, typed);
        let full = done["#include ".len()..].trim_matches(['"', '<', '>']);
        let name = full.rsplit('/').next().unwrap();
        wait(&mut h, typed, 10, |h| has(h, name) || has(h, full));
        h.run_steps(3);
        shot(&mut h, &format!("header-{}", typed.len()));
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(first_line(&h), done, "{typed}");
        for _ in 0..20 {
            h.step();
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(h.state().completion.is_none(), "the list does not return after a choice: {typed}");
        assert!(h.state().docs[0].cursor == done.len());
    }
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_include_completion() {
    include_cases(&[
        ("", "#include \"esp_l", "#include \"esp_log.h\""),
        ("", "#include <esp_l", "#include <esp_log.h>"),
        ("", "#include esp_l", "#include \"esp_log.h\""),
        ("\"", "#include \"esp_l", "#include \"esp_log.h\""),
        ("", "#include stdi", "#include <stdio.h>"),
    ]);
}

/// Headers from subdirectories, also searched by the file name alone.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_include_completion_in_directories() {
    include_cases(&[
        ("", "#include stdbo", "#include <stdbool.h>"),
        ("", "#include driver/gpio.", "#include \"driver/gpio.h\""),
        ("", "#include gpio", "#include \"driver/gpio.h\""),
        ("", "#include <gpio", "#include <driver/gpio.h>"),
        ("", "#include \"FreeRT", "#include \"freertos/FreeRTOS.h\""),
        ("", "#include sys/tim", "#include <sys/time.h>"),
    ]);
}

/// The header list after a character is deleted and after a directory is chosen.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_include_list_follows_text() {
    let t = tempfile::tempdir().unwrap();
    let mut h = include_project(t.path());
    let seen = |h: &H, name: &str| {
        let d = &h.state().docs[0];
        h.state().completion.as_ref().is_some_and(|c| c.shown(&d.text, d.cursor).iter().any(|i| i.insert.trim_end_matches(['"', '>']) == name))
    };
    // Deleting a character restores the names that were not in the shorter list.
    write_include(&mut h, "", "#include \"esp_l");
    wait(&mut h, "esp_l", 10, |h| seen(h, "esp_log.h") && !seen(h, "esp_adc/"));
    h.key_press(Key::Backspace);
    wait(&mut h, "after deleting", 10, |h| seen(h, "esp_adc/"));
    // After a directory its contents are visible.
    write_include(&mut h, "", "#include driver");
    wait(&mut h, "directory", 10, |h| has(h, "driver/"));
    h.key_press(Key::Enter);
    wait(&mut h, "directory contents", 10, |h| has(h, "gpio.h"));
    assert_eq!(first_line(&h), "#include \"driver/");
    // After suggestions are interrupted Ctrl+Space shows the list again.
    write_include(&mut h, "", "#include driv");
    wait(&mut h, "driv", 10, |h| seen(h, "driver/"));
    for _ in 0..2 {
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
    assert!(h.state().completion.is_none());
    h.key_press_modifiers(Modifiers::CTRL, Key::Space);
    wait(&mut h, "Ctrl+Space", 10, |h| seen(h, "driver/"));
    // The quote inserted for the time of the query does not stay in clangd: the analysis still sees the real text.
    write_include(&mut h, "", "#include esp_log");
    wait(&mut h, "error without the quote", 20, |h| h.state().docs[0].diagnostics.iter().any(|d| d.message.contains("FILENAME")));
    // F12 opens headers of ESP-IDF, its replacement of the C library header and the header of the compiler.
    for (line, file) in [("#include \"driver/gpio.h\"", "driver/gpio.h"), ("#include <stdio.h>", "platform_include/stdio.h"), ("#include <stdarg.h>", "include/stdarg.h")] {
        h.state_mut().docs[0].set_text(format!("{line}\n"));
        cursor_at(&mut h, "include");
        h.key_press(Key::F12);
        wait(&mut h, file, 10, |h| h.state().doc().unwrap().path.ends_with(file));
        h.state_mut().go_back();
        h.run_steps(3);
        assert_eq!(h.state().active, 0);
    }
}

/// An unknown function: the button and Alt+Enter add the right header, after which the error disappears.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_missing_include_is_offered() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "none", "Empty C project");
    let code = "#include <stdio.h>\n\nvoid app_main(void)\n{\n    ESP_LOGI(\"a\", \"zażółć\");\n    vTaskDelay(10);\n    gpio_set_level(2, 1);\n    memset(0, 0, 0);\n    esp_restart();\n    ESP_LOGI(\"a\", \"c\");\n    unknown_name();\n}\n";
    h.state_mut().docs[0].set_text(code.into());
    wait(&mut h, "headers", 90, |h| h.state().docs[0].fixes.len() == 6);
    let best = |h: &H| h.state().docs[0].fixes.iter().map(|f| format!("{} {:?}", f.name, f.headers)).collect::<Vec<_>>();
    println!("{:#?}", best(&h));
    let first: Vec<_> = h.state().docs[0].fixes.iter().map(|f| f.headers[0].clone()).collect();
    assert_eq!(first, ["\"esp_log.h\"", "\"freertos/task.h\"", "\"driver/gpio.h\"", "<string.h>", "\"esp_system.h\"", "\"esp_log.h\""]);
    h.run_steps(3);
    shot(&mut h, "missing-header");
    h.get_by_label("+ #include \"esp_log.h\"").click();
    h.run_steps(3);
    assert!(h.state().docs[0].text.starts_with("#include <stdio.h>\n#include \"esp_log.h\"\n\nvoid"));
    let unknown = |h: &H, name: &str| {
        let d = &h.state().docs[0];
        // After a text change the list is empty until the next analysis, so only the error `unknown_name` is certain.
        d.synced != Some(d.rev) || !d.diagnostics.iter().any(|x| x.message.contains("unknown_name"))
            || d.diagnostics.iter().any(|x| x.message.contains(name))
    };
    wait(&mut h, "the error has disappeared", 60, |h| !unknown(h, "ESP_LOGI"));
    println!("{:#?}", best(&h));
    cursor_at(&mut h, "vTaskDelay");
    h.key_press_modifiers(Modifiers::ALT, Key::Enter);
    h.run_steps(3);
    let d = &h.state().docs[0];
    assert!(d.text.contains("#include \"freertos/FreeRTOS.h\"\n#include \"freertos/task.h\"\n"));
    assert!(d.text[d.cursor..].starts_with("vTaskDelay"), "the cursor stays at the same text");
    wait(&mut h, "the second error has disappeared", 60, |h| !unknown(h, "vTaskDelay"));
    shot(&mut h, "missing-header-after");
}

/// Building and code analysis for a chip with a RISC-V core.
/// Checks with files from a real build that the flashing window accepts them only for the chip they were built for.
fn files_suit_only(h: &mut H, files: &[PathBuf], target: &str) {
    use controller_code_studio::dialogs::Dialog;
    use egui_kittest::kittest::NodeT;
    for chip in [target, "esp32s3"] {
        h.state_mut().project.as_mut().unwrap().target = chip.into();
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Project").click();
        h.run_steps(3);
        h.get_by_label_contains("Flash output file…").click();
        h.run_steps(3);
        for file in files {
            if let Some(Dialog::FlashFile(w)) = &mut h.state_mut().dialog {
                w.path = file.display().to_string();
            }
            h.run_steps(3);
            if let Some(Dialog::FlashFile(w)) = &mut h.state_mut().dialog {
                w.address = "0x0".into();
            }
            h.run_steps(3);
            let what = format!("{} for {chip}", file.display());
            assert_eq!(h.query_by_label_contains("The file is for a different chip").is_none(), chip == target, "{what}");
            assert_eq!(h.query_by_label_contains("the same chip as in the project").is_some(), chip == target, "{what}");
            assert_eq!(h.get_by_label("Flash and monitor").accesskit_node().is_disabled(), chip != target, "{what}");
        }
        h.get_by_label("Close").click();
        h.run_steps(3);
    }
    h.state_mut().project.as_mut().unwrap().target = target.into();
}

fn riscv_builds(target: &str) {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_for_target(&mut h, t.path(), "riscv", "Empty C project", target);
    let dir = h.state().dir();
    assert!(read(dir.join("sdkconfig")).contains(&format!("CONFIG_IDF_TARGET=\"{target}\"")));
    assert!(read(dir.join("build/compile_commands.json")).contains("riscv32-esp-elf-gcc"));
    let code = "#include \"driver/gpio.h\"\n#include \"freertos/FreeRTOS.h\"\n#include \"freertos/task.h\"\n\nvoid app_main(void)\n{\n    gpio_set_level(GPIO_NUM_2, 1);\n    vTaskDelay(10);\n}\n";
    h.state_mut().docs[0].set_text(code.replace("vTask", "unknown_name();\n    vTask"));
    wait(&mut h, "diagnostics", 90, |h| !h.state().docs[0].diagnostics.is_empty());
    let d = &h.state().docs[0].diagnostics;
    assert!(d.iter().filter(|d| d.severity == Severity::Error).all(|d| d.message.contains("unknown_name")), "false errors: {d:?}");
    h.state_mut().docs[0].set_text(code.into());
    h.key_press(Key::F7);
    h.run_steps(2);
    wait(&mut h, "build", 500, |h| {
        h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Build && t.term.exit_code().is_some())
    });
    let term = &h.state().task.as_ref().unwrap().term;
    assert_eq!(term.exit_code(), Some(0), "{}", term.text());
    // The ELF file header: 243 means RISC-V.
    let elf = std::fs::read(dir.join("build/riscv.elf")).unwrap();
    assert_eq!(u16::from_le_bytes([elf[18], elf[19]]), 243);
    assert!(dir.join("build/riscv.bin").is_file());
    wait(&mut h, "program size", 20, |h| h.state().size.is_some());
    let regions = &h.state().size.as_ref().unwrap().now.regions;
    assert!(regions.len() == 2 && regions[1].name.ends_with("RAM") && regions[1].used > 0 && regions[1].used < regions[1].total, "{regions:?}");
    h.state_mut().idf(TaskKind::Other, "merge", &["merge-bin"]);
    finish_task(&mut h, "merging");
    files_suit_only(&mut h, &["riscv.bin", "bootloader/bootloader.bin", "merged-binary.bin"].map(|f| dir.join("build").join(f)), target);
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_riscv_c3_builds() {
    riscv_builds("esp32c3");
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_riscv_c6_builds() {
    riscv_builds("esp32c6");
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_riscv_p4_builds() {
    riscv_builds("esp32p4");
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_build_mode_changes_optimization() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "mode", "Empty C project");
    let dir = h.state().dir();
    for (release, option, command) in [(true, "-Os", "build"), (false, "-Og", "reconfigure")] {
        controller_code_studio::project::set_release_in_args(&mut h.state_mut().project.as_mut().unwrap().idf_args, release);
        h.state_mut().idf(TaskKind::Build, command, &[command]);
        wait(&mut h, command, 400, |h| !h.state().task_running());
        let term = &h.state().task.as_ref().unwrap().term;
        assert_eq!(term.exit_code(), Some(0), "{}", term.text());
        let db = read(dir.join("build/compile_commands.json"));
        let line = db.lines().find(|l| l.contains("\"command\"") && l.contains("main/main.c")).unwrap();
        // The last -O option decides.
        let last = line.split_whitespace().rfind(|w| w.starts_with("-O"));
        assert_eq!(last, Some(option), "{line}");
        assert_eq!(controller_code_studio::project::release_in_sdkconfig(&dir), Some(release));
    }
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_build_reports_errors_and_succeeds() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "building", "Empty C project");
    let bad = "#include <stdio.h>\n\nvoid app_main(void)\n{\n    int x = 1\n    printf(\"%d\", x);\n}\n";
    h.state_mut().docs[0].set_text(bad.into());
    h.key_press(Key::F7);
    h.run_steps(2);
    wait(&mut h, "build error", 400, |h| !h.state().task_running() && h.state().tab == Tab::Problems);
    let p = &h.state().build_problems;
    assert!(p.iter().any(|p| p.line == 6 && p.severity == Severity::Error && p.file.ends_with("main/main.c")), "{p:?}");
    shot(&mut h, "problems");
    h.state_mut().docs[0].set_text(bad.replace("= 1\n", "= 1;\n"));
    h.key_press(Key::F7);
    h.run_steps(2);
    wait(&mut h, "successful build", 400, |h| {
        h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Build && t.term.exit_code() == Some(0))
    });
    h.run_steps(2);
    shot(&mut h, "build");
    assert!(h.state().dir().join("build/building.bin").is_file());
    wait(&mut h, "program size", 20, |h| h.state().size.is_some());
    let regions = &h.state().size.as_ref().unwrap().now.regions;
    assert_eq!(regions.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Flash", "DRAM", "IRAM"]);
    assert!(regions.iter().all(|r| r.used > 0 && r.used < r.total), "{regions:?}");
    shot(&mut h, "size-real");

    // Commands from the “Project” menu that do not need a board.
    for command in ["app", "bootloader", "partition-table", "size", "size-components", "size-files", "merge-bin", "uf2", "save-defconfig", "diag"] {
        h.state_mut().idf(TaskKind::Other, command, &[command]);
        assert!(h.state().task_running(), "{command}");
        wait(&mut h, command, 200, |h| !h.state().task_running());
        let term = &h.state().task.as_ref().unwrap().term;
        assert_eq!(term.exit_code(), Some(0), "{command}: {}", term.text());
    }
    let made: Vec<_> = std::fs::read_dir(h.state().dir()).unwrap().flatten().map(|e| e.file_name()).collect();
    println!("files after the commands: {made:?}");
    assert!(h.state().dir().join("build/merged-binary.bin").is_file());
}

#[test]
#[ignore = "requires ESP-IDF and a connected ESP32; overwrites its program"]
fn hardware_flash_and_monitor() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "hello_world", "ESP-IDF example");
    h.key_press(Key::F5);
    h.run_steps(2);
    wait(&mut h, "message from the board", 500, |h| {
        h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Monitor && t.term.text().contains("Hello world!"))
    });
    shot(&mut h, "monitor");
    println!("{}", h.state().task.as_ref().unwrap().term.text().lines().rev().take(12).collect::<Vec<_>>().join("\n"));
    // Building while the monitor is running: the monitor releases the port and the next task starts.
    h.state_mut().build();
    wait(&mut h, "build after the monitor", 120, |h| {
        h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Build && t.term.exit_code() == Some(0))
    });
}

/// The place of a line number (counted from zero) in the active file.
fn line_number(h: &H, line: usize) -> egui::Pos2 {
    let r = h.get_by_label("Breakpoints").rect();
    // The row height and the margin above the first one, the same as in the editor.
    let font = egui::FontId::monospace(h.state().settings.font_size);
    let height = (h.ctx.fonts_mut(|f| f.row_height(&font)) * 1.15).round();
    egui::pos2(r.center().x, r.top() + 4.0 + height * (line as f32 + 0.5))
}

fn click_line(h: &mut H, line: usize) {
    let pos = line_number(h, line);
    h.hover_at(pos);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

fn break_lines(h: &H) -> Vec<usize> {
    h.state().breaks.iter().map(|b| b.line + 1).collect()
}

#[test]
fn breakpoints_in_the_editor() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.step();
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    click_line(&mut h, 6);
    click_line(&mut h, 7);
    assert_eq!(break_lines(&h), [7, 8]);
    click_line(&mut h, 7);
    assert_eq!(break_lines(&h), [7]);
    shot(&mut h, "breakpoints");
    // The dot stands to the left of the line number and does not replace it.
    let shapes: Vec<_> = h.output().shapes.iter().map(|s| &s.shape).collect();
    let dot = shapes.iter().find_map(|s| match s {
        egui::Shape::Circle(c) if c.radius > 5.0 => Some(c.visual_bounding_rect()),
        _ => None,
    });
    let dot = dot.expect("no breakpoint dot");
    let number = shapes.iter().find_map(|s| match s {
        egui::Shape::Text(t) if t.galley.text() == "7" => Some(t.visual_bounding_rect()),
        _ => None,
    });
    let number = number.expect("no line number");
    assert!(dot.right() < number.left() && number.y_range().contains(dot.center().y), "{dot:?} {number:?}");
    // A breakpoint sticks to its line also after the text is changed by another command and by the user.
    let i = h.state().active;
    let text = h.state().docs[i].text.replace("static int", "// a\n// b\nstatic int");
    h.state_mut().docs[i].set_text(text);
    h.run_steps(3);
    assert_eq!(break_lines(&h), [9]);
    cursor_at(&mut h, "counter = counter");
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::CTRL, Key::F8);
    h.run_steps(2);
    assert_eq!(break_lines(&h), [9, 10]);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(break_lines(&h), [9, 11]);
    h.state_mut().save_all();
    // The project file remembers the breakpoints; the panel shows their list and leads to the code.
    h.state_mut().close_project();
    let saved: serde_json::Value = serde_json::from_str(&read(p.join("sample.ccsproj"))).unwrap();
    assert_eq!(saved["breakpoints"], serde_json::json!({"main/main.c": [9, 11]}));
    assert!(h.state_mut().open_project(&p));
    assert_eq!(break_lines(&h), [9, 11]);
    h.state_mut().open_tab(Tab::Debug);
    h.state_mut().show_bottom = true;
    h.run_steps(3);
    h.get_by_value("Automatic");
    shot(&mut h, "debug-no-session");
    h.get_by_label("main/main.c:9").click();
    h.run_steps(3);
    let d = h.state().doc().unwrap();
    assert_eq!(d.text[..d.cursor].matches('\n').count(), 8);
    // Without a session there is nothing to pause or step through.
    h.key_press(Key::F10);
    h.run_steps(2);
    assert!(h.state().debug.is_none());
    h.state_mut().clear_breaks();
    h.state_mut().store_project();
    assert!(!read(p.join("sample.ccsproj")).contains("breakpoints"));
    // In a file that is not code the line numbers do not accept clicks.
    h.state_mut().open_file(&p.join("CMakeLists.txt"));
    h.run_steps(3);
    assert!(h.query_by_label("Breakpoints").is_none());
}

const DEBUGGED: &str = r#"#include <stdio.h>
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

typedef struct { int x; int y; const char *name; } point_t;

static int counter = 0;

static int add(point_t *p, int step)
{
    int sum = p->x + p->y;
    p->x += step;
    return sum;
}

void app_main(void)
{
    point_t p = { .x = 1, .y = 2, .name = "test" };
    int tab[3] = { 1, 2, 3 };
    while (1) {
        int r = add(&p, tab[1]);
        counter++;
        printf("Hello $%d %d\n", counter, r);
        vTaskDelay(pdMS_TO_TICKS(500));
    }
}
"#;

/// A board without JTAG, i.e. over GDB Stub.
#[test]
#[ignore = "requires a connected ESP32 board"]
fn hardware_debug() {
    use controller_code_studio::{debug::{DebugView, State, Step}, registers::Lookup};
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "debug", "Empty C project");
    let dir = h.state().dir();
    // A small program builds faster, and the stub must be listed in it explicitly.
    let cmake = read(dir.join("CMakeLists.txt"));
    std::fs::write(dir.join("CMakeLists.txt"), cmake.replace("project(", "idf_build_set_property(MINIMAL_BUILD ON)\nproject(")).unwrap();
    std::fs::write(dir.join("main/CMakeLists.txt"), "idf_component_register(SRCS \"main.c\" INCLUDE_DIRS \".\" REQUIRES esp_gdbstub)\n").unwrap();
    std::fs::write(dir.join("main/main.c"), DEBUGGED).unwrap();
    let main = std::fs::canonicalize(dir.join("main/main.c")).unwrap();
    wait(&mut h, "end of the task", 200, |h| !h.state().task_running());
    h.state_mut().open_file(&main);
    h.state_mut().docs.iter_mut().for_each(|d| d.reload().unwrap());
    // The breakpoints move together with the text, so the editor must show the new one first.
    h.run_steps(2);
    h.state_mut().toggle_break(&main, 10);
    h.state_mut().add_watch("counter");
    h.key_press(Key::F6);
    h.run_steps(4);
    shot(&mut h, "debug-stub");
    h.get_by_label("Enable and debug").click();
    let stopped = |h: &H| h.state().debug.as_ref().is_some_and(|s| s.is_ready());
    let place = |h: &H| h.state().debug.as_ref().unwrap().place().map(|(p, l)| (p.to_owned(), l + 1));
    let output = |h: &H| h.state().debug.as_ref().unwrap().lines.iter().cloned().collect::<Vec<_>>().join("\n");
    wait(&mut h, "building and flashing", 240, |h| h.state().debug.is_some() || h.state().task.as_ref().is_some_and(|t| t.term.exit_code().is_some_and(|c| c != 0)));
    wait(&mut h, "breakpoint", 20, stopped);
    assert_eq!(place(&h), Some((main.clone(), 11)));
    let s = h.state().debug.as_ref().unwrap();
    let names: Vec<_> = s.frames.iter().map(|f| f.function.as_str()).collect();
    assert!(names.starts_with(&["add", "app_main"]), "{names:?}");
    println!("{:?}", s.vars.iter().map(|v| (&v.name, &v.value)).collect::<Vec<_>>());
    // Fields of a structure and a global variable.
    h.state_mut().debug.as_mut().unwrap().toggle_var("l:p");
    let field = |h: &H, name: &str| {
        let s = h.state().debug.as_ref().unwrap();
        let p = s.vars.iter().find(|v| v.name == "p")?.children.as_ref()?;
        p.iter().find(|c| c.name == name)?.value.clone()
    };
    wait(&mut h, "structure fields", 10, |h| field(h, "x").is_some());
    let x: i32 = field(&h, "x").unwrap().parse().unwrap();
    assert!(field(&h, "name").unwrap().contains("test"));
    h.run_steps(3);
    shot(&mut h, "debug-stop");
    let next = |h: &mut H, what: &str| {
        h.step();
        wait(h, what, 10, stopped);
    };
    // Memory of a structure: the first field is visible in the variables too, and after a step that changes it, it is marked.
    h.state_mut().debug.as_mut().unwrap().show_variable("l:p");
    let memory = |h: &H| {
        let m = &h.state().debug.as_ref().unwrap().memory;
        let bytes: Option<Vec<u8>> = m.bytes.get(..4).and_then(|b| b.iter().copied().collect());
        bytes.filter(|_| m.pending.is_none() && !m.stale).map(|b| i32::from_le_bytes(b.try_into().unwrap()))
    };
    wait(&mut h, "structure memory", 10, |h| memory(h) == Some(x));
    assert!(h.state().debug.as_ref().unwrap().memory.bytes.iter().all(Option::is_some));
    shot(&mut h, "debug-memory");
    // A step, leaving a function and a function lower on the stack.
    h.key_press(Key::F10);
    next(&mut h, "step");
    assert_eq!(place(&h).unwrap().1, 12);
    h.key_press(Key::F10);
    next(&mut h, "step");
    wait(&mut h, "changed value", 10, |h| field(h, "x") == Some((x + 2).to_string()));
    wait(&mut h, "changed memory", 10, |h| memory(h) == Some(x + 2));
    assert!(h.state().debug.as_ref().unwrap().memory.changed[0]);
    // A constant from flash and an address without memory, reading which would hang the chip.
    for (expression, ok) in [("p->name", true), ("0x60000000", false), ("no_such", false)] {
        let s = h.state_mut().debug.as_mut().unwrap();
        s.show_memory(expression);
        wait(&mut h, expression, 10, |h| {
            let m = &h.state().debug.as_ref().unwrap().memory;
            if ok { m.ascii(0, 4) == "test" } else { m.error.is_some() }
        });
    }
    // Every peripheral must be readable without hanging the board; the stub keeps UART0 for itself.
    h.state_mut().debug_view = DebugView::Registers;
    wait(&mut h, "looking for the description", 10, |h| h.state().registers.lookup == Lookup::Missing);
    h.run_steps(2);
    h.get_by_label("Download register descriptions").click();
    wait(&mut h, "register description", 60, |h| h.state().registers.chip.is_some());
    let names: Vec<_> = h.state().registers.chip.as_ref().unwrap().peripherals.iter().map(|p| (p.name.clone(), p.base)).collect();
    for (name, base) in names {
        h.state_mut().registers.peripheral = name.clone();
        wait(&mut h, &name, 15, |h| {
            let r = &h.state().debug.as_ref().unwrap().registers;
            r.base == Some(base) && !r.stale && r.waiting == 0
        });
        let r = &h.state().debug.as_ref().unwrap().registers;
        println!("{name}: {} registers, {:?}", r.words.len(), r.error);
        assert_eq!(r.error.is_some(), name == "UART0", "{name}");
    }
    h.state_mut().registers.peripheral = "GPIO".into();
    wait(&mut h, "GPIO", 10, |h| h.state().debug.as_ref().unwrap().registers.words.contains_key(&0x3ff4_4004));
    h.run_steps(2);
    shot(&mut h, "debug-registers");
    h.state_mut().select_frame(1);
    wait(&mut h, "variables of app_main", 10, |h| h.state().debug.as_ref().unwrap().vars.iter().any(|v| v.name == "tab"));
    h.run_steps(2);
    shot(&mut h, "debug-frame");
    h.key_press_modifiers(Modifiers::SHIFT, Key::F11);
    h.step();
    wait(&mut h, "leaving the function", 10, |h| stopped(h) && h.state().debug.as_ref().unwrap().frames[0].function == "app_main");
    // The second breakpoint in a running program, and the third one no longer fits.
    h.state_mut().toggle_break(&main, 10);
    h.key_press(Key::F6);
    h.step();
    wait(&mut h, "the program running", 10, |h| h.state().debug.as_ref().unwrap().state == State::Running && output(h).contains("Hello $3 "));
    h.state_mut().toggle_break(&main, 23);
    wait(&mut h, "breakpoint added while running", 10, |h| stopped(h) && place(h).is_some_and(|p| p.1 == 24));
    h.state_mut().toggle_break(&main, 11);
    h.state_mut().toggle_break(&main, 22);
    h.run_steps(2);
    assert!(h.state().toasts.iter().any(|t| t.text.contains("that fit in the chip: 2")));
    shot(&mut h, "debug-limit");
    // Both breakpoints are in use: a step borrows a place and ends where it should, and the breakpoint returns.
    h.key_press(Key::F6);
    h.step();
    wait(&mut h, "second breakpoint", 10, |h| stopped(h) && place(h).is_some_and(|p| p.1 == 12));
    h.state_mut().debug.as_mut().unwrap().step(Step::Out);
    next(&mut h, "leaving with all breakpoints in use");
    assert_eq!(place(&h).unwrap().1, 22);
    for line in [24, 12] {
        h.key_press(Key::F6);
        h.step();
        wait(&mut h, "breakpoints after the step", 10, |h| stopped(h) && place(h).is_some_and(|p| p.1 == line));
    }
    h.state_mut().run_to_cursor();
    h.run_steps(2);
    assert!(h.state().toasts.iter().any(|t| t.text.contains("no free breakpoint")));
    h.state_mut().clear_breaks();
    h.state_mut().debug.as_mut().unwrap().resume();
    let lines = h.state().debug.as_ref().unwrap().lines.len();
    wait(&mut h, "the program after removing the breakpoints", 10, |h| h.state().debug.as_ref().unwrap().lines.len() > lines + 2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F6);
    h.step();
    wait(&mut h, "pausing", 10, |h| h.state().debug.as_ref().unwrap().state == State::Stopped);
    assert!(h.state().debug.as_ref().unwrap().reason.is_none());
    println!("{}", output(&h));
    // Between the program's lines there are no remains of the conversation with the stub.
    let text = output(&h);
    let printed = text.split_once("Calling app_main()\n").unwrap().1;
    assert!(printed.lines().all(|l| l.starts_with("Hello $")), "{printed}");
    // After the end the port is free and the program runs from the beginning; attaching works without flashing.
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::CTRL, Key::F6);
    h.step();
    wait(&mut h, "end of the session", 10, |h| h.state().debug.is_none());
    h.state_mut().debug_attach();
    wait(&mut h, "attaching", 15, |h| h.state().debug.as_ref().is_some_and(|s| s.state == State::Running) && output(h).contains("Hello $"));
    h.state_mut().stop_debug();
    wait(&mut h, "end of the session", 10, |h| h.state().debug.is_none());
}

/// JTAG without a connected probe: the real OpenOCD reports an error, and the session ends by itself.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_debug_without_a_probe() {
    use controller_code_studio::{debug::{Config, Effect, Session}, idf, probe::{self, Link}};
    let inst = idf::discover(&[]).into_iter().next().unwrap();
    let env = idf::load_env(&inst).unwrap();
    assert_eq!(probe::boards(&env, "esp32c3")[0], "board/esp32c3-builtin.cfg");
    let boards = probe::boards(&env, "esp32");
    assert!(boards.contains(&"board/esp-wroom-32.cfg".into()) && !boards.iter().any(|b| b.contains("esp32c") || b.contains("esp32s")), "{boards:?}");
    let config = Config { gdb: "gdb".into(), elf: "x".into(), dir: "/".into(), link: Link::Jtag("board/esp32-ethernet-kit-3.3v.cfg".into()), reset: true, limit: None, regions: vec![] };
    let mut s = Session::start(config, env, &[], &[], || {});
    let (start, mut effects) = (Instant::now(), vec![]);
    while !effects.contains(&Effect::Ended) && start.elapsed() < Duration::from_secs(30) {
        effects.extend(s.poll());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(matches!(&effects[..], [Effect::Error(e), Effect::Ended] if e.contains("JTAG")), "{effects:?}");
}

#[test]
#[ignore = "requires the internet"]
fn online_register_descriptions() {
    use controller_code_studio::registers::{self, Access};
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    std::thread::scope(|s| {
        for target in ["esp32", "esp32s2", "esp32s3", "esp32c2", "esp32c3", "esp32c6", "esp32h2", "esp32p4"] {
            s.spawn(move || {
                let chip = registers::download(dir, target).unwrap();
                assert_eq!(registers::load(dir, target).unwrap().peripherals.len(), chip.peripherals.len());
                for name in ["GPIO", "UART0", "UART1", "TIMG0", "I2C0"] {
                    let p = chip.peripherals.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{target} {name}"));
                    assert!(p.registers.iter().any(|r| !r.fields.is_empty()) && !p.ranges().is_empty());
                }
                for p in &chip.peripherals {
                    let ranges = p.ranges();
                    assert!(ranges.is_sorted() && ranges.iter().all(|r| r.0 < r.1 && r.1 <= 1 << 32), "{target} {}", p.name);
                    assert!(p.registers.iter().all(|r| !r.name.contains('%') && r.fields.iter().all(|f| !f.name.contains('%'))), "{target} {}", p.name);
                    let unsafe_read = |r: &registers::Register| r.access == Access::Destructive && ranges.iter().any(|(a, b)| (*a..*b).contains(&(p.base + r.offset)));
                    assert!(!p.registers.iter().any(unsafe_read), "{target} {}", p.name);
                }
                let uart = chip.peripherals.iter().find(|p| p.name == "UART1").unwrap();
                assert!(uart.registers.iter().any(|r| r.name == "FIFO" && r.access == Access::Destructive), "{target}");
            });
        }
    });
    // A chip without a description.
    assert!(registers::download(dir, "esp32x0").err().unwrap().contains("esp32x0"));
}

#[test]
#[ignore = "requires the internet"]
fn online_release_list_and_eim_download() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.step();
    h.state_mut().idf_dialog();
    wait(&mut h, "version list", 60, |h| h.state().releases.is_some());
    let list = h.state().releases.clone().unwrap().unwrap();
    assert!(list.iter().any(|r| !r.old && !r.pre_release && r.supported_targets.iter().any(|t| t == "esp32s3")));
    h.run_steps(3);
    shot(&mut h, "versions");
    let eim = controller_code_studio::idf::download_eim(t.path()).unwrap();
    let out = std::process::Command::new(&eim).arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("eim"), "{out:?}");
    assert_eq!(controller_code_studio::idf::find_eim(t.path(), t.path()), Some(eim));
}

/// Without EIM “Install” waits for its download, and then the installation starts by itself.
#[cfg(unix)]
#[test]
fn installation_waits_for_eim() {
    use controller_code_studio::{app::EimJob, dialogs::Dialog, idf};
    use egui_kittest::kittest::NodeT;
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.step();
    h.state_mut().eim = None;
    h.state_mut().installs.clear();
    h.state_mut().releases = Some(Ok(vec![idf::Release { name: "v6.0.2".into(), pre_release: false, old: false, supported_targets: vec!["esp32".into()] }]));
    h.state_mut().dialog = Some(Dialog::Idf(Default::default()));
    h.run_steps(3);
    assert!(h.query_by_label("Install").is_some() && h.query_by_label_contains(".eim").is_some());
    shot(&mut h, "versions-without-eim");

    let job = EimJob::Install { version: "v6.0.2".into(), targets: vec![], root: t.path().join("esp") };
    h.state_mut().eim_next = Some(job.clone());
    h.run_steps(3);
    assert!(h.query_by_label("Downloading EIM…").is_some() && h.get_by_label("Install").accesskit_node().is_disabled());
    shot(&mut h, "versions-downloading-eim");
    // After an error the window stays, so the user can try again.
    h.state_mut().eim_downloaded(Err("offline".into()));
    h.run_steps(3);
    assert!(h.state().dialog.is_some() && !h.state().task_running() && !h.get_by_label("Install").accesskit_node().is_disabled());

    let eim = t.path().join("eim");
    std::fs::write(&eim, "#!/bin/sh\necho \"$@\" > \"$0.args\"\nsleep 30\n").unwrap();
    std::fs::set_permissions(&eim, std::fs::Permissions::from_mode(0o755)).unwrap();
    h.state_mut().eim_next = Some(job);
    h.state_mut().eim_downloaded(Ok(eim));
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && h.state().task_running() && h.state().eim_next.is_none());
    let args = t.path().join("eim.args");
    wait(&mut h, "EIM", 10, |_| std::fs::read_to_string(&args).is_ok_and(|a| a.contains("install") && a.contains("v6.0.2")));
    h.state_mut().stop_task();
}

/// A full ESP-IDF installation from the “ESP-IDF versions” window: downloading EIM, interrupting, retrying and building a project.
#[cfg(unix)]
#[test]
#[ignore = "requires the internet, downloads several GB"]
fn eim_full_install() {
    use controller_code_studio::{dialogs::Dialog, idf};
    const INSIDE: &str = "CCS_EIM_INSIDE";
    // The EIM registry is in the home directory, so the test runs in a separate process with its own directory.
    let Some(root) = std::env::var_os(INSIDE).map(PathBuf::from) else {
        // Not in `/tmp`, because that is often just RAM.
        let t = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let home = t.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["eim_full_install", "--exact", "--ignored", "--nocapture"]).env(INSIDE, t.path()).env("HOME", &home);
        for k in ["IDF_PATH", "IDF_TOOLS_PATH", "IDF_PYTHON_ENV_PATH", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
            cmd.env_remove(k);
        }
        assert!(cmd.status().unwrap().success());
        return;
    };
    assert!(idf::default_root().starts_with(&root));
    let mut h = harness(&root.join("cfg"));
    h.step();
    // Without EIM in the system the installation downloads it first.
    h.state_mut().eim = None;
    h.state_mut().idf_dialog();
    wait(&mut h, "version list", 60, |h| h.state().releases.is_some());
    h.run_steps(3);

    // The proposed directory of a computer without ESP-IDF.
    let target = idf::install_root();
    assert!(target.ends_with(".espressif/esp32"));
    let install = |h: &mut H| {
        if h.state().dialog.is_none() {
            h.state_mut().idf_dialog();
        }
        h.run_steps(3);
        if let Some(Dialog::Idf(m)) = &mut h.state_mut().dialog {
            assert_eq!(m.root, target.display().to_string());
            m.targets = vec!["esp32".into()];
        }
        h.run_steps(3);
        h.get_by_label("Install").click();
        h.run_steps(3);
        wait(h, "downloading EIM", 120, |h| h.state().eim_next.is_none());
        assert!(h.state().dialog.is_none() && h.state().task_running());
    };
    install(&mut h);
    assert_eq!(h.state().eim, Some(root.join("home/.eim/eim")));
    wait(&mut h, "downloading the tools", 900, |h| h.state().task.as_ref().unwrap().term.eim_progress().fraction > 0.35);
    shot(&mut h, "eim-installation");
    h.state_mut().stop_task();
    wait(&mut h, "interruption", 20, |h| !h.state().task_running() && !h.state().installs.is_empty());
    h.state_mut().idf_dialog();
    h.run_steps(3);
    assert!(!h.state().installs[0].is_finished(), "{:?}", h.state().installs);
    assert!(h.query_by_label("incomplete installation").is_some());
    shot(&mut h, "eim-interrupted");

    install(&mut h);
    let mut last = 0.0;
    wait(&mut h, "installation", 1800, |h| {
        let t = &h.state().task.as_ref().unwrap().term;
        let p = t.eim_progress();
        if p.fraction >= last + 0.05 {
            println!("{:>5.0} s {:>3.0}% {}", t.started.elapsed().as_secs_f32(), p.fraction * 100.0, p.stage());
            last = p.fraction;
        }
        !t.running()
    });
    let term = &h.state().task.as_ref().unwrap().term;
    assert_eq!(term.exit_code(), Some(0), "{}", term.text());
    assert!(term.eim_progress().fraction >= 0.95, "{:?}", term.eim_progress());
    wait(&mut h, "finished version", 20, |h| h.state().installs.iter().any(|i| i.is_finished()));
    let installs = h.state().installs.clone();
    assert_eq!(installs.len(), 1, "{installs:?}");
    assert!(installs[0].is_managed() && installs[0].path.starts_with(&target));
    h.state_mut().idf_dialog();
    h.run_steps(3);
    assert!(h.query_by_label("Install").is_none());
    shot(&mut h, "eim-finished");
    h.state_mut().dialog = None;

    create_for_target(&mut h, &root, "fresh", "Empty C project", "esp32");
    h.key_press(Key::F7);
    h.run_steps(2);
    wait(&mut h, "build", 500, |h| {
        h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Build && t.term.exit_code().is_some())
    });
    let term = &h.state().task.as_ref().unwrap().term;
    assert_eq!(term.exit_code(), Some(0), "{}", term.text());
    assert!(h.state().dir().join("build/fresh.bin").is_file());
}

#[test]
#[ignore = "requires ESP-IDF"]
fn idf_menuconfig_and_shell() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "config", "Empty C project");
    h.state_mut().idf(TaskKind::Menuconfig, "menuconfig", &["menuconfig"]);
    wait(&mut h, "menuconfig", 60, |h| h.state().task.as_ref().unwrap().term.text().contains("Component config"));
    h.run_steps(5);
    shot(&mut h, "menuconfig");
    // Without changes ✖ ends menuconfig right away, also from a submenu.
    h.key_press(Key::Enter);
    h.run_steps(20);
    h.get_by_label("✖").click();
    wait(&mut h, "leaving menuconfig", 20, |h| !h.state().task_running());
    h.run_steps(3);
    assert!(!h.state().menuconfig_open);
    // After a change there is a question about saving first.
    let before = read(h.state().dir().join("sdkconfig"));
    h.state_mut().idf(TaskKind::Menuconfig, "menuconfig", &["menuconfig"]);
    let text = |h: &H| h.state().task.as_ref().unwrap().term.text();
    wait(&mut h, "menuconfig", 60, |h| text(h).contains("Component config"));
    h.event(egui::Event::Text("/".into()));
    wait(&mut h, "search", 10, |h| text(h).contains("Go to selected") || text(h).contains("Jump to"));
    h.event(egui::Event::Text("BOOTLOADER_LOG_COLORS".into()));
    wait(&mut h, "result", 10, |h| text(h).matches("BOOTLOADER_LOG_COLORS").count() > 1);
    h.key_press(Key::Enter);
    wait(&mut h, "symbol", 10, |h| !text(h).contains("BOOTLOADER_LOG_COLORS("));
    h.event(egui::Event::Text(" ".into()));
    h.run_steps(20);
    shot(&mut h, "menuconfig-change");
    h.get_by_label("✖").click();
    wait(&mut h, "question about saving", 10, |h| text(h).contains("Save configuration?"));
    assert!(h.state().menuconfig_open);
    shot(&mut h, "menuconfig-save");
    h.event(egui::Event::Text("y".into()));
    wait(&mut h, "saved", 20, |h| !h.state().task_running());
    h.run_steps(3);
    assert!(!h.state().menuconfig_open);
    assert_ne!(read(h.state().dir().join("sdkconfig")), before);
    h.get_by_label("Terminal").click();
    wait(&mut h, "shell", 20, |h| h.state().shell.is_some());
    h.run_steps(5);
    h.event(egui::Event::Text("echo \"IDF=$ESP_IDF_VERSION\"; idf.py --version".into()));
    h.key_press(Key::Enter);
    wait(&mut h, "idf.py in the terminal", 30, |h| {
        let x = h.state().shell.as_ref().unwrap().text();
        x.contains("IDF=6") && x.contains("ESP-IDF v")
    });
    shot(&mut h, "terminal");
}

/// MenuConfig has its own window, and ✖ ends it with keys, so that it can ask about saving the changes.
#[test]
#[cfg(unix)]
fn menuconfig_has_own_window() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    let start = |h: &mut H, code: &str| {
        // Notifications have ✖ too.
        h.state_mut().toasts.clear();
        h.state_mut().start_task(TaskKind::Menuconfig, "MenuConfig", ["sh", "-c", code].map(str::to_owned).into(), p.clone());
        h.run_steps(3);
    };
    let keys = t.path().join("keys");
    // Pretends to be menuconfig: the alternate screen and three keys.
    let code = format!(
        "stty raw -echo; printf '\\033[?1049hReady'; for i in 1 2 3; do dd bs=1 count=1 2>/dev/null >> '{0}'; done; printf '\\033[?1049l'",
        keys.display()
    );
    start(&mut h, &code);
    wait(&mut h, "menu", 10, |h| h.state().task.as_ref().unwrap().term.text().contains("Ready"));
    h.run_steps(3);
    // In a large program window it takes about half of it, and in the smallest one it fits.
    for (window, width, height) in [
        ([1920.0, 1080.0], 850.0..960.0, 420.0..540.0),
        (controller_code_studio::ui::MIN_WINDOW_SIZE, 740.0..780.0, 350.0..440.0),
    ] {
        h.set_size(window.into());
        h.run_steps(5);
        let term = h.get_by_label("Console MenuConfig").rect();
        assert!(width.contains(&term.width()) && height.contains(&term.height()), "{term:?}");
        assert!(term.top() > 0.0 && term.bottom() < window[1] && term.right() < window[0], "{term:?}");
        shot(&mut h, &format!("menuconfig-window-{}", window[0]));
    }
    // The window is moved by its title but does not leave the program window.
    h.set_size([1920.0, 1080.0].into());
    h.run_steps(5);
    let term = |h: &H| h.get_by_label("Console MenuConfig").rect();
    let (before, title) = (term(&h), h.get_by_label("✖").rect().center() - egui::vec2(400.0, 0.0));
    drag(&mut h, title, title + egui::vec2(-200.0, 100.0));
    let by = term(&h).min - before.min;
    assert!((by - egui::vec2(-200.0, 100.0)).length() < 2.0, "{by:?}");
    assert_eq!(term(&h).size(), before.size());
    shot(&mut h, "menuconfig-moved");
    let title = title + by;
    drag(&mut h, title, egui::pos2(5.0, 1075.0));
    let edge = term(&h);
    assert!(edge.left() > 0.0 && edge.left() < 20.0 && edge.bottom() < 1080.0 && edge.bottom() > 1060.0, "{edge:?}");
    // Dragging the content does not move the window.
    drag(&mut h, edge.center(), edge.center() + egui::vec2(100.0, -100.0));
    assert_eq!(term(&h), edge);
    // Esc goes to the program and does not close the window.
    h.key_press(Key::Escape);
    wait(&mut h, "Esc", 10, |_| std::fs::read(&keys).is_ok_and(|k| k == b"\x1b"));
    assert!(h.state().menuconfig_open);
    h.get_by_label("✖").click();
    wait(&mut h, "closing", 10, |h| !h.state().menuconfig_open);
    assert!(!h.state().task_running());
    assert_eq!(std::fs::read(&keys).unwrap(), b"\x1b\x1bq");
    // Nothing of it stays in the console.
    let empty = |h: &mut H| {
        h.run_steps(3);
        assert!(h.state().task.is_none() && h.query_by_label("Console MenuConfig").is_none());
        assert!(h.query_by_label_contains("The output of the build").is_some());
    };
    empty(&mut h);

    // Before the menu appears, ✖ simply interrupts the task.
    start(&mut h, "exec sleep 60");
    h.get_by_label("✖").click();
    h.run_steps(3);
    assert!(!h.state().menuconfig_open);
    assert!(h.query_by_label("Console MenuConfig").is_none());
    wait(&mut h, "interruption", 10, |h| !h.state().task_running());
    empty(&mut h);

    // After an error the window stays with its description.
    start(&mut h, "echo oops; exit 2");
    wait(&mut h, "error", 10, |h| !h.state().task_running());
    h.step();
    h.state_mut().toasts.clear();
    h.run_steps(3);
    assert!(h.state().menuconfig_open && h.query_by_label("Abort").is_none());
    h.get_by_label("✖").click();
    h.run_steps(3);
    assert!(!h.state().menuconfig_open);
    empty(&mut h);
}

/// “Clear” empties the lists of problems and symbols, and is inactive when the list is empty.
#[test]
fn problems_and_symbols_clear() {
    use controller_code_studio::editor::Action;
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().open_tab(Tab::Problems);
    h.run_steps(3);
    let off = |h: &H| h.get_by_label("Clear").accesskit_node().is_disabled();
    assert!(off(&h));
    let argv = ["sh", "-c", "echo 'main/main.c:3:5: error: oops'; exit 1"].map(str::to_owned).into();
    h.state_mut().start_task(TaskKind::Build, "trial", argv, p.clone());
    wait(&mut h, "error", 10, |h| h.state().build_problems.len() == 1);
    // A task with an error switches to “Problems” by itself.
    h.run_steps(3);
    assert!(h.state().tab == Tab::Problems && h.query_by_label_contains("oops").is_some() && !off(&h));
    // Just the file name in the row, and the full path in the tooltip.
    let full = p.join("main/main.c").display().to_string();
    assert!(h.query_by_label_contains("oops   main.c:3").is_some());
    // The row also has this path as its name for screen readers.
    assert_eq!(h.query_all_by_label(&full).count(), 1);
    h.get_by_label_contains("oops").hover();
    h.run_steps(40);
    assert_eq!(h.query_all_by_label(&full).count(), 2);
    shot(&mut h, "problems-row");
    shot(&mut h, "problems");
    // The whole list goes to a file, also further lines of a message, and the replaced file to the local history.
    h.state_mut().build_problems.push(controller_code_studio::terminal::Problem {
        file: p.join("main/led.c"), line: 2, col: 1, severity: Severity::Warning, message: "first\nsecond".into(),
    });
    let file = p.join("problems.log");
    std::fs::write(&file, "previous list\n").unwrap();
    h.state_mut().save_problems(file.clone());
    wait(&mut h, "saving", 10, |h| h.state().toasts.iter().any(|t| !t.error && t.text.contains("problems.log")));
    let led = p.join("main/led.c").display().to_string();
    assert_eq!(read(&file), format!("{full}:3:5: error: oops (compiler)\n{led}:2:1: warning: first (compiler)\n    second\n"));
    assert!(h.state().local_history().versions(&file).iter().any(|v| v.text().as_deref() == Some("previous list\n")));
    h.state_mut().save_problems(t.path().join("missing/problems.log"));
    wait(&mut h, "write error", 10, |h| h.state().toasts.iter().any(|t| t.error && t.text.contains("problems.log")));
    h.state_mut().toasts.clear();
    h.run_steps(3);
    h.get_by_label("Clear").click();
    h.run_steps(3);
    assert!(h.state().build_problems.is_empty() && h.state().diagnostics.is_empty() && off(&h));
    assert!(h.get_by_label("Save log").accesskit_node().is_disabled());
    assert!(h.query_by_label("Problems").is_some() && h.query_by_label("No problems.").is_some());

    cursor_at(&mut h, "led_set(1)");
    let at = h.state().docs[0].cursor;
    h.state_mut().action(Action::Definition(at));
    wait(&mut h, "symbol", 10, |h| h.state().lookup.as_ref().is_some_and(|l| l.defs.is_some()));
    h.state_mut().open_tab(Tab::Symbols);
    h.run_steps(3);
    assert!(!off(&h) && h.query_by_label_contains("Definitions (").is_some());
    shot(&mut h, "symbols");
    h.get_by_label("Clear").click();
    h.run_steps(3);
    assert!(h.state().lookup.is_none() && off(&h));
    assert!(h.query_by_label_contains("Definitions (").is_none());
}

/// Definitions and declarations in the “Symbols” tab collapse separately.
#[test]
fn symbol_lists_collapse() {
    use controller_code_studio::editor::Action;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let find = |h: &mut H| {
        let at = h.state().docs[0].text.find("led_set(1)").unwrap();
        h.state_mut().active = 0;
        h.state_mut().action(Action::FindAll(at));
        wait(h, "symbol", 10, |h| h.state().lookup.as_ref().is_some_and(|l| l.done));
        h.run_steps(3);
    };
    // Clicks the arrow on the left side of the list header.
    let click = |h: &mut H, title: &str, arrow: &str| {
        let r = h.get_by_label_contains(title).rect();
        let b = h.get_all_by_label(arrow).find(|n| n.rect().y_range().contains(r.center().y) && n.rect().right() <= r.left());
        b.unwrap_or_else(|| panic!("no arrow {arrow} at {title}")).click();
        h.run_steps(3);
    };
    let rows = |h: &H| (h.query_by_label("led.c:2").is_some(), h.query_by_label("led.h:1").is_some());
    find(&mut h);
    assert_eq!(rows(&h), (true, true));
    // The code is in an even column also with names of different lengths, and the full path is in the tooltip.
    h.state_mut().lookup.as_mut().unwrap().decls.as_mut().unwrap()[0].line = 1233;
    h.run_steps(3);
    let panel = h.get_by_label_contains("Definitions (1)").rect().bottom();
    let left = |h: &H, code: &str| h.get_all_by_label(code).map(|n| n.rect()).find(|r| r.top() > panel).unwrap().left();
    assert_eq!(left(&h, "void led_set(int on)"), left(&h, "void led_set(int on);"));
    let edge = h.get_by_label("Console").rect().left();
    assert!((left(&h, "void led_set(int on);") - edge - 330.0).abs() < 20.0);
    let full = p.join("main/led.h").display().to_string();
    assert_eq!(h.query_all_by_label(&full).count(), 1);
    h.get_by_label("led.h:1234").hover();
    h.run_steps(40);
    assert_eq!(h.query_all_by_label(&full).count(), 2);
    shot(&mut h, "symbols-columns");
    h.state_mut().lookup.as_mut().unwrap().decls.as_mut().unwrap()[0].line = 0;
    h.run_steps(3);
    click(&mut h, "Definitions (1)", "⏷");
    assert_eq!(rows(&h), (false, true));
    shot(&mut h, "symbols-collapsed");
    click(&mut h, "Declarations (1)", "⏷");
    assert_eq!(rows(&h), (false, false));
    click(&mut h, "Definitions (1)", "⏶");
    assert_eq!(rows(&h), (true, false));
    // A new search shows all results.
    find(&mut h);
    assert_eq!(rows(&h), (true, true));
}

/// “Symbols” shows only what was asked for, and “Find all” three lists without repetitions.
#[test]
fn symbols_show_only_what_was_asked() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    std::fs::write(p.join("main/once.c"), "static void once(void)\n{\n}\nvoid f(void) { once(); }\n").unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let titles = |h: &H| ["Definitions (", "Declarations (", "References ("].map(|n| h.query_by_label_contains(n).is_some());
    let search = |h: &mut H, needle: &str, m: Modifiers| {
        h.state_mut().active = 0;
        cursor_at(h, needle);
        h.key_press_modifiers(m, Key::F12);
        h.step();
        wait(h, "symbol", 10, |h| h.state().lookup.as_ref().is_some_and(|l| l.done));
        h.run_steps(3);
    };
    search(&mut h, "led_set(1)", Modifiers::NONE);
    assert_eq!(titles(&h), [true, false, false]);
    assert!(h.state().doc().unwrap().path.ends_with("led.c"));
    search(&mut h, "led_set(1)", Modifiers::COMMAND);
    assert_eq!(titles(&h), [false, true, false]);
    assert!(h.state().doc().unwrap().path.ends_with("led.h"));
    search(&mut h, "led_set(1)", Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(titles(&h), [true, true, true]);
    // Searching alone does not change the open file.
    assert!(h.state().doc().unwrap().path.ends_with("main.c"));
    let [defs, decls, refs] = h.state().lookup.as_ref().unwrap().lists().map(|l| l.unwrap().clone());
    assert_eq!((defs.len(), decls.len()), (1, 1));
    assert!(!refs.is_empty() && refs.iter().all(|r| r.path.ends_with("main.c")), "{refs:?}");
    shot(&mut h, "symbols-all");

    // Without a declaration the program says so and goes to the definition.
    h.state_mut().goto(&p.join("main/once.c"), 3, 15);
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::F12);
    h.step();
    wait(&mut h, "once", 10, |h| h.state().lookup.as_ref().is_some_and(|l| l.name == "once" && l.done));
    h.run_steps(3);
    assert!(h.query_by_label("Declarations (0)").is_some());
    assert!(h.state().toasts.iter().any(|t| t.text.contains("Declaration of “once” not found")));
}

/// Drags the edge of a panel with the mouse.
fn drag(h: &mut H, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(2);
    h.event(button(from, true));
    h.run_steps(2);
    for t in [0.3, 0.7, 1.0] {
        h.event(egui::Event::PointerMoved(from.lerp(to, t)));
        h.run_steps(1);
    }
    h.event(button(to, false));
    h.run_steps(3);
}

/// The height at which, just above `y`, the top edge of the panel can be grabbed.
fn edge_above(h: &mut H, x: f32, y: f32) -> f32 {
    (0..12).map(|i| y - i as f32).find(|y| {
        h.event(egui::Event::PointerMoved(egui::pos2(x, *y)));
        h.run_steps(2);
        h.output().platform_output.cursor_icon == egui::CursorIcon::ResizeVertical
    }).expect("top edge of the panel")
}

#[cfg(unix)]
#[test]
fn start_console_height_survives_restart() {
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join("cfg");
    let open = || {
        let mut h = harness(&cfg);
        h.state_mut().start_task(TaskKind::Other, "trial", vec!["true".into()], "/".into());
        wait(&mut h, "task", 10, |h| !h.state().task_running());
        h.run_steps(3);
        h
    };
    let top = |h: &H| h.get_by_label("Collapse").rect().top();
    let mut h = open();
    let before = top(&h);
    let edge = edge_above(&mut h, 400.0, before);
    drag(&mut h, egui::pos2(400.0, edge), egui::pos2(400.0, edge - 150.0));
    let (height, place) = (h.state().start_console_height, top(&h));
    assert!((height - 430.0).abs() < 8.0 && (before - place - 150.0).abs() < 8.0, "{height} {before} {place}");
    shot(&mut h, "start-console-tall");
    let h = open();
    assert_eq!((h.state().start_console_height, top(&h)), (height, place));
    assert_eq!(h.state().bottom_height, 250.0, "the project panel has its own height");
}

#[cfg(unix)]
#[test]
fn start_console_collapse_survives_restart() {
    let t = tempfile::tempdir().unwrap();
    let cfg = t.path().join("cfg");
    let run = |h: &mut H, code: &str| {
        let argv = ["sh", "-c", code].map(str::to_owned).into();
        h.state_mut().start_task(TaskKind::Eim, "trial", argv, "/".into());
        wait(h, "task", 10, |h| !h.state().task_running());
        h.run_steps(3);
    };
    let mut h = harness(&cfg);
    run(&mut h, "exit 0");
    h.get_by_label("Collapse").click();
    h.run_steps(3);
    assert!(h.state().show_bottom, "the project panel has its own state");

    // A new task does not expand a collapsed console, and an error only for a moment.
    let mut h = harness(&cfg);
    run(&mut h, "exit 0");
    assert!(h.query_by_label("Expand").is_some() && h.query_by_label("Console trial").is_none());
    shot(&mut h, "start-console-collapsed");
    run(&mut h, "exit 3");
    assert!(h.query_by_label("Console trial").is_some());
    h.get_by_label("Retry").click();
    h.run_steps(3);
    assert!(h.query_by_label("Console trial").is_some());
    wait(&mut h, "retry", 10, |h| !h.state().task_running());
    run(&mut h, "exit 0");
    assert!(h.query_by_label("Console trial").is_none());
    h.get_by_label("Expand").click();
    h.run_steps(3);

    let mut h = harness(&cfg);
    run(&mut h, "exit 0");
    assert!(h.query_by_label("Console trial").is_some());
}

#[test]
fn panel_sizes_survive_restart() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let cfg = t.path().join("cfg");
    let big = egui::vec2(1600.0, 1000.0);
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.set_size(big);
    // A loaded environment changes the height of the status bar.
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    h.run_steps(3);
    // The top edge of the bottom panel is just above the arrow that hides it.
    let arrow = |h: &H| h.get_by_label("⏷").rect();
    let gap = big.y - h.state().bottom_height - arrow(&h).top();
    drag(&mut h, egui::pos2(230.0, 300.0), egui::pos2(400.0, 300.0));
    let tree = h.state().tree_width;
    assert!((tree - 400.0).abs() < 8.0, "{tree}");
    let (x, y) = (1000.0, arrow(&h).top());
    let edge = edge_above(&mut h, x, y);
    drag(&mut h, egui::pos2(x, edge), egui::pos2(x, 250.0));
    let height = h.state().bottom_height;
    assert!(height > 650.0, "{height}");
    let place = arrow(&h);
    assert!((big.y - height - gap - place.top()).abs() < 4.0, "{place:?}");
    shot(&mut h, "panels-sizes");

    // Starting in a small window limits the panel only for a moment and does not change the saved size.
    let mut h = harness(&cfg);
    h.set_size(egui::vec2(852.0, 500.0));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(5);
    assert!(arrow(&h).top() > 100.0);
    h.set_size(big);
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    h.run_steps(5);
    assert_eq!((h.state().tree_width, h.state().bottom_height), (tree, height));
    assert_eq!(arrow(&h), place);
}

#[test]
fn panel_state_survives_restart() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    assert!(h.state().show_bottom && h.state().show_tree);
    // A settings window opened before collapsing must not restore the old state.
    h.state_mut().settings_dialog();
    h.state_mut().show_bottom = false;
    h.state_mut().show_tree = false;
    h.run_steps(3);
    h.get_by_label("Light").click();
    h.run_steps(2);
    h.get_by_label("Save").click();
    h.run_steps(3);

    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    assert!(!h.state().settings.dark && !h.state().show_bottom && !h.state().show_tree);
    h.get_by_label("⏶").click();
    h.run_steps(3);
    let h = harness(&cfg);
    assert!(h.state().show_bottom && !h.state().show_tree);
}

#[cfg(unix)]
#[test]
fn panels_collapse_and_consoles_clear() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.step();
    let maximized = h.output().viewport_output.values()
        .any(|v| v.commands.contains(&egui::ViewportCommand::Maximized(true)));
    assert!(maximized, "opening a project enlarges the window");
    // The start screen returns to its first size and cannot be maximized.
    let sent = |h: &H| h.output().viewport_output.values().flat_map(|v| v.commands.clone()).collect::<Vec<_>>();
    assert!(h.state_mut().close_project());
    h.step();
    let off = egui::ViewportCommand::EnableButtons { close: true, minimized: true, maximize: false };
    let size = egui::ViewportCommand::InnerSize(controller_code_studio::ui::WINDOW_SIZE.into());
    let commands = sent(&h);
    assert!([egui::ViewportCommand::Maximized(false), off, size].iter().all(|c| commands.contains(c)), "{commands:?}");
    assert!(h.state_mut().open_project(&p));
    h.step();
    assert!(sent(&h).contains(&egui::ViewportCommand::EnableButtons { close: true, minimized: true, maximize: true }));
    // A loaded environment changes the status bar, and further on we compare the positions of its texts.
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);

    let argv = ["sh", "-c", "seq 1000 1100"].map(str::to_owned).into();
    h.state_mut().start_task(TaskKind::Other, "trial", argv, p.clone());
    wait(&mut h, "task", 10, |h| !h.state().task_running());
    h.run_steps(3);
    assert!(h.state().task.as_ref().unwrap().term.text().contains("1100"));
    shot(&mut h, "panels");
    h.get_by_label("Clear").click();
    h.run_steps(3);
    assert_eq!(h.state().task.as_ref().unwrap().term.text(), "");
    shot(&mut h, "panels-cleared");

    // The arrow on the panel hides it, and an up arrow appears on the permanent bar at the bottom.
    assert!(h.query_by_label("⏶").is_none());
    let (saved, down) = (h.get_by_label("Saved").rect(), h.get_by_label("⏷").rect());
    assert!(h.get_by_label("Clear").rect().right() < down.left());
    h.get_by_label("⏷").click();
    h.run_steps(3);
    // The up arrow is under the down arrow, and the texts next to it do not move.
    let up = h.get_by_label("⏶").rect();
    assert!((up.right() - down.right()).abs() < 1.0 && up.top() > 780.0, "{down:?} {up:?}");
    assert_eq!(h.get_by_label("Saved").rect(), saved);
    assert!(saved.right() < up.left());
    assert!(!h.state().show_bottom && h.query_by_label("Console trial").is_none());
    h.get_by_label("⏴").click();
    h.run_steps(3);
    assert!(!h.state().show_tree && h.query_by_label("⏴").is_none());
    shot(&mut h, "panels-collapsed");
    h.get_by_label("⏵").click();
    h.run_steps(3);
    h.get_by_label("⏶").click();
    h.run_steps(3);
    assert!(h.state().show_bottom && h.query_by_label("⏶").is_none());
    h.get_by_label("Terminal").click();
    wait(&mut h, "shell", 10, |h| h.state().shell.as_ref().is_some_and(|s| !s.text().is_empty()));
    assert!(h.state().show_bottom && h.state().show_tree);

    h.state().shell.as_ref().unwrap().write(b"seq 1000 1100\r");
    wait(&mut h, "output", 10, |h| h.state().shell.as_ref().unwrap().text().contains("1100\n"));
    h.run_steps(3);
    h.get_by_label("Clear").click();
    h.run_steps(3);
    let text = h.state().shell.as_ref().unwrap().text();
    assert!(!text.is_empty() && !text.contains("1100"), "only the prompt stays: {text}");
    shot(&mut h, "terminal-cleared");
}

/// A screenshot of the workspace in the light theme; in the default window the toolbar must fit in one row.
#[test]
fn light_workspace_fits_default_window() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().settings.dark = false;
    controller_code_studio::ui::apply_theme(&h.ctx.clone(), false);
    assert!(h.state_mut().open_project(&p));
    h.state_mut().ports = vec!["/dev/ttyUSB0".into()];
    h.run_steps(3);
    let (first, last) = (h.get_by_label("Run").rect(), h.get_by_label("Port:").rect());
    assert!((first.center().y - last.center().y).abs() < 4.0, "{first:?} {last:?}");
    shot(&mut h, "light-project");
}

/// ✖ appears on a tab only under the pointer, and in the tree next to the project there is a read-only ESP-IDF folder.
#[test]
fn tab_close_on_hover_and_idf_in_tree() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let idf = std::fs::canonicalize(t.path()).unwrap().join("idf-test");
    std::fs::create_dir_all(idf.join("examples")).unwrap();
    std::fs::write(idf.join("examples/hello.c"), "int x;\n").unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().installs = vec![controller_code_studio::idf::Installation {
        name: "test".into(),
        path: idf.clone(),
        tools_path: None,
        activation: None,
        status: "finished".into(),
    }];
    h.state_mut().settings.default_idf = Some(idf);
    assert!(h.state_mut().open_project(&p));
    assert!(h.state_mut().open_file(&p.join("main/led.c")));
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    h.state_mut().toasts.clear();
    h.run_steps(3);

    h.get_by_label("⏵ esp-idf").click();
    h.run_steps(3);
    h.get_by_label("⏵ examples").click();
    h.run_steps(3);
    h.get_by_label("    hello.c").click_secondary();
    h.run_steps(3);
    assert!(h.query_by_label("Copy path").is_some() && h.query_by_label_contains("Delete").is_none());
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.get_by_label("    hello.c").click();
    h.run_steps(3);
    assert!(h.state().doc().unwrap().readonly);
    h.state_mut().toasts.clear();
    h.hover_at(egui::pos2(600.0, 500.0));
    h.run_steps(3);
    assert!(h.query_by_label("✖").is_none());
    shot(&mut h, "tree-idf");

    let before = h.get_by_label("led.c").rect();
    h.get_by_label("led.c").hover();
    h.run_steps(3);
    assert_eq!(h.get_by_label("led.c").rect(), before);
    let x = h.get_by_label("✖").rect();
    assert!((x.width() - x.height()).abs() < 0.1, "{x:?}");
    assert!(before.contains_rect(x) && x.center().x > before.center().x, "{before:?} {x:?}");
    shot(&mut h, "tab-hover");
    // Over ✖ the tab stays highlighted.
    h.hover_at(x.center());
    h.run_steps(3);
    shot(&mut h, "tab-hover-x");
    let point = before.left_center() + egui::vec2(3.0, 0.0);
    let hovered = h.ctx.viewport(|v| v.interact_widgets.hovered.clone());
    let tab = h.ctx.viewport(|v| {
        v.prev_pass.widgets.layers().flat_map(|(_, w)| w).filter(|w| w.sense.senses_click() && w.rect.contains(point)).map(|w| w.id).last()
    });
    assert!(tab.is_some_and(|t| hovered.contains(&t)), "{tab:?} {hovered:?}");
    h.get_by_label("✖").click();
    h.run_steps(3);
    assert!(h.state().docs.iter().all(|d| d.name() != "led.c"));
    assert_eq!(h.state().docs.len(), 2);

    // The menu and the window distinguish between a folder and a file.
    for (item, label, title) in [
        ("⏷ main", "Rename folder…", "Rename folder"),
        ("    CMakeLists.txt", "Rename file…", "Rename file"),
    ] {
        h.get_by_label(item).click_secondary();
        h.run_steps(3);
        shot(&mut h, title);
        h.get_by_label(label).click();
        h.run_steps(3);
        assert!(h.query_by_label(title).is_some(), "{title}");
        h.state_mut().dialog = None;
        h.run_steps(3);
    }

    // Collapsing the project hides both folders.
    h.get_all_by_label("⏷ sample").next().unwrap().click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("esp-idf").is_none());
}

/// The bottom panel tabs except the console can be closed; the “View” menu shows their state and restores them.
/// The text of a bottom tab is in the middle of the whole button, also next to ✖.
#[test]
fn bottom_tab_texts_are_centered() {
    fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.visual_bounding_rect())),
            egui::Shape::Vec(all) => all.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let tabs = [(Tab::Cmake, "CMake"), (Tab::Problems, "Problems"), (Tab::Symbols, "Symbols"), (Tab::Git, "Git"), (Tab::Debug, "Debug"), (Tab::Ai, "AI")];
    for (tab, _) in tabs {
        h.state_mut().open_tab(tab);
    }
    for width in [1400.0, controller_code_studio::ui::MIN_WINDOW_SIZE[0]] {
        h.set_size(egui::vec2(width, 820.0));
        // All of them do not fit in the narrowest window together with the room on both sides.
        let tabs = if width > 1000.0 { &tabs[..] } else { &tabs[..3] };
        for tab in [Tab::Git, Tab::Debug, Tab::Ai].into_iter().filter(|t| !tabs.iter().any(|(n, _)| n == t)) {
            h.state_mut().close_tab(tab);
        }
        for &(chosen, _) in tabs {
            h.state_mut().tab = chosen;
            h.run_steps(4);
            let mut drawn = vec![];
            h.output().shapes.iter().for_each(|s| texts(&s.shape, &mut drawn));
            let row = h.get_by_label("Console").rect().top();
            for (_, name) in tabs {
                let button = h.query_all_by_label(name).map(|n| n.rect()).find(|r| (r.top() - row).abs() < 1.0).unwrap();
                let text = drawn.iter().find(|(t, r)| t == name && button.contains_rect(*r)).unwrap().1;
                assert!((text.center().x - button.center().x).abs() < 1.5, "{width} {chosen:?} {name}: {text:?} {button:?}");
            }
        }
        shot(&mut h, &format!("bottom-tabs-{width}"));
    }
}

#[test]
fn panel_tabs_close_and_reopen() {
    use egui::accesskit::Role;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.state_mut().toasts.clear();
    h.run_steps(3);
    assert!(h.query_by_label("Console").is_some() && h.query_by_label("Search").is_none());
    assert!(h.query_by_label("✖").is_none(), "the console cannot be closed");

    // A search opens its tab, and ✖ closes it.
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    h.run_steps(3);
    assert_eq!(h.state().tab, Tab::Search);
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.run_steps(3);
    shot(&mut h, "panel-tabs");
    let rows: Vec<_> = ["Console", "CMake", "Terminal", "Problems", "Symbols"].map(|n| h.get_by_label(n).rect()).into();
    assert!(rows.iter().all(|r| (r.top(), r.bottom()) == (rows[0].top(), rows[0].bottom())), "{rows:?}");
    assert!(rows.iter().all(|r| (r.width() - rows[0].width()).abs() < 1.0), "equal widths: {rows:?}");
    // All tabs, also with the number of errors, fit next to the console buttons.
    #[cfg(unix)]
    {
        let argv = ["sh", "-c", "sleep 60"].map(str::to_owned).into();
        h.state_mut().start_task(TaskKind::Other, "trial", argv, p.clone());
        h.state_mut().build_problems = (1..13).map(|line| controller_code_studio::terminal::Problem {
            file: p.join("main/main.c"), line, col: 1, severity: Severity::Error, message: "x".into(),
        }).collect();
        h.run_steps(3);
        shot(&mut h, "panel-tabs-console");
        let (last, first) = (h.get_by_label("Search").rect(), h.get_by_label("Abort").rect());
        assert!(last.right() <= first.left(), "{last:?} {first:?}");
        h.state_mut().tab = Tab::Problems;
        h.run_steps(3);
        shot(&mut h, "panel-tabs-problems");
        let (last, first) = (h.get_by_label("Search").rect(), h.get_by_label("Save log").rect());
        assert!(last.right() <= first.left() && first.right() < h.get_by_label("Clear").rect().left(), "{last:?} {first:?}");
        h.state_mut().task = None;
        h.state_mut().build_problems.clear();
        h.state_mut().tab = Tab::Search;
    }
    h.set_size(controller_code_studio::ui::WINDOW_SIZE.into());
    h.run_steps(3);
    h.get_by_label("✖").click();
    h.run_steps(3);
    assert!(h.state().tab == Tab::Build && !h.state().search_open);

    let menu = |h: &mut H| {
        h.get_by_label("View").click();
        h.run_steps(3);
    };
    let checked = |h: &H, name: &str| {
        use egui_kittest::kittest::NodeT;
        h.get_by_role_and_label(Role::CheckBox, name).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    for (name, tab) in [("Problems", Tab::Problems), ("Symbols", Tab::Symbols)] {
        h.get_by_label(name).click();
        h.run_steps(3);
        assert_eq!(h.state().tab, tab);
        h.get_by_label("✖").click();
        h.run_steps(3);
        assert!(h.state().tab == Tab::Build && h.query_by_label(name).is_none(), "{name}");
        menu(&mut h);
        assert!(!checked(&h, name) && checked(&h, "Terminal"));
        shot(&mut h, "menu-view");
        h.key_press(Key::Escape);
        h.run_steps(3);
    }

    // The state survives a restart, and checking a tab restores it also in a hidden panel.
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    assert!(h.query_by_label("Problems").is_none() && h.query_by_label("Terminal").is_some());
    h.state_mut().show_bottom = false;
    h.run_steps(3);
    menu(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "Problems").click();
    h.run_steps(3);
    assert!(h.state().show_bottom && h.state().tab == Tab::Problems);
    menu(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "Problems").click();
    h.run_steps(3);
    assert!(h.state().tab == Tab::Build && h.query_by_label("Problems").is_none());
}

/// The “AI” tab is hidden at first. The chat is visible only while the assistant runs, and another permission restarts it at once.
#[cfg(unix)]
#[test]
fn ai_tab_starts_and_stops_the_assistant() {
    use controller_code_studio::{ai::Agent, settings::Settings};
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let agent = t.path().join("agent");
    std::fs::write(&agent, "#!/bin/sh\necho \"started: $*\"\nwhile read -r line; do\n  [ \"$line\" = /exit ] && exit 0\n  [ \"$line\" = fail ] && exit 3\n  echo \"answer: $line\"\ndone\n").unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    for a in Agent::ALL {
        h.state_mut().settings.ai.options_mut(a).command = agent.display().to_string();
    }
    assert!(h.state_mut().open_project(&p));
    h.state_mut().toasts.clear();
    h.run_steps(3);
    assert!(h.query_by_label("AI").is_none());
    // The toolbar has its own “Stop”.
    let stops = |h: &H| h.query_all_by_label("Stop").count();
    h.get_by_label("View").click();
    h.run_steps(3);
    h.get_by_label("AI").click();
    h.run_steps(3);
    shot(&mut h, "ai-opened");
    assert_eq!(h.state().tab, Tab::Ai);
    assert!(h.query_by_label("Start").is_some() && stops(&h) == 1);
    wait(&mut h, "environment", 60, |h| !h.state().env_loading);
    h.run_steps(3);
    shot(&mut h, "ai-stopped");
    let widths = ["Console", "CMake", "Terminal", "Problems", "Symbols", "AI"].map(|n| h.get_by_label(n).rect().width());
    assert!(widths.iter().all(|w| (w - widths[0]).abs() < 1.0), "{widths:?}");

    // A narrow console wraps the long command line.
    let text = |h: &H| h.state().ai.as_ref().map(|c| c.term.text().replace('\n', "")).unwrap_or_default();
    h.get_by_label("Start").click();
    wait(&mut h, "start", 10, |h| text(h).contains("--permission-mode manual"));
    h.run_steps(3);
    assert!(h.query_by_label("Start").is_none() && stops(&h) == 2);
    // The chat gets the keys right away, and there is no shell prompt in it.
    assert!(text(&h).starts_with("started:"), "{}", text(&h));
    h.event(egui::Event::Text("hello".into()));
    h.key_press(Key::Enter);
    wait(&mut h, "answer", 10, |h| text(h).contains("answer: hello"));
    shot(&mut h, "ai-chat");

    // The list goes from the weakest permission to the strongest.
    h.query_all_by_role(egui::accesskit::Role::ComboBox).max_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap().click();
    h.run_steps(3);
    shot(&mut h, "ai-permissions");
    let top = |name: &str| h.query_all_by_label(name).next().unwrap().rect().top();
    assert!(top("Plan only (read-only)") < top("Accept file edits") && top("Accept file edits") < top("Bypass permissions (no questions)"));
    h.get_by_label("Bypass permissions (no questions)").click();
    wait(&mut h, "restart", 10, |h| text(h).contains("--dangerously-skip-permissions"));
    h.run_steps(3);
    assert!(stops(&h) == 2);
    let saved = Settings::load(&cfg);
    assert_eq!(saved.ai.options(Agent::Claude).permission(Agent::Claude).id, "bypass");
    assert!(saved.panel_tabs.ai);

    h.query_all_by_label("Stop").max_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap().click();
    h.run_steps(3);
    assert!(h.state().ai.is_none() && h.query_by_label("Start").is_some());
    // The assistant may also end by itself; after an error its message stays.
    for (line, hidden) in [("/exit", true), ("fail", false)] {
        h.get_by_label("Start").click();
        wait(&mut h, "second start", 10, |h| text(h).contains("--dangerously-skip-permissions"));
        h.run_steps(2);
        h.event(egui::Event::Text(line.into()));
        h.key_press(Key::Enter);
        wait(&mut h, "end", 10, |h| h.state().ai.as_ref().is_none_or(|c| !c.active()));
        h.run_steps(3);
        assert!(h.state().ai.is_none() == hidden && h.query_by_label("Start").is_some(), "{line}");
    }

    // Without the program there is only a message.
    h.state_mut().settings.ai.options_mut(Agent::Claude).command = "/no/such/program".into();
    h.get_by_label("Start").click();
    h.run_steps(3);
    assert!(h.state().ai.is_none() && h.state().toasts.iter().any(|t| t.text.contains("/no/such/program")));
}

/// The wheel moves the list in full-screen programs, e.g. in menuconfig, in the mode of the arrows that the program has chosen.
#[test]
fn wheel_sends_the_arrows_a_full_screen_program_expects() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    for (mode, expected) in [("h", "033 O A"), ("l", "033 [ A")] {
        let script = format!("stty raw -echo; printf '\\033[?1049h\\033[?1{mode}ready '; head -c 3 | od -An -c | tr -s ' '; sleep 5");
        let term = Terminal::spawn("test", &["sh".into(), "-c".into(), script], t.path(), &[], || {}).unwrap();
        h.state_mut().shell = Some(term);
        h.state_mut().open_tab(Tab::Shell);
        h.state_mut().show_bottom = true;
        let text = |h: &H| h.state().shell.as_ref().unwrap().text();
        wait(&mut h, "start", 10, |h| text(h).contains("ready"));
        let at = h.get_by_role(egui::accesskit::Role::Terminal).rect().center();
        h.hover_at(at);
        h.run_steps(2);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 200.0),
            phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE,
        });
        wait(&mut h, expected, 5, |h| text(h).contains(expected));
    }
}

/// The font and the background of the “Terminal” and “AI” tabs; the other consoles keep their own look.
#[cfg(unix)]
#[test]
fn terminal_settings_change_the_font_and_background() {
    use controller_code_studio::{ai::Agent, settings::Settings, terminal::Look};
    use egui::accesskit::Role;
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let agent = t.path().join("agent");
    std::fs::write(&agent, "#!/bin/sh\nprintf '\\033[91m ▐▛███▛█\\n▝▜██████▀\\n ▝▝   ▝▝\\033[0m ready ✻\\n'\nread -r line\n").unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.state_mut().settings.ai.options_mut(Agent::Claude).command = agent.display().to_string();
    assert_eq!(h.state().settings.terminal.font.name, "CCS Mono");
    h.state_mut().open_tab(Tab::Ai);
    h.state_mut().start_ai();
    wait(&mut h, "start", 10, |h| h.state().ai.as_ref().is_some_and(|c| c.term.text().contains("ready")));
    shot(&mut h, "terminal-blocks");
    let console = Look::console(&h.state().settings).background;

    h.state_mut().settings_dialog();
    h.run_steps(3);
    let item = |h: &H, name: &str| h.query_all_by_label(name).map(|n| n.rect()).find(|r| r.left() < 200.0 && r.top() > 150.0).unwrap();
    assert!(item(&h, "Shortcuts").bottom() <= item(&h, "Terminal").top() && item(&h, "Terminal").bottom() <= item(&h, "AI").top());
    h.query_all_by_label("Terminal").find(|n| n.rect().left() < 200.0).unwrap().click();
    wait(&mut h, "fonts", 20, |h| !h.state().fonts.is_empty());
    h.run_steps(3);
    shot(&mut h, "settings-terminal");
    let sliders: Vec<_> = h.query_all_by_role(Role::Slider).map(|n| egui_kittest::kittest::NodeT::accesskit_node(&n).numeric_value()).collect();
    assert_eq!(sliders, [Some(10.0), Some(95.0)]);
    h.query_all_by_role(Role::ComboBox).last().unwrap().click();
    h.run_steps(3);
    h.get_by_label("CCS Mono Light").scroll_to_me();
    h.run_steps(20);
    h.get_by_label("CCS Mono Light").click();
    h.run_steps(3);
    h.get_by_label("amber").click();
    h.run_steps(3);
    let slider = h.query_all_by_role(Role::Slider).last().unwrap().rect();
    // From the gray on the left to black at the right end.
    h.drag_at(slider.center());
    h.run_steps(2);
    h.drop_at(slider.right_center() + egui::vec2(20.0, 0.0));
    h.run_steps(3);
    shot(&mut h, "settings-terminal-black");
    let heights: Vec<_> = h.query_all_by_label("Reset").map(|n| n.rect().height()).collect();
    // One more is on the toolbar.
    assert!(heights.len() == 3 && heights.iter().all(|h| *h >= 26.0), "{heights:?}");
    save_settings(&mut h);
    let saved = Settings::load(&cfg);
    assert_eq!((saved.terminal.font.name.as_str(), saved.terminal.background), ("CCS Mono Light", Some(0)));
    assert_eq!(Look::terminal(&saved).background, egui::Color32::BLACK);
    assert_eq!(Look::console(&saved).background, console);
    assert_eq!(Look::terminal(&saved).text, egui::Color32::from_rgb(0xFF, 0xC8, 0x57));
    // White by default, but not on the light background of the light theme.
    let text = |dark| Look::terminal(&Settings { dark, ..Settings::default() }).text;
    assert_eq!([text(true), text(false)], [egui::Color32::WHITE, egui::Color32::BLACK]);
    shot(&mut h, "terminal-black");
}

#[test]
fn ai_settings_choose_the_assistant() {
    use controller_code_studio::ai::Agent;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().settings_dialog();
    h.run_steps(3);
    assert!(h.get_by_label("AI").rect().bottom() <= h.get_by_label("ESP32").rect().top());
    h.get_by_label("AI").click();
    h.run_steps(3);
    shot(&mut h, "settings-ai");
    let top = |h: &H, name: &str| h.query_all_by_label(name).next().unwrap().rect().top();
    assert!(top(&h, "Claude Code") < top(&h, "ChatGPT") && top(&h, "ChatGPT") < top(&h, "Gemini"));
    let chosen = |h: &H| h.query_all_by_role(egui::accesskit::Role::ComboBox).last().unwrap().rect();
    h.query_all_by_role(egui::accesskit::Role::ComboBox).last().unwrap().scroll_to_me();
    h.run_steps(8);
    shot(&mut h, "settings-ai-end");
    assert!(chosen(&h).top() > top(&h, "Gemini"), "the choice is at the end");
    h.query_all_by_role(egui::accesskit::Role::ComboBox).last().unwrap().click();
    h.run_steps(3);
    h.query_all_by_label("Gemini").last().unwrap().click();
    h.run_steps(3);
    save_settings(&mut h);
    assert_eq!(h.state().settings.ai.agent, Agent::Gemini);
    h.state_mut().open_tab(Tab::Ai);
    h.run_steps(3);
    assert!(h.query_by_label("Gemini").is_some());
}

/// The result of reloading CMake has its own tab and does not disappear after the next task, just like the result in the console.
#[cfg(unix)]
#[test]
fn cmake_output_has_its_own_tab() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    h.get_by_label("CMake").click();
    h.run_steps(3);
    assert!(h.query_by_label("The result of reloading CMake will appear here.").is_some());
    let run = |h: &mut H, kind, text: &str| {
        let argv = ["sh", "-c", &format!("echo {text}")].map(str::to_owned).into();
        h.state_mut().start_task(kind, "trial", argv, p.clone());
        wait(h, text, 20, |h| !h.state().task_running() && h.state().task.as_ref().is_some_and(|t| t.term.text().contains(text)));
        h.run_steps(3);
    };
    // The first line of the result; CMake tasks have a message above it, visible right after the start.
    const WAIT: &str = "Reloading CMake, please wait...";
    let shown = |h: &mut H, cmake| h.state_mut().shown_task(cmake).map(|t| t.term.text().lines().find(|l| !l.is_empty() && *l != WAIT).unwrap_or("").to_owned()).unwrap_or_default();
    run(&mut h, TaskKind::Build, "build-1");
    assert_eq!(h.state().tab, Tab::Build);
    // A closed tab returns when there is something to show.
    h.state_mut().close_tab(Tab::Cmake);
    run(&mut h, TaskKind::Configure, "cmake-1");
    assert!(h.state().tab == Tab::Cmake && h.state_mut().tab_open(Tab::Cmake));
    assert!(h.state_mut().shown_task(true).unwrap().term.text().starts_with(WAIT));
    assert!(!h.state_mut().shown_task(false).unwrap().term.text().contains(WAIT));
    shot(&mut h, "tab-cmake");
    assert_eq!((shown(&mut h, false), shown(&mut h, true)), ("build-1".into(), "cmake-1".into()));
    run(&mut h, TaskKind::Configure, "cmake-2");
    assert_eq!((shown(&mut h, false), shown(&mut h, true)), ("build-1".into(), "cmake-2".into()));
    run(&mut h, TaskKind::Build, "build-2");
    assert_eq!(h.state().tab, Tab::Build);
    assert_eq!((shown(&mut h, false), shown(&mut h, true)), ("build-2".into(), "cmake-2".into()));
    // “Clear” concerns only the visible tab.
    h.get_by_label("CMake").click();
    h.run_steps(3);
    h.get_by_label("Clear").click();
    h.run_steps(3);
    assert_eq!((shown(&mut h, false), shown(&mut h, true)), ("build-2".into(), String::new()));
}

/// The task state is on the status bar and disappears when the task succeeds or when only the monitor is running after flashing.
#[cfg(unix)]
#[test]
fn task_state_is_in_status_bar() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    h.state_mut().toasts.clear();
    let title = "Build, flash and monitor";
    let go = t.path().join("continue");
    let code = format!("while [ ! -e '{}' ]; do sleep 0.05; done; echo 'Executing action: monitor'; exec sleep 60", go.display());
    let start = |h: &mut H, kind, code: &str| {
        h.state_mut().start_task(kind, title, ["sh", "-c", code].map(str::to_owned).into(), p.clone());
    };
    start(&mut h, TaskKind::Monitor, &code);
    h.run_steps(3);
    let bar = h.get_by_label("Line 1, column 1").rect();
    assert!((h.get_by_label(title).rect().center().y - bar.center().y).abs() < 2.0);
    assert!(h.query_by_label_contains("running for ").is_some());
    shot(&mut h, "status-running");
    // In the smallest window the texts do not overlap.
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.state_mut().env_loading = true;
    h.run_steps(5);
    shot(&mut h, "status-narrow");
    let (time, saved) = (h.get_by_label_contains("running for ").rect(), h.get_by_label("Saved").rect());
    assert!(time.right() < saved.left(), "{time:?} {saved:?}");
    h.state_mut().env_loading = false;
    h.set_size(controller_code_studio::ui::WINDOW_SIZE.into());

    std::fs::write(&go, "").unwrap();
    wait(&mut h, "monitor", 10, |h| h.state().task.as_ref().unwrap().term.monitor_started());
    h.run_steps(3);
    assert!(h.state().task_running() && h.query_by_label(title).is_none());
    assert!(h.query_by_label_contains("running for ").is_none());
    shot(&mut h, "stan-monitor");
    // The user interrupting the monitor is not an error.
    h.state_mut().stop_task();
    wait(&mut h, "end", 10, |h| !h.state().task_running());
    h.run_steps(3);
    assert!(h.query_by_label(title).is_none());

    for (code, shown) in [("exit 0", false), ("exit 3", true)] {
        start(&mut h, TaskKind::Build, code);
        wait(&mut h, "build", 10, |h| !h.state().task_running());
        h.run_steps(3);
        assert_eq!(h.query_by_label(title).is_some(), shown, "{code}");
        assert_eq!(h.query_by_label("code 3").is_some(), shown, "{code}");
    }
}

/// The “New” menu in the tree: opens on hover and creates files of the chosen kind.
#[test]
fn new_menu_creates_files() {
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let main = p.join("main");
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let open_menu = |h: &mut H| {
        h.get_by_label("⏷ main").click_secondary();
        h.run_steps(3);
        assert!(h.query_by_label("C++ class").is_none());
        h.get_by_label_contains("New").hover();
        h.run_steps(15);
    };
    for (i, (item, title, ext, files)) in [
        ("C++ class", "New C++ class", Some((".h", ".hpp")), &["n0.cpp", "n0.hpp"][..]),
        ("C++ instance", "New C++ instance", Some((".h", ".hpp")), &["n1.hpp"]),
        ("C/C++ source file", "New C/C++ source file", Some((".c", ".cpp")), &["n2.cpp"]),
        ("C/C++ header file", "New C/C++ header file", Some((".h", ".hpp")), &["n3.hpp"]),
        ("File", "New file", None, &["n4"]),
        ("Folder", "New folder", None, &["n5"]),
        ("HTML file", "New HTML file", None, &["n6.html"]),
    ]
    .into_iter()
    .enumerate()
    {
        let before = std::fs::read_dir(&main).unwrap().count();
        open_menu(&mut h);
        shot(&mut h, "menu-new");
        h.get_all_by_label(item).last().unwrap().click();
        h.run_steps(3);
        assert!(h.query_by_label(title).is_some(), "{title}");
        assert!(h.query_by_label("Copy path").is_none(), "the menu closes");
        h.get_by_role(egui::accesskit::Role::TextInput).type_text(&format!("n{i}"));
        h.run_steps(3);
        if let Some((first, second)) = ext {
            let list = if i == 0 { "Header" } else { "Type" };
            h.get_by_role_and_label(egui::accesskit::Role::ComboBox, list).click();
            h.run_steps(3);
            assert!(h.query_all_by_label(first).next().is_some());
            shot(&mut h, &format!("new-{i}"));
            h.get_by_label(second).click();
            h.run_steps(3);
        }
        h.get_by_label(if matches!(i, 4 | 5) { "OK" } else { "Save" }).click();
        h.run_steps(3);
        assert!(h.state().dialog.is_none(), "{title}");
        for f in files {
            assert!(main.join(f).exists(), "{f}");
        }
        assert_eq!(std::fs::read_dir(&main).unwrap().count(), before + files.len(), "{title}");
        h.state_mut().toasts.clear();
        h.run_steps(3);
    }
    assert!(read(main.join("n0.cpp")).contains("#include \"n0.hpp\""));
    assert!(main.join("n5").is_dir());

    let cmake = main.join("CMakeLists.txt");
    open_menu(&mut h);
    let item = |h: &H| h.get_all_by_label("CMakeLists.txt").last().unwrap().rect().center();
    let at = item(&h);
    let click = |h: &mut H, at| {
        h.hover_at(at);
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
    };
    click(&mut h, at);
    assert!(read(&cmake).contains("\"main.c\"") && h.state().doc().unwrap().path == cmake);
    // The comment is in English regardless of the program's language.
    assert!(read(&cmake).contains("# Used components"));
    // The second time the item is inactive, and the file stays unchanged.
    std::fs::write(&cmake, "mine").unwrap();
    h.state_mut().toasts.clear();
    h.run_steps(3);
    open_menu(&mut h);
    let html = h.get_by_label("HTML file").rect();
    let at = h
        .get_all_by_label("CMakeLists.txt")
        .find(|n| n.accesskit_node().is_disabled() && n.rect().left() == html.left())
        .expect("inactive menu item")
        .rect()
        .center();
    shot(&mut h, "menu-new-cmake");
    click(&mut h, at);
    assert!(h.state().toasts.is_empty());
    assert_eq!(read(&cmake), "mine");
}

/// When there are more tabs than fit, the first and the last one can be reached with the arrows, the wheel and by dragging.
#[test]
fn many_tabs_scroll() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    for i in 10..30 {
        std::fs::write(p.join(format!("main/file{i}.c")), "int x;\n").unwrap();
    }
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().expanded.clear();
    h.run_steps(5);
    assert!(h.query_by_label("◀").is_none(), "a single tab fits");
    for i in 10..30 {
        assert!(h.state_mut().open_file(&p.join(format!("main/file{i}.c"))));
    }
    h.state_mut().toasts.clear();
    h.run_steps(40);
    let visible = |h: &H, name: &str| {
        let (left, right) = (h.state().tree_width, h.get_by_label("◀").rect().left());
        h.query_by_label(name).is_some_and(|n| n.rect().left() >= left && n.rect().right() <= right)
    };
    // A newly opened file is visible right away.
    assert!(visible(&h, "file29.c") && !visible(&h, "main.c"));
    shot(&mut h, "tabs-end");
    for _ in 0..15 {
        h.get_by_label("◀").click();
        h.run_steps(15);
    }
    assert!(visible(&h, "main.c") && !visible(&h, "file29.c"));
    shot(&mut h, "tabs-beginning");
    for _ in 0..15 {
        h.get_by_label("▶").click();
        h.run_steps(15);
    }
    assert!(visible(&h, "file29.c"));

    let at = h.get_by_label("file29.c").rect().center();
    h.hover_at(at);
    h.run_steps(2);
    let wheel = |h: &mut H, y: f32| {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(40);
    };
    wheel(&mut h, 5000.0);
    assert!(visible(&h, "main.c"));
    h.get_by_label("main.c").click();
    h.run_steps(5);
    assert_eq!(h.state().doc().unwrap().name(), "main.c");
    drag(&mut h, at, at - egui::vec2(250.0, 0.0));
    h.run_steps(40);
    assert!(!visible(&h, "main.c"), "dragging");
    assert_eq!(h.state().doc().unwrap().name(), "main.c");
}

/// File icons in the tree and on the tabs, in both themes.
#[test]
fn file_icons_in_tree_and_tabs() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    for f in ["a.cpp", "a.hpp", "a.h", "idf_component.yml", "README.md", "data.json", ".gitignore", "sdkconfig", "LICENSE", "export.bat", "export.fish", "export.ps1", "export.sh", "conftest.py", "code-style.xml", "index.html"] {
        std::fs::write(p.join(f), "\n").unwrap();
    }
    std::fs::create_dir_all(p.join("components")).unwrap();
    std::fs::write(p.join("main/components"), "\n").unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().settings.show_hidden = true;
    assert!(h.state_mut().open_project(&p));
    for f in ["a.cpp", "a.hpp", "CMakeLists.txt"] {
        assert!(h.state_mut().open_file(&p.join(f)));
    }
    h.state_mut().toasts.clear();
    h.run_steps(5);
    // Files and folders of the same level start in the same place.
    let folder = h.get_by_label("⏵ components").rect();
    assert_eq!(folder.left(), h.get_by_label("    a.hpp").rect().left());
    // A file of the same name is narrower, because it has no empty place for the arrow.
    let file = h.get_by_label("    components").rect();
    let arrow = 10.0 + h.ctx.global_style().spacing.icon_spacing;
    assert!((folder.width() - file.width() - arrow).abs() < 0.5, "{folder:?} {file:?}");
    // 3 points on both sides of the icon and the name.
    let font = egui::TextStyle::Button.resolve(&h.ctx.global_style());
    let name = h.ctx.fonts_mut(|f| f.layout_no_wrap("components".into(), font, egui::Color32::WHITE).size().x);
    let content = 16.0 + h.ctx.global_style().spacing.icon_spacing + name;
    assert!((file.width() - content - 6.0).abs() < 1.0, "{file:?} {content}");
    shot(&mut h, "icons-dark");
    h.get_by_label("Light theme").click();
    h.run_steps(5);
    shot(&mut h, "icons-light");
}

#[test]
fn eye_shows_hidden_files() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    std::fs::write(p.join(".gitignore"), "build/\n").unwrap();
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    assert!(h.query_by_label("    .gitignore").is_none());
    shot(&mut h, "eye-hidden");
    let eye = h.get_by_label("Show hidden files").rect();
    assert!(eye.right() < h.get_by_label("…").rect().left());
    h.get_by_label("Show hidden files").click();
    h.run_steps(3);
    assert!(h.query_by_label("    .gitignore").is_some());
    shot(&mut h, "eye-visible");
    // The choice is remembered after a restart.
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    assert!(h.query_by_label("    .gitignore").is_some());
    h.get_by_label("Hide hidden files").click();
    h.run_steps(3);
    assert!(h.query_by_label("    .gitignore").is_none());
}

#[test]
fn tree_arrow_stays_in_place() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let open = h.get_by_label("⏴").rect();
    h.get_by_label("⏴").click();
    h.run_steps(3);
    assert!(!h.state().show_tree);
    shot(&mut h, "tree-collapsed");
    assert_eq!(h.get_by_label("⏵").rect(), open);
    h.get_by_label("⏵").click();
    h.run_steps(3);
    assert_eq!(h.get_by_label("⏴").rect(), open);
}

/// “Run” stands 15 points to the left of the place “Monitor” would have in a row starting at the window edge.
#[test]
fn toolbar_is_moved_right() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.set_size(egui::vec2(1600.0, 900.0));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(6);
    let rect = |h: &H, name: &str| h.get_by_label(name).rect();
    let run = rect(&h, "Run");
    let monitor = h.get_by_label_contains("Monitor").rect();
    assert!((run.left() - (8.0 + monitor.left() - run.left() - 15.0)).abs() <= 1.0, "{run:?} {monitor:?}");
    shot(&mut h, "toolbar-wide");
    // In narrower windows the row does not wrap, it is only moved less.
    for w in [1000.0, 940.0] {
        h.set_size(egui::vec2(w, 820.0));
        h.run_steps(6);
        let (run, port) = (rect(&h, "Run"), rect(&h, "Port:"));
        assert!((run.center().y - port.center().y).abs() < 4.0, "{w}: {run:?} {port:?}");
    }
}

#[test]
fn project_icon_color_is_remembered() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.state_mut().close_project();
    h.run_steps(3);
    let open_palette = |h: &mut H| {
        h.get_by_label("Project options").click();
        h.run_steps(4);
        let (open, color) = (h.get_all_by_label("Open project").last().unwrap().rect(), h.get_by_label_contains("Change icon color").rect());
        assert!(color.top() >= open.bottom() && color.top() - open.bottom() < 10.0, "{open:?} {color:?}");
        h.get_by_label_contains("Change icon color").click();
        h.run_steps(4);
    };
    open_palette(&mut h);
    shot(&mut h, "color-palette");
    let window = h.ctx.content_rect();
    for n in h.get_all_by_label_contains("#") {
        assert!(window.contains_rect(n.rect()));
    }
    assert_eq!(h.get_all_by_label_contains("#").count(), 24);
    h.get_by_label("#9A3FB0").click();
    h.run_steps(4);
    assert!(h.query_by_label("#9A3FB0").is_none() && h.query_by_label_contains("Change icon color").is_none());
    shot(&mut h, "color-chosen");

    // After a restart and opening the project the color stays.
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    h.state_mut().close_project();
    h.run_steps(3);
    let file = h.state().settings.recent[0].path.clone();
    assert_eq!(h.state().settings.icon_colors.get(&file), Some(&[0x9A, 0x3F, 0xB0]));
    open_palette(&mut h);
    h.get_by_label("#FFFFFF").click();
    h.run_steps(4);
    assert_eq!(h.state().settings.icon_colors.get(&file), Some(&[0xFF; 3]));
    // A white icon and a new row of colors on a light background too.
    h.get_by_label("Light theme").click();
    h.run_steps(4);
    shot(&mut h, "color-white-light");
    open_palette(&mut h);
    shot(&mut h, "color-palette-light");
    h.get_by_label("#BFC4CB").click();
    h.run_steps(4);
    shot(&mut h, "color-gray-light");
    open_palette(&mut h);
    h.get_by_label("Default color").click();
    h.run_steps(4);
    assert!(controller_code_studio::settings::Settings::load(&cfg).icon_colors.is_empty());
}

/// Renaming a file in the tree corrects the `#include` lines in open and closed files.
#[test]
fn renaming_file_updates_includes() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().open_file(&p.join("main/led.h"));
    let what = controller_code_studio::dialogs::Prompt::Move(p.join("main/led.h"));
    h.state_mut().dialog = Some(controller_code_studio::dialogs::Dialog::prompt(what, "lamp.h"));
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none() && p.join("main/lamp.h").exists() && !p.join("main/led.h").exists());
    // `main.c` is open and `led.c` is not.
    assert_eq!(read(p.join("main/main.c")), MAIN.replace("led.h", "lamp.h"));
    assert!(read(p.join("main/led.c")).starts_with("#include \"lamp.h\"\n"));
    let docs: Vec<_> = h.state().docs.iter().map(|d| (d.name(), d.dirty(), d.conflict.is_some())).collect();
    assert!(docs.contains(&("main.c".into(), false, false)) && docs.contains(&("lamp.h".into(), false, false)), "{docs:?}");
    assert!(h.state().toasts.iter().any(|t| t.text == "Updated #include lines: 2, files: 2"));

    // A source listed in CMake, also in an open file.
    let cmake = p.join("main/CMakeLists.txt");
    std::fs::write(&cmake, "idf_component_register(SRCS \"main.c\" \"led.c\")\n").unwrap();
    h.state_mut().open_file(&cmake);
    let what = controller_code_studio::dialogs::Prompt::Move(p.join("main/led.c"));
    h.state_mut().dialog = Some(controller_code_studio::dialogs::Dialog::prompt(what, "lamp.c"));
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(read(&cmake), "idf_component_register(SRCS \"main.c\" \"lamp.c\")\n");
    assert!(h.state().docs.iter().any(|d| d.path == cmake && d.text.contains("lamp.c") && !d.dirty()));
    assert!(h.state().toasts.iter().any(|t| t.text == "Updated CMake paths: 1, files: 1"));

    // The main file is also named in the main CMake file, without its directory.
    let top = p.join("CMakeLists.txt");
    let text = read(&top);
    std::fs::write(&top, format!("{text}set(MAIN_FILE \"main.c\")\n")).unwrap();
    let what = controller_code_studio::dialogs::Prompt::Move(p.join("main/main.c"));
    h.state_mut().dialog = Some(controller_code_studio::dialogs::Dialog::prompt(what, "start.c"));
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(read(&top), format!("{text}set(MAIN_FILE \"start.c\")\n"));
    assert_eq!(read(&cmake), "idf_component_register(SRCS \"start.c\" \"lamp.c\")\n");
    assert!(h.state().toasts.iter().any(|t| t.text == "Updated CMake paths: 2, files: 2"));
}

/// Suggestions show only what can be used in the file: without names from headers not included and without `CONFIG_…`.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_completion_shows_only_usable_names() {
    let t = tempfile::tempdir().unwrap();
    let mut h = include_project(t.path());
    let main = h.state().docs[0].path.clone();
    let other = main.with_file_name("other.c");
    std::fs::write(&other, "#include \"driver/gpio.h\"\nint other(void) { return unknown_name2; }\n").unwrap();
    h.state_mut().goto(&other, 0, 0);
    // After analyzing the second file clangd knows `gpio_set_level` and without the filter would suggest it everywhere.
    wait(&mut h, "second file", 60, |h| !h.state().docs[1].diagnostics.is_empty());
    h.state_mut().goto(&main, 0, 0);
    let gpio = "#include \"driver/gpio.h\"\n";
    for (extra, typed, shown, hidden) in [
        ("", "gpio_set", None, Some("gpio_set_level")),
        (gpio, "gpio_set", Some("gpio_set_level"), None),
        ("", "vTaskDel", Some("vTaskDelay"), None),
        ("", "esp_err", Some("ESP_ERROR_CHECK"), None),
        ("", "prin", Some("printf"), Some("PropertyInfo")),
        ("", "printf", Some("printf"), Some("std::")),
        ("#include <stdarg.h>\n", "va_st", Some("va_start"), None),
        ("", "size_", Some("size_t"), None),
        ("", "con", Some("conto"), Some("CONFIG_")),
        ("", "con", Some("conto"), Some("configUSE_")),
        ("", "configMAX_PR", Some("configMAX_PRIORITIES"), None),
        ("", "CONFIG_XT", Some("CONFIG_XTAL_FREQ"), None),
    ] {
        h.state_mut().completion = None;
        let text = format!("{extra}#include \"freertos/FreeRTOS.h\"\n#include \"freertos/task.h\"\nint conto;\nvoid app_main(void)\n{{\n    {typed}\n}}\n");
        h.state_mut().docs[0].set_text(text);
        let at = h.state().docs[0].text.find("\n}").unwrap();
        h.state_mut().docs[0].goto(at..at);
        h.run_steps(3);
        h.key_press_modifiers(Modifiers::CTRL, Key::Space);
        let start = Instant::now();
        let any = |h: &H, n: &str| h.state().completion.as_ref().is_some_and(|c| c.items.iter().any(|i| i.insert.starts_with(n)));
        // The first answer may come before the headers are read, so we wait for the final list.
        let least = Duration::from_secs(if hidden.is_some() { 2 } else { 0 });
        let good = |h: &H| shown.is_none_or(|n| any(h, n)) && hidden.is_none_or(|n| !any(h, n));
        while start.elapsed() < least || !good(&h) && start.elapsed() < Duration::from_secs(20) {
            h.step();
            std::thread::sleep(Duration::from_millis(15));
        }
        let list: Vec<_> = h.state().completion.iter().flat_map(|c| &c.items).map(|i| i.insert.clone()).take(15).collect();
        println!("{typed}: {list:?}");
        assert!(shown.is_none_or(|n| any(&h, n)), "{typed}: {shown:?} missing from {list:?}");
        assert!(hidden.is_none_or(|n| !any(&h, n)), "{typed}: unnecessary {hidden:?} in {list:?}");
    }
}

/// The warning and formatting settings reach the real clangd, and no files are created in the project.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_warnings_and_formatting_follow_settings() {
    use controller_code_studio::editor::Action;
    let t = tempfile::tempdir().unwrap();
    let mut h = include_project(t.path());
    let code = "#include <stdio.h>\nstatic bool isenabled;\nstatic int led_count;\nvoid app_main(void) {\n  int x = 1;\n  if (isenabled) { int led_count = 42; printf(\"%s\", led_count); }\n}\n";
    h.state_mut().docs[0].set_text(code.replace("bool", "_Bool"));
    let seen = |h: &H, text: &str| h.state().docs[0].diagnostics.iter().any(|d| d.message.contains(text));
    wait(&mut h, "name", 30, |h| seen(h, "Better: “isEnabled”"));
    assert!(!seen(&h, "led_count”") && !seen(&h, "app_main") && !seen(&h, "case style"), "{:?}", h.state().docs[0].diagnostics);
    assert!(seen(&h, "nused variable") && !seen(&h, "shadows") && !seen(&h, "magic number"), "{:?}", h.state().docs[0].diagnostics);
    shot(&mut h, "name-warning");

    open_settings(&mut h, "Warnings");
    for name in ["Joined words: isenabled → isEnabled", "Unused variables and functions", "Variable hides another with the same name", "Unnamed numbers in the code"] {
        h.get_by_label(name).scroll_to_me();
        h.run_steps(5);
        h.get_by_label(name).click();
        h.run_steps(3);
    }
    save_settings(&mut h);
    wait(&mut h, "new warnings", 60, |h| seen(h, "shadows") && seen(h, "magic number"));
    assert!(!seen(&h, "isEnabled") && !seen(&h, "nused variable"), "{:?}", h.state().docs[0].diagnostics);

    h.state_mut().settings.style.else_new_line = true;
    h.state_mut().action(Action::Format);
    wait(&mut h, "formatting", 10, |h| h.state().docs[0].text.contains("void app_main(void)\n{\n    int x = 1;\n    if (isenabled) {\n        int"));
    h.state_mut().settings.style.brace_function = false;
    h.state_mut().settings.style.indent = 2;
    h.state_mut().action(Action::Format);
    wait(&mut h, "another style", 10, |h| h.state().docs[0].text.contains("void app_main(void) {\n  int x = 1;"));
    // The rules from the project's file take precedence.
    let dir = h.state().dir();
    assert!(!dir.join(".clang-format").exists() && !dir.join(".clangd").exists());
    std::fs::write(dir.join(".clang-format"), "BasedOnStyle: LLVM\nIndentWidth: 6\n").unwrap();
    h.state_mut().action(Action::Format);
    wait(&mut h, "project style", 10, |h| h.state().docs[0].text.contains("{\n      int x = 1;"));
    assert!(h.state().diagnostics.keys().all(|p| !p.to_string_lossy().contains(".ccs")));
}

/// “Restore defaults” on every page restores only its values.
#[test]
fn defaults_are_restored_per_page() {
    use controller_code_studio::{dialogs::Dialog, highlight::Kind, settings::Settings, shortcuts::Command};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().settings_dialog();
    if let Some(Dialog::Settings(w)) = &mut h.state_mut().dialog {
        w.editor_open = true;
        w.options.font_size = 20.0;
        w.options.colors.set(Kind::Str, true, Some([1, 2, 3]));
        w.options.style.indent = 2;
        w.options.warnings.shadow = true;
        w.options.shortcuts.set(Command::Build, None);
    }
    h.run_steps(4);
    // Which pages have values other than the defaults.
    let changed = |h: &H| {
        let Some(Dialog::Settings(w)) = &h.state().dialog else { panic!("no settings window") };
        let (o, d) = (&w.options, Settings::default());
        [o.font_size != d.font_size, o.colors != d.colors, o.style != d.style, o.warnings != d.warnings, o.shortcuts != d.shortcuts]
    };
    let mut left = [true; 5];
    assert_eq!(changed(&h), left);
    for (i, page) in ["General", "Colors", "Code style", "Warnings", "Shortcuts"].into_iter().enumerate() {
        if i > 0 {
            h.query_all_by_label(page).next().unwrap().click(); // the list item, not the header
            h.run_steps(3);
        }
        h.get_by_label("Set defaults").click();
        h.run_steps(3);
        left[i] = false;
        assert_eq!(changed(&h), left, "{page}");
    }
}

/// The toolbar keeps its height in every window width: moving it to the right must not push the Git buttons to the next row.
#[test]
fn toolbar_does_not_flicker() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    for w in (700..1300).step_by(5) {
        h.set_size(egui::vec2(w as f32, 820.0));
        h.run_steps(6);
        let mut top = || {
            h.step();
            h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect().top()
        };
        let tops = [top(), top(), top()];
        assert!(tops.iter().all(|t| *t == tops[0]), "{w}: {tops:?}");
    }
}

/// The right button does not clear the selection, and the menu copies, cuts and pastes.
#[test]
fn context_menu_uses_selected_text() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let id = h.state().docs[0].id;
    let selected = move |h: &H| {
        let r = egui::text_edit::TextEditState::load(&h.ctx, id).unwrap().cursor.char_range().unwrap().as_sorted_char_range();
        r.start.0..r.end.0
    };
    let editor = h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect();
    let line = |n: usize| editor.left_top() + egui::vec2(40.0, 4.0 + (n as f32 + 0.5) * 19.0);
    let press = |h: &mut H, pos, pressed| {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    };
    let click = |h: &mut H, pos: egui::Pos2| {
        h.hover_at(pos);
        h.run_steps(2);
        press(h, pos, true);
        // A slight hand movement while clicking does not change the selection.
        h.hover_at(pos + egui::vec2(3.0, 0.0));
        h.run_steps(2);
        press(h, pos + egui::vec2(3.0, 0.0), false);
        h.run_steps(3);
    };
    // A click in the menu reaches the editor after a frame or two.
    let copied = |h: &mut H| (0..4).find_map(|_| {
        h.step();
        h.output().platform_output.commands.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
    });
    // “static int” selected.
    let at = MAIN.find("static").unwrap();
    let word = at..at + 10;
    h.state_mut().docs[0].goto(word.clone());
    h.run_steps(3);
    click(&mut h, line(2));
    assert_eq!(selected(&h), word);
    shot(&mut h, "editor-menu");
    h.get_by_label_contains("Copy").click();
    assert_eq!(copied(&mut h).as_deref(), Some("static int"));
    h.run_steps(3);
    assert!(selected(&h) == word && h.state().docs[0].text == MAIN);

    click(&mut h, line(2));
    h.get_by_label_contains("Cut").click();
    assert_eq!(copied(&mut h).as_deref(), Some("static int"));
    h.run_steps(3);
    assert_eq!(h.state().docs[0].text, MAIN.replacen("static int", "", 1));
    assert!(h.state().docs[0].dirty() && selected(&h) == (at..at));

    // The pasted text replaces the selected “led_set”.
    let led = h.state().docs[0].text.find("led_set(1)").unwrap();
    h.state_mut().docs[0].goto(led..led + 7);
    h.run_steps(3);
    click(&mut h, line(6) + egui::vec2(20.0, 0.0));
    assert_eq!(selected(&h), led..led + 7);
    h.get_by_label_contains("Paste").click();
    let asked = (0..4).any(|_| {
        h.step();
        h.output().viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::RequestPaste))
    });
    assert!(asked);
    // This is how the system returns the clipboard contents.
    h.event(egui::Event::Paste("led_get".into()));
    h.run_steps(3);
    assert_eq!(h.state().docs[0].text, MAIN.replacen("static int", "", 1).replacen("led_set(1)", "led_get(1)", 1));

    let text = h.state().docs[0].text.clone();
    h.state_mut().docs[0].goto(led..led + 7);
    h.run_steps(3);
    click(&mut h, line(6) + egui::vec2(20.0, 0.0));
    h.get_by_label_contains("Delete").click();
    assert_eq!(copied(&mut h), None);
    h.run_steps(3);
    assert_eq!(h.state().docs[0].text, text.replacen("led_get", "", 1));
    h.state_mut().docs[0].text = text;
    h.run_steps(3);

    // Commands for a name are inactive where there is none: in an empty line, after the end of a line,
    // at a brace and at words built into the language.
    h.key_press(Key::Escape);
    h.run_steps(3);
    let word = line(6) + egui::vec2(20.0, 0.0);
    for (pos, on) in [(line(1), false), (word, true), (line(4) + egui::vec2(500.0, 0.0), false), (line(5), false), (line(4) - egui::vec2(20.0, 0.0), false), (word, true)] {
        click(&mut h, pos);
        for name in ["Go to definition", "Go to declaration", "Find references", "Find all", "Rename in project"] {
            use egui_kittest::kittest::NodeT;
            assert_eq!(h.get_by_label_contains(name).accesskit_node().is_disabled(), !on, "{name} {pos:?}");
        }
        shot(&mut h, if on { "editor-menu-name" } else { "editor-menu-no-name" });
        h.key_press(Key::Escape);
        h.run_steps(3);
    }

    // The shortcut searches for nothing there either.
    cursor_at(&mut h, "void");
    h.key_press(Key::F12);
    h.run_steps(3);
    assert!(h.state().lookup.is_none());

    // A click outside the selection moves the cursor as before.
    h.state_mut().docs[0].goto(led..led + 7);
    h.run_steps(3);
    click(&mut h, line(4));
    assert!(selected(&h).is_empty() && h.state().docs[0].cursor < led);
}

/// On an `#include` line the menu has “Go to file” in place of the commands for a name.
#[test]
fn include_line_leads_to_the_file() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    std::fs::write(p.join("main/main.c"), format!("#include <none.h>\n{MAIN}")).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let editor = h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect();
    let menu = |h: &mut H, row: f32| {
        let pos = editor.left_top() + egui::vec2(100.0, 4.0 + (row + 0.5) * 19.0);
        h.hover_at(pos);
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        h.run_steps(2);
    };
    let back = |h: &mut H| {
        h.state_mut().go_back();
        h.run_steps(3);
        assert!(h.state().doc().unwrap().path.ends_with("main/main.c"));
    };
    menu(&mut h, 1.0);
    for name in ["Go to definition", "Go to declaration", "Find references", "Find all", "Rename in project"] {
        assert!(h.query_by_label_contains(name).is_none(), "{name}");
    }
    shot(&mut h, "editor-menu-include");
    h.get_by_label_contains("Go to file").click();
    wait(&mut h, "header", 5, |h| h.state().doc().unwrap().path.ends_with("main/led.h"));
    back(&mut h);
    // In other lines the menu is as before.
    menu(&mut h, 3.0);
    assert!(h.query_by_label_contains("Go to file").is_none() && h.query_by_label_contains("Go to definition").is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);
    // The shortcut.
    cursor_at(&mut h, "led.h");
    h.key_press(Key::F12);
    wait(&mut h, "header", 5, |h| h.state().doc().unwrap().path.ends_with("main/led.h"));
    back(&mut h);
    // The menu of the window.
    h.get_by_label("Edit").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Go to definition").is_none());
    h.get_by_label_contains("Go to file").click();
    wait(&mut h, "header", 5, |h| h.state().doc().unwrap().path.ends_with("main/led.h"));
    back(&mut h);
    cursor_at(&mut h, "none.h");
    h.key_press(Key::F12);
    wait(&mut h, "message", 5, |h| h.state().toasts.iter().any(|t| t.text.contains("<none.h>")));
    assert!(h.state().lookup.is_none());
}

/// The commands for a name are inactive in the text of a string and a character, also through the shortcuts.
#[test]
fn quoted_text_blocks_name_commands() {
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    std::fs::write(p.join("main/main.c"), MAIN.replacen("counter = counter + 1", "log(\"counter\", 'c')", 1)).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let editor = h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect();
    let row = editor.left_top() + egui::vec2(0.0, 4.0 + 7.5 * 19.0);
    let code = h.state().docs[0].text.clone();
    let line = code.lines().nth(7).unwrap();
    let char_w = h.ctx.fonts_mut(|f| f.glyph_width(&egui::FontId::monospace(14.0), 'a'));
    for (needle, on) in [("log(", true), ("counter", false), ("c')", false), ("log(", true)] {
        let pos = row + egui::vec2((line.find(needle).unwrap() as f32 + 0.5) * char_w, 0.0);
        h.hover_at(pos);
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        h.run_steps(2);
        for name in ["Go to definition", "Go to declaration", "Find references", "Find all", "Rename in project"] {
            assert_eq!(h.get_by_label_contains(name).accesskit_node().is_disabled(), !on, "{name} {needle}");
        }
        shot(&mut h, if on { "editor-menu-call" } else { "editor-menu-string" });
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
    cursor_at(&mut h, "counter\"");
    for key in [Key::F12, Key::F2] {
        h.key_press(key);
        h.run_steps(3);
    }
    assert!(h.state().lookup.is_none() && h.state().rename.is_none());
}

/// “Search in open file” searches only the active tab, also with unsaved changes.
#[test]
fn search_in_open_file() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let main = h.state().docs[0].path.clone();
    let search = |h: &mut H, query: &str| {
        h.state_mut().search.query = query.into();
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(2);
        wait(h, "results", 10, |h| !h.state().search.running);
        h.run_steps(2);
        h.state().search.results.iter().map(|l| (l.path.clone(), l.line)).collect::<Vec<_>>()
    };
    h.get_by_label("Edit").click();
    h.run_steps(3);
    shot(&mut h, "menu-edit");
    h.get_by_label_contains("Search in open file").click();
    h.run_steps(3);
    assert!(h.state().tab == Tab::Search && h.state().search.in_file);
    let hits = search(&mut h, "led_set");
    assert_eq!(hits, [(main.clone(), 6), (main.clone(), 6)]);
    shot(&mut h, "search-in-file");

    h.state_mut().docs[0].set_text(format!("// fresh_text\n{MAIN}"));
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::ALT, Key::F);
    h.run_steps(3);
    assert_eq!(search(&mut h, "fresh_text"), [(main.clone(), 0)]);

    // The project shortcut restores searching in all files.
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::F);
    h.run_steps(3);
    assert!(!h.state().search.in_file);
    assert!(search(&mut h, "ed_set").iter().any(|(p, _)| *p != main));
    shot(&mut h, "search-in-project");

    // Clicking a result: once it opens a file, once it returns to an open one.
    let count = h.state().docs.len();
    for (file, docs) in [("led.c", count + 1), ("main.c", count + 1), ("led.c", count + 1)] {
        let row = h.get_all_by_label_contains(&format!("{file}:")).next().unwrap().rect();
        for pressed in [true, false] {
            // The empty end of the row, at the right edge of the window.
            let pos = egui::pos2(h.ctx.content_rect().right() - 3.0, row.center().y);
            h.hover_at(pos);
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
        h.run_steps(4);
        let d = &h.state().docs[h.state().active];
        assert!(d.path.ends_with(format!("main/{file}")) && h.state().docs.len() == docs, "{file}");
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(d.id), "{file}");
        let r = egui::text_edit::TextEditState::load(&h.ctx, d.id).unwrap().cursor.char_range().unwrap().as_sorted_char_range();
        assert_eq!(&d.text[r.start.0..r.end.0], "ed_set", "{file}");
    }
    shot(&mut h, "search-click");

    // Right at the left edge of the panel, to the right of the file tree.
    let row = h.get_all_by_label_contains("main.c:").next().unwrap().rect();
    let edge = h.get_by_label("Console").rect().left() - 8.0;
    for pressed in [true, false] {
        let pos = egui::pos2(edge + 5.0, row.center().y);
        h.hover_at(pos);
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
    assert!(h.state().docs[h.state().active].path == main);

    h.get_by_label("Clear").click();
    h.run_steps(3);
    let s = &h.state().search;
    assert!(s.results.is_empty() && !s.shown && s.query == "ed_set");
    assert!(h.query_by_label_contains("Results:").is_none());
    // The result of an abandoned search does not return to the list.
    h.state_mut().run_search();
    h.state_mut().clear_search();
    std::thread::sleep(Duration::from_millis(300));
    h.run_steps(5);
    assert!(h.state().search.results.is_empty());
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::F);
    h.run_steps(3);
    assert!(!search(&mut h, "led_set").is_empty());
}

/// The dot of an unsaved file does not change the tab width.
#[test]
fn unsaved_dot_keeps_tab_width() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().open_file(&p.join("main/led.c"));
    h.state_mut().active = 0;
    h.run_steps(5);
    let tabs = |h: &H| ["main.c", "led.c"].map(|n| {
        // The same name is also in the file tree, on the left side.
        h.get_all_by_label(n).map(|x| x.rect()).max_by(|a, b| a.left().total_cmp(&b.left())).unwrap()
    });
    let before = tabs(&h);
    assert!(before[0].top() == before[1].top());
    for d in &mut h.state_mut().docs {
        let text = format!("{}// change\n", d.text);
        d.set_text(text);
    }
    h.step();
    assert!(h.state().docs.iter().all(|d| d.dirty()));
    assert_eq!(tabs(&h), before);
    shot(&mut h, "dot");
}

/// A clicked list row leads to the code, selects it and highlights the line for a moment.
#[test]
fn clicked_problem_shows_its_code() {
    use controller_code_studio::editor::Diagnostic;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    // A long file: the line with the error is outside the view.
    let long = format!("{}int f(void)\n{{\n    return bad_code;\n}}\n", "// line\n".repeat(200));
    std::fs::write(p.join("main/led.c"), &long).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let file = h.state().docs[0].path.with_file_name("led.c");
    let at = long.find("bad_code").unwrap();
    let d = |range, line, message: &str| Diagnostic { range, line, severity: Severity::Error, message: message.into() };
    // The second range is outdated and points outside the file.
    h.state_mut().diagnostics.insert(file.clone(), vec![d(at..at + 7, 202, "unknown_name"), d(9999..10009, 202, "stare")]);
    h.state_mut().open_tab(Tab::Problems);
    h.run_steps(3);
    let selected = |h: &H| {
        let d = &h.state().docs[h.state().active];
        assert!(d.path == file && h.ctx.memory(|m| m.focused()) == Some(d.id));
        let r = egui::text_edit::TextEditState::load(&h.ctx, d.id).unwrap().cursor.char_range().unwrap().as_sorted_char_range();
        r.start.0..r.end.0
    };
    // The strongest line background across the whole width of the editor.
    let flash = |h: &H| {
        let color = h.ctx.global_style().visuals.selection.bg_fill.gamma_multiply(0.45);
        fn has(s: &egui::Shape, c: egui::Color32) -> bool {
            match s {
                egui::Shape::Vec(v) => v.iter().any(|s| has(s, c)),
                egui::Shape::Rect(r) => r.fill == c && r.rect.width() > 300.0,
                _ => false,
            }
        }
        h.output().shapes.iter().any(|s| has(&s.shape, color))
    };
    assert!(!flash(&h));
    h.get_by_label_contains("unknown_name").click();
    h.run_steps(5);
    assert_eq!(selected(&h), at..at + 7);
    assert!(flash(&h));
    shot(&mut h, "jump-to-problem");
    // The highlight fades, the selection stays.
    h.run_steps(75);
    assert!(!flash(&h) && selected(&h) == (at..at + 7));

    h.get_by_label_contains("stare").click();
    h.run_steps(5);
    let first = long.find("return").unwrap();
    assert!(selected(&h) == (first..first) && flash(&h));
}

/// “Match case” is checked by default, and the search options survive a restart.
#[test]
fn search_options_are_saved() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let open = || {
        let mut h = harness(&t.path().join("cfg"));
        assert!(h.state_mut().open_project(&p));
        h.run_steps(3);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::F);
        h.run_steps(3);
        h
    };
    let options = |h: &H| (h.state().search.case, h.state().search.word);
    let count = |h: &mut H| {
        h.state_mut().search.query = "LED_SET".into();
        h.state_mut().run_search();
        wait(h, "results", 10, |h| !h.state().search.running);
        h.state().search.results.len()
    };
    let mut h = open();
    assert_eq!(options(&h), (true, false));
    assert_eq!(count(&mut h), 0);
    h.get_by_label("Match case").click();
    h.run_steps(3);
    h.get_by_label("Whole words").click();
    h.run_steps(3);
    assert!(count(&mut h) > 0);
    drop(h);
    let mut h = open();
    assert_eq!(options(&h), (false, true));
    // A temporary change made when searching for references does not stay.
    (h.state_mut().search.case, h.state_mut().search.word) = (true, true);
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::ALT, Key::F);
    h.run_steps(3);
    assert_eq!(options(&h), (false, true));
}

/// New files and folders go to `CMakeLists.txt` by themselves, and deleted ones disappear from it.
#[test]
fn new_items_are_added_to_cmake() {
    use controller_code_studio::dialogs::{Dialog, Prompt};
    use controller_code_studio::new_item::Kind;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let main = p.join("main");
    let cmake = main.join("CMakeLists.txt");
    let start = "set(SRCS\n    \"main.c\"\n    \"led.c\"\n)\n\nidf_component_register(SRCS ${SRCS}\n                    INCLUDE_DIRS \".\")\n";
    std::fs::write(&cmake, start).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    // An open file with an unsaved change: nothing of it may be lost.
    h.state_mut().open_file(&cmake);
    let i = h.state().active;
    h.state_mut().docs[i].set_text(format!("# mine\n{start}"));
    let make = |h: &mut H, what: Prompt, name: &str| {
        h.state_mut().dialog = Some(Dialog::Prompt { what, text: name.into(), focus: true, error: None });
        h.run_steps(4);
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert!(h.state().dialog.is_none(), "{name}");
    };
    let toast = |h: &mut H, text: &str| {
        assert!(h.state().toasts.iter().any(|t| t.text == text), "{text}");
        h.state_mut().toasts.clear();
    };
    make(&mut h, Prompt::NewDir(main.clone()), "drv");
    toast(&mut h, "Added drv to INCLUDE_DIRS in CMakeLists.txt.");
    make(&mut h, Prompt::New { dir: main.join("drv"), kind: Kind::Class, ext: ".h" }, "Pin");
    toast(&mut h, "Added Pin.cpp to SRCS in CMakeLists.txt.");
    make(&mut h, Prompt::NewFile(main.clone()), "a.c");
    toast(&mut h, "Added a.c to SRCS in CMakeLists.txt.");
    // A header and a folder outside a component change nothing.
    let full = "# mine\nset(SRCS\n    \"main.c\"\n    \"led.c\"\n    \"drv/Pin.cpp\"\n    \"a.c\"\n)\n\nset(INCLUDE_DIRS\n    \".\"\n    \"drv\"\n)\n\n\
                idf_component_register(SRCS ${SRCS}\n                    INCLUDE_DIRS ${INCLUDE_DIRS})\n";
    make(&mut h, Prompt::NewFile(main.clone()), "b.h");
    make(&mut h, Prompt::NewDir(p.clone()), "dane");
    assert_eq!(read(&cmake), full);
    assert_eq!(h.state().docs.iter().find(|d| d.path == cmake).unwrap().text, full);
    assert_eq!(read(p.join("CMakeLists.txt")), "project(sample)\n");

    h.state_mut().dialog = Some(Dialog::Delete(main.join("drv")));
    h.run_steps(3);
    button(&mut h, "Delete");
    h.run_steps(3);
    toast(&mut h, "Removed drv from CMakeLists.txt.");
    assert_eq!(read(&cmake), full.replace("    \"drv/Pin.cpp\"\n", "").replace("    \"drv\"\n", ""));
}

/// The menu under the three dots creates `main/CMakeLists.txt` anew and reloads CMake.
#[test]
fn dots_menu_rebuilds_and_reloads_cmake() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let cmake = p.join("main/CMakeLists.txt");
    std::fs::create_dir_all(p.join("main/drv")).unwrap();
    std::fs::write(p.join("main/drv/pin.cpp"), "").unwrap();
    std::fs::write(p.join("main/drv/pin.h"), "").unwrap();
    std::fs::write(&cmake, "stare").unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let pick = |h: &mut H, label: &str| {
        h.get_by_label("…").click();
        h.run_steps(3);
        let first = h.get_by_label("Reload CMake").rect();
        assert!(first.bottom() <= h.get_by_label("Rebuild CMakeLists (main)").rect().top());
        shot(h, "menu-dots");
        h.get_by_label(label).click();
        h.run_steps(3);
        assert!(h.query_by_label("Reload CMake").is_none());
    };
    pick(&mut h, "Rebuild CMakeLists (main)");
    let text = read(&cmake);
    assert!(text.starts_with("set(SRCS\n    \"drv/pin.cpp\"\n    \"led.c\"\n    \"main.c\"\n)\n\nset(INCLUDE_DIRS\n    \".\"\n    \"drv\"\n)\n"), "{text}");
    assert_eq!(read(p.join("CMakeLists.txt")), "project(sample)\n");
    assert_eq!(h.state().doc().unwrap().path, cmake);
    shot(&mut h, "cmake-anew");
    // An open file with an unsaved change is created anew too, and one changed on disk at the same time stays.
    let i = h.state().active;
    h.state_mut().docs[i].set_text("mine".into());
    pick(&mut h, "Rebuild CMakeLists (main)");
    assert_eq!((read(&cmake), &h.state().doc().unwrap().text), (text.clone(), &text));
    h.state_mut().docs[i].set_text("mine".into());
    std::fs::write(&cmake, "from outside").unwrap();
    h.state_mut().rebuild_main_cmake();
    assert_eq!(read(&cmake), "from outside");
    h.state_mut().docs[i].reload().unwrap();
    // Without ESP-IDF reloading ends with a message and not with a task. An environment loaded only now would replace its absence.
    wait(&mut h, "environment", 60, |h| !h.state().env_loading);
    h.state_mut().env = None;
    h.state_mut().env_error = Some("no environment".into());
    pick(&mut h, "Reload CMake");
    assert!(h.state().toasts.iter().any(|t| t.text == "no environment"));
}

/// A folder and a class added from the tree build without manual changes in CMake, and after they are deleted the project still builds.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_new_items_are_built() {
    use controller_code_studio::dialogs::{Dialog, Prompt};
    use controller_code_studio::new_item::Kind;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "fresh", "Empty C++ project");
    let main = h.state().dir().join("main");
    let plain = h.state().docs[0].text.clone();
    for (what, name) in [(Prompt::NewDir(main.clone()), "drv"), (Prompt::New { dir: main.join("drv"), kind: Kind::Class, ext: ".h" }, "Pin")] {
        h.state_mut().dialog = Some(Dialog::Prompt { what, text: name.into(), focus: true, error: None });
        h.run_steps(4);
        h.key_press(Key::Enter);
        h.run_steps(4);
    }
    let build = |h: &mut H, text: String| {
        let i = h.state().docs.iter().position(|d| d.name() == "main.cpp").unwrap();
        h.state_mut().docs[i].set_text(text);
        h.key_press(Key::F7);
        h.run_steps(2);
        wait(h, "build", 400, |h| h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Build && !t.term.running()));
        let term = &h.state().task.as_ref().unwrap().term;
        assert_eq!(term.exit_code(), Some(0), "{}", term.text());
    };
    build(&mut h, format!("#include \"Pin.h\"\n{}", plain.replace("{\n", "{\n    static Pin pin;\n    (void)pin;\n")));
    h.state_mut().dialog = Some(Dialog::Delete(main.join("drv")));
    h.run_steps(3);
    button(&mut h, "Delete");
    h.run_steps(3);
    build(&mut h, plain);
    // A file created anew from the menu under the three dots is accepted by CMake too.
    std::fs::create_dir_all(main.join("a/b")).unwrap();
    std::fs::write(main.join("a/b/x.cpp"), "#include \"b/x.h\"\n").unwrap();
    std::fs::write(main.join("a/b/x.h"), "").unwrap();
    for label in ["Rebuild CMakeLists (main)", "Reload CMake"] {
        h.get_by_label("…").click();
        h.run_steps(3);
        h.get_by_label(label).click();
        h.run_steps(3);
    }
    wait(&mut h, "reloading CMake", 200, |h| h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Configure && !t.term.running()));
    let term = &h.state().task.as_ref().unwrap().term;
    assert_eq!(term.exit_code(), Some(0), "{}", term.text());
    assert!(read(main.join("../build/compile_commands.json")).contains("a/b/x.cpp"));
}

/// A project in a Git repository with one commit and a remote repository on disk.
fn git_project(t: &Path) -> (PathBuf, PathBuf) {
    use controller_code_studio::git;
    let (p, far) = (t.join("sample"), t.join("remote.git"));
    sample(&p);
    git::init(&p).unwrap();
    git::run(&p, &["symbolic-ref", "HEAD", "refs/heads/main"]).unwrap();
    git::set_user(&p, "Ola", "ola@example.com").unwrap();
    git::run(&p, &["config", "commit.gpgsign", "false"]).unwrap();
    git::add(&p, &p).unwrap();
    git::run(&p, &["commit", "-q", "-m", "beginning"]).unwrap();
    git::run(t, &["init", "-q", "--bare", "remote.git"]).unwrap();
    git::run(&far, &["symbolic-ref", "HEAD", "refs/heads/main"]).unwrap();
    git::add_remote(&p, "origin", &far.to_string_lossy()).unwrap();
    (p, far)
}

fn git_idle(h: &mut H, what: &str) {
    wait(h, what, 6, |h| !h.state().git.busy && h.state().git.term.as_ref().is_none_or(|t| !t.running()));
    h.run_steps(3);
}

/// After the data is loaded the window changes its size and returns to the center, so it can be clicked only then.
fn git_wait(h: &mut H, what: &str, secs: u64, ok: impl FnMut(&H) -> bool) {
    wait(h, what, secs, ok);
    h.run_steps(3);
}

fn button(h: &mut H, name: &str) {
    h.get_all_by_role_and_label(egui::accesskit::Role::Button, name).last().unwrap().click();
    h.run_steps(3);
}

#[test]
fn git_repository_is_created_from_menu() {
    use controller_code_studio::{git, git_ui};
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.set_size(egui::vec2(1600.0, 900.0));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(6);
    let off = |h: &H, name: &str| h.get_by_label(name).accesskit_node().is_disabled();
    assert!(["Pull", "Commit", "Push"].iter().all(|n| off(&h, n)));
    button(&mut h, "Git");
    assert!(h.get_by_label_contains("Fetch").accesskit_node().is_disabled());
    h.get_by_label_contains("Create Git Repository").click();
    h.run_steps(2);
    git_idle(&mut h, "creating the repository");
    assert!(p.join(".git").is_dir() && read(p.join(".gitignore")).contains("/build/"));
    assert!(["Pull", "Commit", "Push"].iter().all(|n| !off(&h, n)));
    // Without a server address the Push window leads to adding one.
    button(&mut h, "Push");
    git_wait(&mut h, "Push window", 6, |h| h.query_by_label("Manage Remotes…").is_some());
    shot(&mut h, "git-push-no-server");
    button(&mut h, "Manage Remotes…");
    git_wait(&mut h, "remotes window", 6, |h| h.query_by_label_contains("There are no remotes yet").is_some());
    shot(&mut h, "git-remotes");
    // The window closes after the address is saved; an error and removing leave it open.
    let fill = |h: &mut H, field: &str, text: &str| {
        h.get_by_label(field).focus();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND | Modifiers::CTRL, Key::A);
        h.run_steps(2);
        h.get_by_label(field).type_text(text);
        h.run_steps(3);
    };
    fill(&mut h, "URL", "https://example.com/a.git");
    fill(&mut h, "Name", "bad name");
    button(&mut h, "Add");
    h.run_steps(2);
    git_idle(&mut h, "a wrong name");
    assert!(h.state().dialog.is_some());
    fill(&mut h, "Name", "origin");
    button(&mut h, "Add");
    git_wait(&mut h, "closing after adding", 6, |h| h.state().dialog.is_none());
    assert_eq!(git::run(&p, &["remote", "get-url", "origin"]).unwrap().trim(), "https://example.com/a.git");
    h.state_mut().git(git_ui::Act::Remotes, &p);
    git_wait(&mut h, "the list", 6, |h| h.query_by_label_contains("a.git").is_some());
    button(&mut h, "Remove");
    git_wait(&mut h, "removing", 6, |h| h.query_by_label_contains("There are no remotes yet").is_some());
}

/// The buttons are after the port list, in the order Pull, Commit, Push, and in a narrow window they move together to a new row.
#[test]
fn git_buttons_stand_after_port() {
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    // In the narrowest window a long port name leaves no space for the buttons.
    for (w, port, one_row) in [(1600.0, None, true), (1366.0, None, true), (940.0, None, true), (940.0, Some("/dev/ttyACM0"), false), (1600.0, None, true)] {
        h.state_mut().ports = port.map(str::to_owned).into_iter().collect();
        h.set_size(egui::vec2(w, 820.0));
        h.run_steps(8);
        shot(&mut h, &format!("git-toolbar-{w}"));
        let port = h.get_by_label("Port:").rect();
        let r = ["Pull", "Commit", "Push"].map(|n| h.get_by_label(n).rect());
        assert!(r[0].right() < r[1].left() && r[1].right() < r[2].left() && r[2].right() <= w, "{w}: {r:?}");
        assert!(r.iter().all(|x| x.top() == r[0].top()), "{w}: {r:?}");
        assert_eq!((r[0].center().y - port.center().y).abs() < 4.0, one_row, "{w}: {r:?} {port:?}");
    }
}

#[test]
fn git_commit_push_and_pull() {
    use controller_code_studio::{git, git_ui};
    let t = tempfile::tempdir().unwrap();
    let (p, far) = git_project(t.path());
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(5);
    // A change from the editor not saved yet gets into the commit too.
    h.state_mut().goto(&p.join("main/main.c"), 0, 0);
    let i = h.state().active;
    h.state_mut().docs[i].set_text(MAIN.replace("counter = 0", "counter = 7"));
    std::fs::write(p.join("main/fresh.c"), "int fresh;\n").unwrap();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::CTRL, Key::K);
    h.run_steps(3);
    git_wait(&mut h, "Commit window", 6, |h| h.query_by_label("main/main.c").is_some());
    // The differences of the first file are visible right away, both versions next to each other.
    git_wait(&mut h, "preview", 6, |h| h.query_by_label("static int counter = 7;").is_some());
    let (old, new) = (h.get_by_label("static int counter = 0;").rect(), h.get_by_label("static int counter = 7;").rect());
    assert!(old.top() == new.top() && old.left() < new.left(), "{old:?} {new:?}");
    shot(&mut h, "git-commit");
    // Closing the window does not lose the description.
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Message").click();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Message").type_text("Counter from seven");
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    button(&mut h, "Commit");
    git_wait(&mut h, "Commit window", 6, |h| h.query_by_label("main/main.c").is_some());
    shot(&mut h, "git-commit-description");
    button(&mut h, "Commit + Push…");
    shot(&mut h, "git-commit-after");
    git_wait(&mut h, "Push window", 6, |h| h.query_by_label("To push: 2").is_some());
    shot(&mut h, "git-push");
    let info = git::info(&p).unwrap();
    assert_eq!(info.last_message, "Counter from seven");
    assert!(info.changes.iter().any(|c| c.path == "main/fresh.c" && c.untracked()), "the new file was not selected");
    assert!(git::run(&p, &["show", "HEAD:main/main.c"]).unwrap().contains("counter = 7"));
    button(&mut h, "Push");
    git_idle(&mut h, "push");
    shot(&mut h, "git-tab");
    assert_eq!(h.state().tab, Tab::Git);
    assert_eq!(git::run(&far, &["rev-parse", "main"]).unwrap(), git::run(&p, &["rev-parse", "HEAD"]).unwrap());
    assert_eq!(git::info(&p).unwrap().upstream, Some(("origin".into(), "main".into())));

    // Someone else pushes a change, and Pull loads it into the open file too.
    git::run(t.path(), &["clone", "-q", "remote.git", "colleague"]).unwrap();
    let other = t.path().join("colleague");
    git::set_user(&other, "Jan", "jan@example.com").unwrap();
    std::fs::write(other.join("main/main.c"), MAIN.replace("counter = 0", "counter = 9")).unwrap();
    git::run(&other, &["-c", "commit.gpgsign=false", "commit", "-q", "-am", "nine"]).unwrap();
    git::run(&other, &["push", "-q"]).unwrap();
    button(&mut h, "Pull");
    git_wait(&mut h, "Pull window", 6, |h| h.query_by_label_contains("Rebase my changes").is_some());
    shot(&mut h, "git-pull");
    button(&mut h, "Pull");
    git_idle(&mut h, "pull");
    assert!(h.state().docs.iter().any(|d| d.text.contains("counter = 9")), "{}", h.state().git.term.as_ref().unwrap().text());

    // The history and a commit preview from which one can return.
    button(&mut h, "Show Git Log");
    git_wait(&mut h, "history", 6, |h| h.query_by_label("nine").is_some());
    shot(&mut h, "git-history");
    h.get_by_label("nine").click_secondary();
    h.run_steps(3);
    h.get_by_label("Show Whole Commit").click();
    git_wait(&mut h, "changes in the commit", 6, |h| {
        matches!(&h.state().git.view, git_ui::View::Text { lines, .. } if lines.iter().any(|l| l == "+static int counter = 9;"))
    });
    shot(&mut h, "git-changes");
    button(&mut h, "Back");
    assert!(h.query_by_label("nine").is_some());
}

/// The commits, the files and the differences stand next to each other, and the lines between them can be dragged.
#[test]
fn git_history_is_divided_into_parts() {
    use controller_code_studio::{git, git_ui::Act};
    use egui::accesskit::Role;
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    std::fs::write(p.join("main/main.c"), MAIN.replace("counter = 0", "counter = 5")).unwrap();
    std::fs::write(p.join("main/led.h"), "void led_set(int state);\n").unwrap();
    git::commit(&p, "five", &["main/main.c".to_owned(), "main/led.h".to_owned()].into(), &Default::default()).unwrap();
    git::run(&p, &["mv", "main/main.c", "main/start.c"]).unwrap();
    git::run(&p, &["commit", "-q", "-m", "renamed"]).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.set_size(egui::vec2(1600.0, 1000.0));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().git(Act::Log, &p);
    git_wait(&mut h, "history", 6, |h| h.query_by_label("five").is_some());
    h.get_by_label("five").click();
    git_wait(&mut h, "files", 6, |h| h.query_by_label("led.h: Modified file").is_some());
    h.get_by_label("main.c: Modified file").click();
    git_wait(&mut h, "differences", 6, |h| h.query_by_label("static int counter = 5;").is_some());
    shot(&mut h, "git-history-parts");
    // In a single column the deleted line is above the added one.
    let lines = |h: &H| ["static int counter = 0;", "static int counter = 5;"].map(|l| h.get_by_label(l).rect());
    let [old, new] = lines(&h);
    assert!(old.left() == new.left() && old.bottom() <= new.top() + 1.0, "{old:?} {new:?}");

    // The dividers are between the parts, at the height of the commits.
    let bars = |h: &H| {
        // Without the edge of the file tree, which is to the left of the commits.
        let row = h.get_by_label("five").rect();
        let bars = h.get_all_by_role(Role::Splitter).map(|s| s.rect()).filter(|r| r.y_range().contains(row.center().y) && r.left() > row.left());
        let mut x: Vec<f32> = bars.map(|r| r.center().x).collect();
        x.sort_by(f32::total_cmp);
        x
    };
    let before = bars(&h);
    assert_eq!(before.len(), 2, "{before:?}");
    let y = h.get_by_label("five").rect().center().y;
    drag(&mut h, egui::pos2(before[1], y), egui::pos2(before[1] + 60.0, y));
    let after = bars(&h);
    assert!((after[1] - before[1] - 60.0).abs() < 2.0 && after[0] == before[0], "{before:?} {after:?}");
    drag(&mut h, egui::pos2(before[0], y), egui::pos2(before[0] - 90.0, y));
    assert!((bars(&h)[0] - before[0] + 90.0).abs() < 2.0);
    shot(&mut h, "git-history-parts-moved");

    h.state_mut().git.sizes.unified = false;
    h.run_steps(3);
    let [old, new] = lines(&h);
    assert!(old.top() == new.top() && old.right() < new.left(), "{old:?} {new:?}");
    shot(&mut h, "git-history-side-by-side");
    h.state_mut().git.sizes.unified = true;
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.run_steps(5);
    shot(&mut h, "git-history-small");
    h.set_size(egui::vec2(1600.0, 1000.0));
    h.run_steps(5);

    // The history of a file goes back beyond its rename and has no file list.
    h.state_mut().git(Act::History, &p.join("main/start.c"));
    git_wait(&mut h, "file history", 6, |h| h.query_by_label("Differences: 0").is_some());
    assert_eq!(bars(&h).len(), 1);
    h.get_by_label("five").click();
    git_wait(&mut h, "old name", 6, |h| h.query_by_label("static int counter = 5;").is_some());
    shot(&mut h, "git-history-file");
    h.get_by_label("beginning").click();
    git_wait(&mut h, "first commit", 6, |h| h.query_by_label("static int counter = 0;").is_some());
    assert!(h.query_by_label("static int counter = 5;").is_none());
}

/// Changes not committed yet look like the Git history, but without the commits.
#[test]
fn git_show_diff_looks_like_history() {
    use controller_code_studio::git_ui::{Act, View};
    use egui::accesskit::Role;
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let main = p.join("main/main.c");
    let mut h = harness(&t.path().join("cfg"));
    h.set_size(egui::vec2(1600.0, 1000.0));
    assert!(h.state_mut().open_project(&p));
    // Without changes there is only a message.
    h.state_mut().git(Act::Diff, &main);
    wait(&mut h, "message", 6, |h| !h.state().toasts.is_empty());
    assert!(matches!(h.state().git.view, View::Output));
    h.state_mut().toasts.clear();

    std::fs::write(&main, MAIN.replace("counter = 0", "counter = 5").replace("    led_set(1); // led_set in a comment\n", "")).unwrap();
    std::fs::write(p.join("main/fresh.c"), "int fresh;\n").unwrap();
    std::fs::remove_file(p.join("main/led.h")).unwrap();
    h.state_mut().git(Act::Diff, &p.join("main"));
    git_wait(&mut h, "files", 6, |h| h.query_by_label("main.c: Modified file").is_some());
    h.get_by_label("main.c: Modified file").click();
    git_wait(&mut h, "differences", 6, |h| h.query_by_label("static int counter = 5;").is_some());
    shot(&mut h, "git-show-diff");
    let [old, new] = ["static int counter = 0;", "static int counter = 5;"].map(|l| h.get_by_label(l).rect());
    assert!(old.left() == new.left() && old.bottom() <= new.top() + 1.0, "{old:?} {new:?}");
    let row = h.get_by_label("main.c: Modified file").rect();
    let bars = |h: &H| h.get_all_by_role(Role::Splitter).filter(|s| s.rect().y_range().contains(row.center().y) && s.rect().left() > row.left()).count();
    assert_eq!(bars(&h), 1);
    h.state_mut().git.sizes.unified = false;
    h.run_steps(3);
    shot(&mut h, "git-show-diff-sides");
    h.state_mut().git.sizes.unified = true;
    h.get_by_label_contains("fresh.c: ").click();
    git_wait(&mut h, "new file", 6, |h| h.query_by_label("int fresh;").is_some());

    // A single file has no list; read again after the changes are undone, it is empty.
    h.state_mut().git(Act::Diff, &main);
    git_wait(&mut h, "one file", 6, |h| h.query_by_label("static int counter = 5;").is_some());
    assert!(h.query_by_label("main.c: Modified file").is_none() && bars(&h) == 0);
    std::fs::write(&main, MAIN).unwrap();
    h.state_mut().git(Act::Diff, &main);
    git_wait(&mut h, "no changes", 6, |h| h.query_by_label("There are no changes.").is_some());
}

#[test]
fn git_changes_and_conflicts_in_editor() {
    use controller_code_studio::changes::Kind;
    use controller_code_studio::git;
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let main = p.join("main/main.c");
    let commit = |text: &str| {
        std::fs::write(&main, text).unwrap();
        git::commit(&p, "change", &["main/main.c".to_owned()].into(), &Default::default()).unwrap();
    };
    let kinds = |h: &H| h.state().docs[0].git.marks().iter().map(|m| (m.lines.clone(), m.kind)).collect::<Vec<_>>();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p) && h.state_mut().open_file(&main));
    h.run_steps(5);
    assert!(kinds(&h).is_empty());

    // A new line at the beginning, a changed variable and a removed call; the changes are visible without saving the file.
    let text = format!("// new\n{}", MAIN.replace("counter = 0", "counter = 5").replace("    led_set(1); // led_set in a comment\n", ""));
    h.state_mut().docs[0].set_text(text.clone());
    wait(&mut h, "change marks", 6, |h| kinds(h) == [(0..1, Kind::Added), (3..4, Kind::Changed), (7..7, Kind::Deleted)]);
    shot(&mut h, "git-changed-lines");
    // A commit made outside the program removes the marks.
    assert!(h.state_mut().save_all());
    commit(&text);
    wait(&mut h, "marks after the commit", 6, |h| kinds(h).is_empty());

    git::new_branch(&p, "other", "HEAD", true).unwrap();
    commit(&text.replace("counter = 5", "counter = 7"));
    git::checkout(&p, "main", &git::info(&p).unwrap()).unwrap();
    commit(&text.replace("counter = 5", "counter = 6"));
    let conflict = |h: &H| h.query_by_label("Accept mine").is_some();
    for (button_name, expected) in [
        ("Accept mine", "static int counter = 6;\n"),
        ("Accept theirs", "static int counter = 7;\n"),
        ("Accept both", "static int counter = 6;\nstatic int counter = 7;\n"),
    ] {
        assert!(git::merge(&p, "other", false).is_err());
        wait(&mut h, "conflict buttons", 6, conflict);
        h.run_steps(3);
        shot(&mut h, "git-conflict-in-editor");
        button(&mut h, button_name);
        assert_eq!(h.state().docs[0].text, text.replace("static int counter = 5;\n", expected));
        assert!(!conflict(&h) && h.state_mut().save_all());
        git::run(&p, &["merge", "--abort"]).unwrap();
        wait(&mut h, "aborting", 6, |h| h.state().docs[0].text.contains("= 6") && !h.state().docs[0].text.contains("= 7"));
    }

    // During a rebase own changes are at the bottom of a conflict.
    git::checkout(&p, "other", &git::info(&p).unwrap()).unwrap();
    assert!(git::rebase(&p, "main").is_err());
    wait(&mut h, "rebase conflict", 6, |h| conflict(h) && h.state().docs[0].git.rebasing);
    h.run_steps(3);
    button(&mut h, "Accept mine");
    assert!(h.state().docs[0].text.contains("= 7") && !h.state().docs[0].text.contains("= 6"));
}

#[test]
fn git_menus_work_for_files() {
    use controller_code_studio::{git, git_ui::Act};
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(5);
    button(&mut h, "Git");
    for name in ["Commit…", "Push…", "Update Project…", "Pull…", "Fetch", "Merge…", "Rebase…", "Branches…", "Reset HEAD…", "Clone…", "VCS Operations"] {
        assert!(h.query_by_label_contains(name).is_some(), "{name}");
    }
    h.get_by_label_contains("Current File").hover();
    h.run_steps(15);
    shot(&mut h, "git-menu");
    assert!(h.query_by_label_contains("Commit File…").is_some());
    for (host, items) in [
        ("GitLab", &["Open on GitLab", "Merge Requests", "Create Merge Request…", "Issues"][..]),
        ("Bitbucket", &["Open on Bitbucket", "Pull Requests", "Create Pull Request…"]),
        ("Codeberg", &["Open on Codeberg", "Pull Requests", "Create Pull Request…", "Issues"]),
    ] {
        h.get_by_label_contains(host).hover();
        h.run_steps(15);
        for name in items {
            assert!(h.query_by_label_contains(name).is_some(), "{host}: {name}");
        }
        assert_eq!(h.query_by_label_contains("Issues").is_some(), items.contains(&"Issues"), "{host}");
    }
    shot(&mut h, "git-hosts");
    h.key_press(Key::Escape);
    h.run_steps(3);

    let main = p.join("main/main.c");
    std::fs::write(&main, "broken\n").unwrap();
    std::fs::write(p.join("main/led.c"), "other\n").unwrap();
    h.get_all_by_label_contains("main.c").next().unwrap().click_secondary();
    h.run_steps(3);
    h.get_all_by_label_contains("Git").last().unwrap().hover();
    h.run_steps(15);
    shot(&mut h, "git-file-menu");
    h.get_by_label_contains("Rollback…").click();
    h.run_steps(3);
    git_wait(&mut h, "rollback window", 6, |h| h.query_by_label("main/main.c").is_some());
    shot(&mut h, "git-rollback");
    // Only the file the command was called for is selected, although all the changes are listed.
    let on = |h: &H, name: &str| h.get_by_label(name).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True);
    assert!(on(&h, "main/main.c") && !on(&h, "main/led.c") && h.query_by_label("Modified: 1").is_some());
    button(&mut h, "Collapse all");
    assert!(h.query_by_label("main/main.c").is_none());
    button(&mut h, "Expand all");
    button(&mut h, "Group by folder");
    shot(&mut h, "git-rollback-flat");
    button(&mut h, "Group by folder");
    button(&mut h, "Show Diff");
    git_wait(&mut h, "differences in the rollback window", 6, |h| h.query_by_label_contains("Differences: ").is_some());
    shot(&mut h, "git-rollback-diff");
    button(&mut h, "Show Diff");
    button(&mut h, "Rollback");
    git_idle(&mut h, "rolling back the changes");
    assert!(read(&main) == MAIN && read(p.join("main/led.c")) == "other\n" && h.state().dialog.is_none());
    git::rollback(&p, &["main/led.c".to_owned()].into(), &Default::default(), |_| ()).unwrap();

    // A new component that is not in any commit: its files and folders disappear, and so do the open tabs.
    let led = p.join("components/led");
    std::fs::create_dir_all(led.join("include")).unwrap();
    for (f, text) in [("CMakeLists.txt", "idf_component_register(SRCS \"led.c\")\n"), ("led.c", "int led;\n"), ("include/led.h", "\n")] {
        std::fs::write(led.join(f), text).unwrap();
    }
    h.state_mut().open_file(&led.join("led.c"));
    h.run_steps(3);
    h.state_mut().git(Act::Rollback, &p);
    let listed = |h: &H| h.query_by_label("components/led/led.c").is_some();
    git_wait(&mut h, "new files in the rollback window", 6, listed);
    shot(&mut h, "git-rollback-new");
    h.get_by_label("Also delete new files").click();
    h.run_steps(3);
    assert!(!listed(&h));
    h.get_by_label("Also delete new files").click();
    h.run_steps(3);
    button(&mut h, "Rollback");
    git_idle(&mut h, "deleting the new files");
    assert!(!p.join("components").exists() && h.state().dialog.is_none());
    assert!(read(&main) == MAIN && !h.state().docs.iter().any(|d| d.path.starts_with(&led)));
    assert!(!h.state().local_history().versions(&led.join("led.c")).is_empty());

    // A conflict: the reason stays in the window, and the operation can be aborted from it.
    git::new_branch(&p, "other", "HEAD", true).unwrap();
    std::fs::write(&main, "other\n").unwrap();
    git::commit(&p, "other", &["main/main.c".to_owned()].into(), &Default::default()).unwrap();
    git::checkout(&p, "main", &git::info(&p).unwrap()).unwrap();
    std::fs::write(&main, "mine\n").unwrap();
    git::commit(&p, "mine", &["main/main.c".to_owned()].into(), &Default::default()).unwrap();
    h.state_mut().git(Act::Branches, &p);
    git_wait(&mut h, "branches window", 6, |h| h.query_by_label("other").is_some());
    h.get_by_label("other").click();
    h.run_steps(3);
    shot(&mut h, "git-branches");
    button(&mut h, "Merge…");
    git_wait(&mut h, "Merge window", 6, |h| h.query_by_label("Merge branch").is_some());
    button(&mut h, "Merge");
    git_idle(&mut h, "merge");
    git_wait(&mut h, "conflict", 6, |h| h.query_by_label("Abort operation").is_some());
    shot(&mut h, "git-conflict");
    button(&mut h, "Abort operation");
    git_idle(&mut h, "aborting");
    assert_eq!(read(&main), "mine\n");
    h.key_press(Key::Escape);
    h.run_steps(3);

    // Every window draws itself and closes.
    for act in [
        Act::Commit, Act::Push, Act::Update, Act::Pull, Act::Merge, Act::Rebase, Act::Branches, Act::NewBranch, Act::NewTag, Act::Reset,
        Act::Stash, Act::Unstash, Act::Rollback, Act::CompareRevision, Act::CompareBranch, Act::Remotes, Act::Clone, Act::Operations,
    ] {
        h.state_mut().git(act, &p);
        h.run_steps(3);
        git_wait(&mut h, "repository state", 6, |h| h.query_by_label("Reading the repository…").is_none());
        shot(&mut h, &format!("git-window-{act:?}"));
        h.state_mut().toasts.clear();
        h.run_steps(2);
        h.get_by_label("✖").click();
        h.run_steps(3);
        assert!(h.state().dialog.is_none(), "{act:?}");
    }
    for act in [Act::Blame, Act::Revision, Act::History] {
        h.state_mut().git(act, &main);
        git_wait(&mut h, "file preview", 6, |h| h.query_by_label_contains("main/main.c").is_some() && h.state().tab == Tab::Git);
        h.state_mut().tab = Tab::Build;
    }
}

/// Without changes every “Commit” command shows only a message, in a window that can be moved and closed.
#[test]
fn git_commit_without_changes_shows_message() {
    use controller_code_studio::git_ui::Act;
    const TEXT: &str = "There are no changes to commit.";
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(5);
    // Opening the project has created its file.
    controller_code_studio::git::commit(&p, "project", &["sample.ccsproj".to_owned()].into(), &Default::default()).unwrap();
    for way in 0..3 {
        match way {
            0 => button(&mut h, "Commit"),
            1 => h.key_press_modifiers(Modifiers::COMMAND | Modifiers::CTRL, Key::K),
            _ => h.state_mut().git(Act::Commit, &p.join("main/main.c")),
        }
        git_wait(&mut h, "message", 6, |h| h.query_by_label(TEXT).is_some());
        assert!(h.query_by_label("Commit + Push…").is_none());
        shot(&mut h, "git-commit-nothing");
        let before = h.get_by_label(TEXT).rect();
        let from = before.center() - egui::vec2(0.0, 55.0);
        h.hover_at(from);
        h.run_steps(2);
        h.drag_at(from);
        h.run_steps(2);
        h.hover_at(from + egui::vec2(60.0, 40.0));
        h.run_steps(2);
        h.drop_at(from + egui::vec2(60.0, 40.0));
        h.run_steps(3);
        let moved = h.get_by_label(TEXT).rect().center() - before.center();
        assert!((moved - egui::vec2(60.0, 40.0)).length() < 3.0, "{moved:?}");
        h.get_by_label("✖").click();
        h.run_steps(3);
        assert!(h.state().dialog.is_none());
    }
    // The last description can still be corrected.
    button(&mut h, "Commit");
    git_wait(&mut h, "message", 6, |h| h.query_by_label(TEXT).is_some());
    button(&mut h, "Amend the last commit");
    assert!(h.query_by_label("Commit + Push…").is_some());
}

/// Opening and closing tabs must not change the project file, because it is committed. Older versions kept the tabs in it.
#[test]
fn open_files_are_outside_the_project() {
    let t = tempfile::tempdir().unwrap();
    let (p, cfg) = (t.path().join("sample"), t.path().join("cfg"));
    sample(&p);
    let file = p.join("sample.ccsproj");
    std::fs::write(&file, r#"{"name": "sample", "open_files": ["main/led.c", "main/main.c"], "active_file": "main/led.c"}"#).unwrap();
    let names = |h: &H| h.state().docs.iter().map(|d| d.name()).collect::<Vec<_>>();
    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    assert_eq!((names(&h), h.state().active), (vec!["led.c".to_owned(), "main.c".to_owned()], 0));
    h.state_mut().store_project();
    let saved = read(&file);
    assert!(!saved.contains("open_files") && !saved.contains("active_file"), "{saved}");

    let time = || std::fs::metadata(&file).unwrap().modified().unwrap();
    let before = time();
    h.state_mut().open_file(&p.join("main/led.h"));
    assert!(h.state_mut().close_project());
    assert_eq!((read(&file), time()), (saved, before));

    let mut h = harness(&cfg);
    assert!(h.state_mut().open_project(&p));
    assert_eq!((names(&h).len(), h.state().doc().unwrap().name()), (3, "led.h".to_owned()));
    // On another computer there are no remembered tabs.
    let mut h = harness(&t.path().join("other"));
    assert!(h.state_mut().open_project(&p));
    assert_eq!(names(&h), ["main.c"]);
}

/// The file tree marks files that differ from the last commit, and collapsed folders with such files.
#[test]
fn git_changes_are_marked_in_tree() {
    use controller_code_studio::git;
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let (main, led, fresh) = (p.join("main/main.c"), p.join("main/led.c"), p.join("main/fresh.c"));
    std::fs::write(&main, MAIN.replace("counter = 0", "counter = 8")).unwrap();
    std::fs::write(&fresh, "int fresh;\n").unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    git_wait(&mut h, "marks", 6, |h| h.state().git.marks.of(&main, false).is_some());
    let marks = |h: &H| [&main, &led, &fresh].map(|f| h.state().git.marks.of(f, false));
    assert_eq!(marks(&h), [Some('M'), None, Some('?')]);
    let dir = p.join("main");
    assert_eq!([true, false].map(|inside| h.state().git.marks.of(&dir, inside)), [Some('M'), None]);
    shot(&mut h, "git-tree-marks");
    button(&mut h, "Light theme");
    shot(&mut h, "git-tree-marks-light");
    h.state_mut().expanded.remove(&dir);
    h.run_steps(3);
    shot(&mut h, "git-tree-marks-folder");

    // Saving in the editor and a commit from outside are noticed without waiting for the next full reading.
    h.state_mut().open_file(&led);
    h.run_steps(3);
    let i = h.state().active;
    h.state_mut().docs[i].set_text("int led;\n".into());
    h.state_mut().docs[i].save().unwrap();
    wait(&mut h, "saved file", 6, |h| h.state().git.marks.of(&led, false) == Some('M'));
    git::commit(&p, "all", &["main/main.c", "main/led.c", "main/fresh.c"].map(str::to_owned).into(), &Default::default()).unwrap();
    wait(&mut h, "commit", 6, |h| marks(h) == [None; 3]);
}

/// The state of a file is told by the color of its name, and for a screen reader by the description.
#[test]
fn git_file_states_have_colors() {
    use controller_code_studio::{git, git_ui::Act};
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    // A conflict, as after an interrupted merge.
    git::run(&p, &["checkout", "-q", "-b", "other"]).unwrap();
    std::fs::write(p.join("main/led.h"), "void other(void);\n").unwrap();
    git::run(&p, &["commit", "-q", "-m", "other", "--", "main/led.h"]).unwrap();
    git::run(&p, &["checkout", "-q", "main"]).unwrap();
    std::fs::write(p.join("main/led.h"), "void mine(void);\n").unwrap();
    git::run(&p, &["commit", "-q", "-m", "mine", "--", "main/led.h"]).unwrap();
    assert!(git::run(&p, &["merge", "other"]).is_err());
    std::fs::write(p.join("main/main.c"), "int modified;\n").unwrap();
    std::fs::write(p.join("main/added.c"), "int added;\n").unwrap();
    git::add(&p, &p.join("main/added.c")).unwrap();
    std::fs::write(p.join("main/fresh.c"), "int fresh;\n").unwrap();
    std::fs::remove_file(p.join("main/led.c")).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.set_size(egui::vec2(1600.0, 1000.0));
    assert!(h.state_mut().open_project(&p));
    // All rows of the list fit.
    h.state_mut().git.sizes.files = 0.8;
    h.state_mut().git(Act::Commit, &p);
    git_wait(&mut h, "files", 6, |h| h.query_by_label("main.c: Modified file").is_some());
    for name in ["added.c: New file, added to Git", "led.c: Deleted file", "led.h: Conflict to resolve", "fresh.c: New file that Git does not track yet"] {
        assert!(h.query_by_label(name).is_some(), "{name}");
    }
    shot(&mut h, "git-file-colors");
    // The buttons are on the right, and “Commit” is the last one.
    let [cancel, push, commit] = ["Cancel", "Commit + Push…", "Commit"].map(|b| h.get_all_by_role_and_label(egui::accesskit::Role::Button, b).last().unwrap().rect());
    assert!(cancel.right() < push.left() && push.right() < commit.left() && cancel.left() > 1000.0, "{cancel:?} {push:?} {commit:?}");
    h.get_by_label("led.c: Deleted file").click();
    h.run_steps(3);
    shot(&mut h, "git-file-colors-chosen");
    h.state_mut().dialog = None;
    h.run_steps(3);
    button(&mut h, "Light theme");
    h.state_mut().git(Act::Commit, &p);
    git_wait(&mut h, "files again", 6, |h| h.query_by_label("main.c: Modified file").is_some());
    shot(&mut h, "git-file-colors-light");
}

/// The parts of the “Commit” window change their height, and of the “Push” window their width.
#[test]
fn git_window_parts_are_resized() {
    use controller_code_studio::{git, git_ui::Act};
    use egui::accesskit::Role;
    fn drag(h: &mut H, n: usize, by: egui::Vec2) -> egui::Vec2 {
        let at = |h: &H| h.get_all_by_role(Role::Splitter).map(|s| s.rect().center()).collect::<Vec<_>>();
        // The windows are drawn last, after the panels of the main window.
        let all = at(h);
        let (i, from) = (all.len() - n, all[all.len() - n]);
        h.drag_at(from);
        h.run_steps(2);
        h.hover_at(from + by);
        h.run_steps(2);
        h.drop_at(from + by);
        h.run_steps(3);
        at(h)[i] - from
    }
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let main = p.join("main/main.c");
    let long: String = (0..60).map(|i| format!("int line_{i};\n")).collect();
    std::fs::write(&main, format!("{long}{MAIN}")).unwrap();
    git::commit(&p, "longer", &["main/main.c".to_owned()].into(), &Default::default()).unwrap();
    let text = format!("{long}{MAIN}").replace("line_2;", "second;").replace("int line_50;\n", "").replace("counter = 0", "counter = 8");
    std::fs::write(&main, text).unwrap();
    std::fs::write(p.join("main/fresh.c"), "int fresh;\n").unwrap();
    let mut h = harness(&t.path().join("cfg"));
    h.set_size(egui::vec2(1600.0, 1000.0));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(5);
    button(&mut h, "Commit");
    git_wait(&mut h, "differences", 6, |h| h.query_by_label("Differences: 3").is_some());
    shot(&mut h, "git-commit-parts");
    for n in [2, 3] {
        let by = drag(&mut h, n, egui::vec2(0.0, 50.0));
        assert!((by.y - 50.0).abs() < 2.0, "{n}: {by:?}");
    }
    // The line between the versions makes one wider and the other narrower.
    let sides = |h: &H| ["static int counter = 0;", "static int counter = 8;"].map(|l| h.get_by_label(l).rect().left());
    let before = sides(&h);
    for x in [-250.0, 400.0] {
        let old = sides(&h);
        let by = drag(&mut h, 1, egui::vec2(x, 0.0));
        assert!((by.x - x).abs() < 2.0, "{by:?}");
        let new = sides(&h);
        assert!(new[0] == old[0] && (new[1] - old[1] - x).abs() < 2.0, "{old:?} {new:?}");
        shot(&mut h, &format!("git-commit-sides-{x}"));
    }
    // Neither version disappears.
    drag(&mut h, 1, egui::vec2(-3000.0, 0.0));
    assert!(sides(&h)[1] > before[0] + 80.0);
    shot(&mut h, "git-commit-sides-narrow");
    h.state_mut().git.sizes.sides = 0.5;
    h.run_steps(3);
    shot(&mut h, "git-commit-parts-moved");
    // Hidden lines, a new file and collapsed differences.
    assert!(h.query_by_label("int line_30;").is_none());
    h.get_by_label("Hide unchanged lines").click();
    h.run_steps(3);
    for _ in 0..2 {
        h.get_all_by_label("⏷").last().unwrap().click();
        h.run_steps(5);
    }
    shot(&mut h, "git-commit-all-lines");
    h.get_by_label("fresh.c: New file that Git does not track yet").click();
    git_wait(&mut h, "new file", 6, |h| h.query_by_label("int fresh;").is_some());
    h.get_by_label("main/fresh.c").click();
    h.run_steps(3);
    shot(&mut h, "git-commit-new-file");
    h.state_mut().git.sizes.diff = false;
    h.run_steps(3);
    shot(&mut h, "git-commit-no-differences");
    h.state_mut().git.sizes.diff = true;
    // In the smallest window everything still fits.
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.run_steps(5);
    shot(&mut h, "git-commit-small");
    assert!(h.get_by_label("Commit + Push…").rect().bottom() < 480.0);
    h.set_size(egui::vec2(1600.0, 1000.0));
    h.run_steps(5);
    h.key_press(Key::Escape);
    h.run_steps(3);

    git::commit(&p, "next", &["main/main.c".to_owned(), "main/fresh.c".to_owned()].into(), &Default::default()).unwrap();
    h.state_mut().git(Act::Push, &p);
    git_wait(&mut h, "files to push", 6, |h| h.query_by_label("fresh.c: New file, added to Git").is_some());
    shot(&mut h, "git-push-parts");
    // The options are on the left, and the buttons on the right with “Push” in the corner.
    let [cancel, push] = ["Cancel", "Push"].map(|b| h.get_all_by_role_and_label(Role::Button, b).last().unwrap().rect());
    let force = h.get_by_label_contains("Force push").rect();
    assert!(force.right() < cancel.left() && cancel.right() < push.left() && push.height() >= 28.0, "{force:?} {cancel:?} {push:?}");
    let by = drag(&mut h, 1, egui::vec2(-70.0, 0.0));
    assert!((by.x + 70.0).abs() < 2.0, "{by:?}");
    h.get_by_label_contains("longer").click();
    h.run_steps(3);
    assert!(h.query_by_label("fresh.c: New file, added to Git").is_none() && h.query_by_label("main.c: Modified file").is_some());
    shot(&mut h, "git-push-one-commit");
}

/// “Clear” stands in the tab row and empties the output and the lists shown in the “Git” tab.
#[test]
fn git_and_debug_tabs_are_cleared() {
    use controller_code_studio::git_ui::Act;
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let off = |h: &H| h.get_by_label("Clear").accesskit_node().is_disabled();
    const EMPTY: &str = "The output of Git commands will appear here.";
    for tab in [Tab::Debug, Tab::Git] {
        h.state_mut().open_tab(tab);
        h.run_steps(3);
        assert!(off(&h));
    }
    assert!(h.query_by_label(EMPTY).is_some());
    h.state_mut().git(Act::Fetch, &p);
    wait(&mut h, "fetch", 10, |h| h.query_by_label(EMPTY).is_none() && h.query_by_label("Abort").is_none());
    h.run_steps(3);
    assert!(!off(&h));
    shot(&mut h, "git-clear");
    h.get_by_label("Clear").click();
    h.run_steps(3);
    assert!(off(&h) && h.query_by_label(EMPTY).is_some());

    h.state_mut().git(Act::Log, &p);
    git_wait(&mut h, "history", 6, |h| h.query_by_label(EMPTY).is_none() && !off(h));
    h.get_by_label("Clear").click();
    h.run_steps(3);
    assert!(off(&h) && h.query_by_label(EMPTY).is_some());
}

/// The right-click menu of an ordinary text field, in a panel and in a window.
#[test]
fn text_fields_have_a_menu() {
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().open_tab(Tab::Search);
    h.state_mut().search.query = "żółw idf".into();
    h.run_steps(3);
    let field = h.get_all_by_role(egui::accesskit::Role::TextInput).find(|n| n.accesskit_node().value().as_deref() == Some("żółw idf")).unwrap().rect();
    let at = field.left_center() + egui::vec2(12.0, 0.0);
    let open = |h: &mut H| {
        h.hover_at(at);
        h.run_steps(2);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        h.run_steps(3);
    };
    let off = |h: &H, name: &str| h.get_by_label_contains(name).accesskit_node().is_disabled();
    let copied = |h: &mut H| (0..4).find_map(|_| {
        h.step();
        h.output().platform_output.commands.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
    });
    let select = |h: &mut H| {
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(3);
    };
    // Nothing is selected: only pasting, at the clicked place.
    open(&mut h);
    assert!(off(&h, "Copy") && off(&h, "Cut") && off(&h, "Delete") && !off(&h, "Paste"));
    h.key_press(Key::Escape);
    h.run_steps(3);
    // Escape also took the focus away from the field.
    h.get_all_by_role(egui::accesskit::Role::TextInput).find(|n| n.rect().center().distance(field.center()) < 10.0).unwrap().click();
    h.run_steps(3);
    select(&mut h);
    open(&mut h);
    shot(&mut h, "field-menu");
    h.get_by_label_contains("Copy").click();
    assert_eq!(copied(&mut h).as_deref(), Some("żółw idf"));
    h.run_steps(3);
    assert_eq!(h.state().search.query, "żółw idf");

    // The selection stays after copying, and the pasted text replaces it.
    open(&mut h);
    h.get_by_label_contains("Paste").click();
    assert!((0..4).any(|_| {
        h.step();
        h.output().viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::RequestPaste))
    }));
    h.event(egui::Event::Paste("zażółć".into()));
    h.run_steps(3);
    assert_eq!(h.state().search.query, "zażółć");

    select(&mut h);
    open(&mut h);
    h.get_by_label_contains("Cut").click();
    assert_eq!(copied(&mut h).as_deref(), Some("zażółć"));
    h.run_steps(3);
    assert_eq!(h.state().search.query, "");

    h.event(egui::Event::Text("abc".into()));
    h.run_steps(3);
    select(&mut h);
    open(&mut h);
    h.get_by_label_contains("Delete").click();
    assert_eq!(copied(&mut h), None);
    h.run_steps(3);
    assert_eq!(h.state().search.query, "");

    // In a window Escape closes only the menu.
    h.state_mut().git(controller_code_studio::git_ui::Act::Clone, &p);
    h.run_steps(5);
    let url = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "URL");
    url.click_secondary();
    h.run_steps(5);
    assert!(!off(&h, "Paste"));
    shot(&mut h, "field-menu-window");
    h.key_press(Key::Escape);
    h.run_steps(5);
    assert!(h.query_by_label_contains("Paste").is_none() && h.state().dialog.is_some());
}

#[test]
fn git_clone_opens_project() {
    use controller_code_studio::{git, git_ui::Act};
    let t = tempfile::tempdir().unwrap();
    let (p, far) = git_project(t.path());
    git::run(&p, &["push", "-q", "origin", "main"]).unwrap();
    let cfg = t.path().join("cfg");
    let mut h = harness(&cfg);
    h.state_mut().settings.projects_dir = t.path().join("projects");
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    h.state_mut().git(Act::Clone, &p);
    h.run_steps(3);
    let url = far.to_string_lossy().into_owned();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "URL").type_text(&url);
    h.run_steps(3);
    button(&mut h, "Clone");
    git_idle(&mut h, "clone");
    shot(&mut h, "git-cloned");
    button(&mut h, "Open Project");
    let dir = std::fs::canonicalize(t.path().join("projects/remote")).unwrap();
    assert_eq!(h.state().dir(), dir);
}

const CTRL: Modifiers = Modifiers::CTRL;

/// The text of the active file with `|` at the cursor.
fn marked(h: &H) -> String {
    let d = h.state().doc().unwrap();
    format!("{}|{}", &d.text[..d.cursor], &d.text[d.cursor..])
}

#[test]
fn lines_are_edited_with_shortcuts_and_menu() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().docs[0].set_text("one\ntwo\nthree\n".into());
    cursor_at(&mut h, "wo");
    let press = |h: &mut H, m, k| {
        h.key_press_modifiers(m, k);
        h.run_steps(2);
    };
    press(&mut h, CTRL, Key::D);
    assert_eq!(marked(&h), "one\ntwo\nt|wo\nthree\n");
    press(&mut h, Modifiers::ALT, Key::ArrowDown);
    assert_eq!(marked(&h), "one\ntwo\nthree\nt|wo\n");
    for _ in 0..3 {
        press(&mut h, Modifiers::ALT, Key::ArrowUp);
    }
    assert_eq!(marked(&h), "t|wo\none\ntwo\nthree\n");
    press(&mut h, CTRL | Modifiers::SHIFT, Key::D);
    assert_eq!(marked(&h), "o|ne\ntwo\nthree\n");
    // From the menu, which takes the focus away from the editor, the same works, and typing goes on.
    button(&mut h, "Edit");
    h.get_by_label_contains("Lines").click();
    h.run_steps(4);
    shot(&mut h, "lines-menu");
    h.get_by_label_contains("Join lines").click();
    h.run_steps(4);
    assert_eq!(marked(&h), "one| two\nthree\n");
    h.event(egui::Event::Text("!".into()));
    h.run_steps(2);
    assert_eq!(marked(&h), "one!| two\nthree\n");
    for _ in 0..12 {
        press(&mut h, Modifiers::COMMAND, Key::Z);
    }
    assert_eq!(h.state().docs[0].text, "one\ntwo\nthree\n");
}

#[test]
fn file_opens_by_name_and_line_by_number() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    cursor_at(&mut h, "static");
    let open = |h: &mut H, query: &str| {
        h.key_press_modifiers(CTRL, Key::P);
        wait(h, "file list", 5, |h| h.query_by_label_contains("CMakeLists.txt main").is_some() || h.query_all_by_label_contains("led.c").count() > 1);
        h.run_steps(3);
        h.event(egui::Event::Text(query.into()));
        h.run_steps(4);
    };
    open(&mut h, "led");
    shot(&mut h, "open-file");
    // The shortest matching name comes first, and an arrow key selects the next one.
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().dialog.is_none());
    assert!(h.state().doc().unwrap().path.ends_with("main/led.h"), "{:?}", h.state().doc().unwrap().path);
    // The keyboard belongs to the opened file right away.
    h.event(egui::Event::Text("x".into()));
    h.run_steps(2);
    assert_eq!(marked(&h), "x|void led_set(int on);\n");
    open(&mut h, "main.c:7");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(marked(&h).contains("\n|    led_set(1)"), "{}", marked(&h));

    h.key_press_modifiers(CTRL, Key::G);
    h.run_steps(4);
    h.event(egui::Event::Text("8:6".into()));
    h.run_steps(2);
    shot(&mut h, "go-to-line");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().dialog.is_none() && marked(&h).contains("\n    c|ounter = "), "{}", marked(&h));
    // A number that is too large leads to the end of the file, and an invalid one changes nothing.
    h.key_press_modifiers(CTRL, Key::G);
    h.run_steps(4);
    h.event(egui::Event::Text("x".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().dialog.is_some());
    h.key_press(Key::Backspace);
    h.event(egui::Event::Text("999".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(marked(&h).ends_with("}\n|"), "{}", marked(&h));
}

#[test]
fn header_and_source_are_switched() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    cursor_at(&mut h, "static");
    // `main.c` has no header.
    h.key_press_modifiers(Modifiers::ALT, Key::O);
    wait(&mut h, "message", 5, |h| h.state().toasts.iter().any(|t| t.text.contains("main.c")));
    assert!(h.state_mut().open_file(&p.join("main/led.c")));
    cursor_at(&mut h, "led_set");
    for name in ["main/led.h", "main/led.c"] {
        h.key_press_modifiers(Modifiers::ALT, Key::O);
        wait(&mut h, name, 5, |h| h.state().doc().unwrap().path.ends_with(name));
        h.run_steps(3);
    }
    // The cursor in the file stayed in its place.
    assert!(marked(&h).contains("void |led_set"), "{}", marked(&h));
}

#[test]
fn words_brackets_and_parameters_are_marked() {
    use controller_code_studio::code::{Call, Parameters, Signature};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let text = "int sum(int a, int b)\n{\n    int result = a + b; // result\n    if (result > 10) {\n        while (result) {\n            result--;\n        }\n    }\n    return result;\n}\n\nvoid app_main(void)\n{\n    sum(1, 2);\n}\n";
    h.state_mut().docs[0].set_text(text.into());
    cursor_at(&mut h, "result =");
    assert_eq!(h.state().docs[0].occurrences.len(), 5);
    shot(&mut h, "occurrences");
    cursor_at(&mut h, "{\n    int result");
    assert!(h.state().docs[0].occurrences.is_empty());
    shot(&mut h, "brackets");
    // A word from a comment and a keyword are not marked.
    for w in ["result\n    if", "while"] {
        cursor_at(&mut h, w);
        assert!(h.state().docs[0].occurrences.is_empty(), "{w}");
    }

    let open = text.find("(1, 2)").unwrap();
    let label = "sum(int a, int b) -> int";
    let show = |h: &mut H, arg| {
        h.state_mut().parameters = Some(Parameters {
            call: Call { open, arg },
            signatures: vec![Signature { label: label.into(), params: vec![5..10, 12..17] }],
            active: 0,
            param: arg,
        });
        h.run_steps(3);
    };
    cursor_at(&mut h, "2);");
    show(&mut h, 1);
    assert!(h.query_by_label(label).is_some());
    shot(&mut h, "parameters");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().parameters.is_none() && h.query_by_label(label).is_none());
    // Leaving the parentheses closes the popup.
    show(&mut h, 1);
    for _ in 0..2 {
        h.key_press(Key::ArrowRight);
        h.run_steps(3);
    }
    assert!(h.state().parameters.is_none());
}

#[test]
fn branch_is_in_status_bar() {
    use controller_code_studio::git;
    let t = tempfile::tempdir().unwrap();
    let (p, _) = git_project(t.path());
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(egui::accesskit::Role::Button, "main").is_some());
    shot(&mut h, "branch");
    git::new_branch(&p, "feature/screen", "HEAD", true).unwrap();
    wait(&mut h, "new branch", 6, |h| h.query_by_label("feature/screen").is_some());
    git::run(&p, &["checkout", "-q", "--detach"]).unwrap();
    let hash = git::run(&p, &["rev-parse", "HEAD"]).unwrap()[..7].to_owned();
    wait(&mut h, "commit outside a branch", 6, |h| h.query_by_label(&hash).is_some());
    h.get_by_label(&hash).click();
    git_wait(&mut h, "branches window", 6, |h| h.query_by_label_contains("feature/screen").is_some());
    assert!(h.state().dialog.is_some());
}

/// Parameters and occurrences according to the real clangd.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_parameters_and_occurrences() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "parameters", "Empty C project");
    let code = "#include \"driver/gpio.h\"\n\nstatic int a(int x) { return x; }\nstatic int b(int x) { return x + x; }\n\nvoid app_main(void)\n{\n    int on = a(1) + b(2);\n    // here\n    unknown_name();\n}\n";
    h.state_mut().docs[0].set_text(code.into());
    wait(&mut h, "analysis", 60, |h| !h.state().docs[0].diagnostics.is_empty());
    // The variable `x` of the second function is different from that of the first one.
    cursor_at(&mut h, "x; }\nstatic int b");
    assert_eq!(h.state().docs[0].occurrences.len(), 5);
    wait(&mut h, "occurrences", 20, |h| h.state().docs[0].occurrences.len() == 2);

    cursor_at(&mut h, "// here");
    let shown = |h: &H| h.state().parameters.as_ref().filter(|p| !p.signatures.is_empty()).map(|p| (p.signatures[p.active].label.clone(), p.param));
    for c in "gpio_set_level(".chars() {
        h.event(egui::Event::Text(c.into()));
        h.run_steps(2);
    }
    wait(&mut h, "parameters", 20, |h| shown(h).is_some());
    let (label, param) = shown(&h).unwrap();
    assert!(label.starts_with("gpio_set_level(gpio_num_t gpio_num, uint32_t level)") && param == 0, "{label}");
    h.key_press(Key::Escape);
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().parameters.is_none());
    h.key_press_modifiers(CTRL | Modifiers::SHIFT, Key::Space);
    wait(&mut h, "parameters on request", 20, |h| shown(h).is_some());
    for c in "2, a(".chars() {
        h.event(egui::Event::Text(c.into()));
        h.run_steps(2);
    }
    wait(&mut h, "inner function", 20, |h| shown(h).is_some_and(|s| s.0.starts_with("a(int x)")));
    // After the parenthesis is closed the outer function returns with its second parameter.
    h.event(egui::Event::Text(")".into()));
    wait(&mut h, "outer function", 20, |h| shown(h).is_some_and(|s| s.0.starts_with("gpio_set_level") && s.1 == 1));
    shot(&mut h, "parameters-clangd");
    h.event(egui::Event::Text(")".into()));
    h.run_steps(3);
    assert!(h.state().parameters.is_none());
}

#[test]
fn file_structure_is_listed() {
    use controller_code_studio::{dialogs::Dialog, structure};
    use serde_json::json;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    cursor_at(&mut h, "counter = counter");
    let range = |a: (usize, usize), b: (usize, usize)| json!({"start": {"line": a.0, "character": a.1}, "end": {"line": b.0, "character": b.1}});
    let symbol = |name: &str, kind, detail: &str, all, at: (usize, usize)| json!({"name": name, "kind": kind, "detail": detail, "range": all, "selectionRange": range(at, at)});
    let list = structure::items(&json!([
        symbol("counter", 13, "int", range((2, 0), (2, 22)), (2, 11)),
        symbol("app_main", 12, "void ()", range((4, 0), (8, 1)), (4, 5)),
    ]));
    let open = |h: &mut H| {
        h.key_press_modifiers(CTRL | Modifiers::SHIFT, Key::O);
        h.run_steps(4);
        // Without clangd the window says what is missing.
        assert!(h.query_by_label_contains("Code analysis is not running yet").is_some());
        let Some(Dialog::Structure(w)) = &mut h.state_mut().dialog else { panic!("no window") };
        w.items = Some(list.clone());
        h.run_steps(4);
    };
    // At the beginning the function with the cursor is selected.
    open(&mut h);
    shot(&mut h, "structure");
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.state().dialog.is_none() && marked(&h).contains("void app_main|(void)"), "{}", marked(&h));
    open(&mut h);
    h.event(egui::Event::Text("count".into()));
    h.run_steps(4);
    assert!(h.query_by_label_contains("app_main void").is_none());
    h.get_by_label_contains("counter int").click();
    h.run_steps(4);
    assert!(h.state().dialog.is_none() && marked(&h).contains("static int counter| = 0"), "{}", marked(&h));
    h.state_mut().go_back();
    h.run_steps(3);
    assert!(marked(&h).contains("app_main|(void)"), "{}", marked(&h));
    open(&mut h);
    h.event(egui::Event::Text("zzz".into()));
    h.run_steps(4);
    assert!(h.query_by_label("No name matches.").is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    // A file that is not code has no structure.
    assert!(h.state_mut().open_file(&p.join("CMakeLists.txt")));
    h.run_steps(3);
    h.key_press_modifiers(CTRL | Modifiers::SHIFT, Key::O);
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
}

#[test]
fn inactive_code_stays_dimmed_while_typing() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().docs[0].set_text("int a;\n#if 0\nint żółw = 1;\n#else\nint b;\n#endif\n".into());
    h.run_steps(3);
    let d = &mut h.state_mut().docs[0];
    let from = d.text.find("int żółw").unwrap();
    d.set_inactive(std::iter::once(from..from + "int żółw = 1;".len()).collect());
    shot(&mut h, "disabled-code");
    let inactive = |h: &H| {
        let d = &h.state().docs[0];
        d.inactive().iter().map(|r| d.text[r.clone()].to_owned()).collect::<Vec<_>>()
    };
    let mut write = |at: &str, text: &str| {
        cursor_at(&mut h, at);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(2);
        inactive(&h)
    };
    assert_eq!(write("int a", "ż "), ["int żółw = 1;"]);
    assert_eq!(write("= 1", "x "), ["int żółw x = 1;"]);
    assert_eq!(write("int b", "y "), ["int żółw x = 1;"]);
}

/// File structure and disabled code according to the real clangd.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_structure_and_inactive_code() {
    use controller_code_studio::{dialogs::Dialog, structure::Symbol};
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "structure", "Empty C project");
    let code = "#include \"sdkconfig.h\"\n\ntypedef struct {\n    int x;\n} point_t;\n\n#if CONFIG_FREERTOS_HZ == 100\nstatic int slow = 1;\n#else\nstatic int fast = 2;\n#endif\n\nvoid app_main(void)\n{\n}\n";
    h.state_mut().docs[0].set_text(code.into());
    let inactive = |h: &H| {
        let d = &h.state().docs[0];
        d.inactive().iter().map(|r| d.text[r.clone()].to_owned()).collect::<Vec<_>>()
    };
    wait(&mut h, "disabled code", 60, |h| inactive(h) == ["static int fast = 2;"]);
    shot(&mut h, "disabled-code-clangd");
    cursor_at(&mut h, "static int slow");
    h.key_press_modifiers(CTRL | Modifiers::SHIFT, Key::O);
    let items = |h: &H| match &h.state().dialog {
        Some(Dialog::Structure(w)) => w.items.clone(),
        _ => None,
    };
    wait(&mut h, "structure", 30, |h| items(h).is_some());
    let list: Vec<_> = items(&h).unwrap().into_iter().map(|i| (i.depth, i.name, i.symbol)).collect();
    let want = [(0, "point_t", Symbol::Type), (1, "x", Symbol::Variable), (0, "slow", Symbol::Variable), (0, "app_main", Symbol::Function)];
    assert_eq!(list, want.map(|(d, n, s)| (d, n.to_owned(), s)));
    shot(&mut h, "structure-clangd");
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(marked(&h).contains("void app_main|(void)"), "{}", marked(&h));

    // An option change in menuconfig works without a change in the file.
    let config = h.state().dir().join("build/config/sdkconfig.h");
    let text = read(&config);
    assert!(text.contains("#define CONFIG_FREERTOS_HZ 100\n"));
    std::fs::write(&config, text.replace("#define CONFIG_FREERTOS_HZ 100\n", "#define CONFIG_FREERTOS_HZ 1000\n")).unwrap();
    wait(&mut h, "new option", 60, |h| inactive(h) == ["static int slow = 1;"]);
}

/// The list of fixes under Alt+Enter, the light bulb and in the menu.
#[test]
fn quick_fixes_are_listed_and_applied() {
    use controller_code_studio::{editor::IncludeFix, fixes::{Change, QuickFix}};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let code = "int żółw = 1\nint b = żułw;\n";
    let reset = |h: &mut H, at: &str| {
        let d = &mut h.state_mut().docs[0];
        d.set_text(code.into());
        let fix = |from: &str, len, title: &str, change| {
            let at = code.find(from).unwrap();
            QuickFix { range: at..at + len, title: title.into(), detail: "description".into(), change }
        };
        let semicolon = code.find('\n').unwrap();
        let name = code.find("żułw").unwrap();
        d.set_quick(vec![
            fix("int b", 3, "semicolon", Change::Edits(vec![(semicolon..semicolon, ";".into())])),
            fix("żułw", 6, "typo", Change::Edits(vec![(name..name + "żułw".len(), "żółw".into())])),
            fix("b =", 1, "name", Change::Rename(code.find("b =").unwrap(), "beta".into())),
        ]);
        cursor_at(h, at);
    };
    let open = |h: &mut H| {
        h.key_press_modifiers(Modifiers::ALT, Key::Enter);
        h.run_steps(4);
    };
    let text = |h: &H| h.state().docs[0].text.clone();

    // The fix of the fragment with the cursor comes first.
    reset(&mut h, "żułw");
    open(&mut h);
    shot(&mut h, "quick-fixes");
    assert!(h.query_by_label("semicolon").is_some() && h.query_by_label("name").is_some());
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(text(&h), code.replace("żułw", "żółw"));
    assert!(h.query_by_label("semicolon").is_none());
    // After a text change the fixes are outdated.
    open(&mut h);
    assert!(h.query_by_label("No quick fixes in this line").is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("No quick fixes in this line").is_none());

    // A missing semicolon is also visible in the line it belongs to. The cursor stays at its text, and Ctrl+Z undoes the change.
    reset(&mut h, "= 1");
    h.run_steps(60);
    open(&mut h);
    assert!(h.query_by_label("typo").is_none());
    h.get_by_label("semicolon").click();
    h.run_steps(3);
    assert_eq!(text(&h), code.replacen('\n', ";\n", 1));
    assert!(marked(&h).contains("|= 1;"), "{}", marked(&h));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(text(&h), code);

    // The light bulb opens the same list; the arrow keys select, and typing closes it.
    reset(&mut h, "b =");
    h.get_by_label("Quick fixes").click();
    h.run_steps(5);
    assert!(h.query_by_label("semicolon").is_some());
    h.event(egui::Event::Text("x".into()));
    h.run_steps(3);
    assert!(h.query_by_label("semicolon").is_none() && text(&h).contains("int xb"));
    reset(&mut h, "b =");
    open(&mut h);
    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    let r = h.state_mut().rename.take().expect("rename window");
    assert_eq!((r.old.as_str(), r.new.as_str()), ("b", "beta"));
    assert_eq!(text(&h), code);

    // The edit menu.
    reset(&mut h, "b =");
    h.get_by_label("Edit").click();
    h.run_steps(3);
    h.get_by_label_contains("Quick fixes Alt+Enter").click();
    h.run_steps(6);
    assert!(h.query_by_label("semicolon").is_some());

    // A missing header alone is added right away.
    reset(&mut h, "b =");
    let d = &mut h.state_mut().docs[0];
    d.set_quick(vec![]);
    d.fixes.push(IncludeFix { name: "b".into(), at: code.find("b =").unwrap(), headers: vec!["\"b.h\"".into()] });
    open(&mut h);
    assert!(text(&h).contains("#include \"b.h\""), "{}", text(&h));
}

/// Fixes from the real clangd.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_quick_fixes() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "fixes", "Empty C project");
    let code = "#include <stdio.h>\n\nstatic int counter = 0;\n\nvoid app_main(void)\n{\n    int a = 1\n    countr = a;\n    printf(\"%s\", a);\n}\n";
    h.state_mut().docs[0].set_text(code.into());
    for (at, old, new) in [
        ("int a", "int a = 1\n", "int a = 1;\n"),
        ("countr", "countr", "counter"),
        ("%s", "%s", "%d"),
    ] {
        cursor_at(&mut h, at);
        let before = h.state().docs[0].text.clone();
        h.key_press_modifiers(Modifiers::ALT, Key::Enter);
        // A list opened before the analysis ends completes itself.
        wait(&mut h, at, 90, |h| !h.state().docs[0].line_fixes().is_empty());
        h.run_steps(3);
        println!("{:#?}", h.state().docs[0].line_fixes());
        shot(&mut h, "quick-fixes-clangd");
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().docs[0].text, before.replacen(old, new, 1));
    }
    wait(&mut h, "no errors", 60, |h| {
        let d = &h.state().docs[0];
        d.synced == Some(d.rev) && !d.diagnostics.iter().any(|x| x.severity == Severity::Error)
    });
}

/// Sets the text of the open file with the cursor at `|`.
fn set_marked(h: &mut H, marked: &str) {
    let at = marked.find('|').unwrap();
    let i = h.state().active;
    let d = &mut h.state_mut().docs[i];
    d.set_text(marked.replacen('|', "", 1));
    d.goto(at..at);
    h.run_steps(3);
}

fn type_text(h: &mut H, text: &str) {
    for c in text.chars() {
        h.event(egui::Event::Text(c.into()));
        h.run_steps(2);
    }
}

/// Tab expands a template and moves between the places, and the repetitions change together.
#[test]
fn templates_expand_with_tab() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    let text = |h: &H| h.state().docs[0].text.clone();
    let press = |h: &mut H, m: Modifiers, k: Key| {
        h.key_press_modifiers(m, k);
        h.run_steps(3);
    };
    set_marked(&mut h, "void f(void)\n{\n    |\n}\n");
    type_text(&mut h, "for");
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!(text(&h), "void f(void)\n{\n    for (int i = 0; i < count; i++) {\n        \n    }\n}\n");
    shot(&mut h, "template");
    type_text(&mut h, "row");
    assert!(text(&h).contains("for (int row = 0; row < count; row++) {"), "{}", text(&h));
    h.key_press(Key::Backspace);
    h.run_steps(3);
    assert!(text(&h).contains("for (int ro = 0; ro < count; ro++) {"), "{}", text(&h));
    press(&mut h, Modifiers::NONE, Key::Escape);
    if h.state().completion.is_some() {
        press(&mut h, Modifiers::NONE, Key::Escape);
    }
    // After Escape Tab makes an indentation again.
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(text(&h).contains("for (int ro     = 0; ro < count"), "{}", text(&h));

    // Tab, Shift+Tab, typing in several places and the end inside the loop.
    set_marked(&mut h, "void f(void)\n{\n    for|\n}\n");
    press(&mut h, Modifiers::NONE, Key::Tab);
    press(&mut h, Modifiers::NONE, Key::Tab);
    type_text(&mut h, "8");
    press(&mut h, Modifiers::SHIFT, Key::Tab);
    type_text(&mut h, "k");
    assert!(text(&h).contains("for (int k = 0; k < 8; k++) {"), "{}", text(&h));
    press(&mut h, Modifiers::NONE, Key::Escape);
    set_marked(&mut h, "void f(void)\n{\n    while|\n}\n");
    press(&mut h, Modifiers::NONE, Key::Tab);
    type_text(&mut h, "1");
    press(&mut h, Modifiers::NONE, Key::Tab);
    type_text(&mut h, "9;");
    assert_eq!(text(&h), "void f(void)\n{\n    while (1) {\n        9;\n    }\n}\n");
    // After the last place Tab inserts an ordinary indentation.
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert!(text(&h).contains("9;    \n"));

    // Outside a function the same shortcut inserts a task function and headers; in an expression and a comment Tab expands nothing.
    set_marked(&mut h, "#include <stdio.h>\n\ntask|\n");
    press(&mut h, Modifiers::NONE, Key::Tab);
    type_text(&mut h, "blink");
    assert!(text(&h).starts_with("#include <stdio.h>\n#include \"freertos/FreeRTOS.h\"\n#include \"freertos/task.h\"\n\nstatic void blink(void *arg)\n{\n"), "{}", text(&h));
    shot(&mut h, "task-template");
    set_marked(&mut h, "// task|\n");
    press(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!(text(&h), "// task    \n");
}

/// The template list from the shortcut and from the menu works without clangd, and undo restores the text from before the insertion.
#[test]
fn templates_are_listed_and_undone() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().open_project(&p);
    let main = "void f(void)\n{\n    |\n}\n";
    set_marked(&mut h, main);
    h.key_press_modifiers(Modifiers::CTRL, Key::J);
    h.run_steps(3);
    shot(&mut h, "templates");
    let keys = |h: &H| h.state().completion.as_ref().map(|c| c.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>());
    let list = keys(&h).unwrap();
    assert!(list.contains(&"task".into()) && !list.contains(&"struct".into()), "{list:?}");
    type_text(&mut h, "dela");
    h.key_press(Key::Enter);
    h.run_steps(3);
    let text = h.state().docs[0].text.clone();
    assert!(text.contains("\n    vTaskDelay(pdMS_TO_TICKS(1000));\n") && text.contains("freertos/task.h"), "{text}");
    for _ in 0..5 {
        if h.state().docs[0].text.contains("vTaskDelay") {
            h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            h.run_steps(3);
        }
    }
    assert!(!h.state().docs[0].text.contains("vTaskDelay") && !h.state().docs[0].text.contains("#include"));

    // From the Edit menu, and in the middle of an expression just an explanation.
    set_marked(&mut h, main);
    h.get_by_label("Edit").click();
    h.run_steps(3);
    h.get_by_label_contains("Insert code template").click();
    h.run_steps(4);
    assert!(keys(&h).is_some());
    h.key_press(Key::Escape);
    set_marked(&mut h, "int a = |;\n");
    h.key_press_modifiers(Modifiers::CTRL, Key::J);
    h.run_steps(3);
    assert!(keys(&h).is_none() && h.state().toasts.iter().any(|t| t.text.starts_with("A template can only be inserted")));
}

/// All templates, inserted in the editor, compile in C and C++ with a real ESP-IDF.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_templates_compile() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "templates", "Empty C++ project");
    build_templates(h, Family::Esp32);
}

fn build_templates(mut h: H, family: Family) {
    use controller_code_studio::snippets;
    use controller_code_studio::{highlight::Lang, style::CodeStyle};
    let main = h.state().dir().join("main");
    let add = |text: &mut String, marker: &str, key: &str| {
        let at = text.find(marker).unwrap();
        text.insert_str(at, key);
        let (start, s) = snippets::typed(text, Lang::C, at + key.len(), family).unwrap_or_else(|| panic!("{key}: {text}"));
        s.insert(text, start..at + key.len(), &CodeStyle::default());
    };
    for name in ["templates_c.c", "templates_cpp.cpp"] {
        let mut text = String::from("#include <stdint.h>\n\n/*file*/\n\nvoid NAME(void)\n{\n    int count = 3, condition = 0, value = 1;\n/*body*/\n}\n")
            .replace("NAME", name.split('.').next().unwrap());
        for key in ["log", "struct", "enum", "task", "timer", "isr", "i2c", "nvs", "wifi"] {
            add(&mut text, "/*file*/", key);
            text = text.replacen("/*file*/", "\n\n/*file*/", 1);
        }
        text = text.replacen("} name_t;", "} data_t;", 1);
        text = text.replacen("typedef struct {\n    \n", "typedef struct {\n    int a;\n", 1);
        for key in ["for", "while", "do", "if", "switch", "log", "delay", "task", "timer", "isr", "i2c", "nvs"] {
            add(&mut text, "/*body*/", key);
            text = text.replacen("/*body*/", "\n/*body*/", 1);
        }
        text = text.replacen("/*body*/", "    sensor_init();\n    nvs_init();\n    wifi_start();\n", 1);
        std::fs::write(main.join(name), text).unwrap();
    }
    let cmake = main.join("CMakeLists.txt");
    std::fs::write(&cmake, read(&cmake).replacen("\"main.cpp\"", "\"main.cpp\"\n    \"templates_c.c\"\n    \"templates_cpp.cpp\"", 1)).unwrap();
    assert!(read(&cmake).contains("templates_c.c"));
    h.state_mut().build();
    wait(&mut h, "building the templates", 400, |h| {
        h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Build && t.term.exit_code().is_some())
    });
    let log = h.state().task.as_ref().unwrap().term.text();
    let found: Vec<_> = log.lines().filter(|l| l.contains("templates_c") && (l.contains("error") || l.contains("warning"))).collect();
    assert!(found.is_empty() && h.state().task.as_ref().unwrap().term.exit_code() == Some(0), "{found:#?}\n{log}");
}

#[test]
fn deleting_a_file_keeps_the_open_one_selected() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let p = std::fs::canonicalize(p).unwrap();
    let files = ["a.c", "b.c", "c.c"].map(|f| p.join("main").join(f));
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().docs.clear();
    for f in &files {
        std::fs::write(f, "int x;\n").unwrap();
        assert!(h.state_mut().open_file(f));
    }
    h.state_mut().active = 1;
    h.state_mut().dialog = Some(controller_code_studio::dialogs::Dialog::Delete(files[0].clone()));
    h.run_steps(3);
    button(&mut h, "Delete");
    h.run_steps(3);
    assert!(!files[0].exists());
    assert_eq!((h.state().docs.len(), &h.state().docs[h.state().active].path), (2, &files[1]));

    // A late answer with the environment must not reach a closed project.
    h.state_mut().load_env();
    assert!(h.state_mut().close_project() && !h.state().env_loading);
    h.run_steps(60);
    assert!(h.state().env.is_none());
}

#[test]
fn local_history_restores_previous_and_deleted_files() {
    use controller_code_studio::{dialogs::Dialog, history::{Kind, Window}};
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let p = std::fs::canonicalize(p).unwrap();
    let main = p.join("main/main.c");
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    assert!(h.state_mut().open_file(&main));
    h.run_steps(3);
    let window = |h: &H| match &h.state().dialog {
        Some(Dialog::History(w)) => match &**w {
            Window::File(f) => Some((f.versions.iter().map(|v| (v.kind, v.text().unwrap())).collect::<Vec<_>>(), f.selected)),
            Window::Deleted { .. } => None,
        },
        _ => None,
    };
    let open = |h: &mut H| {
        h.key_press_modifiers(CTRL | Modifiers::SHIFT, Key::H);
        h.run_steps(4);
    };
    open(&mut h);
    assert!(h.query_by_label_contains("has no previous versions yet").is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);

    // Saving leaves the content from before the edit, and the window selects the first version different from the current text.
    let changed = MAIN.replace("counter + 1", "counter + 2");
    h.state_mut().docs[0].set_text(changed.clone());
    assert!(h.state_mut().save_all());
    open(&mut h);
    assert_eq!(window(&h).unwrap(), (vec![(Kind::Saved, changed.clone()), (Kind::Outside, MAIN.into())], 1));
    assert!(h.query_by_label("-    counter = counter + 1;").is_some() && h.query_by_label("+    counter = counter + 2;").is_some());
    shot(&mut h, "history");
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    assert!(h.query_by_label("This version is the same as the current text.").is_some());
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.get_by_label("Restore this version").click();
    h.run_steps(4);
    assert!(h.state().dialog.is_none());
    assert_eq!((h.state().docs[0].text.as_str(), read(&main).as_str()), (MAIN, MAIN));
    let versions = h.state().local_history().versions(&main);
    assert_eq!(versions.iter().map(|v| v.kind).collect::<Vec<_>>(), [Kind::Saved, Kind::Before, Kind::Outside]);

    // Text rejected in favor of the version from disk is in the history too.
    h.state_mut().docs[0].set_text("mine\n".into());
    std::fs::write(&main, "theirs\n").unwrap();
    h.state_mut().docs[0].check_disk();
    h.state_mut().resolve_conflict(0, false);
    assert_eq!(h.state().docs[0].text, "theirs\n");
    assert_eq!(h.state().local_history().versions(&main)[0].text().unwrap(), "mine\n");

    // Renaming takes the history along.
    let new = main.with_file_name("start.c");
    h.state_mut().dialog = Some(Dialog::prompt(controller_code_studio::dialogs::Prompt::Move(main.clone()), "start.c"));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(new.is_file() && h.state().dialog.is_none());
    assert!(h.state().local_history().versions(&main).is_empty());
    assert_eq!(h.state().local_history().versions(&new).len(), 4);

    // A deleted folder: the file returns from the list together with the folder.
    h.state_mut().dialog = Some(Dialog::Delete(p.join("main")));
    h.run_steps(3);
    button(&mut h, "Delete");
    h.run_steps(3);
    assert!(!new.exists());
    h.get_by_label("File").click();
    h.run_steps(3);
    h.get_by_label_contains("Deleted files…").click();
    wait(&mut h, "list of deleted files", 10, |h| h.query_by_label_contains("main/start.c").is_some());
    assert!(h.query_by_label_contains("main/led.h").is_some());
    // The window changes its size after the list is loaded, and the click is to hit the row in its final place.
    h.run_steps(4);
    shot(&mut h, "history-deleted");
    h.get_by_label_contains("main/start.c").click();
    h.run_steps(4);
    shot(&mut h, "history-deleted-file");
    assert!(h.query_by_label("Content of the deleted file").is_some() && h.query_by_label("theirs").is_some());
    h.get_by_label("Restore this version").click();
    h.run_steps(4);
    assert_eq!(read(&new), "theirs\n");
    assert!(h.state().dialog.is_none() && h.state().doc().unwrap().path == new);
}

/// With a running monitor the reset goes through it, and during flashing it is blocked.
#[cfg(unix)]
#[test]
fn board_is_reset_with_button() {
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    h.state_mut().toasts.clear();
    h.state_mut().project.as_mut().unwrap().port = "/dev/no-such-port".into();
    h.run_steps(3);
    shot(&mut h, "reset");
    // Without the monitor the program opens the port itself and shows the error in a notification.
    h.get_by_label("Reset").click();
    wait(&mut h, "reset error", 10, |h| h.state().toasts.iter().any(|t| t.error && t.text.contains("/dev/no-such-port")));
    assert!(h.state().can_reset());

    let go = t.path().join("continue");
    let code = format!(
        "stty raw -echo; while [ ! -e '{}' ]; do sleep 0.05; done; echo 'Executing action: monitor'; head -c 2 | od -An -tx1; exec sleep 60",
        go.display()
    );
    h.state_mut().start_task(TaskKind::Monitor, "trial", ["sh", "-c", &code].map(str::to_owned).into(), p.clone());
    h.run_steps(3);
    assert!(h.get_by_label("Reset").accesskit_node().is_disabled());
    h.state_mut().toasts.clear();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F9);
    h.run_steps(2);
    std::fs::write(&go, "").unwrap();
    wait(&mut h, "monitor", 10, |h| h.state().task.as_ref().unwrap().term.monitor_started());
    h.run_steps(3);
    h.get_by_label("Reset").click();
    wait(&mut h, "monitor shortcut", 10, |h| h.state().task.as_ref().unwrap().term.text().contains("14 12"));
    h.state_mut().stop_task();
}

/// A substitute Python in place of `esp_idf_size`: the size and the difference after consecutive builds, and then the chart.
#[cfg(unix)]
#[test]
fn program_size_is_shown_after_build() {
    use controller_code_studio::idf::Env;
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let build = p.join("build");
    std::fs::create_dir_all(build.join("partition_table")).unwrap();
    std::fs::write(build.join("project_description.json"), r#"{"project_name": "sample", "app_bin": "sample.bin", "target": "esp32"}"#).unwrap();
    let mut table = vec![0xAA, 0x50, 0, 0, 0, 0, 1, 0, 0, 0, 0x10, 0];
    table.resize(32, 0);
    table.resize(64, 0xFF);
    std::fs::write(build.join("partition_table/partition-table.bin"), table).unwrap();
    std::fs::write(build.join("compile_commands.json"), "[]").unwrap();
    let python = t.path().join("bin/python");
    std::fs::create_dir_all(python.parent().unwrap()).unwrap();
    std::fs::write(&python, "#!/bin/sh\necho '{\"layout\": [{\"name\": \"IRAM\", \"total\": 131072, \"used\": 44247}, {\"name\": \"DRAM\", \"total\": 180736, \"used\": 176000}]}'\n").unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    let path = format!("{}:/usr/bin:/bin", python.parent().unwrap().display());
    h.state_mut().env = Some(Env { vars: vec![("PATH".into(), path)], idf: t.path().into() });
    h.state_mut().size = None;
    let compile = |h: &mut H, bytes: usize| {
        let code = format!("head -c {bytes} /dev/zero > build/sample.bin");
        h.state_mut().start_task(TaskKind::Build, "trial", ["sh", "-c", &code].map(str::to_owned).into(), p.clone());
        wait(h, "size", 10, |h| h.state().size.as_ref().is_some_and(|s| s.now.regions[0].used == bytes as u64));
        h.run_steps(3);
    };
    h.set_size(egui::vec2(1400.0, 820.0));
    compile(&mut h, 524_288);
    assert!(h.query_by_label_contains("Flash 50%").is_some() && h.query_by_label_contains("RAM 97%").is_some());
    assert_eq!(h.state().size.as_ref().unwrap().change("Flash"), None);
    compile(&mut h, 526_336);
    assert!(h.query_by_label_contains("(+2.0 KB)").is_some());
    h.state_mut().toasts.clear();
    h.get_by_label_contains("Flash 50%").click();
    h.run_steps(4);
    shot(&mut h, "size");
    assert!(h.query_by_label("514.0 KB / 1.00 MB (50%)").is_some() && h.query_by_label("+2.0 KB").is_some());
    assert!(h.query_by_label("IRAM").is_some());
    h.key_press(Key::Escape);
    h.state_mut().settings.dark = false;
    controller_code_studio::ui::apply_theme(&h.ctx.clone(), false);
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.run_steps(5);
    shot(&mut h, "size-narrow");
    let (size, saved) = (h.get_by_label_contains("Flash 50%").rect(), h.get_by_label("Saved").rect());
    assert!(size.right() < saved.left(), "{size:?} {saved:?}");

    // The program may also shrink, and after it is deleted the size disappears.
    compile(&mut h, 525_312);
    assert_eq!(h.state().size.as_ref().unwrap().change("Flash"), Some(-1024));
    h.state_mut().start_task(TaskKind::Other, "trial", ["rm", "build/sample.bin"].map(str::to_owned).into(), p.clone());
    wait(&mut h, "no size", 10, |h| h.state().size.is_none());
}

/// The time, the level and tag filter and log recording work on an open monitor.
#[cfg(unix)]
#[test]
fn monitor_filters_and_saves_log() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    h.state_mut().toasts.clear();
    let go = t.path().join("continue");
    let code = format!(
        "echo build; echo 'Executing action: monitor'; printf '\\033[0;32mI (10) main: start\\033[0m\\n\\033[0;31mE (20) wifi: no network\\033[0m\\nprintf without level\\n\\033[0;33mW (30) wifi: retrying\\033[0m\\nD (32) main: details\\nV (35) main: more details\\n'; while [ ! -e '{}' ]; do sleep 0.05; done; echo 'I (40) main: end'; exec sleep 60",
        go.display()
    );
    let start = |h: &mut H| h.state_mut().start_task(TaskKind::Monitor, "trial", ["sh", "-c", &code].map(str::to_owned).into(), p.clone());
    let text = |h: &H| h.state().task.as_ref().unwrap().term.text();
    start(&mut h);
    wait(&mut h, "log", 10, |h| text(h).contains("retrying"));
    h.run_steps(3);
    let all = text(&h);
    shot(&mut h, "monitor-log");
    // The level buttons are equal squares in a fixed order.
    let mut right = 0.0;
    for letter in ["I", "W", "E", "D", "V"] {
        let rect = h.get_by_label(letter).rect();
        assert!((rect.size() - egui::vec2(22.0, 22.0)).length() < 0.1 && rect.left() > right, "{letter}: {rect:?}");
        right = rect.right();
    }

    // The level: lines without a level stay, and after it is turned on again everything returns.
    h.get_by_role_and_label(egui::accesskit::Role::Button, "I").click();
    h.run_steps(3);
    assert!(!text(&h).contains("start") && text(&h).contains("no network") && text(&h).contains("printf without level"), "{}", text(&h));
    shot(&mut h, "monitor-levels");
    h.get_by_label("Light theme").click();
    h.run_steps(4);
    shot(&mut h, "monitor-levels-light");
    h.get_by_label("Dark theme").click();
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "I").click();
    h.run_steps(3);
    assert_eq!(text(&h), all);

    // The tag typed in the field.
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Tag").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Tag").type_text("WiFi");
    h.run_steps(3);
    assert!(text(&h).contains("build") && text(&h).contains("retrying"));
    assert!(!text(&h).contains("start") && !text(&h).contains("printf"), "{}", text(&h));

    h.get_by_label("Time").click();
    h.run_steps(3);
    assert!(h.state().settings.monitor_time);
    let line = text(&h).lines().find(|l| l.contains("no network")).unwrap().to_owned();
    assert!(line.as_bytes()[2] == b':' && line.find("E (20)") == Some(13), "{line}");
    shot(&mut h, "monitor-filter");

    // The recording covers the whole log, and new lines are appended.
    let file = p.join("monitor.log");
    std::fs::write(&file, "previous log\n").unwrap();
    h.state_mut().save_log(file.clone());
    h.run_steps(3);
    assert!(h.query_by_label("Save log").is_none());
    let (tag, stop) = (h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Tag").rect(), h.get_by_label("Stop saving").rect());
    assert!(tag.right() < stop.left() && tag.width() > 80.0, "{tag:?} {stop:?}");
    std::fs::write(&go, "").unwrap();
    wait(&mut h, "new line", 10, |_| read(&file).contains("end"));
    assert!(!text(&h).contains("end"));
    let saved = read(&file);
    assert_eq!(saved.lines().count(), 7, "{saved}");
    assert!(saved.contains("  I (10) main: start\n") && !saved.contains('\x1b') && !saved.contains("build"));
    assert!(h.state().local_history().versions(&file).iter().any(|v| v.text().as_deref() == Some("previous log\n")));
    h.get_by_label("Stop saving").click();
    wait(&mut h, "end of recording", 10, |h| h.state().toasts.iter().any(|t| !t.error && t.text.contains("monitor.log")));
    assert!(h.query_by_label("Save log").is_some());

    // A failed write restores the button right away.
    h.state_mut().save_log(t.path().join("missing/monitor.log"));
    wait(&mut h, "write error", 10, |h| h.state().toasts.iter().any(|t| t.error));
    assert!(h.state().monitor_log().unwrap().saving().is_none());

    // The smallest window fits the whole bar.
    h.state_mut().toasts.clear();
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.run_steps(5);
    shot(&mut h, "monitor-narrow");
    let (tag, save) = (h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Tag").rect(), h.get_by_label("Save log").rect());
    assert!(tag.right() < save.left(), "{tag:?} {save:?}");
    // The toolbar has a button with the same text.
    let stops = |h: &H| h.get_all_by_label("Stop").count();
    let (stop, clear) = (h.get_all_by_label("Stop").last().unwrap().rect(), h.get_by_label("Clear").rect());
    assert!(stop.right() < clear.left() && clear.left() - stop.right() < 20.0 && stop.top() == clear.top(), "{stop:?} {clear:?}");
    let tabs = ["Console", "CMake", "Terminal", "Problems", "Symbols"].map(|l| h.get_by_role_and_label(egui::accesskit::Role::Button, l).rect().right());
    assert!(tabs.iter().all(|t| *t <= stop.left()), "{tabs:?} {stop:?}");

    // The filter stays after the monitor is started again, and “Clear” also removes the remembered lines.
    let first = h.state().task.as_ref().unwrap().term.started;
    start(&mut h);
    wait(&mut h, "second monitor", 10, |h| h.state().task.as_ref().unwrap().term.started != first && text(h).contains("retrying"));
    assert!(!text(&h).contains("start"));
    h.get_by_label("Clear").click();
    h.run_steps(3);
    h.state_mut().monitor = Default::default();
    h.run_steps(3);
    assert!(!text(&h).contains("retrying"), "{}", text(&h));

    // The button ends the monitor and gives way to “Resume”, and the text stays.
    start(&mut h);
    wait(&mut h, "third monitor", 10, |h| text(h).contains("retrying") && stops(h) == 2);
    h.get_all_by_label("Stop").last().unwrap().click();
    wait(&mut h, "end of the monitor", 10, |h| !h.state().task_running());
    h.run_steps(3);
    assert!(stops(&h) == 1 && h.query_by_label("Abort").is_none() && text(&h).contains("retrying"));
    let (resume, clear) = (h.get_by_label("Resume").rect(), h.get_by_label("Clear").rect());
    assert!((resume.right() - stop.right()).abs() < 1.0 && resume.top() == clear.top(), "{resume:?} {stop:?}");
    shot(&mut h, "monitor-resume");
}

/// The partition table window: a ready-made ESP-IDF table, errors shown live and saving to `partitions.csv` and `sdkconfig`.
#[test]
fn partition_editor_checks_and_saves() {
    use controller_code_studio::{dialogs::Dialog, idf::Env};
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let tables = t.path().join("idf/components/partition_table");
    std::fs::create_dir_all(&tables).unwrap();
    let single = "# Name,   Type, SubType, Offset,  Size, Flags\nnvs,      data, nvs,     ,        0x6000,\nphy_init, data, phy,     ,        0x1000,\nfactory,  app,  factory, ,        1M,\n";
    std::fs::write(tables.join("partitions_singleapp.csv"), single).unwrap();
    let ota = "nvs, data, nvs, , 0x4000,\notadata, data, ota, , 0x2000,\nphy_init, data, phy, , 0x1000,\nfactory, app, factory, , 1M,\nota_0, app, ota_0, , 1M,\nota_1, app, ota_1, , 1M,\n";
    std::fs::write(tables.join("partitions_two_ota.csv"), ota).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 20, |h| !h.state().env_loading);
    h.state_mut().toasts.clear();
    h.state_mut().env = Some(Env { vars: vec![], idf: t.path().join("idf") });
    // Without a configuration it is not known how much flash there is.
    h.state_mut().partitions_dialog();
    assert!(h.state().dialog.is_none() && h.state().toasts.iter().any(|t| t.error && t.text.contains("sdkconfig")));
    let config = "CONFIG_ESPTOOLPY_FLASHSIZE_2MB=y\n# CONFIG_ESPTOOLPY_FLASHSIZE_4MB is not set\nCONFIG_ESPTOOLPY_FLASHSIZE=\"2MB\"\nCONFIG_PARTITION_TABLE_SINGLE_APP=y\n# CONFIG_PARTITION_TABLE_CUSTOM is not set\nCONFIG_PARTITION_TABLE_CUSTOM_FILENAME=\"partitions.csv\"\nCONFIG_PARTITION_TABLE_FILENAME=\"partitions_singleapp.csv\"\nCONFIG_PARTITION_TABLE_OFFSET=0x8000\n";
    std::fs::write(p.join("sdkconfig"), config).unwrap();
    h.state_mut().toasts.clear();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Project").click();
    h.run_steps(3);
    h.get_by_label_contains("Partition table").click();
    h.run_steps(4);
    assert!(h.query_by_label_contains("partitions_singleapp.csv").is_some());
    assert!(h.query_by_label("No errors.").is_some() && h.query_by_label("0x10000 · 1.00 MB").is_some());
    shot(&mut h, "partitions");
    for (head, field) in [("Name", "Name 1"), ("Offset", "Offset 1"), ("Size", "Size 1")] {
        let (head, field) = (h.get_by_label(head).rect(), h.get_by_label(field).rect());
        assert!((head.left() - field.left()).abs() < 2.0 && field.width() > 60.0, "{head:?} {field:?}");
    }

    // Two OTA programs do not fit in 2 MB, so saving is blocked until the size is changed.
    h.get_by_label("Templates").click();
    h.run_steps(3);
    h.get_by_label("partitions_two_ota.csv").click();
    h.run_steps(4);
    assert!(h.query_by_label_contains("ota_1: does not fit").is_some());
    assert!(h.get_by_label("Save").accesskit_node().is_disabled());
    shot(&mut h, "partitions-error");
    let editor = |h: &mut H, f: &dyn Fn(&mut controller_code_studio::partitions::Editor)| {
        let Some(Dialog::Partitions(w)) = &mut h.state_mut().dialog else { panic!("no window") };
        f(w);
        h.run_steps(3);
    };
    editor(&mut h, &|w| w.config.flash = 4 << 20);
    assert!(!h.get_by_label("Save").accesskit_node().is_disabled());

    // A new row from the table fields and the removal of another one.
    h.get_by_label("Add partition").click();
    h.run_steps(4);
    assert!(h.get_by_label("Name 7").is_focused());
    h.get_by_label("Size 7").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label("Size 7").type_text("bad");
    h.run_steps(3);
    assert!(h.query_by_label_contains("part1: “bad” is not a number").is_some());
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label("Size 7").type_text("64K");
    h.run_steps(3);
    // In the smallest window everything fits.
    h.set_size(controller_code_studio::ui::MIN_WINDOW_SIZE.into());
    h.run_steps(5);
    shot(&mut h, "partitions-narrow");
    let (save, min) = (h.get_by_label("Save").rect(), controller_code_studio::ui::MIN_WINDOW_SIZE);
    assert!(save.bottom() < min[1] && h.get_by_label("Size 7").rect().right() < min[0], "{save:?}");
    h.get_by_label("Save").click();
    h.run_steps(4);
    assert!(h.state().dialog.is_none(), "{:?}", h.state().toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
    assert_eq!(read(p.join("partitions.csv")), format!("{ota}part1, data, nvs, , 64K,\n"));
    let saved = read(p.join("sdkconfig"));
    assert!(saved.contains("CONFIG_PARTITION_TABLE_CUSTOM=y") && saved.contains("CONFIG_ESPTOOLPY_FLASHSIZE=\"4MB\""), "{saved}");
    let old = h.state().local_history().versions(&p.join("sdkconfig"));
    assert!(old.iter().any(|v| v.text().as_deref() == Some(config)));

    // A file open in the editor: the window takes its unsaved text, and saving changes both copies.
    h.set_size(controller_code_studio::ui::WINDOW_SIZE.into());
    let file = std::fs::canonicalize(p.join("partitions.csv")).unwrap();
    assert!(h.state_mut().open_file(&file));
    let i = h.state().active;
    h.state_mut().settings.autosave = false;
    h.state_mut().docs[i].set_text("# mine\nfactory, app, factory, , 1M,\n".into());
    h.run_steps(3);
    h.state_mut().partitions_dialog();
    h.run_steps(3);
    assert!(h.query_by_label_contains("The project uses the built-in").is_none());
    editor(&mut h, &|w| w.table.rows[0].fields[4] = "2M".into());
    h.get_by_label("Save").click();
    h.run_steps(4);
    assert_eq!(read(&file), "# mine\nfactory, app, factory, , 2M,\n");
    assert_eq!(h.state().docs[i].text, read(&file));
}

/// Our rules and `gen_esp32part.py` from ESP-IDF agree on errors and partition positions.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_partition_rules_match() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    let p = t.path().join("sample");
    sample(&p);
    assert!(h.state_mut().open_project(&p));
    wait(&mut h, "environment", 60, |h| h.state().env.is_some());
    compare_partition_rules(&h.state().env.clone().unwrap(), "");
}

/// Compares our checking of partition tables with the script from the SDK.
fn compare_partition_rules(env: &Env, options: &str) {
    use controller_code_studio::partitions::{Config, Table, check};
    let t = tempfile::tempdir().unwrap();
    let config = Config::parse(&format!("CONFIG_ESPTOOLPY_FLASHSIZE=\"4MB\"\nCONFIG_PARTITION_TABLE_OFFSET=0x8000\n{options}"));
    let dir = env.idf.join("components/partition_table");
    let mut cases: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path())
        .filter(|f| f.extension().is_some_and(|e| e == "csv") && !f.to_string_lossy().contains("tee")).map(read).collect();
    assert!(cases.len() > 2);
    cases.extend([
        "a,app,factory,,1M\na,data,nvs,,0x6000", "a,app,factory,,5M", "a,app,factory,0x11000,1M", "a,app,factory,0x8000,1M",
        "a,app,factory,0x10000,1M\nb,data,nvs,0x20000,0x6000", "a,app,factory,,1000", "a,app,,,1M", "a,app,factory,,", "a,xyz,factory,,1M",
        "a,app,factory,,1M,fast", "a,app,factory,,1M,encrypted:readonly", "a,data,nvs,,0x2000", "a,data,nvs,,0x2000,readonly", "a,data,ota,,0x3000",
        "a,data,ota,,0x2000\nb,data,ota,,0x2000", "a,data,coredump,,64K,readonly", "a,data,,,100\nb,data,fat,,4K", "a,0x40,1,,4K", 
        "a,app,factory,,-0x200000\nb,data,spiffs,,-4M", "a,data,fat,0x9001,4K", "a,data,fat,,010", "a,app,test,0x20000,1m\nb,data,fat,0x9000,4k", "a,data,fat,,0",
        "a, app, 0x10, , 0b1000000000000", "a,partition_table,ota,,\nb,data,fat,,4K", "a,data,0x100,,4K", "a,255,1,,4K",
        "a,app,factory,0x11000,1M", "a,data,littlefs,,64K",
    ].map(str::to_owned));
    if !options.is_empty() {
        // ESP-IDF lets components add names of subtypes, and its script needs the bootloader offset for the bootloader type.
        cases.extend(["a,app,own,,1M", "a,bootloader,primary,,", "a,2,0,,4K", "a,2,ota,,4K", "a,data,nvs,,0x6000,readonly"].map(str::to_owned));
    }
    let csv = t.path().join("t.csv");
    let mut different = vec![];
    for case in &cases {
        std::fs::write(&csv, case).unwrap();
        let (bin, python) = (t.path().join("t.bin"), env.find("python").unwrap());
        let _ = std::fs::remove_file(&bin);
        let out = std::process::Command::new(python).arg(dir.join("gen_esp32part.py")).args(["--flash-size", "4MB", "--offset", "0x8000"])
            .arg(&csv).arg(&bin).envs(env.vars.iter().map(|(k, v)| (k, v))).output().unwrap();
        let theirs: Option<Vec<(u64, u64)>> = out.status.success().then(|| {
            let word = |b: &[u8]| u64::from(u32::from_le_bytes(b.try_into().unwrap()));
            read_bytes(&bin).chunks(32).take_while(|e| e[..2] == [0xAA, 0x50]).map(|e| (word(&e[4..8]), word(&e[8..12]))).collect()
        });
        let c = check(&Table::parse(case).rows, &config, None);
        let ours = c.ok().then(|| c.places.iter().map(|p| p.unwrap_or_default()).collect());
        if ours != theirs {
            different.push(format!("{case}\n  ours {ours:?} {:?}\n  ESP-IDF {theirs:?} {}", c.problems, String::from_utf8_lossy(&out.stderr)));
        }
    }
    assert!(different.is_empty(), "{}", different.join("\n\n"));
}

fn read_bytes(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

/// A table saved in the window gets into `partition-table.bin` of a real project.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_partition_editor_is_used_by_build() {
    use controller_code_studio::dialogs::Dialog;
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "partitions", "Empty C project");
    wait(&mut h, "configuration", 300, |h| h.state().configured() && !h.state().task_running());
    h.run_steps(3);
    h.state_mut().partitions_dialog();
    {
        let Some(Dialog::Partitions(w)) = &mut h.state_mut().dialog else { panic!("no window") };
        w.config.flash = 8 << 20;
        let factory = w.table.rows.iter_mut().find(|r| r.fields[0] == "factory").unwrap();
        factory.fields[4] = "5M".into();
    }
    h.run_steps(3);
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    h.state_mut().idf(TaskKind::Build, "table", &["partition-table"]);
    wait(&mut h, "table", 300, |h| !h.state().task_running());
    let term = &h.state().task.as_ref().unwrap().term;
    assert_eq!(term.exit_code(), Some(0), "{}", term.text());
    let dir = h.state().dir();
    let table = read_bytes(&dir.join("build/partition_table/partition-table.bin"));
    assert!(table.chunks(32).any(|e| e[..2] == [0xAA, 0x50] && e[2] == 0 && e[8..12] == (5u32 << 20).to_le_bytes()));
    let config = read(dir.join("sdkconfig"));
    assert!(config.contains("CONFIG_PARTITION_TABLE_CUSTOM=y") && config.contains("CONFIG_ESPTOOLPY_FLASHSIZE=\"8MB\""));
}

fn click(h: &mut H, name: &str, n: usize) {
    let pos = h.query_all_by_label(name).nth(n).unwrap().rect().center();
    h.hover_at(pos);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.run_steps(2);
}

/// The signs at the line numbers fold blocks, and the cursor skips hidden text.
#[test]
fn blocks_fold_with_signs() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    let text = "int a;\nvoid f(void) {\n    if (a) {\n        a = 1;\n    }\n    żółw();\n}\nint b;\n";
    h.state_mut().docs[0].set_text(text.into());
    h.run_steps(3);
    // A block is unfolded by the sign at the line number and by the ellipsis after the brace.
    let folded = |h: &H| h.query_all_by_label("Unfold block").count() / 2;
    assert_eq!((h.query_all_by_label("Fold block").count(), folded(&h)), (2, 0));
    // The cursor from the text being hidden goes to the end of the line with the brace, and the editor keeps the focus.
    cursor_at(&mut h, "a = 1");
    click(&mut h, "Fold block", 0);
    assert_eq!((h.query_all_by_label("Fold block").count(), folded(&h)), (0, 1));
    assert!(marked(&h).contains("void f(void) {|\n"), "{}", marked(&h));
    shot(&mut h, "folded-block");
    for (key, place) in [
        (Key::ArrowDown, "    żółw();\n}|\n"), (Key::ArrowDown, "int b;|\n"), (Key::ArrowUp, "\n}|\n"), (Key::ArrowUp, "\nv|oid f"),
        (Key::End, "void f(void) {|\n"), (Key::ArrowRight, "\n|}\n"), (Key::ArrowLeft, "void f(void) {|\n"),
    ] {
        h.key_press(key);
        h.run_steps(3);
        assert!(marked(&h).contains(place), "{key:?}: {}", marked(&h));
        assert_eq!(folded(&h), 1, "{key:?}");
    }
    // A selection covers hidden text too.
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::CTRL, Key::A);
    h.run_steps(3);
    shot(&mut h, "folded-selected");
    h.event(egui::Event::Copy);
    h.step();
    let copied = h.output().platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == text));
    assert!(copied && folded(&h) == 1);
    cursor_at(&mut h, "int a");
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    h.run_steps(3);
    shot(&mut h, "folded-selected-part");
    assert_eq!(folded(&h), 1);
    // Typing above a block does not unfold it, and a jump to a hidden place does.
    cursor_at(&mut h, "int a");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(folded(&h), 1);
    cursor_at(&mut h, "żółw");
    assert_eq!(folded(&h), 0);
    // Enter after the brace of a folded block types inside, so it unfolds the block.
    click(&mut h, "Fold block", 0);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(folded(&h), 0);
    assert!(marked(&h).contains("{\n    |\n    if (a)"), "{}", marked(&h));
    // Deleting the line with the brace must not leave an invisible rest.
    click(&mut h, "Fold block", 0);
    h.key_press_modifiers(CTRL, Key::Z);
    h.run_steps(3);
    let docs = &h.state().docs[0];
    assert!(docs.blocks.hiding(docs.cursor).is_none());
}

/// Class functions have signs that lead to the definition and the declaration, also without clangd.
#[test]
fn class_functions_have_signs() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    std::fs::write(p.join("main/lamp.hpp"), "class Base {\npublic:\n    virtual ~Base();\n    virtual void show() = 0;\n};\n\nclass Lamp : public Base {\npublic:\n    Lamp();\n    void show() override;\n    void blink(int n) {\n        if (n) {\n            while (n) {\n                switch (n) {\n                case 1: {\n                    { n--; }\n                }\n                }\n            }\n        }\n    }\n};\n").unwrap();
    std::fs::write(p.join("main/lamp.cpp"), "#include \"lamp.hpp\"\n\nLamp::Lamp()\n{\n}\n\nvoid Lamp::show()\n{\n}\n").unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(3);
    let (plain, over) = ("Class function: go to definition or declaration", "Overrides a base class function: go to it");
    assert!(h.query_by_label(plain).is_none());
    h.state_mut().open_file(&p.join("main/lamp.hpp"));
    h.run_steps(3);
    shot(&mut h, "class-functions");
    assert_eq!(h.query_all_by_label(plain).count(), 2);
    assert_eq!(h.query_all_by_label(over).count(), 1);
    assert_eq!(h.query_all_by_label("Virtual function: go to definition or declaration").count(), 2);
    click(&mut h, over, 0);
    wait(&mut h, "definition", 20, |h| h.state().doc().unwrap().path.ends_with("lamp.cpp"));
    h.run_steps(3);
    assert!(marked(&h).contains("Lamp::show|()"), "{}", marked(&h));
    assert_eq!(h.query_all_by_label(plain).count(), 2);
    shot(&mut h, "class-functions-cpp");
    h.state_mut().settings.dark = false;
    controller_code_studio::ui::apply_theme(&h.ctx, false);
    h.state_mut().open_file(&p.join("main/lamp.hpp"));
    h.run_steps(3);
    shot(&mut h, "class-functions-light");
}

/// The sign at `override` leads to the base class function according to clangd.
#[test]
#[ignore = "requires ESP-IDF"]
fn idf_override_leads_to_the_base_class() {
    let t = tempfile::tempdir().unwrap();
    let mut h = harness(&t.path().join("cfg"));
    create_with_wizard(&mut h, t.path(), "classes", "Empty C++ project");
    let code = "class Other { public: void show() {} };\nclass Base {\npublic:\n    virtual void show() = 0;\n};\nclass Lamp : public Base {\npublic:\n    void show() override { }\n};\nextern \"C\" void app_main(void)\n{\n    Lamp l;\n    l.show();\n    unknown_name();\n}\n";
    h.state_mut().docs[0].set_text(code.into());
    wait(&mut h, "diagnostics", 60, |h| !h.state().docs[0].diagnostics.is_empty());
    click(&mut h, "Overrides a base class function: go to it", 0);
    wait(&mut h, "base function", 30, |h| h.state().lookup.as_ref().is_some_and(|l| l.done));
    h.run_steps(5);
    assert!(marked(&h).contains("virtual void show|() = 0"), "{}", marked(&h));
}

/// A brace typed in an indented line at the very end of the file reduces the indentation and does not crash the program.
#[test]
fn closing_brace_at_the_end_of_file() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().settings.style.auto_close = false;
    let text = "void f() {\n    ";
    h.state_mut().docs[0].set_text(text.into());
    h.state_mut().docs[0].goto(text.len()..text.len());
    h.run_steps(3);
    h.event(egui::Event::Text("}".into()));
    h.run_steps(3);
    assert_eq!(marked(&h), "void f() {\n}|");
}

/// Random keys, jumps and folding: the cursor never stays in hidden text, and the program keeps working.
#[test]
fn random_editing_with_folded_blocks() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let base = "class A {\npublic:\n    void f(int a) {\n        if (a) {\n            żółw();\n        } else {\n            b();\n        }\n    }\n    int x;\n};\n\nvoid A::g()\n{\n    while (1) {\n        c();\n    }\n}\nint z[] = {\n    1,\n    2,\n};\n";
    std::fs::write(p.join("main/a.cpp"), base).unwrap();
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.state_mut().settings.autosave = false;
    assert!(h.state_mut().open_file(&p.join("main/a.cpp")));
    h.run_steps(3);
    let i = h.state().active;
    let steps: usize = std::env::var("CCS_RANDOM_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(400);
    let mut seed = 12345u64;
    // A fixed sequence of numbers (xorshift), so that an error can be reproduced.
    let mut random = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let keys = [
        Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight, Key::Home, Key::End, Key::Enter, Key::Backspace, Key::Delete, Key::Tab, Key::PageDown,
    ];
    let commands = [Key::Z, Key::Y, Key::A, Key::D, Key::ArrowRight, Key::End, Key::Home];
    for step in 0..steps {
        if step % 150 == 0 {
            h.state_mut().docs[i].set_text(base.into());
            h.run_steps(2);
            cursor_at(&mut h, "int x");
        }
        match random(10) {
            0..=2 => {
                let name = if random(3) > 0 { "Fold block" } else { "Unfold block" };
                // A sign scrolled under the tabs is not visible, and a click would hit a tab.
                let top = h.query_all_by_label_contains("a.cpp").map(|n| n.rect()).find(|r| r.left() > 200.0).unwrap().bottom() + 4.0;
                let seen: Vec<_> = h.query_all_by_label(name).enumerate().filter(|(_, n)| n.rect().top() >= top).map(|(n, _)| n).collect();
                if !seen.is_empty() {
                    click(&mut h, name, seen[random(seen.len())]);
                }
            }
            3..=6 => h.key_press_modifiers(if random(4) == 0 { Modifiers::SHIFT } else { Modifiers::NONE }, keys[random(keys.len())]),
            7 => h.event(egui::Event::Text(["{", "}", "ż", "a"][random(4)].into())),
            8 => h.key_press_modifiers(Modifiers::COMMAND | Modifiers::CTRL, commands[random(commands.len())]),
            _ => {
                let lines = h.state().docs[i].text.matches('\n').count().max(1);
                h.state_mut().docs[i].goto_line(random(lines), 0);
            }
        }
        h.run_steps(3);
        assert_eq!(h.state().active, i, "step {step}");
        let d = &h.state().docs[i];
        assert!(d.blocks.hiding(d.cursor).is_none(), "step {step}: {}", marked(&h));
    }
}

// ---------------------------------------------------------------- ESP8266

/// A program with a fake ESP8266_RTOS_SDK: enough for the interface, without a compiler.
fn with_fake_esp8266(t: &Path) -> H {
    let sdk = t.join("esp/ESP8266_RTOS_SDK");
    for (file, text) in [("tools/idf.py", ""), ("components/esp8266/x.h", ""), ("version.txt", "v3.4-test"), ("export.sh", "export IDF_PATH=x\n")] {
        let file = sdk.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let cfg = t.join("cfg");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("settings.json"), serde_json::json!({"language": "en", "idf_roots": [t.join("esp")], "default_esp8266": sdk}).to_string()).unwrap();
    let mut h = harness(&cfg);
    wait(&mut h, "installations", 20, |h| h.state().default_installation(Family::Esp8266).is_some());
    h
}

#[test]
fn esp8266_is_next_to_esp32() {
    use controller_code_studio::{dialogs::Dialog, project::Project};
    use egui_kittest::kittest::NodeT;
    let t = tempfile::tempdir().unwrap();
    let mut h = with_fake_esp8266(t.path());
    h.get_by_label_contains("Tools").click();
    h.run_steps(5);
    shot(&mut h, "esp8266-tools");
    h.get_by_label("ESP8266").click();
    h.run_steps(5);
    // The default folder may already contain an installation on this computer.
    if let Some(Dialog::Idf(m)) = &mut h.state_mut().dialog {
        m.root = t.path().join("free").display().to_string();
    }
    h.run_steps(3);
    assert!(h.query_by_label("v3.4-test").is_some() && h.query_by_label("Install").is_some());
    shot(&mut h, "esp8266-versions");
    h.state_mut().dialog = None;

    for (kind, name, board) in [("Empty C project", "first", "D1 mini · 4 MB"), ("Empty C++ project", "second", "ESP-01S · 1 MB")] {
        h.state_mut().new_project(Family::Esp8266);
        h.run_steps(4);
        h.get_by_label(kind).click();
        if let Some(Dialog::NewProject(n)) = &mut h.state_mut().dialog {
            n.name = name.into();
            n.parent = t.path().display().to_string();
        }
        h.run_steps(2);
        if name == "second" {
            h.get_by_label("Board").click();
            h.run_steps(3);
            h.get_by_label(board).click();
            h.run_steps(3);
        }
        shot(&mut h, &format!("esp8266-new-{name}"));
        // The board is above the SDK, like in AVR projects.
        let top = |h: &H, label: &str| h.query_all_by_label(label).next().unwrap().rect().top();
        assert!(top(&h, "Board") < top(&h, "ESP8266 SDK"));
        h.get_by_label("Create project").click();
        h.run_steps(3);
        let p = h.state().project.clone().unwrap();
        assert_eq!((p.name.as_str(), p.family()), (name, Family::Esp8266));
        let mb = if name == "first" { 4 } else { 1 };
        assert_eq!(read(p.dir().join("sdkconfig.defaults")), format!("CONFIG_ESPTOOLPY_FLASHSIZE_{mb}MB=y\n"));
        assert_eq!(h.state().settings.recent[0].target, "esp8266");
        h.state_mut().stop_task();
    }
    wait(&mut h, "environment", 30, |h| !h.state().env_loading && !h.state().task_running());
    h.state_mut().dialog = None;
    h.state_mut().toasts.clear();
    h.run_steps(3);
    // The debugger cannot work with this chip, and commands unknown to the SDK are not in the menu.
    assert!(h.get_all_by_label_contains("Debug").any(|n| n.accesskit_node().is_disabled()));
    shot(&mut h, "esp8266-project");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Project").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Flash part").is_some() && h.query_by_label_contains("Export").is_none());
    shot(&mut h, "esp8266-menu");
    h.key_press(Key::Escape);
    h.run_steps(3);

    for size in [controller_code_studio::ui::MIN_WINDOW_SIZE, [1400.0, 900.0]] {
        h.set_size(size.into());
        h.state_mut().settings_dialog();
        h.run_steps(4);
        h.get_by_label("Editor").click();
        h.run_steps(3);
        let page = h.query_all_by_label("ESP8266").last().expect("the page on the list");
        page.click();
        h.run_steps(3);
        assert!(h.query_by_label("v3.4-test").is_some());
        shot(&mut h, &format!("esp8266-settings-{}", size[0]));
        h.state_mut().dialog = None;
        h.run_steps(2);
    }

    // Moving the project to a chip with another SDK: the configuration starts again.
    let dir = h.state().dir();
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::write(dir.join("build/CMakeCache.txt"), "").unwrap();
    std::fs::write(dir.join("sdkconfig"), "CONFIG_IDF_TARGET=\"esp8266\"\n").unwrap();
    h.state_mut().set_target("esp32s3");
    assert!(!dir.join("sdkconfig").exists() && dir.join("sdkconfig.old").is_file() && !dir.join("build/CMakeCache.txt").exists());
    assert_eq!(Project::open(&dir).unwrap().family(), Family::Esp32);
    h.state_mut().stop_task();
}

/// The folder with ESP8266_RTOS_SDK installed by the program: the variable `CCS_ESP8266` or the default one.
fn esp8266_root() -> PathBuf {
    std::env::var_os("CCS_ESP8266").map_or_else(controller_code_studio::esp8266::default_root, PathBuf::from)
}

fn with_esp8266(t: &Path, name: &str, kind: &str) -> H {
    use controller_code_studio::dialogs::Dialog;
    let cfg = t.join("cfg");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("settings.json"), serde_json::json!({"language": "en", "idf_roots": [esp8266_root()]}).to_string()).unwrap();
    let mut h = harness(&cfg);
    wait(&mut h, "installations", 20, |h| h.state().default_installation(Family::Esp8266).is_some());
    h.state_mut().new_project(Family::Esp8266);
    h.run_steps(4);
    h.get_by_label(kind).click();
    if let Some(Dialog::NewProject(n)) = &mut h.state_mut().dialog {
        n.name = name.into();
        n.parent = t.display().to_string();
    }
    h.run_steps(2);
    h.get_by_label("Create project").click();
    h.run_steps(2);
    wait(&mut h, "configuration", 300, |h| h.state().configured() && !h.state().task_running());
    assert!(read(h.state().dir().join("sdkconfig")).contains("CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y"));
    wait(&mut h, "clangd", 30, |h| h.state().lsp.is_some());
    h
}

fn finish_task(h: &mut H, what: &str) {
    wait(h, what, 400, |h| !h.state().task_running());
    let term = &h.state().task.as_ref().unwrap().term;
    assert_eq!(term.exit_code(), Some(0), "{what}: {}", term.text());
}

fn esp8266_builds(name: &str, kind: &str) {
    let t = tempfile::tempdir().unwrap();
    let mut h = with_esp8266(t.path(), name, kind);
    // clangd reports an unknown function, so it understands this compiler.
    let good = h.state().docs[0].text.clone();
    h.state_mut().docs[0].set_text(good.replace("(void)\n{\n", "(void)\n{\n    missing_function();\n"));
    wait(&mut h, "analysis", 40, |h| h.state().docs[0].diagnostics.iter().any(|d| d.message.contains("missing_function")));
    assert_eq!(h.state().docs[0].diagnostics.len(), 1, "{:?}", h.state().docs[0].diagnostics);
    h.state_mut().docs[0].set_text(good);
    h.key_press(Key::F7);
    h.run_steps(2);
    finish_task(&mut h, "building");
    assert!(h.state().dir().join(format!("build/{name}.bin")).is_file());
    wait(&mut h, "program size", 20, |h| h.state().size.is_some());
    let size = &h.state().size.as_ref().unwrap().now;
    assert_eq!(size.regions.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Flash", "DRAM", "IRAM"]);
    assert!(size.regions.iter().all(|r| r.used > 0 && r.used < r.total), "{size:?}");
    h.run_steps(3);
    shot(&mut h, &format!("esp8266-{name}"));
    let build = h.state().dir().join("build");
    files_suit_only(&mut h, &[build.join(format!("{name}.bin")), build.join("bootloader/bootloader.bin")], "esp8266");

    if kind.contains("C++") {
        return;
    }
    for command in ["app", "bootloader", "partition-table", "size", "size-components", "size-files"] {
        h.state_mut().idf(TaskKind::Other, command, &[command]);
        finish_task(&mut h, command);
    }
    // Release mode and the monitor speed go to `sdkconfig`, and a new component is built.
    controller_code_studio::project::set_release_in_args(&mut h.state_mut().project.as_mut().unwrap().idf_args, true);
    let dir = h.state().dir();
    controller_code_studio::esp8266::create_component(&dir.join("components"), "my-led", Family::Esp8266).unwrap();
    controller_code_studio::esp8266::set_monitor_baud(&dir, 115_200).unwrap();
    h.state_mut().idf(TaskKind::Build, "build", &["reconfigure", "build"]);
    finish_task(&mut h, "release");
    let config = read(dir.join("sdkconfig"));
    assert!(config.contains("CONFIG_ESPTOOLPY_MONITOR_BAUD=115200\n") && config.contains("CONFIG_COMPILER_OPTIMIZATION_LEVEL_RELEASE=y\n"));
    let db = read(dir.join("build/compile_commands.json"));
    let line = db.lines().find(|l| l.contains("\"command\"") && l.contains("main/main.c")).unwrap();
    assert_eq!(line.split_whitespace().rfind(|w| w.starts_with("-O")), Some("-Os"), "{line}");
    assert!(db.contains("my-led.c"));
    // With `NDEBUG` the SDK would lose the calls inside `assert`, and with them `app_main`.
    assert!(!db.contains("NDEBUG"));
    let map = read(dir.join(format!("build/{name}.map")));
    let linked = map.split("Linker script and memory map").nth(1).unwrap();
    assert!(linked.lines().any(|l| l.trim_end().ends_with(" app_main")), "app_main is not in the program");
}

#[test]
#[ignore = "requires ESP8266_RTOS_SDK"]
fn esp8266_c_project_builds() {
    esp8266_builds("plain", "Empty C project");
}

#[test]
#[ignore = "requires ESP8266_RTOS_SDK"]
fn esp8266_cpp_project_builds() {
    esp8266_builds("plus", "Empty C++ project");
}

#[test]
#[ignore = "requires ESP8266_RTOS_SDK"]
fn esp8266_templates_compile() {
    let t = tempfile::tempdir().unwrap();
    let h = with_esp8266(t.path(), "templates", "Empty C++ project");
    build_templates(h, Family::Esp8266);
}

#[test]
#[ignore = "requires ESP8266_RTOS_SDK"]
fn esp8266_partition_rules_match_and_menuconfig_ends() {
    let t = tempfile::tempdir().unwrap();
    let mut h = with_esp8266(t.path(), "config", "Empty C project");
    compare_partition_rules(&h.state().env.clone().unwrap(), "CONFIG_IDF_TARGET=\"esp8266\"\n");

    let text = |h: &H| h.state().task.as_ref().unwrap().term.text();
    for change in [false, true] {
        h.state_mut().idf(TaskKind::Menuconfig, "menuconfig", &["menuconfig"]);
        wait(&mut h, "menuconfig", 120, |h| text(h).contains("Component config"));
        h.run_steps(5);
        shot(&mut h, "esp8266-menuconfig");
        let before = read(h.state().dir().join("sdkconfig"));
        // Into the first submenu with the compiler name.
        h.key_press(Key::Enter);
        h.run_steps(20);
        if change {
            h.state_mut().task.as_ref().unwrap().term.write(b"\r");
            h.run_steps(20);
            h.event(egui::Event::Text("x".into()));
            h.key_press(Key::Enter);
            h.run_steps(20);
        }
        shot(&mut h, &format!("esp8266-menuconfig-{change}"));
        h.state_mut().close_menuconfig();
        // The first time this version asks also without changes, because another tool has written `sdkconfig`.
        wait(&mut h, "question about saving", 15, |h| text(h).contains("save your new configuration"));
        shot(&mut h, "esp8266-menuconfig-save");
        if !change {
            h.key_press(Key::Tab);
            h.run_steps(5);
        }
        h.key_press(Key::Enter);
        wait(&mut h, "leaving menuconfig", 20, |h| !h.state().task_running());
        h.run_steps(3);
        assert!(!h.state().menuconfig_open);
        assert_eq!(read(h.state().dir().join("sdkconfig")) != before, change);
    }
}

/// A full installation with the button, and then the repair of a damaged one (about 500 MB).
#[test]
#[ignore = "downloads ESP8266_RTOS_SDK"]
fn esp8266_online_install() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("esp8266");
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().sdk_dialog(Family::Esp8266);
    if let Some(controller_code_studio::dialogs::Dialog::Idf(m)) = &mut h.state_mut().dialog {
        m.root = root.display().to_string();
    }
    h.run_steps(3);
    h.get_by_label("Install").click();
    h.run_steps(3);
    let own = |h: &H| h.state().family_installs(Family::Esp8266).find(|i| i.path.starts_with(&root)).cloned();
    finish_task(&mut h, "installation");
    assert!(h.state().task.as_ref().unwrap().term.eim_progress().fraction >= 0.9);
    wait(&mut h, "the new version on the list", 20, |h| own(h).is_some_and(|i| i.is_finished()));
    let sdk = own(&h).unwrap();
    std::fs::remove_dir_all(root.join("tools/xtensa-lx106-elf")).unwrap();
    std::fs::remove_dir_all(root.join("venv")).unwrap();
    std::fs::remove_file(sdk.path.join("tools/idf.py")).unwrap();
    h.state_mut().sdk_install(Family::Esp8266, &root);
    finish_task(&mut h, "repair");
    let env = controller_code_studio::idf::load_env(&sdk).unwrap();
    assert!(env.has_toolchain("esp8266") && env.has_python() && env.find("clangd").is_some() && sdk.path.join("tools/idf.py").is_file());
}

// ---------------------------------------------------------------- AVR

/// A program with the AVR SDK files and fake tools: enough for the interface, without a compiler.
fn with_fake_avr(t: &Path) -> H {
    use controller_code_studio::avr;
    let root = t.join("avr");
    avr::installer(&root).unwrap();
    std::fs::write(root.join("ccs-install.json"), r#"{"status": "finished"}"#).unwrap();
    std::fs::create_dir_all(root.join("tools/avr-gcc/7.3.0")).unwrap();
    let cfg = t.join("cfg");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("settings.json"), serde_json::json!({"language": "en", "idf_roots": [root], "default_avr": root.join(avr::SDK)}).to_string()).unwrap();
    let mut h = harness(&cfg);
    wait(&mut h, "installations", 20, |h| h.state().default_installation(Family::Avr).is_some());
    h
}

fn new_avr_project(h: &mut H, parent: &Path, name: &str, kind: &str, board: &str) {
    use controller_code_studio::dialogs::Dialog;
    h.state_mut().new_project(Family::Avr);
    h.run_steps(4);
    h.get_by_label(kind).click();
    h.run_steps(2);
    h.get_by_label("Board").click();
    h.run_steps(3);
    h.query_all_by_label(board).last().unwrap().click();
    h.run_steps(3);
    if let Some(Dialog::NewProject(n)) = &mut h.state_mut().dialog {
        n.name = name.into();
        n.parent = parent.display().to_string();
    }
    h.run_steps(2);
}

#[test]
fn avr_is_after_the_other_families() {
    use egui_kittest::kittest::NodeT;
    use controller_code_studio::{dialogs::Dialog, project::Project};
    let t = tempfile::tempdir().unwrap();
    let mut h = with_fake_avr(t.path());
    for menu in ["New project", "Tools"] {
        h.get_by_label_contains(menu).click();
        h.run_steps(5);
        let tops = ["ESP32", "ESP8266", "AVR"].map(|n| h.get_by_label(n).rect().top());
        assert!(tops[0] < tops[1] && tops[1] < tops[2], "{tops:?}");
        shot(&mut h, &format!("avr-{menu}"));
        if menu == "New project" {
            h.key_press(Key::Escape);
            h.run_steps(5);
        }
    }
    h.get_by_label("AVR").click();
    h.run_steps(5);
    if let Some(Dialog::Idf(m)) = &mut h.state_mut().dialog {
        m.root = t.path().join("free").display().to_string();
    }
    h.run_steps(3);
    assert!(h.query_all_by_label("GCC 7.3.0").next().is_some() && h.query_by_label("Install").is_some());
    shot(&mut h, "avr-versions");
    h.state_mut().dialog = None;

    new_avr_project(&mut h, t.path(), "uno", "Empty C project", "Arduino Uno");
    shot(&mut h, "avr-new-uno");
    // The settings of a board are hidden, and after hiding them again they fit the board.
    let chosen = |h: &H| match &h.state().dialog {
        Some(Dialog::NewProject(n)) => (n.avr_board, n.target.clone(), n.avr.programmer.clone(), n.avr.clock),
        _ => panic!("no window"),
    };
    let uno = chosen(&h);
    assert!(h.query_by_label("Clock").is_none() && h.query_all_by_label("Programmer").next().is_none() && h.query_all_by_label("Chip").next().is_none());
    h.get_by_label("Advanced").click();
    h.run_steps(3);
    shot(&mut h, "avr-new-advanced");
    assert!(h.query_all_by_label("Programmer").next().is_some() && h.query_all_by_label("Chip").next().is_some());
    if let Some(Dialog::NewProject(n)) = &mut h.state_mut().dialog {
        n.avr.clock = 1_000_000;
    }
    h.run_steps(2);
    assert_eq!(chosen(&h).3, 1_000_000);
    h.get_by_label("Advanced").click();
    h.run_steps(3);
    assert_eq!(chosen(&h), uno);
    h.get_by_label("Create project").click();
    h.run_steps(3);
    let p = h.state().project.clone().unwrap();
    assert_eq!((p.target.as_str(), p.avr().programmer.as_str(), p.avr().clock), ("atmega328p", "arduino", 16_000_000));
    assert_eq!(Project::open(p.dir()).unwrap().avr, p.avr);
    assert!(h.state().docs[0].text.contains("HelloWorld") && !h.state().docs[0].text.contains("PORTB") && read(p.dir().join("CMakeLists.txt")).contains("AVR_SDK_PATH"));
    wait(&mut h, "environment", 30, |h| !h.state().env_loading && !h.state().task_running());
    h.state_mut().dialog = None;
    h.state_mut().toasts.clear();

    // The compiler with the headers of the chips is in the tree below the SDK.
    h.run_steps(3);
    let tops = ["⏵ avr-sdk", "⏵ avr-gcc"].map(|n| h.get_by_label(n).rect().top());
    assert!(tops[0] < tops[1]);
    h.get_by_label("⏵ avr-gcc").click();
    h.run_steps(3);
    assert!(h.query_by_label("⏵ 7.3.0").is_some());

    // Commands of ESP chips are hidden, and a bootloader cannot do what a separate programmer can.
    for size in [controller_code_studio::ui::MIN_WINDOW_SIZE, [1400.0, 900.0]] {
        h.set_size(size.into());
        h.run_steps(5);
        for hidden in ["MenuConfig", "Debug"] {
            assert!(h.query_all_by_label(hidden).next().is_none(), "{hidden}");
        }
        shot(&mut h, &format!("avr-project-{}", size[0]));
        let (first, last) = (h.get_by_label("Run").rect(), h.get_by_value("Arduino (USB)").rect());
        assert!((first.center().y - last.center().y).abs() < 4.0 && last.right() <= size[0], "{first:?} {last:?}");
    }
    let menu = |h: &mut H| {
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Project").click();
        h.run_steps(3);
    };
    menu(&mut h);
    shot(&mut h, "avr-menu-uno");
    for hidden in ["MenuConfig", "Partition", "Build part", "Flash part", "Export", "Diagnostics", "Erase"] {
        assert!(h.query_all_by_label_contains(hidden).next().is_none(), "{hidden}");
    }
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.get_by_value("Arduino (USB)").click();
    h.run_steps(3);
    assert!(h.query_by_label("Digispark (USB)").is_none());
    shot(&mut h, "avr-programmers");
    h.get_by_label("USBasp").click();
    h.run_steps(3);
    assert_eq!(h.state().project.as_ref().unwrap().avr().programmer, "usbasp");
    menu(&mut h);
    shot(&mut h, "avr-menu-usbasp");
    for shown in ["Flash part", "Diagnostics", "Erase"] {
        assert!(h.query_all_by_label_contains(shown).next().is_some(), "{shown}");
    }
    // The bootloader is made for one clock.
    h.get_by_label_contains("Flash part").click();
    h.run_steps(3);
    shot(&mut h, "avr-menu-bootloader");
    assert!(!h.get_by_label_contains("bootloader-flash").accesskit_node().is_disabled());
    h.state_mut().project.as_mut().unwrap().avr.as_mut().unwrap().clock = 1_000_000;
    h.run_steps(3);
    assert!(h.get_by_label_contains("bootloader-flash").accesskit_node().is_disabled());
    h.state_mut().project.as_mut().unwrap().avr.as_mut().unwrap().clock = 16_000_000;
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);

    // The Arduino bootloader is not in another chip, and its clock is different too.
    h.state_mut().project.as_mut().unwrap().avr.as_mut().unwrap().programmer = "arduino".into();
    h.state_mut().set_target("attiny85");
    let o = h.state().project.as_ref().unwrap().avr();
    assert_eq!((o.programmer.as_str(), o.clock), ("usbasp", 1_000_000));
    // The code of a new project fits the new chip, but changed code stays.
    let code = |h: &H| h.state().docs[0].text.clone();
    assert!(!code(&h).contains("HelloWorld") && code(&h).contains("#define LED PB1"));
    h.state_mut().set_target("atmega8a");
    assert!(code(&h).contains("HelloWorld") && code(&h).contains("UCSRA"));
    let mine = code(&h).replace("HelloWorld", "Mine");
    h.state_mut().docs[0].set_text(mine.clone());
    h.state_mut().set_target("attiny85");
    assert_eq!(code(&h), mine);
    h.state_mut().stop_task();
    h.state_mut().dialog = None;
    let p = h.state().project.clone().unwrap();
    h.state_mut().dialog = Some(Dialog::Project(Box::new(p)));
    h.run_steps(3);
    shot(&mut h, "avr-project-settings");
    assert!(h.query_by_label("Flash speed").is_none() && h.query_by_label("Build mode").is_none() && h.query_by_label("Clock").is_some());
    h.state_mut().dialog = Some(Dialog::FlashFile(Box::new(controller_code_studio::flash_file::Window::new(h.state()))));
    h.run_steps(3);
    shot(&mut h, "avr-flash-file");
    assert!(h.query_by_label("Address in flash").is_none());
    h.state_mut().dialog = None;
    let path = h.state().docs[0].path.clone();
    h.state_mut().toggle_break(&path, 3);
    h.state_mut().debug();
    assert!(h.state().breaks.is_empty() && h.state().debug.is_none());

    new_avr_project(&mut h, t.path(), "tiny", "Empty C++ project", "Chip only, without a board");
    shot(&mut h, "avr-new-chip");
    if let Some(Dialog::NewProject(n)) = &h.state().dialog {
        assert_eq!((n.avr.programmer.as_str(), n.avr.clock), ("usbasp", 1_000_000));
    }
    // The long list of chips has a search field, which has the focus from the start.
    assert!(h.query_by_label("Advanced").is_none());
    let search = |h: &mut H, text: &str| {
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Chip").click();
        h.run_steps(4);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(4);
    };
    search(&mut h, "Tiny 85");
    shot(&mut h, "avr-chip-search");
    assert!(h.query_by_label("ATtiny85").is_some() && h.query_by_label("ATmega8").is_none());
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(chosen(&h).1, "attiny85");
    assert!(h.query_by_label("ATtiny85").is_none(), "the list is closed");
    search(&mut h, "xyz");
    assert!(h.query_by_label("There is no such chip").is_some());
    h.key_press(Key::Escape);
    h.run_steps(4);
    // The earlier text is forgotten.
    search(&mut h, "644p");
    h.get_by_label("ATmega644PA").click();
    h.run_steps(4);
    assert_eq!(chosen(&h).1, "atmega644pa");
    h.state_mut().dialog = None;
    h.state_mut().settings_dialog();
    h.run_steps(4);
    h.query_all_by_label("AVR").last().expect("the page on the list").click();
    h.run_steps(3);
    assert!(h.query_all_by_label("GCC 7.3.0").next().is_some());
    shot(&mut h, "avr-settings");
}

/// The folder with the AVR SDK installed by the program: the variable `CCS_AVR` or the default one.
fn avr_root() -> PathBuf {
    std::env::var_os("CCS_AVR").map_or_else(controller_code_studio::avr::default_root, PathBuf::from)
}

fn with_avr(t: &Path, name: &str, kind: &str, board: &str) -> H {
    // The program finds the default folder by itself.
    let roots: Vec<_> = std::env::var_os("CCS_AVR").map(PathBuf::from).into_iter().collect();
    let cfg = t.join("cfg");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("settings.json"), serde_json::json!({"language": "en", "idf_roots": roots}).to_string()).unwrap();
    let mut h = harness(&cfg);
    wait(&mut h, "installations", 20, |h| h.state().default_installation(Family::Avr).is_some());
    new_avr_project(&mut h, t, name, kind, board);
    h.get_by_label("Create project").click();
    h.run_steps(2);
    wait(&mut h, "configuration", 60, |h| h.state().configured() && !h.state().task_running());
    wait(&mut h, "clangd", 30, |h| h.state().lsp.is_some());
    h
}

fn avr_builds(name: &str, kind: &str, board: &str) {
    let t = tempfile::tempdir().unwrap();
    let mut h = with_avr(t.path(), name, kind, board);
    let good = h.state().docs[0].text.clone();
    h.state_mut().docs[0].set_text(good.replace("    while (1)", "    missing_function();\n    while (1)"));
    wait(&mut h, "analysis", 40, |h| h.state().docs[0].diagnostics.iter().any(|d| d.message.contains("missing_function")));
    assert_eq!(h.state().docs[0].diagnostics.len(), 1, "{:?}", h.state().docs[0].diagnostics);
    h.state_mut().docs[0].set_text(good);
    wait(&mut h, "no problems", 40, |h| h.state().docs[0].diagnostics.is_empty());
    h.key_press(Key::F7);
    h.run_steps(2);
    finish_task(&mut h, "building");
    wait(&mut h, "program size", 20, |h| h.state().size.is_some());
    let size = &h.state().size.as_ref().unwrap().now;
    assert_eq!(size.regions.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Flash", "RAM"]);
    assert!(size.regions[0].used > 100 && size.regions.iter().all(|r| r.used < r.total), "{size:?}");
    h.run_steps(3);
    shot(&mut h, &format!("avr-built-{name}"));
    let dir = h.state().dir();
    assert_eq!(controller_code_studio::flash_file::built_app(&dir), Some(dir.join(format!("build/{name}.hex"))));

    // A new component and a new clock are built.
    controller_code_studio::esp8266::create_component(&dir.join("components"), "my-led", Family::Avr).unwrap();
    h.state_mut().project.as_mut().unwrap().avr.as_mut().unwrap().clock = 12_000_000;
    for command in ["build", "size", "size-files"] {
        h.state_mut().idf(TaskKind::Other, command, &[command]);
        finish_task(&mut h, command);
    }
    let db = read(dir.join("build/compile_commands.json"));
    assert!(db.contains("my-led.c") && db.contains("-DF_CPU=12000000UL") && !db.contains("-DF_CPU=16"));

    // An error in the code is on the list of problems.
    let main = h.state().docs[0].path.clone();
    let text = read(&main);
    h.state_mut().docs[0].set_text(text.replace("    while (1)", "    WRONG;\n    while (1)"));
    h.state_mut().build();
    wait(&mut h, "a failed build", 60, |h| !h.state().task_running() && !h.state().build_problems.is_empty());
    assert!(h.state().build_problems.iter().any(|p| p.file == main && p.message.contains("WRONG")), "{:?}", h.state().build_problems.len());
    h.state_mut().docs[0].set_text(text);
    h.state_mut().build();
    finish_task(&mut h, "the corrected program");

    // AVRDUDE has a programmer that only pretends to write.
    let p = h.state().project.clone().unwrap();
    let env = h.state().env.clone().unwrap();
    for command in ["flash", "fuses", "erase-flash"] {
        let mut argv = env.idf_py().unwrap();
        argv.extend(p.avr().args(&p.target));
        argv.extend(["--programmer", "dryrun", command].map(str::to_owned));
        h.state_mut().start_task(TaskKind::Flash, command, argv, dir.clone());
        finish_task(&mut h, command);
    }
}

#[test]
#[ignore = "requires the AVR SDK"]
fn avr_c_project_builds() {
    avr_builds("plain", "Empty C project", "Arduino Uno");
}

#[test]
#[ignore = "requires the AVR SDK"]
fn avr_cpp_project_builds() {
    avr_builds("plus", "Empty C++ project", "Digispark");
}

#[test]
#[ignore = "requires the AVR SDK"]
fn avr_templates_compile() {
    use controller_code_studio::{highlight::Lang, snippets, style::CodeStyle};
    let t = tempfile::tempdir().unwrap();
    let mut h = with_avr(t.path(), "templates", "Empty C++ project", "Arduino Uno");
    let main = h.state().dir().join("main");
    let mut keys = vec![];
    for name in ["templates_c.c", "templates_cpp.cpp"] {
        let mut text = String::from("#include <stdint.h>\n\n/*file*/\n\nvoid NAME(void)\n{\n    int count = 3, condition = 0;\n/*body*/\n}\n")
            .replace("NAME", name.split('.').next().unwrap());
        for marker in ["/*file*/", "/*body*/"] {
            let list = snippets::available(&text, Lang::C, text.find(marker).unwrap(), Family::Avr).unwrap().1;
            for s in list {
                let at = text.find(marker).unwrap();
                text.insert_str(at, s.key);
                s.insert(&mut text, at..at + s.key.len(), &CodeStyle::default());
                text = text.replacen(marker, &format!("\n\n{marker}"), 1);
                text = text.replacen("} name_t;", &format!("}} {}_t;", s.key), 1).replacen("typedef struct {\n    \n", "typedef struct {\n    int a;\n", 1).replace("(value)", "(count)");
                keys.push(s.key);
            }
        }
        // Both files are in one program, so each handles another interrupt.
        std::fs::write(main.join(name), if name.ends_with(".c") { text } else { text.replace("INT0_vect", "INT1_vect") }).unwrap();
    }
    assert!(keys.contains(&"watchdog") && !keys.contains(&"wifi") && keys.iter().filter(|k| **k == "delay").count() == 2, "{keys:?}");
    let cmake = main.join("CMakeLists.txt");
    std::fs::write(&cmake, read(&cmake).replacen("\"main.cpp\"", "\"main.cpp\"\n    \"templates_c.c\"\n    \"templates_cpp.cpp\"", 1)).unwrap();
    h.state_mut().build();
    finish_task(&mut h, "building the templates");
    let log = h.state().task.as_ref().unwrap().term.text();
    let found: Vec<_> = log.lines().filter(|l| l.contains("warning") && !l.contains("-Wunused")).collect();
    let built = h.state().dir().join("build/parts/main/CMakeFiles/component_main.dir/templates_cpp.cpp.obj");
    assert!(found.is_empty() && built.is_file(), "{found:#?}\n{log}");
}

/// The whole way of the “Run” button with a pretended board: building, flashing at the second speed and the monitor.
#[cfg(unix)]
#[test]
#[ignore = "requires the AVR SDK"]
fn avr_runs_on_a_pretended_arduino() {
    use std::io::BufRead;
    let t = tempfile::tempdir().unwrap();
    let mut h = with_avr(t.path(), "run", "Empty C project", "Arduino Nano");
    let mut board = std::process::Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/avr/fake_arduino.py"))
        .stdout(std::process::Stdio::piped()).spawn().unwrap();
    let mut port = String::new();
    std::io::BufReader::new(board.stdout.take().unwrap()).read_line(&mut port).unwrap();
    h.state_mut().project.as_mut().unwrap().port = port.trim().into();
    h.key_press(Key::F5);
    wait(&mut h, "a text from the board", 60, |h| h.state().task.as_ref().is_some_and(|t| t.kind == TaskKind::Monitor && t.term.text().contains("hello from the board")));
    shot(&mut h, "avr-run");
    h.state_mut().stop_task();
    wait(&mut h, "the end of the monitor", 20, |h| !h.state().task_running());

    // A ready file goes the same way, without building, and a wrong chip stops before writing.
    let hex = h.state().dir().join("build/run.hex");
    assert!(h.state_mut().flash_avr_file(&hex, false));
    finish_task(&mut h, "flashing a file");
    let p = h.state_mut().project.as_mut().unwrap();
    p.target = "atmega168p".into();
    assert!(h.state_mut().flash_avr_file(&hex, false));
    wait(&mut h, "another chip", 60, |h| !h.state().task_running());
    let text = h.state().task.as_ref().unwrap().term.text();
    assert!(h.state().task.as_ref().unwrap().term.exit_code() != Some(0) && text.contains("another chip"), "{text}");
    board.kill().unwrap();
    board.wait().unwrap();
}

/// A separate programmer with a pretended chip: the bootloader, the program without it, and only the allowed fuse bits.
#[cfg(unix)]
#[test]
#[ignore = "requires the AVR SDK and, the first time, the internet"]
fn avr_bootloader_with_a_pretended_programmer() {
    use controller_code_studio::dialogs::Dialog;
    use std::io::BufRead;
    let t = tempfile::tempdir().unwrap();
    let mut h = with_avr(t.path(), "isp", "Empty C project", "Arduino Uno");
    h.state_mut().project.as_mut().unwrap().avr.as_mut().unwrap().programmer = "arduino_as_isp".into();
    let state = t.path().join("chip.json");
    let chip = |h: &mut H, fuses: [&str; 3]| {
        let mut p = std::process::Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/avr/fake_isp.py"))
            .arg(&state).args(fuses).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut port = String::new();
        std::io::BufReader::new(p.stdout.take().unwrap()).read_line(&mut port).unwrap();
        h.state_mut().project.as_mut().unwrap().port = port.trim().into();
        p
    };
    let now = || serde_json::from_str::<serde_json::Value>(&read(&state)).unwrap();
    let text = |h: &H| h.state().task.as_ref().unwrap().term.text();
    let fuses = |l: u8, h: u8, e: u8| serde_json::json!({"l": l, "h": h, "e": e});

    // A new chip has another clock, so nothing is written.
    let mut p = chip(&mut h, ["62", "d9", "ff"]);
    let before = now();
    h.state_mut().idf(TaskKind::Flash, "bootloader", &["bootloader-flash"]);
    wait(&mut h, "a wrong clock", 60, |h| !h.state().task_running());
    assert!(h.state().task.as_ref().unwrap().term.exit_code() != Some(0) && text(&h).contains("another clock"), "{}", text(&h));
    assert_eq!(now(), before);
    p.kill().unwrap();
    p.wait().unwrap();

    // With a crystal the window asks first, and then only the two settings in the high fuse change.
    let mut p = chip(&mut h, ["ff", "d9", "fd"]);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Project").click();
    h.run_steps(3);
    h.get_by_label_contains("Flash part").click();
    h.run_steps(3);
    h.get_by_label_contains("bootloader-flash").click();
    h.run_steps(3);
    assert!(matches!(h.state().dialog, Some(Dialog::AvrBootloader)));
    shot(&mut h, "avr-bootloader");
    h.query_all_by_label("Flash").last().unwrap().click();
    h.run_steps(3);
    finish_task(&mut h, "the bootloader");
    assert!(text(&h).contains("The bootloader is ready"), "{}", text(&h));
    let s = now();
    assert_eq!((&s["fuses"], s["first"].as_u64(), s["last"].as_u64()), (&fuses(0xff, 0xde, 0xfd), Some(0x7e00), Some(0x7f80)));
    assert!(s["changed"].as_array().unwrap().iter().all(|f| f == "h"), "{s}");

    // A ready file with a bootloader keeps it.
    let sdk = h.state().env.clone().unwrap().idf;
    let boot = sdk.join("bootloaders/optiboot_atmega328.hex");
    assert!(h.state_mut().flash_avr_file(&boot, false));
    finish_task(&mut h, "a file with a bootloader");
    assert_eq!(now()["fuses"], fuses(0xff, 0xde, 0xfd));

    // The program alone erases the bootloader, and the chip starts from the program.
    h.state_mut().flash();
    finish_task(&mut h, "the program");
    let s = now();
    assert_eq!((&s["fuses"], s["first"].as_u64()), (&fuses(0xff, 0xdf, 0xfd), Some(0)));
    assert!(s["last"].as_u64().unwrap() < 0x7e00 && s["changed"].as_array().unwrap().iter().all(|f| f == "h"), "{s}");
    // The second time there is nothing to change.
    let writes = s["changed"].clone();
    h.state_mut().flash();
    finish_task(&mut h, "the program again");
    assert_eq!(now()["changed"], writes);
    p.kill().unwrap();
    p.wait().unwrap();
}

/// A real Arduino Nano or Uno: flashing, the monitor in both directions, the reset and the protection against a wrong chip.
#[test]
#[ignore = "requires the AVR SDK and a connected Arduino Nano or Uno; overwrites its program"]
fn hardware_on_arduino_nano() {
    const PROGRAM: &str = r#"#include <avr/io.h>
#include <util/delay.h>
#include <util/setbaud.h>

static void put(char c)
{
    while (!(UCSR0A & _BV(UDRE0))) {
    }
    UDR0 = c;
}

static void print(const char *text)
{
    while (*text) {
        put(*text++);
    }
}

int main(void)
{
    UBRR0 = UBRR_VALUE;
#if USE_2X
    UCSR0A |= _BV(U2X0);
#endif
    UCSR0B = _BV(TXEN0) | _BV(RXEN0);
    print("\r\nSTARTED\r\n");
    for (uint8_t i = 0;; i++) {
        if (UCSR0A & _BV(RXC0)) {
            print("got ");
            put(UDR0);
            print("\r\n");
        }
        _delay_ms(10);
        if (i == 99) {
            print("tick\r\n");
            i = 0;
        }
    }
}
"#;
    let t = tempfile::tempdir().unwrap();
    let mut h = with_avr(t.path(), "nano", "Empty C project", "Arduino Nano");
    let text = |h: &H| h.state().task.as_ref().map(|t| t.term.text()).unwrap_or_default();
    h.key_press(Key::F5);
    wait(&mut h, "the code of a new project", 90, |h| text(h).contains("\n        HelloWorld"));
    // The text comes once and not all the time.
    let start = Instant::now();
    wait(&mut h, "the silence", 10, |_| start.elapsed() > Duration::from_secs(3));
    assert_eq!(text(&h).matches("HelloWorld").count(), 1, "{}", text(&h));
    shot(&mut h, "avr-nano-start");
    h.state_mut().stop_task();
    wait(&mut h, "the end of the monitor", 20, |h| !h.state().task_running());
    h.state_mut().docs[0].set_text(format!("#define BAUD 9600\n{PROGRAM}"));
    // The console has the focus, so the key would go to it.
    h.state_mut().run_all();
    wait(&mut h, "the program on the board", 90, |h| text(h).contains("tick"));
    shot(&mut h, "avr-nano");
    // The port is free and the next key goes to the chip.
    h.state_mut().task.as_mut().unwrap().term.write(b"x");
    wait(&mut h, "an answer from the chip", 10, |h| text(h).contains("got x"));
    let starts = text(&h).matches("STARTED").count();
    h.state_mut().reset_board();
    wait(&mut h, "a reset from the monitor", 10, |h| text(h).matches("STARTED").count() > starts);
    h.state_mut().stop_task();
    wait(&mut h, "the end of the monitor", 20, |h| !h.state().task_running());
    h.state_mut().reset_board();
    wait(&mut h, "a reset without the monitor", 10, |h| h.state().can_reset());
    let toasts: Vec<_> = h.state().toasts.iter().map(|t| t.text.clone()).collect();
    println!("{toasts:?}");

    let hex = h.state().dir().join("build/nano.hex");
    h.state_mut().project.as_mut().unwrap().target = "atmega168p".into();
    assert!(h.state_mut().flash_avr_file(&hex, false));
    wait(&mut h, "another chip", 60, |h| !h.state().task_running());
    assert!(text(&h).contains("another chip") && h.state().task.as_ref().unwrap().term.exit_code() != Some(0), "{}", text(&h));
    h.state_mut().project.as_mut().unwrap().target = "atmega328p".into();
    assert!(h.state_mut().flash_avr_file(&hex, true));
    wait(&mut h, "the program from the file", 60, |h| text(h).contains("tick"));
    h.state_mut().stop_task();
    wait(&mut h, "the end of the monitor", 20, |h| !h.state().task_running());
}

/// The code of a new project for every chip, in both languages.
#[test]
#[ignore = "requires the AVR SDK"]
fn avr_start_code_fits_every_chip() {
    use controller_code_studio::{avr, idf};
    let env = idf::load_env(&idf::scan_root(&avr_root())[0]).unwrap();
    let t = tempfile::tempdir().unwrap();
    for c in &avr::CHIPS {
        for (file, program) in [("a.c", "avr-gcc"), ("a.cpp", "avr-g++")] {
            std::fs::write(t.path().join(file), avr::start_code(c.target)).unwrap();
            let clock = avr::Options::for_target(c.target).clock;
            let out = std::process::Command::new(env.find(program).unwrap())
                .args([&format!("-mmcu={}", c.target), &format!("-DF_CPU={clock}UL"), "-Os", "-Wall", "-Werror", file, "-o", "a.elf"])
                .current_dir(t.path()).output().unwrap();
            assert!(out.status.success(), "{}: {}", c.name, String::from_utf8_lossy(&out.stderr));
        }
    }
}

/// Every example for the chips most often used without a board.
#[test]
#[ignore = "requires the AVR SDK"]
fn avr_examples_build() {
    use controller_code_studio::{avr, idf, project};
    let sdk = avr_root().join(avr::SDK);
    let env = idf::load_env(&idf::scan_root(&avr_root())[0]).unwrap();
    let t = tempfile::tempdir().unwrap();
    for target in ["atmega328p", "atmega8a", "attiny85"] {
        for example in project::list_examples(&sdk) {
            let name = format!("{target}_{}", example.display());
            let p = project::create(&sdk, &project::Source::Example(example), t.path(), &name, target).unwrap();
            let argv = env.idf_py().unwrap();
            let out = std::process::Command::new(&argv[0]).args(&argv[1..]).args(p.avr().args(target)).arg("build")
                .envs(env.vars.clone()).current_dir(p.dir()).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && !text.contains("warning:"), "{name}: {text}");
        }
    }
}

/// A full installation with the button, and then the repair of a damaged one (about 400 MB).
#[test]
#[ignore = "downloads the AVR SDK"]
fn avr_online_install() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("avr");
    let mut h = harness(&t.path().join("cfg"));
    h.state_mut().sdk_dialog(Family::Avr);
    if let Some(controller_code_studio::dialogs::Dialog::Idf(m)) = &mut h.state_mut().dialog {
        m.root = root.display().to_string();
    }
    h.run_steps(3);
    h.get_by_label("Install").click();
    h.run_steps(3);
    let own = |h: &H| h.state().family_installs(Family::Avr).find(|i| i.path.starts_with(&root)).cloned();
    finish_task(&mut h, "installation");
    assert!(h.state().task.as_ref().unwrap().term.eim_progress().fraction >= 0.8);
    wait(&mut h, "the new version on the list", 20, |h| own(h).is_some_and(|i| i.is_finished()));
    let sdk = own(&h).unwrap();
    std::fs::remove_dir_all(root.join("tools/avrdude")).unwrap();
    std::fs::remove_dir_all(root.join("venv")).unwrap();
    std::fs::remove_file(sdk.path.join("tools/cmake/cxx.cpp")).unwrap();
    h.state_mut().sdk_install(Family::Avr, &root);
    finish_task(&mut h, "repair");
    let env = controller_code_studio::idf::load_env(&sdk).unwrap();
    assert!(env.has_toolchain("attiny85") && env.has_python() && env.find("clangd").is_some() && sdk.path.join("tools/cmake/cxx.cpp").is_file());
}

/// Rows of the file tree leave one pixel above and below the icon, and the tabs of open files are as tall as the rows used to be.
#[test]
fn tree_rows_are_lower_than_file_tabs() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("sample");
    sample(&p);
    let mut h = harness(&t.path().join("cfg"));
    assert!(h.state_mut().open_project(&p));
    h.run_steps(5);
    let height = |h: &H, name: &str, left: bool| {
        h.query_all_by_label_contains(name).map(|n| n.rect()).find(|r| (r.left() < 200.0) == left && r.top() > 60.0).unwrap().height()
    };
    let rows = ["esp-idf", "main", "led.c", "CMakeLists.txt"].map(|n| height(&h, n, true));
    let tab = height(&h, "main.c", false);
    shot(&mut h, "tree-rows");
    assert!(rows.iter().all(|r| (r - 18.0).abs() < 0.1) && (tab - 24.0).abs() < 0.1, "{rows:?} {tab}");
}
