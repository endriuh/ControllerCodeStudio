//! Shortcuts to the program on the desktop and in the start menu, depending on how the program was installed.

use crate::assoc;
use std::path::{Path, PathBuf};

pub const FILE: &str = "ControllerCodeStudio.desktop";
const NAME: &str = "ControllerCodeStudio";
/// The name under the desktop icon, where there is little room.
const SHORT_NAME: &str = "CCStudio";

/// The kind of the running program.
#[derive(Clone, Debug, PartialEq)]
pub enum Package {
    Plain(PathBuf),
    /// An `.AppImage` file; the program itself runs from a temporary directory that disappears when it is closed.
    AppImage(PathBuf),
    Flatpak { id: String, filesystems: Vec<String> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Desktop,
    Menu,
}

impl Place {
    /// The visible name of the shortcut.
    fn name(self) -> &'static str {
        match self {
            Self::Desktop => SHORT_NAME,
            Self::Menu => NAME,
        }
    }
}

impl Package {
    /// `None` when the program file cannot be determined.
    pub fn current() -> Option<Self> {
        let info = std::fs::read_to_string("/.flatpak-info").ok();
        Self::detect(info.as_deref(), std::env::current_exe().ok(), |k| std::env::var_os(k).map(PathBuf::from))
    }

    fn detect(flatpak: Option<&str>, exe: Option<PathBuf>, var: impl Fn(&str) -> Option<PathBuf>) -> Option<Self> {
        if let Some(info) = flatpak {
            let value = |key| info.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
            let filesystems = value("filesystems").unwrap_or("").split(';').filter(|s| !s.is_empty()).map(str::to_owned).collect();
            return Some(Self::Flatpak { id: value("name")?.to_owned(), filesystems });
        }
        let exe = exe?;
        // The variables are also inherited by programs started from another AppImage, e.g. from an editor's terminal.
        if let (Some(image), Some(dir)) = (var("APPIMAGE"), var("APPDIR"))
            && image.is_file()
            && exe.starts_with(std::fs::canonicalize(&dir).unwrap_or(dir))
        {
            return Some(Self::AppImage(image));
        }
        // After a running program is rebuilt Linux appends “(deleted)” to the path.
        let exe = match exe.to_str().and_then(|e| e.strip_suffix(" (deleted)")) {
            Some(e) if !exe.is_file() => PathBuf::from(e),
            _ => exe,
        };
        exe.is_file().then_some(Self::Plain(exe))
    }

    /// What the shortcut will run, in a form for the user.
    pub fn describe(&self) -> String {
        match self {
            Self::Plain(p) => p.display().to_string(),
            Self::AppImage(p) => format!("AppImage: {}", p.display()),
            Self::Flatpak { id, .. } => format!("Flatpak: {id}"),
        }
    }

    /// The content of the `.desktop` file.
    pub fn desktop_entry(&self, place: Place) -> String {
        let (exec, icon, extra) = match self {
            Self::Plain(p) | Self::AppImage(p) => (format!("{} %f", quoted(p)), NAME, format!("X-CCS-Path={}\n", p.display())),
            // `@@` makes the indicated file available inside the sandbox.
            Self::Flatpak { id, .. } => {
                (format!("flatpak run --file-forwarding {id} @@ %f @@"), id.as_str(), format!("X-Flatpak={id}\n"))
            }
        };
        format!(
            "[Desktop Entry]\nType=Application\nVersion=1.0\nName={}\n\
             Comment=Development environment for microcontrollers\n\
             Comment[pl]=Środowisko programistyczne dla mikrokontrolerów\n\
             Exec={exec}\nIcon={icon}\nTerminal=false\n\
             Categories=Development;IDE;\nMimeType={};\nStartupWMClass={NAME}\n{extra}",
            place.name(), assoc::MIME
        )
    }

