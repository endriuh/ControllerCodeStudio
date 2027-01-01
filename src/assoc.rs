//! Associating `.ccsproj` files with the program and their icon: Linux (XDG files) and Windows (user registry). macOS requires an `.app`
//! bundle, so it is skipped.

use crate::launcher::{FILE as DESKTOP, Package};
use crate::project;
use std::path::{Path, PathBuf};

pub const MIME: &str = "application/x-ccsproj";
/// The icon of project files; it is also the name the system looks for by default for this type.
const FILE_ICON: &str = "application-x-ccsproj";
const PROG_ID: &str = "ControllerCodeStudio.Project";

/// Checks the association and the icon of the files and assigns them if needed. `Ok(true)`: this has just been done. Does not change the
/// choice if the user assigned another program to the files.
pub fn ensure() -> Result<bool, String> {
    let Some(package) = Package::current() else { return Ok(false) };
    // Flatpak has the association in its own package and cannot change system settings.
    let (Package::Plain(exe) | Package::AppImage(exe)) = &package else { return Ok(false) };
    if cfg!(windows) {
        windows(&dirs::data_local_dir().unwrap_or_default(), exe)
    } else if cfg!(target_os = "linux") {
        linux(&dirs::data_dir().unwrap_or_default(), &package)
    } else {
        Ok(false)
    }
}

/// A program started in the background.
pub fn command(program: &str) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: no flashing console window at start.
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

pub fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = command(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn linux(data: &Path, package: &Package) -> Result<bool, String> {
    let changed = write_files(data, package).map_err(|e| e.to_string())?;
    if changed || !icon_registered(data) {
        run("update-mime-database", &[&data.join("mime").to_string_lossy()])?;
        // Only refreshes the menu cache; the association works without this program too.
        let _ = run("update-desktop-database", &[&data.join("applications").to_string_lossy()]);
    }
    let default = run("xdg-mime", &["query", "default", MIME])?;
    if !default.is_empty() {
        // The program's entry alone is usually enough for the system to choose it as the default.
        return Ok(changed && default == DESKTOP);
    }
    run("xdg-mime", &["default", DESKTOP, MIME])?;
    Ok(true)
}

/// Whether the file type database knows our icon. Another program may have rebuilt it, or the previous attempt failed.
fn icon_registered(data: &Path) -> bool {
    ["icons", "generic-icons"].iter().all(|f| {
        std::fs::read_to_string(data.join("mime").join(f))
            .is_ok_and(|t| t.lines().any(|l| l.split_once(':') == Some((MIME, FILE_ICON))))
    })
}

/// Writes the description of the file type, the icons and the program's entry. Returns whether anything changed.
fn write_files(data: &Path, package: &Package) -> std::io::Result<bool> {
    let desktop = data.join("applications").join(DESKTOP);
    let old = std::fs::read_to_string(&desktop).unwrap_or_default();
    // We change the entry only when it points to a program that no longer exists.
    let keep = old.lines().find_map(|l| l.strip_prefix("X-CCS-Path=")).is_some_and(|p| Path::new(p).is_file());
    let entry = if keep { old } else { package.desktop_entry() };
    // `generic-icon` is ours too: GTK prefers a generic icon from the user's theme to ours from `hicolor`.
    let mime = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="{MIME}">
    <comment>ControllerCodeStudio project</comment>
    <comment xml:lang="pl">Projekt ControllerCodeStudio</comment>
    <sub-class-of type="application/json"/>
    <icon name="{FILE_ICON}"/>
    <generic-icon name="{FILE_ICON}"/>
    <glob pattern="*.{}"/>
  </mime-type>
</mime-info>
"#,
        project::EXT
    );
    let icons = data.join("icons/hicolor");
    let file_icon = icons.join(format!("scalable/mimetypes/{FILE_ICON}.svg"));
    let mut changed = write_app_icon(data)?;
    let files: [(PathBuf, &[u8]); 3] = [
        (data.join("mime/packages/controllercodestudio.xml"), mime.as_bytes()),
        (file_icon.clone(), include_bytes!("../assets/project.svg")),
        (desktop, entry.as_bytes()),
    ];
    for (path, content) in files {
        changed |= write_changed(&path, content)?;
    }
    refresh_icons(&icons, &file_icon);
    Ok(changed)
}

/// Writes the file if its content differs. Returns whether it was written.
fn write_changed(path: &Path, content: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).is_ok_and(|c| c == content) {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, content)?;
    Ok(true)
}

/// Writes the program icon that the `.desktop` files refer to.
pub fn write_app_icon(data: &Path) -> std::io::Result<bool> {
    let icons = data.join("icons/hicolor");
    let icon = icons.join("scalable/apps/ControllerCodeStudio.svg");
    let changed = write_changed(&icon, include_bytes!("../assets/icon.svg"))?;
    refresh_icons(&icons, &icon);
    Ok(changed)
}

/// The desktop skips icons missing from `icon-theme.cache` until the theme directory is newer than that file. Without this the program has
/// no icon on the taskbar.
fn refresh_icons(theme: &Path, icon: &Path) {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if time(icon) > time(theme) {
        let _ = std::fs::File::open(theme).and_then(|d| d.set_modified(std::time::SystemTime::now()));
    }
}

