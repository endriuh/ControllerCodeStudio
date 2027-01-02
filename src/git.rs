//! Git commands without the interface. The functions wait for `git`, so they are called in a thread (`App::job`). Network commands run in
//! the terminal (`git_ui.rs`), because they may ask for a password.

use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// The most commits in one list.
const MAX_COMMITS: &str = "--max-count=300";
/// Longer results are cut, so that they do not clog the window.
const MAX_TEXT: usize = 4_000_000;
const CONFLICT_MARKS: [&str; 2] = ["<<<<<<< ", ">>>>>>> "];

/// A changed file: the state in the index and in the working directory, as in `git status --porcelain`.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// Relative to the repository, with `/` separators.
    pub path: String,
    pub index: char,
    pub work: char,
}

impl Change {
    pub fn untracked(&self) -> bool {
        self.work == '?'
    }

    pub fn conflict(&self) -> bool {
        self.index == 'U' || self.work == 'U' || matches!((self.index, self.work), ('A', 'A') | ('D', 'D'))
    }

    /// Whether the file is in the last commit, i.e. can be restored from there.
    fn in_head(&self) -> bool {
        if self.conflict() {
            return !matches!((self.index, self.work), ('U', 'A') | ('D', _));
        }
        self.index != 'A' && self.work != 'A' && !self.untracked()
    }

    /// Whether the file appeared after the last commit, so returning to that commit means deleting it.
    pub fn is_new(&self) -> bool {
        !self.conflict() && !self.in_head()
    }

    /// Whether [`rollback`] may delete this new file.
    pub fn removable(&self) -> bool {
        let name = self.path.rsplit('/').next().unwrap_or_default();
        // A path with `/` at the end is another repository. The project file and the configuration are made by the program itself,
        // and losing them would change more than what the user has just added.
        self.is_new() && !name.is_empty() && name != "sdkconfig" && !name.ends_with(".ccsproj")
    }

    /// One letter of the state; the interface shows it as a color (`git_ui::change_color`).
    pub fn letter(&self) -> char {
        match (self.index, self.work) {
            _ if self.conflict() => '!',
            _ if self.untracked() => '?',
            (_, 'D') | ('D', ' ') => 'D',
            ('A', _) | (_, 'A') => 'A',
            _ => 'M',
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    /// The short hash of the first parent; empty for the first commit.
    pub parent: String,
    /// The same moment as `date`, in seconds since 1970.
    pub time: i64,
    pub author: String,
    pub date: String,
    pub refs: String,
    pub subject: String,
}

/// The repository state needed by the windows.
#[derive(Clone, Debug, Default)]
pub struct Info {
    /// Empty when HEAD does not point to a branch.
    pub branch: String,
    /// The repository has at least one commit.
    pub has_head: bool,
    pub branches: Vec<String>,
    /// With the name of the remote repository, e.g. `origin/main`.
    pub remote_branches: Vec<String>,
    pub remotes: Vec<(String, String)>,
    /// The remote repository and branch tracked by the current branch.
    pub upstream: Option<(String, String)>,
    pub outgoing: Vec<Commit>,
    pub recent: Vec<Commit>,
    pub changes: Vec<Change>,
    pub stashes: Vec<String>,
    /// An interrupted operation, e.g. `merge` or `rebase`, that must be finished or aborted.
    pub state: Option<&'static str>,
    pub merge_message: String,
    pub last_message: String,
    pub user: String,
    pub email: String,
}

/// The directory of the repository that contains `path`. In a submodule it is the submodule's directory.
pub fn root_of(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|d| d.join(".git").exists()).map(Path::to_owned)
}

/// The directory with the repository data, determined without running `git`.
fn dot_git(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    // In a submodule and an additional working directory `.git` is a file with a path.
    match std::fs::read_to_string(&dot) {
        Ok(t) => Some(root.join(t.strip_prefix("gitdir:")?.trim())),
        Err(_) => Some(dot),
    }
}

/// Changes when HEAD starts pointing to another commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    root: PathBuf,
    files: Vec<FileState>,
}

type FileState = Option<(std::time::SystemTime, u64)>;

fn file_state(file: &Path) -> FileState {
    std::fs::metadata(file).ok().and_then(|m| Some((m.modified().ok()?, m.len())))
}

/// Changes after a commit, after adding files to the index and after a change of one of the `files`. It does not run `git`.
pub fn quick_state<'a>(root: &Path, files: impl Iterator<Item = &'a Path>) -> (Option<Stamp>, Vec<FileState>) {
    let index = dot_git(root).map(|d| file_state(&d.join("index")));
    (stamp(root), index.into_iter().chain(files.map(file_state)).collect())
}

/// Reads only the dates and sizes of files, so it can be called often.
pub fn stamp(root: &Path) -> Option<Stamp> {
    let dir = dot_git(root)?;
    let mut files = vec![dir.join("HEAD"), dir.join("logs/HEAD"), dir.join("reftable/tables.list")];
    // Without the log (`core.logAllRefUpdates=false`) a commit is visible only in the branch file, and that one is shared by the working
    // directories.
    if let Some(name) = std::fs::read_to_string(&files[0]).ok().as_deref().and_then(|h| h.strip_prefix("ref: ")) {
        let common = std::fs::read_to_string(dir.join("commondir")).map_or_else(|_| dir.clone(), |c| dir.join(c.trim()));
        files.push(common.join(name.trim()));
    }
    Some(Stamp { root: root.to_owned(), files: files.iter().map(|f| file_state(f)).collect() })
}

/// Whether a rebase is in progress. Own changes are then at the bottom of a conflict, the other way round than with merge.
pub fn rebasing(root: &Path) -> bool {
    dot_git(root).is_some_and(|d| d.join("rebase-merge").exists() || d.join("rebase-apply/rebasing").exists())
}

/// The current branch, and outside a branch the commit hash. Reads just the `HEAD` file, so it does not run `git`.
pub fn head(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(dot_git(root)?.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: ") {
        // The placeholder name in the new repository format (reftable).
        Some("refs/heads/.invalid") => None,
        Some(r) => Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_owned()),
        None => head.get(..7).map(str::to_owned),
    }
}

/// A path relative to the repository in Git notation; empty for the repository itself.
pub fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
    if cfg!(windows) { rel.replace('\\', "/") } else { rel.into_owned() }
}

/// Without `literal` a name with `*` or a leading `:` would be a pattern.
fn pathspec(rel: &str) -> String {
    if rel.is_empty() { ".".into() } else { format!(":(literal){rel}") }
}