    /// Whether the `.desktop` file with the content `entry` runs this program and is visible.
    fn started_by(&self, entry: &str) -> bool {
        // Further sections are additional actions from the shortcut menu.
        let main = entry.split("\n[").next().unwrap_or("");
        let value = |key: &str| main.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=')).map(str::trim);
        if value("Hidden") == Some("true") || value("NoDisplay") == Some("true") {
            return false;
        }
        let Some(exec) = value("Exec") else { return false };
        match self {
            Self::Plain(p) | Self::AppImage(p) => {
                let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
                words(exec).iter().any(|w| w.starts_with('/') && real(Path::new(w)) == real(p))
            }
            Self::Flatpak { id, .. } => exec.contains("flatpak") && words(exec).contains(id),
        }
    }

    /// An existing shortcut to this program in the directory `dir`, also under another name.
    fn find_in(&self, dir: &Path) -> Option<PathBuf> {
        let mut files: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
        files.sort();
        files.into_iter().filter(|f| f.extension().is_some_and(|e| e == "desktop")).find(|f| {
            // Entries are sometimes saved in a different encoding.
            std::fs::read(f).is_ok_and(|t| self.started_by(&String::from_utf8_lossy(&t)))
        })
    }

    /// Without access Flatpak would write the file in its own temporary directory and report success.
    fn check_access(&self) -> Result<(), String> {
        let Self::Flatpak { id, filesystems } = self else { return Ok(()) };
        let has = |n: &str| filesystems.iter().any(|f| f.strip_suffix(":create").or(f.strip_suffix(":rw")).unwrap_or(f) == n);
        if ["host", "home", "xdg-desktop"].into_iter().any(has) {
            return Ok(());
        }
        Err(tr!("launcher.no_access", command = format!("flatpak override --user --filesystem=xdg-desktop:create {id}")))
    }
}

/// An `Exec` argument: first quoting, then the rules for writing a value in a `.desktop` file.
fn quoted(path: &Path) -> String {
    let mut s = String::new();
    for c in path.to_string_lossy().chars() {
        match c {
            '"' | '`' | '$' | '\\' => s.extend(['\\', c]),
            '%' => s.push_str("%%"),
            c => s.push(c),
        }
    }
    format!("\"{}\"", s.replace('\\', "\\\\"))
}

/// Splits an `Exec` value into arguments; reverses the notation of [`quoted`].
fn words(exec: &str) -> Vec<String> {
    let exec = exec.replace("\\\\", "\\").replace("%%", "%");
    let (mut out, mut word, mut inside) = (vec![], String::new(), false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => inside = !inside,
            '\\' if inside => word.extend(chars.next()),
            c if c.is_whitespace() && !inside => out.push(std::mem::take(&mut word)),
            c => word.push(c),
        }
    }
    out.push(word);
    out.retain(|w| !w.is_empty());
    out
}

/// The shortcut file and whether it has just been created.
#[derive(Debug, PartialEq)]
pub struct Created {
    pub file: PathBuf,
    pub new: bool,
}

/// Creates a shortcut unless the program already has one there. Our own shortcut to a file that no longer exists is corrected.
pub fn create(place: Place) -> Result<Created, String> {
    let package = Package::current().ok_or(tr!("launcher.no_program"))?;
    if let (Package::Flatpak { id, .. }, Place::Menu) = (&package, place) {
        // The menu entry is created by Flatpak itself during installation.
        return Ok(Created { file: format!("{id}.desktop").into(), new: false });
    }
    package.check_access()?;
    let desktop = || dirs::desktop_dir().ok_or_else(|| tr!("launcher.no_desktop").to_owned());
    if cfg!(windows) {
        let dir = match place {
            Place::Desktop => desktop()?,
            Place::Menu => dirs::data_dir().unwrap_or_default().join(r"Microsoft\Windows\Start Menu\Programs"),
        };
        return windows(&dir, &package, place);
    }
    let data = dirs::data_dir().unwrap_or_default();
    let dir = match place {
        Place::Desktop => desktop()?,
        Place::Menu => data.join("applications"),
    };
    // The menu also collects entries from system directories, e.g. from a `.deb` package.
    let system = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut places = vec![dir.clone()];
    if place == Place::Menu {
        places.extend(system.split(':').map(|d| Path::new(d).join("applications")));
    }
    if let Some(file) = places.iter().find_map(|d| package.find_in(d)) {
        return Ok(Created { file, new: false });
    }
    // Flatpak already has the icon in the system, under the name of its identifier.
    if !matches!(package, Package::Flatpak { .. }) {
        assoc::write_app_icon(&data).map_err(|e| e.to_string())?;
    }
    let file = write_entry(&dir, &package, place).map_err(|e| format!("{}: {e}", dir.display()))?;
    match place {
        // GNOME starts only trusted shortcuts from the desktop; other desktops do not require this.
        Place::Desktop => drop(assoc::run("gio", &["set", &file.to_string_lossy(), "metadata::trusted", "true"])),
        Place::Menu => drop(assoc::run("update-desktop-database", &[&dir.to_string_lossy()])),
    }
    Ok(Created { file, new: true })
}

