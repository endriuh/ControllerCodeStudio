//! What the user has open in a project. It changes all the time, so it is kept in the settings directory, in
//! `projects/<name>-<path hash>.json`: in the `.ccsproj` file every opened tab would be a change to commit.

use crate::history::path_hash;
use crate::settings::write_atomic;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DIR: &str = "projects";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    /// The `.ccsproj` file, for whoever looks into the directory.
    project: PathBuf,
    /// Open files (relative to the project directory when possible).
    pub open_files: Vec<PathBuf>,
    pub active_file: Option<PathBuf>,
}

fn file(settings: &Path, project: &Path) -> PathBuf {
    let name = project.file_stem().unwrap_or_default().to_string_lossy();
    settings.join(DIR).join(format!("{name}-{}.json", path_hash(project)))
}

fn read(settings: &Path, project: &Path) -> Option<Workspace> {
    serde_json::from_str(&std::fs::read_to_string(file(settings, project)).ok()?).ok()
}

impl Workspace {
    pub fn new(open_files: Vec<PathBuf>, active_file: Option<PathBuf>) -> Self {
        Self { project: PathBuf::new(), open_files, active_file }
    }

    /// `None` when the project has not been open yet, or when none of its files is left, e.g. after creating it again.
    pub fn load(settings: &Path, project: &Path) -> Option<Self> {
        let w = read(settings, project)?;
        let dir = project.parent()?;
        (w.open_files.is_empty() || w.open_files.iter().any(|f| dir.join(f).is_file())).then_some(w)
    }

    pub fn save(mut self, settings: &Path, project: &Path) -> std::io::Result<()> {
        self.project = project.to_owned();
        if read(settings, project).as_ref() == Some(&self) {
            return Ok(());
        }
        std::fs::create_dir_all(settings.join(DIR))?;
        write_atomic(&file(settings, project), serde_json::to_string_pretty(&self)?.as_bytes())
    }
}

/// Keeps the open files after the project file `old` has been renamed to `new`.
pub fn moved(settings: &Path, old: &Path, new: &Path) -> std::io::Result<()> {
    let Some(mut w) = read(settings, old).filter(|_| old != new) else { return Ok(()) };
    // The project file itself may be open too.
    if let (Some(from), Some(to)) = (old.file_name(), new.file_name()) {
        w.open_files.iter_mut().chain(&mut w.active_file).filter(|f| f.as_os_str() == from).for_each(|f| *f = to.into());
    }
    w.save(settings, new)?;
    std::fs::remove_file(file(settings, old))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_project_has_its_file() {
        let t = tempfile::tempdir().unwrap();
        let (cfg, a, b) = (t.path().join("cfg"), t.path().join("a/a.ccsproj"), t.path().join("b/a.ccsproj"));
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::write(&a, "{}").unwrap();
        assert_eq!(Workspace::load(&cfg, &a), None);
        let open = Workspace::new(vec!["a.ccsproj".into(), "main/gone.c".into()], Some("a.ccsproj".into()));
        open.clone().save(&cfg, &a).unwrap();
        Workspace::default().save(&cfg, &b).unwrap();
        assert_eq!(Workspace::load(&cfg, &a).unwrap().open_files, open.open_files);
        assert!(Workspace::load(&cfg, &b).unwrap().open_files.is_empty(), "all tabs were closed");

        assert_eq!(Workspace::load(&cfg, &a).unwrap().project, a);

        let new = t.path().join("a/new.ccsproj");
        std::fs::rename(&a, &new).unwrap();
        assert_eq!(Workspace::load(&cfg, &a), None, "no file is left");
        moved(&cfg, &a, &new).unwrap();
        let open = Workspace::load(&cfg, &new).unwrap();
        assert_eq!((open.open_files[0].as_path(), open.active_file), (Path::new("new.ccsproj"), Some("new.ccsproj".into())));
        assert_eq!(std::fs::read_dir(cfg.join(DIR)).unwrap().count(), 2);
    }
}