/// Text typed by the user must not be taken for an option.
fn value(text: &str) -> Result<&str, String> {
    let text = text.trim();
    if text.is_empty() || text.starts_with('-') { Err(tr!("git.bad_name", name = text)) } else { Ok(text) }
}

fn exec(root: &Path, args: &[&str], input: Option<&[u8]>) -> Result<std::process::Output, String> {
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound if root.is_dir() => tr!("git.not_installed").to_owned(),
        _ => format!("git: {e}"),
    };
    let mut child = crate::assoc::command("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=false", "-c", "color.ui=false"])
        .args(args)
        // There is no window where one could answer a question or correct the description.
        .envs([("GIT_TERMINAL_PROMPT", "0"), ("GIT_EDITOR", "true"), ("GIT_PAGER", "cat")])
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
        // When git has finished earlier, the reason is in its message.
        let _ = stdin.write_all(data);
    }
    child.wait_with_output().map_err(failed)
}

fn result(out: std::process::Output) -> Result<String, String> {
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(text);
    }
    // Git writes about conflicts to the standard output.
    let all = format!("{}\n{}", String::from_utf8_lossy(&out.stderr).trim(), text.trim());
    Err(match all.trim() {
        "" => format!("git: {}", out.status),
        t => t.to_owned(),
    })
}

pub fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    result(exec(root, args, None)?)
}

/// Runs a command for files. The list goes through the input, because it could exceed the command line length.
fn run_for(root: &Path, args: &[&str], paths: &[String]) -> Result<String, String> {
    let list: String = paths.iter().map(|p| pathspec(p) + "\0").collect();
    let args = [args, &["--pathspec-from-file=-", "--pathspec-file-nul"]].concat();
    result(exec(root, &args, Some(list.as_bytes()))?)
}

fn line(root: &Path, args: &[&str]) -> String {
    run(root, args).map(|t| t.trim().to_owned()).unwrap_or_default()
}

fn parse_status(text: &str) -> Vec<Change> {
    let mut list: Vec<Change> = vec![];
    for entry in text.split('\0') {
        let mut c = entry.chars();
        let (Some(index), Some(work), Some(' ')) = (c.next(), c.next(), c.next()) else { continue };
        let path = c.as_str().to_owned();
        // A file removed from the index but still present on disk has two entries.
        match list.iter_mut().find(|o| index == '?' && o.path == path) {
            Some(old) => old.work = 'M',
            None => list.push(Change { path, index, work }),
        }
    }
    list
}

pub fn changes(root: &Path) -> Result<Vec<Change>, String> {
    changes_in(root, root)
}

/// Changes in the folder `dir` of the repository.
pub fn changes_in(root: &Path, dir: &Path) -> Result<Vec<Change>, String> {
    let mut args = vec!["--no-optional-locks", "status", "--porcelain=v1", "-z", "--no-renames", "--untracked-files=all"];
    // Changes inside a submodule are committed in the submodule itself.
    args.push("--ignore-submodules=dirty");
    let spec = pathspec(&relative(root, dir));
    if dir != root {
        args.extend(["--", &spec]);
    }
    run(root, &args).map(|t| parse_status(&t))
}

fn commits(root: &Path, args: &[&str]) -> Result<Vec<Commit>, String> {
    let base = ["log", "-z", "--no-show-signature", "--format=%H%x1f%h%x1f%p%x1f%at%x1f%an%x1f%ad%x1f%D%x1f%s", "--date=format:%Y-%m-%d %H:%M"];
    let text = run(root, &[&base, args].concat())?;
    Ok(text
        .split('\0')
        .filter_map(|c| {
            let mut f = c.split('\x1f').map(str::to_owned);
            Some(Commit {
                hash: f.next()?,
                short: f.next()?,
                parent: f.next()?.split(' ').next().unwrap_or_default().to_owned(),
                time: f.next()?.parse().unwrap_or(0),
                author: f.next()?,
                date: f.next()?,
                refs: f.next()?,
                subject: f.next()?,
            })
        })
        .collect())
}

/// The history of the whole repository or of a file or folder.
pub fn log(root: &Path, path: &Path) -> Result<Vec<Commit>, String> {
    let rel = relative(root, path);
    if rel.is_empty() {
        return commits(root, &[MAX_COMMITS, "HEAD", "--branches", "--remotes", "--tags"]);
    }
    // `--follow` also shows the history from before a rename, but works for a single file only.
    if path.is_dir() { commits(root, &[MAX_COMMITS, "--", &pathspec(&rel)]) } else { commits(root, &[MAX_COMMITS, "--follow", "--", &rel]) }
}

/// The name of a file before and after every commit of its history, because it may have been renamed.
pub fn names(root: &Path, path: &Path, commits: &[Commit]) -> Result<Vec<(String, String)>, String> {
    let rel = relative(root, path);
    let args = ["log", "-z", "--no-show-signature", "--no-ext-diff", "--name-status", "--format=%x1e%H", MAX_COMMITS, "--follow", "--", &rel];
    let text = run(root, &args)?;
    let mut renamed: HashMap<&str, (&str, &str)> = HashMap::new();
    let mut hash = "";
    let mut parts = text.split('\0');
    while let Some(part) = parts.next() {
        let part = part.trim_start_matches('\n');
        if let Some(h) = part.strip_prefix('\x1e') {
            hash = h.trim_end();
        } else if part.starts_with(['R', 'C']) {
            if let (Some(old), Some(new)) = (parts.next(), parts.next()) {
                renamed.insert(hash, (old, new));
            }
        } else {
            parts.next();
        }
    }
    // From the newest commit back; Git does not list the files of merges.
    let mut now = rel.as_str();
    Ok(commits
        .iter()
        .map(|c| {
            let (old, new) = renamed.get(c.hash.as_str()).copied().unwrap_or((now, now));
            now = old;
            (old.to_owned(), new.to_owned())
        })
        .collect())
}

fn state(dir: &Path) -> Option<&'static str> {
    [
        ("rebase-apply/applying", "am"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ]
    .into_iter()
    .find(|(file, _)| dir.join(file).exists())
    .map(|(_, name)| name)
}

fn git_dir(root: &Path) -> PathBuf {
    line(root, &["rev-parse", "--absolute-git-dir"]).into()
}

