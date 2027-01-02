//! The interface language. The texts are in the `lang/*.ccsl` files (JSON: key → text) built into the program and copied to the `lang`
//! directory next to the settings. The user can correct them there and add their own.

use crate::settings::write_atomic;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};

type Texts = HashMap<String, String>;

const EXT: &str = "ccsl";
const NAME: &str = "language.name";
/// The default language.
pub const DEFAULT: &str = "en";
/// The content of the built-in languages copied last (JSON: code → file).
/// Its name comes from earlier versions: with another one the copies they made would look like files changed by the user.
const COPIES: &str = ".kopie.json";
const BUILTIN: [(&str, &str); 2] =
    [("pl", include_str!("../lang/pl.ccsl")), ("en", include_str!("../lang/en.ccsl"))];

/// English is complete and fills the gaps in the other languages.
static ENGLISH: LazyLock<Texts> = LazyLock::new(|| parse(BUILTIN[1].1).expect("the built-in language is valid"));
static CURRENT: RwLock<Option<&'static Texts>> = RwLock::new(None);

#[derive(Clone, Debug, PartialEq)]
pub struct Language {
    /// The file name without the extension, e.g. `pl`.
    pub code: String,
    pub name: String,
}

/// Text in the selected language: `tr!("key")` gives `&'static str`, and `tr!("key", error, path = p.display())` a `String` with the
/// values inserted.
#[macro_export]
macro_rules! tr {
    (@value $n:ident) => { $n };
    (@value $n:ident $v:expr) => { $v };
    ($key:literal) => { $crate::lang::text($key) };
    ($key:literal, $($n:ident $(= $v:expr)?),+ $(,)?) => {
        $crate::lang::fill($crate::lang::text($key), &[$((stringify!($n), &$crate::tr!(@value $n $($v)?))),+])
    };
}

pub fn text(key: &'static str) -> &'static str {
    let current = *CURRENT.read().unwrap_or_else(|e| e.into_inner());
    let english: &'static Texts = &ENGLISH;
    current.and_then(|t| t.get(key)).or_else(|| english.get(key)).map_or(key, String::as_str)
}

/// Inserts values in place of `{name}`. Braces inside the values themselves do not matter.
pub fn fill(template: &str, values: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let value = rest.find('}').and_then(|end| Some((end, values.iter().find(|(n, _)| *n == &rest[1..end])?.1)));
        if let Some((end, v)) = value {
            out.push_str(&v.to_string());
            rest = &rest[end + 1..];
        } else {
            out.push('{');
            rest = &rest[1..];
        }
    }
    out + rest
}

fn parse(json: &str) -> Result<Texts, String> {
    let texts: Texts = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if texts.get(NAME).is_none_or(|n| n.trim().is_empty()) {
        return Err(tr!("lang.no_name").into());
    }
    Ok(texts)
}

/// Places for values in a text, e.g. `{file}`.
fn slots(text: &str) -> BTreeSet<&str> {
    text.split('{').skip(1).filter_map(|s| s.split_once('}')).map(|(n, _)| n).collect()
}

pub fn user_dir(settings_dir: &Path) -> PathBuf {
    settings_dir.join("lang")
}