fn write_entry(dir: &Path, package: &Package, place: Place) -> std::io::Result<PathBuf> {
    let file = dir.join(match package {
        Package::Flatpak { id, .. } => format!("{id}.desktop"),
        _ => FILE.into(),
    });
    std::fs::create_dir_all(dir)?;
    std::fs::write(&file, package.desktop_entry(place))?;
    #[cfg(unix)]
    if place == Place::Desktop {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = place;
    Ok(file)
}

fn windows(dir: &Path, package: &Package, place: Place) -> Result<Created, String> {
    let Package::Plain(exe) = package else { return Err(tr!("launcher.no_program").into()) };
    // Windows shows the file name under the icon.
    let file = dir.join(format!("{}.lnk", place.name()));
    // A single quote in PowerShell text is written twice.
    let text = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'; $w = New-Object -ComObject WScript.Shell; \
         foreach ($f in Get-ChildItem -LiteralPath '{}' -Filter *.lnk) {{ \
         if ($w.CreateShortcut($f.FullName).TargetPath -eq '{exe}') {{ Write-Output $f.FullName; exit }} }}; \
         $s = $w.CreateShortcut('{}'); $s.TargetPath = '{exe}'; $s.WorkingDirectory = '{}'; $s.Save()",
        text(dir), text(&file), text(exe.parent().unwrap_or(exe)), exe = text(exe),
    );
    let found = assoc::run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script])?;
    Ok(if found.is_empty() { Created { file, new: true } } else { Created { file: found.into(), new: false } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_is_detected() {
        let t = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(t.path()).unwrap();
        let (mount, image, exe) = (dir.join("mount"), dir.join("CCS.AppImage"), dir.join("mount/usr/bin/ccs"));
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        for f in [&image, &exe] {
            std::fs::write(f, "").unwrap();
        }
        let vars = |k: &str| match k {
            "APPIMAGE" => Some(image.clone()),
            "APPDIR" => Some(mount.clone()),
            _ => None,
        };
        assert_eq!(Package::detect(None, Some(exe.clone()), vars), Some(Package::AppImage(image.clone())));
        assert_eq!(Package::detect(None, Some(exe.clone()), |_| None), Some(Package::Plain(exe.clone())));
        // An ordinary program started from the terminal of another AppImage.
        let other = dir.join("ccs");
        std::fs::write(&other, "").unwrap();
        assert_eq!(Package::detect(None, Some(other.clone()), vars), Some(Package::Plain(other.clone())));
        let rebuilt = PathBuf::from(format!("{} (deleted)", other.display()));
        assert_eq!(Package::detect(None, Some(rebuilt), |_| None), Some(Package::Plain(other)));
        assert_eq!(Package::detect(None, Some(dir.join("missing")), |_| None), None);
        let info = "[Application]\nname=pl.ccs.Studio\nruntime=runtime/x\n\n[Context]\nshared=network;\nfilesystems=xdg-desktop;home:ro;\n";
        let p = Package::detect(Some(info), Some(exe), vars).unwrap();
        assert_eq!(p, Package::Flatpak { id: "pl.ccs.Studio".into(), filesystems: vec!["xdg-desktop".into(), "home:ro".into()] });
        assert!(p.check_access().is_ok());
        let closed = Package::Flatpak { id: "pl.ccs.Studio".into(), filesystems: vec!["home:ro".into()] };
        assert!(closed.check_access().unwrap_err().contains("--filesystem=xdg-desktop:create pl.ccs.Studio"));
    }

    #[test]
    fn existing_shortcut_is_found_under_any_name() {
        let t = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(t.path()).unwrap();
        let (exe, desk) = (dir.join("a b"), dir.join("Desktop"));
        std::fs::write(&exe, "").unwrap();
        let p = Package::Plain(exe.clone());
        assert_eq!(p.find_in(&desk), None);
        let own = write_entry(&desk, &p, Place::Desktop).unwrap();
        assert_eq!(p.find_in(&desk), Some(own.clone()));
        // The same file, but a different program.
        assert_eq!(Package::Plain(dir.join("a")).find_in(&desk), None);
        std::fs::rename(&own, desk.join("Moje IDE.desktop")).unwrap();
        assert_eq!(p.find_in(&desk), Some(desk.join("Moje IDE.desktop")));

        let odd = Path::new("/x y/5%$a\\b\"c");
        assert_eq!(words(&format!("{} %f", quoted(odd))), [odd.to_str().unwrap(), "%f"]);

        let p = Package::Plain("/x/ccs".into());
        for (entry, found) in [
            ("[Desktop Entry]\nExec=/x/ccs %f\n", true), ("[Desktop Entry]\nExec=env A=1 /x/ccs\n", true), ("[Desktop Entry]\nExec = \"/x/ccs\"\n", true),
            ("[Desktop Entry]\nExec=/x/ccs2 %f\n", false), ("[Desktop Entry]\nExec=code /x/ccs/file\n", false), ("[Desktop Entry]\nExec=/x/ccs\nHidden=true\n", false),
            ("[Desktop Entry]\nExec=/y\n\n[Desktop Action a]\nExec=/x/ccs\n", false), ("", false),
        ] {
            assert_eq!(p.started_by(entry), found, "{entry}");
        }
        let f = Package::Flatpak { id: "pl.ccs.Studio".into(), filesystems: vec![] };
        assert!(f.started_by("[Desktop Entry]\nExec=/usr/bin/flatpak run --branch=stable pl.ccs.Studio @@ %f @@\n"));
        assert!(!f.started_by("[Desktop Entry]\nExec=/usr/bin/flatpak run pl.ccs.Studio2\n"));
    }

    #[test]
    fn entries_start_the_right_program() {
        let t = tempfile::tempdir().unwrap();
        let flatpak = Package::Flatpak { id: "pl.ccs.Studio".into(), filesystems: vec![] };
        for (p, name, exec) in [
            (Package::Plain("/x/5%$a".into()), FILE, "Exec=\"/x/5%%\\\\$a\" %f\n"),
            (Package::AppImage("/x y/C.AppImage".into()), FILE, "Exec=\"/x y/C.AppImage\" %f\n"),
            (flatpak, "pl.ccs.Studio.desktop", "Exec=flatpak run --file-forwarding pl.ccs.Studio @@ %f @@\nIcon=pl.ccs.Studio\n"),
        ] {
            let file = write_entry(&t.path().join("Desktop"), &p, Place::Desktop).unwrap();
            assert!(file.ends_with(name));
            let entry = std::fs::read_to_string(&file).unwrap();
            assert!(entry.contains(exec), "{p:?}");
            // Only the desktop icon has the short name. The window class must stay the same.
            assert!(entry.contains("\nName=CCStudio\n") && entry.contains("\nStartupWMClass=ControllerCodeStudio\n"));
            assert!(p.desktop_entry(Place::Menu).contains("\nName=ControllerCodeStudio\n"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o111, 0o111);
            }
            if std::env::var_os("CCS_VALIDATE").is_some() {
                assert_eq!(assoc::run("desktop-file-validate", &[&file.to_string_lossy()]), Ok(String::new()));
            }
        }
    }
}