pub fn info(root: &Path) -> Result<Info, String> {
    let mut i = Info { changes: changes(root)?, ..Info::default() };
    i.branch = line(root, &["symbolic-ref", "--short", "-q", "HEAD"]);
    i.has_head = has_head(root);
    for r in line(root, &["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"]).lines() {
        if let Some(b) = r.strip_prefix("refs/heads/") {
            i.branches.push(b.into());
        } else if let Some(b) = r.strip_prefix("refs/remotes/").filter(|b| !b.ends_with("/HEAD")) {
            i.remote_branches.push(b.into());
        }
    }
    for entry in run(root, &["config", "-z", "--get-regexp", r"^remote\..*\.url$"]).unwrap_or_default().split('\0') {
        if let Some((key, url)) = entry.split_once('\n')
            && let Some(name) = key.strip_prefix("remote.").and_then(|k| k.strip_suffix(".url"))
            && !i.remotes.iter().any(|(n, _)| n == name)
        {
            i.remotes.push((name.into(), url.into()));
        }
    }
    if !i.branch.is_empty() {
        let up = line(root, &["for-each-ref", "--format=%(upstream:remotename)%09%(upstream:remoteref)", &format!("refs/heads/{}", i.branch)]);
        i.upstream = up
            .split_once('\t')
            .and_then(|(remote, b)| Some((remote.to_owned(), b.strip_prefix("refs/heads/")?.to_owned())))
            .filter(|(remote, _)| i.remotes.iter().any(|(n, _)| n == remote));
    }
    if i.has_head {
        // Without a tracked branch, what is to be sent is what no remote repository has.
        i.outgoing = commits(root, &[MAX_COMMITS, "@{upstream}..HEAD"])
            .or_else(|_| commits(root, &[MAX_COMMITS, "HEAD", "--not", "--remotes"]))
            .unwrap_or_default();
        i.recent = commits(root, &["--max-count=30"]).unwrap_or_default();
        i.last_message = line(root, &["log", "-1", "--no-show-signature", "--format=%B"]);
    }
    i.stashes = run(root, &["stash", "list", "-z", "--format=%gs"])
        .unwrap_or_default()
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let dir = git_dir(root);
    i.state = state(&dir);
    if i.state.is_some() {
        let text = std::fs::read_to_string(dir.join("MERGE_MSG")).unwrap_or_default();
        i.merge_message = text.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n").trim().to_owned();
    }
    i.user = line(root, &["config", "user.name"]);
    i.email = line(root, &["config", "user.email"]);
    Ok(i)
}

fn has_head(root: &Path) -> bool {
    last_commit(root).is_some()
}

/// The hash of the last commit; `None` before the first one.
pub fn last_commit(root: &Path) -> Option<String> {
    run(root, &["rev-parse", "-q", "--verify", "HEAD"]).ok().map(|t| t.trim().to_owned())
}

// ------------------------------------------------------------ preview

fn shorten(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n…");
    }
    text
}

/// Differences between `rev` (empty means the last commit) and the files on disk.
pub fn diff(root: &Path, rev: &str, path: &Path) -> Result<String, String> {
    let empty;
    let rev = if !rev.trim().is_empty() {
        value(rev)?
    } else if has_head(root) {
        "HEAD"
    } else {
        // Before the first commit we compare with an empty tree.
        empty = result(exec(root, &["hash-object", "-t", "tree", "--stdin"], Some(b""))?)?.trim().to_owned();
        &empty
    };
    let rel = relative(root, path);
    let spec = pathspec(&rel);
    let text = run(root, &["diff", "--no-ext-diff", rev, "--", &spec])?;
    if text.is_empty() && path.is_file() && run(root, &["ls-files", "--error-unmatch", "--", &spec]).is_err() {
        // `diff` does not show a file outside Git. Code 1 here only means that there are differences.
        let out = exec(root, &["diff", "--no-ext-diff", "--no-index", "--", "/dev/null", &rel], None)?;
        return if out.status.code() == Some(1) { Ok(shorten(String::from_utf8_lossy(&out.stdout).into())) } else { result(out) };
    }
    Ok(shorten(text))
}

pub fn show_commit(root: &Path, hash: &str) -> Result<String, String> {
    run(root, &["show", "--no-ext-diff", "--no-show-signature", "--stat", "--patch", value(hash)?]).map(shorten)
}

pub fn blame(root: &Path, path: &Path) -> Result<String, String> {
    run(root, &["blame", "--date=short", "--", &relative(root, path)]).map(shorten)
}

/// The file content from the last commit.
pub fn revision(root: &Path, path: &Path) -> Result<String, String> {
    let text = run(root, &["show", &format!("HEAD:{}", relative(root, path))])?;
    if text.contains('\0') { Err(tr!("git.binary").into()) } else { Ok(shorten(text)) }
}

/// The file text from the last commit for comparison with the editor; `None` when it is not there.
pub fn base(root: &Path, path: &Path) -> Option<String> {
    blob(root, "HEAD", &relative(root, path))
}

/// The text of a file from the commit `rev`; `None` when it is not there.
fn blob(root: &Path, rev: &str, file: &str) -> Option<String> {
    let text = run(root, &["cat-file", "blob", &format!("{rev}:{file}")]).ok()?;
    Some(if text.contains('\r') { text.replace("\r\n", "\n") } else { text })
}