fn windows(data: &Path, exe: &Path) -> Result<bool, String> {
    let ext = format!(r"HKCU\Software\Classes\.{}", project::EXT);
    let command = format!(r"HKCU\Software\Classes\{PROG_ID}\shell\open\command");
    let owner = run("reg", &["query", &ext, "/ve"]).unwrap_or_default();
    if owner.contains("REG_SZ") && !owner.contains(PROG_ID) {
        return Ok(false);
    }
    let old = run("reg", &["query", &command, "/ve"]).unwrap_or_default();
    // The value has the form: "C:\...\program.exe" "%1".
    if owner.contains(PROG_ID) && old.split('"').nth(1).is_some_and(|p| Path::new(p).is_file()) {
        return windows_icon(data);
    }
    let open = format!("\"{}\" \"%1\"", exe.display());
    run("reg", &["add", &command, "/ve", "/d", &open, "/f"])?;
    run("reg", &["add", &ext, "/ve", "/d", PROG_ID, "/f"])?;
    windows_icon(data)?;
    Ok(true)
}

/// Writes the icon of project files and enters it in the registry. Returns whether anything changed.
fn windows_icon(data: &Path) -> Result<bool, String> {
    let content = include_bytes!("../assets/project.ico");
    let file = data.join("ControllerCodeStudio").join("project.ico");
    let key = format!(r"HKCU\Software\Classes\{PROG_ID}\DefaultIcon");
    let path = file.to_string_lossy();
    let saved = std::fs::read(&file).is_ok_and(|c| c == content);
    if saved && run("reg", &["query", &key, "/ve"]).is_ok_and(|v| v.contains(&*path)) {
        return Ok(false);
    }
    std::fs::create_dir_all(file.parent().unwrap_or(data)).map_err(|e| e.to_string())?;
    std::fs::write(&file, content).map_err(|e| e.to_string())?;
    run("reg", &["add", &key, "/ve", "/d", &path, "/f"])?;
    // Explorer remembers old icons until it is told to refresh them.
    let _ = run("ie4uinit.exe", &["-show"]);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(p: &Path) -> Package {
        Package::Plain(p.to_owned())
    }

    #[test]
    fn files_are_written_once_and_follow_moved_program() {
        let t = tempfile::tempdir().unwrap();
        let (data, a, b) = (t.path().join("data"), t.path().join("a b"), t.path().join("b"));
        std::fs::write(&a, "").unwrap();
        std::fs::write(&b, "").unwrap();
        let entry = || std::fs::read_to_string(data.join("applications").join(DESKTOP)).unwrap();
        assert!(write_files(&data, &plain(&a)).unwrap());
        assert!(!write_files(&data, &plain(&a)).unwrap());
        assert!(entry().contains(&format!("Exec=\"{}\" %f\n", a.display())));
        // A second copy of the program does not take over the files while the first one exists.
        assert!(!write_files(&data, &plain(&b)).unwrap());
        std::fs::remove_file(&a).unwrap();
        assert!(write_files(&data, &plain(&b)).unwrap());
        assert!(entry().contains(&format!("Exec=\"{}\" %f\n", b.display())));
    }

    #[test]
    fn file_icon_is_restored() {
        let t = tempfile::tempdir().unwrap();
        let (data, exe) = (t.path().join("data"), t.path().join("a"));
        std::fs::write(&exe, "").unwrap();
        write_files(&data, &plain(&exe)).unwrap();
        let icon = data.join("icons/hicolor/scalable/mimetypes/application-x-ccsproj.svg");
        std::fs::remove_file(&icon).unwrap();
        assert!(write_files(&data, &plain(&exe)).unwrap() && icon.is_file());
        // A file type database without the entry or with an old icon needs rebuilding.
        assert!(!icon_registered(&data));
        let db = data.join("mime/icons");
        std::fs::write(&db, "application/x-ccsproj:ControllerCodeStudio\n").unwrap();
        assert!(!icon_registered(&data));
        std::fs::write(&db, "a/b:c\napplication/x-ccsproj:application-x-ccsproj\n").unwrap();
        assert!(!icon_registered(&data));
        std::fs::copy(&db, data.join("mime/generic-icons")).unwrap();
        assert!(icon_registered(&data));
    }

    #[cfg(unix)]
    #[test]
    fn stale_icon_cache_is_invalidated() {
        let t = tempfile::tempdir().unwrap();
        let exe = t.path().join("a");
        std::fs::write(&exe, "").unwrap();
        write_files(t.path(), &plain(&exe)).unwrap();
        let theme = t.path().join("icons/hicolor");
        let time = || std::fs::metadata(&theme).unwrap().modified().unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::open(&theme).unwrap().set_modified(old).unwrap();
        // Also when the icon was already written by a previous version of the program.
        assert!(!write_files(t.path(), &plain(&exe)).unwrap());
        let new = time();
        assert!(new > old + std::time::Duration::from_secs(3000));
        write_files(t.path(), &plain(&exe)).unwrap();
        assert_eq!(time(), new, "the refresh happens once");
    }
}