/// Copies the built-in languages to the user's directory. Refreshes copies from a previous version of the program and leaves files changed
/// by the user alone. Write errors do no harm: the built-in texts remain.
pub fn install(settings_dir: &Path) {
    let dir = user_dir(settings_dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let old: Texts =
        std::fs::read_to_string(dir.join(COPIES)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let mut copies = old.clone();
    for (code, json) in BUILTIN {
        let file = dir.join(format!("{code}.{EXT}"));
        let ours = match std::fs::read(&file) {
            Ok(now) if now == json.as_bytes() => true,
            Ok(now) => old.get(code).is_some_and(|c| c.as_bytes() == now) && write_atomic(&file, json.as_bytes()).is_ok(),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound && write_atomic(&file, json.as_bytes()).is_ok(),
        };
        if ours {
            copies.insert(code.into(), json.into());
        }
    }
    if copies != old && let Ok(json) = serde_json::to_vec(&copies) {
        let _ = write_atomic(&dir.join(COPIES), &json);
    }
}

/// Checks the file and only copies a valid one to the user's directory. The user's translation being replaced stays next to it as `.bak`.
pub fn import(settings_dir: &Path, from: &Path) -> Result<Language, String> {
    let code = from
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|_| from.extension().is_some_and(|e| e == EXT))
        .ok_or(tr!("lang.bad_extension"))?;
    let json = std::fs::read_to_string(from).map_err(|e| e.to_string())?;
    let mut texts = parse(&json)?;
    let name = texts.remove(NAME).unwrap_or_default();
    // Unknown keys may come from another version of the program, so they are not an error.
    texts.retain(|k, _| ENGLISH.contains_key(k));
    if texts.is_empty() {
        return Err(tr!("lang.no_texts").into());
    }
    let mut bad: Vec<_> = texts.iter().filter(|(k, v)| !usable(k, v)).map(|(k, _)| k.as_str()).collect();
    if !bad.is_empty() {
        bad.sort_unstable();
        let more = if bad.len() > 5 { ", …" } else { "" };
        bad.truncate(5);
        return Err(tr!("lang.bad_texts", keys = bad.join(", ") + more));
    }
    let dir = user_dir(settings_dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{code}.{EXT}"));
    if let Ok(old) = std::fs::read(&file)
        && old != json.as_bytes()
        && !BUILTIN.iter().any(|(_, b)| b.as_bytes() == old)
    {
        write_atomic(&dir.join(format!("{code}.{EXT}.bak")), &old).map_err(|e| e.to_string())?;
    }
    write_atomic(&file, json.as_bytes()).map_err(|e| e.to_string())?;
    Ok(Language { code: code.into(), name })
}

/// A text with different places for values would lose e.g. the file name or the error message.
fn usable(key: &str, text: &str) -> bool {
    !text.trim().is_empty() && ENGLISH.get(key).is_some_and(|p| slots(p) == slots(text))
}

/// Built-in languages and those added by the user, and descriptions of files that cannot be loaded.
pub fn available(settings_dir: &Path) -> (Vec<Language>, Vec<String>) {
    let mut list: Vec<Language> = BUILTIN
        .iter()
        .filter_map(|(code, json)| Some(Language { code: (*code).into(), name: parse(json).ok()?.remove(NAME)? }))
        .collect();
    let mut errors = vec![];
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(user_dir(settings_dir)).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    for file in files.iter().filter(|f| f.extension().is_some_and(|e| e == EXT)) {
        let Some(code) = file.file_stem().and_then(|s| s.to_str()) else { continue };
        match read(file) {
            Ok(mut texts) => {
                let name = texts.remove(NAME).unwrap_or_default();
                match list.iter_mut().find(|l| l.code == code) {
                    Some(l) => l.name = name,
                    None => list.push(Language { code: code.into(), name }),
                }
            }
            Err(error) => errors.push(tr!("lang.bad_file", file = file.display(), error)),
        }
    }
    (list, errors)
}

fn read(file: &Path) -> Result<Texts, String> {
    parse(&std::fs::read_to_string(file).map_err(|e| e.to_string())?)
}

/// The texts of a language: the user's file takes precedence over the built-in one.
fn load(settings_dir: &Path, code: &str) -> Texts {
    let mut texts = BUILTIN.iter().find(|(c, _)| *c == code).and_then(|(_, j)| parse(j).ok()).unwrap_or_default();
    if let Ok(user) = read(&user_dir(settings_dir).join(format!("{code}.{EXT}"))) {
        texts.extend(user.into_iter().filter(|(k, v)| usable(k, v)));
    }
    texts
}

/// Switches the language of the whole program.
pub fn set(settings_dir: &Path, code: &str) {
    // The texts live until the program ends, so `tr!` does not have to copy them in every frame.
    let texts: &'static Texts = Box::leak(Box::new(load(settings_dir, code)));
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(texts);
}

/// Sets the language at start. When `code` is unknown, chooses the default one.
pub fn start(settings_dir: &Path, code: &mut String) -> (Vec<Language>, Vec<String>) {
    let (list, _) = available(settings_dir);
    if !list.iter().any(|l| l.code == *code) {
        *code = DEFAULT.into();
    }
    set(settings_dir, code);
    // A second time, so that the error descriptions are already in the right language.
    available(settings_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_languages_match() {
        let polish = parse(BUILTIN[0].1).unwrap();
        for (code, json) in BUILTIN {
            let texts = parse(json).unwrap();
            let keys = |t: &Texts| t.keys().cloned().collect::<BTreeSet<_>>();
            let diff: Vec<_> = keys(&polish).symmetric_difference(&keys(&texts)).cloned().collect();
            assert!(diff.is_empty(), "{code}: different keys: {diff:?}");
            for (k, v) in &texts {
                assert_eq!(slots(v), slots(&polish[k]), "{code}: {k}");
                assert!(!v.trim().is_empty(), "{code}: {k} is empty");
            }
        }
    }

    /// Every key from the code is in the file and has the same values to insert, and the file has no unnecessary ones.
    #[test]
    fn keys_in_code_exist() {
        let mut used = BTreeSet::from([NAME.to_owned()]);
        for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap().flatten() {
            if f.path().is_dir() {
                continue;
            }
            if f.file_name() == "lang.rs" {
                used.extend([
                    "lang.bad_extension".into(),
                    "lang.bad_file".into(),
                    "lang.bad_texts".into(),
                    "lang.no_name".into(),
                    "lang.no_texts".into(),
                ]);
                continue;
            }
            // `include_str!` ends like `tr!`.
            let code = std::fs::read_to_string(f.path()).unwrap().replace("include_str!(", "");
            for part in code.split("tr!(\"").skip(1) {
                let (key, rest) = part.split_once('"').unwrap();
                let text = ENGLISH.get(key).unwrap_or_else(|| panic!("{:?}: missing key {key}", f.file_name()));
                assert_eq!(rest.starts_with(')'), slots(text).is_empty(), "{key}: values to insert");
                for s in slots(text) {
                    assert!(rest.split(['(', ' ', ',', ')', '\n']).any(|w| w == s), "{key}: missing value {s}");
                }
                used.insert(key.to_owned());
            }
        }
        let unused: Vec<_> = ENGLISH.keys().filter(|k| !used.contains(*k)).collect();
        assert!(unused.is_empty(), "unused keys: {unused:?}");
    }

    #[test]
    fn values_are_inserted_once() {
        assert_eq!(fill("{a} i {b}, {c} {", &[("a", &"{b}"), ("b", &2)]), "{b} i 2, {c} {");
    }

    #[test]
    fn builtin_languages_are_copied() {
        let t = tempfile::tempdir().unwrap();
        let dir = user_dir(t.path());
        let get = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
        install(t.path());
        assert_eq!((get("pl.ccsl").as_str(), get("en.ccsl").as_str()), (BUILTIN[0].1, BUILTIN[1].1));
        assert_eq!(available(t.path()).0.len(), 2);

        // Without the files the built-in texts are used.
        std::fs::remove_dir_all(&dir).unwrap();
        let (list, errors) = available(t.path());
        assert_eq!((list.len(), errors.len()), (2, 0));
        assert_eq!(load(t.path(), "en")["common.close"], "Close");

        // A copy from a previous version is refreshed, and a file changed by the user stays.
        std::fs::create_dir_all(&dir).unwrap();
        let old = r#"{"language.name": "Old"}"#;
        let mine = r#"{"language.name": "Mine"}"#;
        std::fs::write(dir.join(COPIES), serde_json::json!({"pl": old, "en": old}).to_string()).unwrap();
        std::fs::write(dir.join("en.ccsl"), old).unwrap();
        std::fs::write(dir.join("pl.ccsl"), mine).unwrap();
        install(t.path());
        assert_eq!((get("pl.ccsl").as_str(), get("en.ccsl").as_str()), (mine, BUILTIN[1].1));
    }

    #[test]
    fn only_valid_files_are_imported() {
        let t = tempfile::tempdir().unwrap();
        let dir = user_dir(t.path());
        let from = |name: &str, json: &str| {
            let f = t.path().join(name);
            std::fs::write(&f, json).unwrap();
            import(t.path(), &f)
        };
        for (name, json) in [
            ("de.ccsl", "{"),
            ("de.ccsl", r#"{"common.close": "Schließen"}"#),
            ("de.ccsl", r#"{"language.name": "Deutsch", "other": "x"}"#),
            ("de.ccsl", r#"{"language.name": "Deutsch", "delete.failed": "ohne Platzhalter"}"#),
            ("de.ccsl", r#"{"language.name": "Deutsch", "common.close": " "}"#),
            ("de.json", r#"{"language.name": "Deutsch", "common.close": "Schließen"}"#),
        ] {
            assert!(from(name, json).is_err(), "{name}: {json}");
            assert!(!dir.exists(), "a bad file does not get into the directory");
        }
        let good = r#"{"language.name": "Deutsch", "common.close": "Schließen", "new.key": "x"}"#;
        assert_eq!(from("de.ccsl", good), Ok(Language { code: "de".into(), name: "Deutsch".into() }));
        assert_eq!(std::fs::read_to_string(dir.join("de.ccsl")).unwrap(), good);
        from("de.ccsl", r#"{"language.name": "Deutsch", "common.close": "Zu"}"#).unwrap();
        assert_eq!(load(t.path(), "de")["common.close"], "Zu");
        assert_eq!(std::fs::read_to_string(dir.join("de.ccsl.bak")).unwrap(), good);
    }

    #[test]
    fn user_files_add_and_correct_languages() {
        let t = tempfile::tempdir().unwrap();
        let dir = user_dir(t.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("de.ccsl"),
            r#"{"language.name": "Deutsch", "common.close": "Schließen", "delete.failed": "ohne Platzhalter"}"#,
        )
        .unwrap();
        std::fs::write(dir.join("bad.ccsl"), "{").unwrap();
        std::fs::write(dir.join("no-name.ccsl"), "{}").unwrap();
        let (list, errors) = available(t.path());
        let codes: Vec<_> = list.iter().map(|l| l.code.as_str()).collect();
        assert_eq!(codes, ["pl", "en", "de"]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        let de = load(t.path(), "de");
        assert_eq!(de["common.close"], "Schließen");
        assert!(!de.contains_key("delete.failed"), "English replaces a bad text");
    }
}