/// The text of a file from the last commit and from the disk; a side without the file is empty.
pub fn sides(root: &Path, path: &Path) -> Result<(String, String), String> {
    if path.is_dir() {
        // A submodule: Git describes its change with commit hashes.
        return diff(root, "", path).map(|t| (String::new(), t));
    }
    let old = base(root, path).unwrap_or_default();
    let link = path.symlink_metadata().is_ok_and(|m| m.is_symlink());
    let data = if link { std::fs::read_link(path).map(|t| t.to_string_lossy().into_owned().into_bytes()) } else { std::fs::read(path) };
    let data = match data {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if data.contains(&0) || old.contains('\0') {
        return Err(tr!("git.binary").into());
    }
    if data.len().max(old.len()) > MAX_TEXT {
        return Err(tr!("git.too_long").into());
    }
    Ok((old, String::from_utf8_lossy(&data).replace("\r\n", "\n")))
}

/// The text of a file before and after a commit; a side without the file is empty. `old` is its name from before the commit.
pub fn commit_sides(root: &Path, hash: &str, old: &str, new: &str) -> Result<(String, String), String> {
    let hash = value(hash)?;
    let sides = (blob(root, &format!("{hash}^"), old), blob(root, hash, new));
    if sides == (None, None) {
        // A submodule: Git describes its change with commit hashes.
        let args = ["show", "--no-ext-diff", "--no-show-signature", "--first-parent", "-m", "--format=", hash, "--", &pathspec(new)];
        return run(root, &args).map(|t| (String::new(), shorten(t)));
    }
    let (old, new) = (sides.0.unwrap_or_default(), sides.1.unwrap_or_default());
    if old.contains('\0') || new.contains('\0') {
        return Err(tr!("git.binary").into());
    }
    if old.len().max(new.len()) > MAX_TEXT {
        return Err(tr!("git.too_long").into());
    }
    Ok((old, new))
}

/// Files changed by every given commit; for a merge, compared with its first parent.
pub fn files_of(root: &Path, hashes: &[String]) -> Result<HashMap<String, Vec<Change>>, String> {
    let mut all: HashMap<String, Vec<Change>> = HashMap::new();
    if hashes.is_empty() {
        return Ok(all);
    }
    let args = [
        "log", "--stdin", "--no-walk=unsorted", "--first-parent", "-m", "-z", "--name-status", "--no-renames", "--no-show-signature",
        "--no-ext-diff", "--format=%x1e%H",
    ];
    let text = result(exec(root, &args, Some((hashes.join("\n") + "\n").as_bytes()))?)?;
    let mut hash = String::new();
    let mut parts = text.split('\0');
    while let Some(part) = parts.next() {
        let part = part.trim_start_matches('\n');
        if let Some(h) = part.strip_prefix('\x1e') {
            hash = h.to_owned();
            all.entry(hash.clone()).or_default();
        } else if let (Some(work), Some(path)) = (part.chars().next(), parts.next()) {
            all.entry(hash.clone()).or_default().push(Change { path: path.to_owned(), index: ' ', work });
        }
    }
    Ok(all)
}

// ------------------------------------------------------------ changes

/// Files with a conflict in which `<<<<<<<` markers remain.
fn unresolved(root: &Path, files: &[Change]) -> Result<(), String> {
    let left: Vec<_> = files
        .iter()
        .filter(|c| c.conflict())
        .filter(|c| {
            let data = std::fs::read(root.join(&c.path)).unwrap_or_default();
            String::from_utf8_lossy(&data).lines().any(|l| CONFLICT_MARKS.iter().any(|m| l.starts_with(m)))
        })
        .map(|c| c.path.as_str())
        .collect();
    if left.is_empty() { Ok(()) } else { Err(tr!("git.unresolved", files = left.join("\n"))) }
}

/// Adds file deletions to the index too.
fn stage(root: &Path, files: &[Change]) -> Result<(), String> {
    // Git would report deletions already in the index as an unknown path.
    let paths: Vec<_> = files
        .iter()
        .filter(|c| c.work != ' ' || root.join(&c.path).symlink_metadata().is_ok())
        .map(|c| c.path.clone())
        .collect();
    if paths.is_empty() { Ok(()) } else { run_for(root, &["add", "-A"], &paths).map(drop) }
}

pub fn set_user(root: &Path, name: &str, email: &str) -> Result<(), String> {
    run(root, &["config", "user.name", value(name)?])?;
    run(root, &["config", "user.email", value(email)?]).map(drop)
}

#[derive(Clone, Debug, Default)]
pub struct CommitOptions {
    pub amend: bool,
    /// Adds the `Signed-off-by` line.
    pub sign_off: bool,
    /// `Name <e-mail>` when the author is someone else than the user; otherwise empty.
    pub author: String,
}

/// Commits only the indicated files; others, added to the index earlier, stay in it.
pub fn commit(root: &Path, message: &str, selected: &BTreeSet<String>, options: &CommitOptions) -> Result<(), String> {
    let files: Vec<Change> = changes(root)?.into_iter().filter(|c| selected.contains(&c.path)).collect();
    unresolved(root, &files)?;
    stage(root, &files)?;
    let mut args = vec!["commit", "-m", message];
    if options.amend {
        args.push("--amend");
    }
    if options.sign_off {
        args.push("--signoff");
    }
    let author = format!("--author={}", options.author.trim());
    if !options.author.trim().is_empty() {
        args.push(&author);
    }
    // A merge cannot be committed in part.
    if state(&git_dir(root)).is_some() {
        return run(root, &args).map(drop);
    }
    args.push("--only");
    if files.is_empty() {
        return run(root, &args).map(drop);
    }
    run_for(root, &args, &files.into_iter().map(|c| c.path).collect::<Vec<_>>()).map(drop)
}

/// Finishes an interrupted operation (`merge`, `rebase`…) after the conflicts are resolved.
pub fn resume(root: &Path, operation: &str) -> Result<(), String> {
    let files: Vec<_> = changes(root)?.into_iter().filter(Change::conflict).collect();
    unresolved(root, &files)?;
    stage(root, &files)?;
    run(root, &[operation, "--continue"]).map(drop)
}

/// Restores the `selected` files from the last commit and deletes the new ones listed also in `delete`. Other new files stay on disk, only
/// outside Git. Every file is given to `keep` before its content is lost.
pub fn rollback(root: &Path, selected: &BTreeSet<String>, delete: &BTreeSet<String>, keep: impl Fn(&Path)) -> Result<(), String> {
    let deleted = |c: &Change| c.removable() && delete.contains(&c.path);
    let files: Vec<_> = changes(root)?.into_iter().filter(|c| selected.contains(&c.path) && (!c.untracked() || deleted(c))).collect();
    if files.is_empty() {
        return Err(tr!("git.no_changes").into());
    }
    for c in files.iter().filter(|c| c.in_head() || deleted(c)) {
        keep(&root.join(&c.path));
    }
    let names = |ok: &dyn Fn(&Change) -> bool| files.iter().filter(|c| ok(c)).map(|c| c.path.clone()).collect::<Vec<_>>();
    let tracked = names(&|c| !c.untracked());
    if !tracked.is_empty() {
        run_for(root, &["reset", "-q"], &tracked)?;
    }
    let old = names(&Change::in_head);
    if !old.is_empty() {
        run_for(root, &["checkout", "-q"], &old)?;
    }
    for c in files.iter().filter(|c| deleted(c)) {
        let file = root.join(&c.path);
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", file.display())),
            _ => {}
        }
        // Git does not know empty folders, so they would stay after e.g. a new component.
        for dir in file.ancestors().skip(1).take_while(|d| *d != root && d.starts_with(root)) {
            if dir.exists() && !remove_empty(dir) {
                break;
            }
        }
    }
    Ok(())
}

