//! New files from the “New” menu in the tree: names, extensions and initial content.

use crate::idf::Family;
use crate::{import, project, style::CodeStyle};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

pub const CMAKE: &str = "CMakeLists.txt";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A pair of files: `.cpp` and a header.
    Class,
    /// A class entirely in a header.
    Instance,
    Source,
    Header,
    Html,
}

impl Kind {
    /// Extensions to choose from; the first one is the default.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Class | Self::Instance | Self::Header => &[".h", ".hpp"],
            Self::Source => &[".c", ".cpp"],
            Self::Html => &[".html"],
        }
    }

    /// The name without an extension that the user may have added themselves.
    fn stem(self, name: &str) -> &str {
        let class = (self == Self::Class).then_some(".cpp");
        self.extensions().iter().copied().chain(class).find_map(|e| name.strip_suffix(e)).filter(|s| !s.is_empty()).unwrap_or(name)
    }

    fn files(self, name: &str, ext: &str, style: &CodeStyle) -> Vec<(String, String)> {
        let stem = self.stem(name);
        let file = format!("{stem}{ext}");
        let class = class_name(stem);
        match self {
            Self::Class => {
                let code = style.class_source(&file, &class);
                vec![(file.clone(), style.class_header(&file, &class, false)), (format!("{stem}.cpp"), code)]
            }
            Self::Instance => vec![(file.clone(), style.class_header(&file, &class, true))],
            Self::Header => vec![(file.clone(), style.header(&file, ""))],
            Self::Source => vec![(file, String::new())],
            Self::Html => {
                let html = "<!DOCTYPE html>\n<html>\n<head>\n    <meta charset=\"utf-8\">\n    <title></title>\n</head>\n<body>\n\n</body>\n</html>\n";
                vec![(file, html.into())]
            }
        }
    }
}

/// A valid C++ class name made from the file name.
fn class_name(stem: &str) -> String {
    let s: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    if s.starts_with(|c: char| c.is_ascii_digit()) { format!("_{s}") } else { s }
}

/// Creates a file with content; does not overwrite an existing one.
pub fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let mut file = std::fs::File::create_new(path).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => tr!("file.exists").into(),
        _ => e.to_string(),
    })?;
    file.write_all(text.as_bytes()).map_err(|e| {
        let _ = std::fs::remove_file(path);
        e.to_string()
    })
}

/// Creates all files of the given kind or none.
pub fn create(kind: Kind, dir: &Path, name: &str, ext: &str, style: &CodeStyle) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut done: Vec<PathBuf> = vec![];
    for (file, text) in kind.files(name, ext, style) {
        let path = dir.join(file);
        if let Err(e) = write_new(&path, &text) {
            for p in done {
                let _ = std::fs::remove_file(p);
            }
            return Err(e);
        }
        done.push(path);
    }
    Ok(done)
}

/// Creates `CMakeLists.txt`: the main one when `project` gives the project name, and in another folder a component file.
pub fn create_cmake(dir: &Path, project: Option<&str>, family: Family) -> Result<PathBuf, String> {
    let path = dir.join(CMAKE);
    let text = match project {
        Some(name) => project::root_cmake(name),
        None => import::folder_cmake(dir),
    };
    write_new(&path, &family.cmake(text))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(kind: Kind, name: &str, ext: &str) -> Vec<String> {
        kind.files(name, ext, &CodeStyle::default()).into_iter().map(|(f, _)| f).collect()
    }

    #[test]
    fn typed_extension_is_not_doubled() {
        assert_eq!(names(Kind::Class, "Led", ".hpp"), ["Led.hpp", "Led.cpp"]);
        assert_eq!(names(Kind::Class, "Led.cpp", ".h"), ["Led.h", "Led.cpp"]);
        assert_eq!(names(Kind::Source, "a.c", ".cpp"), ["a.cpp"]);
        assert_eq!(names(Kind::Header, "a.b", ".h"), ["a.b.h"]);
        assert_eq!(names(Kind::Html, "index.html", ".html"), ["index.html"]);
        assert_eq!(names(Kind::Header, ".h", ".h"), [".h.h"]);
    }

    #[test]
    fn class_name_is_valid() {
        assert_eq!(class_name("my-led 2"), "my_led_2");
        assert_eq!(class_name("7seg"), "_7seg");
    }

    #[test]
    fn class_is_created_whole_or_not_at_all() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("Led.cpp"), "mine").unwrap();
        assert!(create(Kind::Class, t.path(), "Led", ".h", &CodeStyle::default()).is_err());
        assert!(!t.path().join("Led.h").exists());
        assert_eq!(std::fs::read_to_string(t.path().join("Led.cpp")).unwrap(), "mine");
    }

    #[test]
    fn cmake_fits_folder() {
        let t = tempfile::tempdir().unwrap();
        let sub = t.path().join("led");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("b.cpp"), "").unwrap();
        std::fs::write(sub.join("a.c"), "").unwrap();
        let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
        let text = read(create_cmake(&sub, None, Family::Esp32).unwrap());
        assert!(text.contains("set(SRCS\n    \"a.c\"\n    \"b.cpp\"\n)") && text.contains("INCLUDE_DIRS \".\"\n"), "{text}");
        assert!(create_cmake(&sub, None, Family::Esp32).is_err());
        assert!(read(create_cmake(t.path(), Some("sample"), Family::Esp32).unwrap()).contains("project(sample)"));
    }
}