/// Deletes a folder that has no files, also in its subfolders.
fn remove_empty(dir: &Path) -> bool {
    fn folders(dir: &Path) -> Option<Vec<PathBuf>> {
        let mut list = vec![];
        for e in std::fs::read_dir(dir).ok()? {
            let e = e.ok()?;
            if !e.file_type().ok()?.is_dir() {
                return None;
            }
            list.extend(folders(&e.path())?);
        }
        list.push(dir.to_owned());
        Some(list)
    }
    // The subfolders are before the folder they lie in.
    folders(dir).is_some_and(|list| list.iter().all(|d| std::fs::remove_dir(d).is_ok()))
}

/// Whether the change concerns `path` or a file in it.
pub fn covers(root: &Path, path: &Path, c: &Change) -> bool {
    root.join(&c.path).starts_with(path)
}

pub fn add(root: &Path, path: &Path) -> Result<(), String> {
    run(root, &["add", "-A", "--", &pathspec(&relative(root, path))]).map(drop)
}

/// A `.gitignore` entry covering exactly one file or folder.
fn ignore_line(rel: &str, dir: bool) -> String {
    let mut out = String::from("/");
    for c in rel.chars() {
        if matches!(c, '*' | '?' | '[' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    if dir {
        out.push('/');
    } else if out.ends_with(' ') {
        out.insert(out.len() - 1, '\\');
    }
    out
}

pub fn ignore(root: &Path, path: &Path) -> Result<(), String> {
    let file = root.join(".gitignore");
    let mut text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let entry = ignore_line(&relative(root, path), path.is_dir());
    if text.lines().any(|l| l == entry) {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text += &entry;
    text.push('\n');
    crate::settings::write_atomic(&file, text.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))
}

/// Creates a repository with a `.gitignore` in it, so that build results do not get into commits.
pub fn init(dir: &Path) -> Result<(), String> {
    run(dir, &["init"])?;
    let file = dir.join(".gitignore");
    if file.exists() {
        return Ok(());
    }
    crate::settings::write_atomic(&file, b"# Build output\n/build/\n/sdkconfig.old\n").map_err(|e| format!("{}: {e}", file.display()))
}

pub fn merge(root: &Path, branch: &str, no_ff: bool) -> Result<(), String> {
    let mut args = vec!["merge", "--no-edit"];
    if no_ff {
        args.push("--no-ff");
    }
    args.push(value(branch)?);
    run(root, &args).map(drop)
}

pub fn rebase(root: &Path, onto: &str) -> Result<(), String> {
    run(root, &["rebase", value(onto)?]).map(drop)
}

/// Switches to a branch. For a remote one creates a local one with the same name if it does not exist.
pub fn checkout(root: &Path, branch: &str, info: &Info) -> Result<(), String> {
    let branch = value(branch)?;
    if info.branches.iter().any(|b| b == branch) {
        return run(root, &["checkout", branch, "--"]).map(drop);
    }
    let local = info.remotes.iter().find_map(|(r, _)| branch.strip_prefix(r.as_str())?.strip_prefix('/')).unwrap_or(branch);
    if info.branches.iter().any(|b| b == local) {
        return run(root, &["checkout", local, "--"]).map(drop);
    }
    run(root, &["checkout", "-b", local, "--track", branch]).map(drop)
}

pub fn delete_branch(root: &Path, branch: &str, force: bool) -> Result<(), String> {
    run(root, &["branch", if force { "-D" } else { "-d" }, value(branch)?]).map(drop)
}

pub fn new_branch(root: &Path, name: &str, from: &str, checkout: bool) -> Result<(), String> {
    let mut args = if checkout { vec!["checkout", "--no-track", "-b"] } else { vec!["branch", "--no-track"] };
    args.push(value(name)?);
    // Before the first commit HEAD does not exist yet.
    if from.trim() != "HEAD" || has_head(root) {
        args.push(value(from)?);
    }
    run(root, &args).map(drop)
}

pub fn new_tag(root: &Path, name: &str, message: &str, on: &str) -> Result<(), String> {
    let (name, on) = (value(name)?, value(on)?);
    let message = message.trim();
    if message.is_empty() { run(root, &["tag", name, on]) } else { run(root, &["tag", "-a", "-m", message, name, on]) }.map(drop)
}

pub fn reset(root: &Path, mode: &str, to: &str) -> Result<(), String> {
    run(root, &["reset", &format!("--{mode}"), value(to)?, "--"]).map(drop)
}

pub fn stash(root: &Path, message: &str, untracked: bool) -> Result<(), String> {
    if !changes(root)?.iter().any(|c| untracked || !c.untracked()) {
        return Err(tr!("git.no_changes").into());
    }
    let mut args = vec!["stash", "push"];
    if untracked {
        args.push("--include-untracked");
    }
    if !message.trim().is_empty() {
        args.extend(["-m", message.trim()]);
    }
    run(root, &args).map(drop)
}

/// `operation`: `apply`, `pop` or `drop`.
pub fn unstash(root: &Path, operation: &str, index: usize) -> Result<(), String> {
    run(root, &["stash", operation, &format!("stash@{{{index}}}")]).map(drop)
}

pub fn add_remote(root: &Path, name: &str, url: &str) -> Result<(), String> {
    run(root, &["remote", "add", value(name)?, value(url)?]).map(drop)
}

pub fn set_remote_url(root: &Path, name: &str, url: &str) -> Result<(), String> {
    run(root, &["remote", "set-url", value(name)?, value(url)?]).map(drop)
}

pub fn remove_remote(root: &Path, name: &str) -> Result<(), String> {
    run(root, &["remote", "remove", value(name)?]).map(drop)
}

/// Writes uncommitted changes in tracked files to a file.
pub fn create_patch(root: &Path, file: &Path) -> Result<(), String> {
    let out = exec(root, &["diff", "--no-ext-diff", "--binary", "HEAD"], None)?;
    if !out.status.success() {
        return result(out).map(drop);
    }
    if out.stdout.is_empty() {
        return Err(tr!("git.no_changes").into());
    }
    crate::settings::write_atomic(file, &out.stdout).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn apply_patch(root: &Path, file: &Path) -> Result<(), String> {
    run(root, &["apply", "--whitespace=nowarn", "--", &file.to_string_lossy()]).map(drop)
}

// ------------------------------------------------------------ hosting services and names

/// A service that stores repositories and shows them in the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    GitHub,
    GitLab,
    Bitbucket,
    Codeberg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Requests,
    NewRequest,
    Issues,
}

impl Page {
    pub const ALL: [Self; 4] = [Self::Home, Self::Requests, Self::NewRequest, Self::Issues];
}

impl Host {
    pub const ALL: [Self; 4] = [Self::GitHub, Self::GitLab, Self::Bitbucket, Self::Codeberg];

    pub fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Bitbucket => "Bitbucket",
            Self::Codeberg => "Codeberg",
        }
    }

    fn domain(self) -> &'static str {
        match self {
            Self::GitHub => "github.com",
            Self::GitLab => "gitlab.com",
            Self::Bitbucket => "bitbucket.org",
            Self::Codeberg => "codeberg.org",
        }
    }

    /// The end of the page address; `{branch}` stands for the current branch. `None` when the service has no such page.
    pub fn path(self, page: Page) -> Option<&'static str> {
        Some(match (self, page) {
            (_, Page::Home) => "",
            (Self::GitHub | Self::Codeberg, Page::Requests) => "/pulls",
            (Self::GitHub, Page::NewRequest) => "/compare/{branch}?expand=1",
            (Self::Codeberg, Page::NewRequest) => "/compare/{branch}",
            (Self::GitHub | Self::Codeberg, Page::Issues) => "/issues",
            (Self::GitLab, Page::Requests) => "/-/merge_requests",
            (Self::GitLab, Page::NewRequest) => "/-/merge_requests/new?merge_request%5Bsource_branch%5D={branch}",
            (Self::GitLab, Page::Issues) => "/-/issues",
            (Self::Bitbucket, Page::Requests) => "/pull-requests/",
            (Self::Bitbucket, Page::NewRequest) => "/pull-requests/new?source={branch}",
            // Bitbucket removed issues in August 2026.
            (Self::Bitbucket, Page::Issues) => return None,
        })
    }

    /// The repository page from the address of the remote repository.
    pub fn repository(self, url: &str) -> Option<String> {
        let domain = self.domain();
        let rest = url.trim().trim_end_matches('/');
        let rest = rest.strip_suffix(".git").unwrap_or(rest);
        let path = if let Some(p) = rest.strip_prefix("git@").and_then(|r| r.strip_prefix(domain)?.strip_prefix(':')) {
            p
        } else {
            // The address may contain a user name and a token that must not be passed to the browser.
            let (_, after) = rest.split_once("://")?;
            let (host, path) = after.split_once('/')?;
            let host = host.rsplit('@').next()?.split(':').next()?;
            if host != domain {
                return None;
            }
            path
        };
        // Only GitLab has groups inside groups.
        let parts = path.split('/').count();
        let whole = parts == 2 || parts > 2 && self == Self::GitLab;
        (whole && path.split('/').all(|p| !p.is_empty())).then(|| format!("https://{domain}/{path}"))
    }
}

/// The address of a page of the repository in the given service.
pub fn web_page(root: &Path, host: Host, page: Page) -> Result<String, String> {
    let i = info(root)?;
    let tracked = i.upstream.as_ref().map(|(r, _)| r.as_str());
    let mut remotes: Vec<_> = i.remotes.iter().collect();
    remotes.sort_by_key(|(n, _)| (Some(n.as_str()) != tracked, n != "origin"));
    let base = remotes.iter().find_map(|(_, url)| host.repository(url)).ok_or_else(|| tr!("git.not_connected", host = host.name()))?;
    let mut branch = String::new();
    for b in i.upstream.map_or(i.branch, |(_, b)| b).bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            branch.push(b as char);
        } else {
            branch += &format!("%{b:02X}");
        }
    }
    Ok(base + &host.path(page).unwrap_or_default().replace("{branch}", &branch))
}

/// The folder name that `git clone` would choose for the address.
pub fn clone_name(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    url.rsplit(['/', ':', '\\']).next().unwrap_or("").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        init(&root).unwrap();
        run(&root, &["symbolic-ref", "HEAD", "refs/heads/main"]).unwrap();
        set_user(&root, "Ola", "ola@example.com").unwrap();
        run(&root, &["config", "commit.gpgsign", "false"]).unwrap();
        run(&root, &["config", "core.autocrlf", "false"]).unwrap();
        (t, root)
    }

    fn write(root: &Path, name: &str, text: &str) {
        std::fs::write(root.join(name), text).unwrap();
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    fn state_of(root: &Path) -> Vec<(String, char)> {
        changes(root).unwrap().iter().map(|c| (c.path.clone(), c.letter())).collect()
    }

    #[test]
    fn commit_takes_only_selected_files() {
        let (_t, root) = repo();
        write(&root, "a", "1\n");
        write(&root, "*", "1\n");
        write(&root, "żółw file", "completely different content\n");
        assert!(diff(&root, "", &root.join("a")).unwrap().contains("+1"), "before the first commit");
        commit(&root, "first", &set(&["*"]), &Default::default()).unwrap();
        assert_eq!(state_of(&root), [(".gitignore", '?'), ("a", '?'), ("żółw file", '?')].map(|(p, c)| (p.to_owned(), c)));
        commit(&root, "# rest", &set(&["a", "żółw file", ".gitignore"]), &Default::default()).unwrap();
        assert!(changes(&root).unwrap().is_empty());
        // Deleted ones, also already from the index, and an amended last commit.
        run(&root, &["rm", "-q", "a"]).unwrap();
        std::fs::remove_file(root.join("*")).unwrap();
        commit(&root, "deleted", &set(&["a", "*"]), &Default::default()).unwrap();
        commit(&root, "deleted files", &set(&[]), &CommitOptions { amend: true, ..Default::default() }).unwrap();
        let i = info(&root).unwrap();
        assert!(i.changes.is_empty() && i.branch == "main" && i.outgoing.len() == 3);
        assert_eq!(i.recent.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["deleted files", "# rest", "first"]);
        assert_eq!(log(&root, &root.join("żółw file")).unwrap().len(), 1);
        assert!(show_commit(&root, &i.recent[1].hash).unwrap().contains("żółw file"));
        assert!(blame(&root, &root.join("żółw file")).unwrap().contains("Ola"));
    }

    #[test]
    fn commit_options_sides_and_files() {
        let (_t, root) = repo();
        write(&root, "a", "1\n");
        write(&root, "b", "1\n");
        commit(&root, "1", &set(&["a", "b", ".gitignore"]), &Default::default()).unwrap();
        write(&root, "a", "2\r\n");
        std::fs::remove_file(root.join("b")).unwrap();
        std::fs::create_dir(root.join("ż")).unwrap();
        write(&root, "ż/new", "n\n");
        assert_eq!(sides(&root, &root.join("a")), Ok(("1\n".into(), "2\n".into())));
        assert_eq!(sides(&root, &root.join("b")), Ok(("1\n".into(), String::new())));
        assert_eq!(sides(&root, &root.join("ż/new")), Ok((String::new(), "n\n".into())));
        std::fs::write(root.join("bin"), b"\0\x01").unwrap();
        assert!(sides(&root, &root.join("bin")).is_err());

        let options = CommitOptions { sign_off: true, author: "Jan <jan@example.com>".into(), ..Default::default() };
        commit(&root, "2", &set(&["a", "b", "ż/new"]), &options).unwrap();
        let i = info(&root).unwrap();
        assert_eq!(i.recent[0].author, "Jan");
        assert!(i.last_message.contains("Signed-off-by:"), "{}", i.last_message);
        let hashes: Vec<_> = i.recent.iter().map(|c| c.hash.clone()).collect();
        let files = files_of(&root, &hashes).unwrap();
        let names = |n: usize| files[&hashes[n]].iter().map(|c| (c.letter(), c.path.as_str())).collect::<Vec<_>>();
        assert_eq!(names(0), [('M', "a"), ('D', "b"), ('A', "ż/new")]);
        assert_eq!(names(1).len(), 3);
        assert!(files_of(&root, &[]).unwrap().is_empty());
    }

    #[test]
    fn stamp_follows_commits() {
        let (_t, root) = repo();
        let a = root.join("a");
        write(&root, "a", "1\r\n2\n");
        assert_eq!(base(&root, &a), None);
        for log in ["true", "false"] {
            run(&root, &["config", "core.logAllRefUpdates", log]).unwrap();
            let before = stamp(&root).unwrap();
            assert_eq!(stamp(&root).unwrap(), before);
            // The file date has limited precision.
            std::thread::sleep(std::time::Duration::from_millis(20));
            write(&root, "a", &format!("1\r\n{log}\n"));
            commit(&root, "x", &set(&["a"]), &Default::default()).unwrap();
            assert_ne!(stamp(&root).unwrap(), before, "{log}");
            assert_eq!(base(&root, &a).unwrap(), format!("1\n{log}\n"));
        }
        // In an additional working directory the branch file lies in the main repository.
        let other = root.with_file_name("second");
        run(&root, &["worktree", "add", "-q", "-b", "second", &other.to_string_lossy()]).unwrap();
        assert!(stamp(&other).unwrap().files.last().unwrap().is_some());
        assert!(!rebasing(&other));
    }

    #[test]
    fn rollback_deletes_only_indicated_new_files() {
        let (_t, root) = repo();
        write(&root, "a", "1\n");
        write(&root, "b", "1\n");
        commit(&root, "x", &set(&["a", "b", ".gitignore"]), &Default::default()).unwrap();
        write(&root, "a", "2\n");
        std::fs::remove_file(root.join("b")).unwrap();
        write(&root, "fresh", "1\n");
        write(&root, "outside", "1\n");
        add(&root, &root.join("fresh")).unwrap();
        assert_eq!(revision(&root, &root.join("a")).unwrap(), "1\n");
        // A file that is not selected keeps its changes.
        rollback(&root, &set(&["b"]), &set(&[]), |_| ()).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a")).unwrap(), "2\n");
        let every = set(&["a", "b", "fresh", "outside"]);
        rollback(&root, &every, &set(&[]), |_| ()).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a")).unwrap(), "1\n");
        assert!(root.join("b").exists());
        assert_eq!(state_of(&root), [("fresh".to_owned(), '?'), ("outside".into(), '?')]);
        assert!(rollback(&root, &every, &set(&[]), |_| ()).is_err());

        // A new component: its folder disappears together with the files, also with an empty subfolder.
        for f in ["components/led/led.c", "components/led/include/led.h", "x.ccsproj", "sdkconfig"] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            write(&root, f, "1\n");
        }
        std::fs::create_dir_all(root.join("components/led/empty")).unwrap();
        std::fs::create_dir_all(root.join("nested")).unwrap();
        init(&root.join("nested")).unwrap();
        add(&root, &root.join("components/led/led.c")).unwrap();
        let all: BTreeSet<String> = changes(&root).unwrap().into_iter().map(|c| c.path).collect();
        let kept = std::cell::RefCell::new(vec![]);
        let led = set(&["components/led/led.c", "components/led/include/led.h"]);
        rollback(&root, &led, &all, |f| kept.borrow_mut().push(relative(&root, f))).unwrap();
        assert!(!root.join("components").exists() && root.join("fresh").exists());
        assert_eq!(kept.borrow().len(), 2);
        rollback(&root, &all, &all, |_| ()).unwrap();
        assert!(!root.join("fresh").exists() && !root.join("outside").exists());
        assert!(root.join("nested/.git").exists() && root.join("x.ccsproj").exists() && root.join("sdkconfig").exists());
        assert!(rollback(&root, &all, &all, |_| ()).is_err());
    }

    #[test]
    fn conflict_is_resolved_or_aborted() {
        let (_t, root) = repo();
        write(&root, "a", "1\n");
        commit(&root, "1", &set(&["a", ".gitignore"]), &Default::default()).unwrap();
        new_branch(&root, "other", "HEAD", true).unwrap();
        write(&root, "a", "2\n");
        commit(&root, "2", &set(&["a"]), &Default::default()).unwrap();
        checkout(&root, "main", &info(&root).unwrap()).unwrap();
        write(&root, "a", "3\n");
        commit(&root, "3", &set(&["a"]), &Default::default()).unwrap();

        assert!(merge(&root, "other", false).is_err());
        assert_eq!(info(&root).unwrap().state, Some("merge"));
        run(&root, &["merge", "--abort"]).unwrap();
        assert!(merge(&root, "other", false).is_err());
        let i = info(&root).unwrap();
        assert!(i.changes[0].conflict() && !i.merge_message.is_empty());
        // A file with conflict markers must not get into a commit.
        assert!(commit(&root, "m", &set(&["a"]), &Default::default()).is_err());
        write(&root, "a", "23\n");
        commit(&root, "m", &set(&["a"]), &Default::default()).unwrap();
        assert!(info(&root).unwrap().state.is_none() && changes(&root).unwrap().is_empty());
        delete_branch(&root, "other", false).unwrap();

        // The same for a rebase finished with the button.
        new_branch(&root, "second", "HEAD~1", true).unwrap();
        write(&root, "a", "4\n");
        commit(&root, "4", &set(&["a"]), &Default::default()).unwrap();
        assert!(!rebasing(&root) && rebase(&root, "main").is_err() && rebasing(&root));
        assert!(resume(&root, "rebase").is_err());
        write(&root, "a", "5\n");
        resume(&root, "rebase").unwrap();
        assert!(info(&root).unwrap().state.is_none());
        assert!(delete_branch(&root, "main", false).is_ok() || delete_branch(&root, "main", true).is_ok());
    }

    #[test]
    fn stash_patch_tag_and_reset() {
        let (t, root) = repo();
        write(&root, "a", "1\n");
        commit(&root, "1", &set(&["a", ".gitignore"]), &Default::default()).unwrap();
        assert!(stash(&root, "", true).is_err(), "there is nothing to stash");
        write(&root, "a", "2\n");
        let patch = t.path().join("changes.patch");
        create_patch(&root, &patch).unwrap();
        stash(&root, "stashed", false).unwrap();
        assert!(info(&root).unwrap().stashes[0].contains("stashed"));
        unstash(&root, "pop", 0).unwrap();
        rollback(&root, &set(&["a"]), &set(&[]), |_| ()).unwrap();
        apply_patch(&root, &patch).unwrap();
        commit(&root, "2", &set(&["a"]), &Default::default()).unwrap();
        new_tag(&root, "v1", "note", "HEAD~1").unwrap();
        assert!(diff(&root, "v1", &root).unwrap().contains("+2"));
        reset(&root, "hard", "v1").unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a")).unwrap(), "1\n");
        for bad in ["--hard", "", " -x"] {
            assert!(reset(&root, "soft", bad).is_err() && new_branch(&root, bad, "HEAD", false).is_err());
        }
    }

    #[test]
    fn remote_branch_gets_local_one() {
        let (t, root) = repo();
        write(&root, "a", "1\n");
        commit(&root, "1", &set(&["a", ".gitignore"]), &Default::default()).unwrap();
        let far = t.path().join("remote.git");
        run(t.path(), &["init", "-q", "--bare", "remote.git"]).unwrap();
        add_remote(&root, "origin", &far.to_string_lossy()).unwrap();
        run(&root, &["push", "-q", "origin", "main:fresh"]).unwrap();
        let i = info(&root).unwrap();
        assert_eq!(i.remote_branches, ["origin/fresh"]);
        assert!(i.upstream.is_none() && i.outgoing.is_empty());
        checkout(&root, "origin/fresh", &i).unwrap();
        let i = info(&root).unwrap();
        assert_eq!((i.branch.as_str(), i.upstream), ("fresh", Some(("origin".into(), "fresh".into()))));
        assert_eq!(root_of(&root.join("a")), Some(root.clone()));
        remove_remote(&root, "origin").unwrap();
        assert!(info(&root).unwrap().remotes.is_empty());
    }

    #[test]
    fn ignored_path_is_exact() {
        let (_t, root) = repo();
        std::fs::create_dir(root.join("d[1]")).unwrap();
        write(&root, "d[1]/x", "");
        write(&root, "a*", "");
        write(&root, "ab", "");
        for p in ["d[1]", "a*", "a*"] {
            ignore(&root, &root.join(p)).unwrap();
        }
        assert_eq!(state_of(&root), [(".gitignore".to_owned(), '?'), ("ab".into(), '?')]);
        assert_eq!(std::fs::read_to_string(root.join(".gitignore")).unwrap().matches("a\\*").count(), 1);
        assert_eq!(ignore_line("a ", false), "/a\\ ");
    }

    #[test]
    fn web_pages_of_every_host() {
        let (_t, root) = repo();
        run(&root, &["symbolic-ref", "HEAD", "refs/heads/new/a&b"]).unwrap();
        run(&root, &["remote", "add", "origin", "git@gitlab.com:group/sub/house.git"]).unwrap();
        run(&root, &["remote", "add", "mirror", "https://codeberg.org/ola/house.git"]).unwrap();
        let page = |host, page| web_page(&root, host, page);
        assert_eq!(
            page(Host::GitLab, Page::NewRequest).unwrap(),
            "https://gitlab.com/group/sub/house/-/merge_requests/new?merge_request%5Bsource_branch%5D=new/a%26b"
        );
        assert_eq!(page(Host::Codeberg, Page::NewRequest).unwrap(), "https://codeberg.org/ola/house/compare/new/a%26b");
        assert_eq!(page(Host::Codeberg, Page::Home).unwrap(), "https://codeberg.org/ola/house");
        assert!(page(Host::Bitbucket, Page::Home).unwrap_err().contains("Bitbucket"));
    }

    #[test]
    fn github_address_is_recognized() {
        let page = Some("https://github.com/ola/house".to_owned());
        for url in ["git@github.com:ola/house.git", "https://github.com/ola/house", "https://ola:token@github.com/ola/house.git/", "ssh://git@github.com:22/ola/house.git"] {
            assert_eq!(Host::GitHub.repository(url), page, "{url}");
        }
        for url in ["https://gitlab.com/ola/house", "/home/ola/house.git", "https://github.com.bad.example/ola/house", "https://github.com/ola", ""] {
            assert_eq!(Host::GitHub.repository(url), None, "{url}");
        }
        let page = |host: Host, url: &str| host.repository(url);
        for (host, domain) in [(Host::GitLab, "gitlab.com"), (Host::Bitbucket, "bitbucket.org"), (Host::Codeberg, "codeberg.org")] {
            let expected = Some(format!("https://{domain}/ola/house"));
            for url in [format!("git@{domain}:ola/house.git"), format!("https://ola:token@{domain}/ola/house.git"), format!("ssh://git@{domain}/ola/house")] {
                assert_eq!(page(host, &url), expected, "{url}");
                assert_eq!(page(Host::GitHub, &url), None, "{url}");
            }
        }
        assert_eq!(page(Host::GitLab, "git@gitlab.com:group/sub/house.git").as_deref(), Some("https://gitlab.com/group/sub/house"));
        assert_eq!(page(Host::GitLab, "https://gitlab.com/group//house"), None);
        assert_eq!(page(Host::Codeberg, "https://codeberg.org/a/b/c"), None);
        assert_eq!(clone_name("git@github.com:ola/house.git"), "house");
        assert_eq!(clone_name("https://github.com/ola/house/"), "house");
    }
}
