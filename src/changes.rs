//! Changes since the last commit, shown at the line numbers, and Git conflicts in the file text.

use std::collections::HashMap;
use std::ops::Range;

/// With more differences the whole changed area is a single change, because an exact comparison would take too long.
const MAX_EDITS: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Changed,
    /// Lines deleted before the given one; the range is empty.
    Deleted,
}

/// Changed lines of the current text, counted from zero.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub lines: Range<usize>,
    pub kind: Kind,
}

/// Differences between `base` and `text`, in file order.
pub fn marks(base: &str, text: &str) -> Vec<Mark> {
    if base == text {
        return vec![];
    }
    let (old, new): (Vec<_>, Vec<_>) = (base.split_inclusive('\n').collect(), text.split_inclusive('\n').collect());
    let mark = |(old, lines): (Range<usize>, Range<usize>)| {
        let kind = match (old.is_empty(), lines.is_empty()) {
            (true, _) => Kind::Added,
            (false, false) => Kind::Changed,
            (false, true) => Kind::Deleted,
        };
        Mark { lines, kind }
    };
    differences(&old, &new).into_iter().map(mark).collect()
}

/// Differences in the form known from `git diff`, with three unchanged lines around them; empty when the texts are the same.
pub fn unified(base: &str, text: &str) -> Vec<String> {
    const AROUND: usize = 3;
    let (old, new): (Vec<_>, Vec<_>) = (base.split_inclusive('\n').collect(), text.split_inclusive('\n').collect());
    let all = differences(&old, &new);
    let mut out = vec![];
    let line = |sign: char, l: &str| format!("{sign}{}", l.trim_end_matches('\n'));
    // Nearby changes share a header.
    for group in all.chunk_by(|a, b| b.0.start - a.0.end <= 2 * AROUND) {
        let (first, last) = (&group[0], &group[group.len() - 1]);
        let before = first.0.start.min(AROUND);
        let after = (old.len() - last.0.end).min(AROUND);
        let (a, b) = (first.0.start - before..last.0.end + after, first.1.start - before..last.1.end + after);
        // Git describes an empty range with the number of the line before it.
        let at = |r: &Range<usize>| format!("{},{}", r.start + usize::from(!r.is_empty()), r.len());
        out.push(format!("@@ -{} +{} @@", at(&a), at(&b)));
        let mut from = a.start;
        for (removed, added) in group {
            out.extend(old[from..removed.start].iter().map(|l| line(' ', l)));
            out.extend(old[removed.clone()].iter().map(|l| line('-', l)));
            out.extend(new[added.clone()].iter().map(|l| line('+', l)));
            from = removed.end;
        }
        out.extend(old[from..a.end].iter().map(|l| line(' ', l)));
    }
    out
}

/// A row of the side-by-side view, with line numbers counted from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Same(usize, usize),
    /// The side that has no such line is `None`.
    Changed(Option<usize>, Option<usize>),
    /// Hidden unchanged lines: how many.
    Skipped(usize),
}

/// Rows of the side-by-side view and the numbers of the rows where the differences start. With `around` only that many unchanged
/// lines stay next to every difference.
pub fn side_by_side(old: &[&str], new: &[&str], around: Option<usize>) -> (Vec<Row>, Vec<usize>) {
    let all = differences(old, new);
    let (mut rows, mut starts) = (vec![], vec![]);
    let (mut x, mut y) = (0, 0);
    for i in 0..=all.len() {
        let (a, b) = all.get(i).cloned().unwrap_or((old.len()..old.len(), new.len()..new.len()));
        let same = a.start - x;
        let head = around.map_or(same, |n| if i == 0 { 0 } else { n });
        let tail = around.map_or(0, |n| if i == all.len() { 0 } else { n });
        // Hiding a single line would not save any space.
        let hidden = Some(same.saturating_sub(head.saturating_add(tail))).filter(|n| *n > 1);
        for k in 0..same {
            match hidden {
                Some(n) if k == head => rows.push(Row::Skipped(n)),
                Some(n) if k > head && k < head + n => {}
                _ => rows.push(Row::Same(x + k, y + k)),
            }
        }
        if i < all.len() {
            starts.push(rows.len());
            rows.extend((0..a.len().max(b.len())).map(|k| Row::Changed((k < a.len()).then_some(a.start + k), (k < b.len()).then_some(b.start + k))));
        }
        (x, y) = (a.end, b.end);
    }
    (rows, starts)
}

/// Rows of `side_by_side` for a single column: in every difference the deleted lines come before the added ones.
pub fn one_column(rows: &[Row]) -> (Vec<Row>, Vec<usize>) {
    let (mut out, mut starts) = (Vec::with_capacity(rows.len()), vec![]);
    for group in rows.chunk_by(|a, b| matches!((a, b), (Row::Changed(..), Row::Changed(..)))) {
        if !matches!(group[0], Row::Changed(..)) {
            out.extend(group);
            continue;
        }
        starts.push(out.len());
        out.extend(group.iter().filter_map(|r| if let Row::Changed(a @ Some(_), _) = r { Some(Row::Changed(*a, None)) } else { None }));
        out.extend(group.iter().filter_map(|r| if let Row::Changed(_, b @ Some(_)) = r { Some(Row::Changed(None, *b)) } else { None }));
    }
    (out, starts)
}

/// Moves line numbers from the text `old` to `new`. Lines that no longer exist disappear from the list.
pub fn move_lines<T>(old: &str, new: &str, items: &mut Vec<T>, line: impl Fn(&mut T) -> &mut usize) {
    let (old, new): (Vec<_>, Vec<_>) = (old.split('\n').collect(), new.split('\n').collect());
    let changes = differences(&old, &new);
    items.retain_mut(|item| {
        let at = line(item);
        let mut moved = *at as isize;
        for (removed, added) in changes.iter().take_while(|(removed, _)| removed.start <= *at) {
            if removed.contains(at) {
                *at = (added.start + *at - removed.start).min(added.end.saturating_sub(1));
                return !added.is_empty();
            }
            moved += added.len() as isize - removed.len() as isize;
        }
        *at = moved.max(0) as usize;
        true
    });
}

/// Changed lines: a range in `old` and the corresponding one in `new`.
fn differences(old: &[&str], new: &[&str]) -> Vec<(Range<usize>, Range<usize>)> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[start..old.len() - end], &new[start..new.len() - end]);

    // Numbers instead of lines: comparing them is much faster.
    let mut ids = HashMap::new();
    let mut number = |line| {
        let next = ids.len();
        *ids.entry(line).or_insert(next)
    };
    let a: Vec<usize> = old.iter().map(|l| number(*l)).collect();
    let b: Vec<usize> = new.iter().map(|l| number(*l)).collect();

    let mut out = vec![];
    let (mut x, mut y) = (0, 0);
    for (i, j) in common(&a, &b).into_iter().chain([(a.len(), b.len())]) {
        if i > x || j > y {
            out.push((start + x..start + i, start + y..start + j));
        }
        (x, y) = (i + 1, j + 1);
    }
    out
}

/// Pairs of equal elements from the shortest list of changes (Myers algorithm).
fn common(a: &[usize], b: &[usize]) -> Vec<(usize, usize)> {
    if a.is_empty() || b.is_empty() {
        return vec![];
    }
    let limit = (a.len() + b.len()).min(MAX_EDITS);
    // The furthest place in `a` on the diagonal `x - y`; the middle of the array is the diagonal 0.
    let mid = limit + 1;
    let mut far = vec![0; 2 * mid + 1];
    // The fragment of `far` before every step, from the diagonal `-d - 1`.
    let mut steps: Vec<Vec<usize>> = vec![];
    // Whether the diagonal `k` (shifted by `mid`) is entered through an added or a deleted line.
    let inserted = |far: &[usize], i: usize, first: bool, last: bool| first || !last && far[i - 1] < far[i + 1];
    let found = (0..=limit).any(|d| {
        steps.push(far[mid - d - 1..=mid + d + 1].to_vec());
        (mid - d..=mid + d).step_by(2).any(|i| {
            let mut x = if inserted(&far, i, i == mid - d, i == mid + d) { far[i + 1] } else { far[i - 1] + 1 };
            let mut y = x + mid - i;
            while x < a.len() && y < b.len() && a[x] == b[y] {
                (x, y) = (x + 1, y + 1);
            }
            far[i] = x;
            x >= a.len() && y >= b.len()
        })
    });
    if !found {
        return vec![];
    }
    let mut out = vec![];
    let (mut x, mut y) = (a.len(), b.len());
    for (d, far) in steps.iter().enumerate().rev() {
        // In the saved fragment the diagonal 0 is at index `d + 1`.
        let i = x + d + 1 - y;
        let (px, py) = if d == 0 {
            (0, 0)
        } else if inserted(far, i, i == 1, i == 2 * d + 1) {
            (far[i + 1], far[i + 1] + d - i)
        } else {
            (far[i - 1], far[i - 1] + d + 2 - i)
        };
        while x > px && y > py {
            (x, y) = (x - 1, y - 1);
            out.push((x, y));
        }
        (x, y) = (px, py);
    }
    out.reverse();
    out
}

/// A conflict written by Git into a file. The ranges are bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Merge {
    /// From `<<<<<<<` to the end of the line with `>>>>>>>`.
    pub range: Range<usize>,
    /// Lines above `=======` and below it, without the markers.
    pub top: Range<usize>,
    pub bottom: Range<usize>,
    /// Descriptions at the markers, e.g. branch names.
    pub top_name: String,
    pub bottom_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Both,
}

impl Merge {
    /// The text that will replace the conflict.
    pub fn resolved(&self, text: &str, side: Side) -> String {
        let (top, bottom) = (&text[self.top.clone()], &text[self.bottom.clone()]);
        match side {
            Side::Top => top.to_owned(),
            Side::Bottom => bottom.to_owned(),
            Side::Both => format!("{top}{bottom}"),
        }
    }
}

/// The description after a marker of seven `mark` characters; `None` when the line is not one.
fn marker(line: &str, mark: char) -> Option<&str> {
    let rest = line.trim_end();
    let name = rest.trim_start_matches(mark);
    (rest.len() - name.len() == 7 && (name.is_empty() || name.starts_with(' '))).then(|| name.trim())
}

/// Complete conflicts in the text. With a second `=======` the boundary is unknown, so we skip those.
pub fn merges(text: &str) -> Vec<Merge> {
    let mut out = vec![];
    if !text.contains("<<<<<<<") {
        return out;
    }
    let mut open: Option<Merge> = None;
    // The end of the upper part and the number of `=======` markers.
    let (mut top_end, mut middle) = (None, 0);
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let (start, end) = (at, at + line.len());
        at = end;
        if let Some(name) = marker(line, '<') {
            open = Some(Merge { range: start..end, top: end..end, bottom: end..end, top_name: name.into(), bottom_name: String::new() });
            (top_end, middle) = (None, 0);
            continue;
        }
        let Some(m) = &mut open else { continue };
        if marker(line, '|').is_some() && middle == 0 {
            // The common ancestor in the `diff3` style: it belongs to neither side.
            top_end.get_or_insert(start);
        } else if marker(line, '=') == Some("") {
            middle += 1;
            m.top.end = *top_end.get_or_insert(start);
            m.bottom = end..end;
        } else if let Some(name) = marker(line, '>') {
            m.bottom.end = start;
            m.range.end = end;
            m.bottom_name = name.into();
            out.extend(open.take().filter(|_| middle == 1));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_by_side_pairs_lines_and_hides_the_rest() {
        let old: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let mut new = old.clone();
        new[10] = "x".into();
        new.insert(11, "y".into());
        let (old, new): (Vec<_>, Vec<_>) = (old.iter().map(String::as_str).collect(), new.iter().map(String::as_str).collect());
        let (rows, starts) = side_by_side(&old, &new, Some(2));
        let expected = [
            Row::Skipped(8), Row::Same(8, 8), Row::Same(9, 9), Row::Changed(Some(10), Some(10)), Row::Changed(None, Some(11)),
            Row::Same(11, 12), Row::Same(12, 13), Row::Skipped(7),
        ];
        assert_eq!((rows.as_slice(), starts), (&expected[..], vec![3]));
        let (rows, starts) = side_by_side(&old, &new, None);
        assert_eq!((rows.len(), starts), (21, vec![10]));
        assert_eq!(side_by_side(&old, &old, Some(2)), (vec![Row::Skipped(20)], vec![]));
        assert_eq!(side_by_side(&[], &["a"], Some(2)), (vec![Row::Changed(None, Some(0))], vec![0]));
    }

    #[test]
    fn one_column_puts_deleted_lines_first() {
        let (rows, _) = side_by_side(&["a", "b", "c", "d"], &["a", "x", "y", "z", "d"], None);
        let (rows, starts) = one_column(&rows);
        let changed = |a, b| Row::Changed(a, b);
        let middle = [changed(Some(1), None), changed(Some(2), None), changed(None, Some(1)), changed(None, Some(2)), changed(None, Some(3))];
        assert_eq!(rows, [&[Row::Same(0, 0)], &middle[..], &[Row::Same(3, 4)]].concat());
        assert_eq!(starts, [1]);
    }

    #[test]
    fn lines_follow_their_text() {
        let moved = |old: &str, new: &str, lines: &[usize]| {
            let mut out = lines.to_vec();
            move_lines(old, new, &mut out, |l| l);
            out
        };
        let old = "a\nb\nc\nd";
        assert_eq!(moved(old, "a\nx\ny\nb\nc\nd", &[0, 1, 3]), [0, 3, 5]);
        assert_eq!(moved(old, "a\nd", &[0, 1, 2, 3]), [0, 1]);
        assert_eq!(moved(old, "a\nb = 1\nc\nd", &[1, 2]), [1, 2]);
        // Enter at the beginning of a line moves it together with its breakpoint, and at the end leaves the breakpoint in place.
        assert_eq!(moved(old, "a\n\nb\nc\nd", &[1]), [2]);
        assert_eq!(moved(old, "a\nb\n\nc\nd", &[1]), [1]);
        // Two different changes at once.
        assert_eq!(moved(old, "x\na\nb\nd", &[0, 1, 2, 3]), [1, 2, 3]);
        assert_eq!(moved(old, "", &[0, 3]), [0, 0]);
    }

    #[test]
    fn unified_diff_has_context_and_line_numbers() {
        let old: String = (1..=20).map(|i| format!("{i}\n")).collect();
        let new = old.replacen("5\n", "fünf\n", 1).replacen("18\n", "", 1) + "end";
        assert_eq!(unified(&old, &new), [
            "@@ -2,7 +2,7 @@", " 2", " 3", " 4", "-5", "+fünf", " 6", " 7", " 8",
            "@@ -15,6 +15,6 @@", " 15", " 16", " 17", "-18", " 19", " 20", "+end",
        ]);
        assert_eq!(unified("", "a\n"), ["@@ -0,0 +1,1 @@", "+a"]);
        assert_eq!(unified("a\n", ""), ["@@ -1,1 +0,0 @@", "-a"]);
        assert!(unified("a\n", "a\n").is_empty());
    }

    fn short(base: &str, text: &str) -> String {
        marks(base, text)
            .iter()
            .map(|m| format!("{}{}-{}", ['+', '~', '-'][m.kind as usize], m.lines.start, m.lines.end))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn changed_lines_are_marked() {
        let base = "a\nb\nc\nd\ne\n";
        for (text, expected) in [
            (base, ""),
            ("a\nb\nX\nc\nd\ne\n", "+2-3"),
            ("a\nX\nc\nd\ne\n", "~1-2"),
            ("a\nd\ne\n", "-1-1"),
            ("b\nc\nX\ne\nf\ng\n", "-0-0 ~2-3 +4-6"),
            ("a\nb\nc\nd\n", "-4-4"),
            ("a\nb\nc\nd\ne", "~4-5"),
            ("", "-0-0"),
        ] {
            assert_eq!(short(base, text), expected, "{text:?}");
        }
        assert_eq!(short("", "a\nb\n"), "+0-2");
    }

    /// Lines outside the marked ones must be the same in both texts, also with many differences.
    #[test]
    fn unmarked_lines_are_the_same() {
        let mut seed = 7u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for size in 0..60 {
            let mut make = || (0..random(size + 1)).map(|_| format!("{}\n", random(5))).collect::<String>();
            let (old, new) = (make(), make());
            let (a, b): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
            let marks = marks(&old, &new);
            let kept: Vec<_> = (0..b.len()).filter(|i| !marks.iter().any(|m| m.lines.contains(i))).map(|i| b[i]).collect();
            // The consecutive lines of the old text remain and no common one was lost.
            let mut rest = a.iter();
            assert!(kept.iter().all(|k| rest.any(|l| l == k)), "{old:?} {new:?}");
            let mut best = vec![vec![0; b.len() + 1]; a.len() + 1];
            for i in 0..a.len() {
                for j in 0..b.len() {
                    best[i + 1][j + 1] = if a[i] == b[j] { best[i][j] + 1 } else { best[i][j + 1].max(best[i + 1][j]) };
                }
            }
            assert_eq!(kept.len(), best[a.len()][b.len()], "{old:?} {new:?}");
        }
        let lines = |start: usize| (start..start + 3000).map(|i| format!("{i}\n")).collect::<String>();
        assert_eq!(short(&format!("x\n{}y\n", lines(0)), &format!("x\n{}y\n", lines(5000))), "~1-3001");
    }

    #[test]
    fn conflicts_are_found_and_resolved() {
        let text = "a\n<<<<<<< HEAD\nmine\n=======\ntheirs\nżółw\n>>>>>>> other branch\nb\n";
        let [m] = &merges(text)[..] else { panic!() };
        assert_eq!((m.top_name.as_str(), m.bottom_name.as_str()), ("HEAD", "other branch"));
        assert_eq!(&text[m.range.end..], "b\n");
        assert_eq!(m.resolved(text, Side::Top), "mine\n");
        assert_eq!(m.resolved(text, Side::Bottom), "theirs\nżółw\n");
        assert_eq!(m.resolved(text, Side::Both), "mine\ntheirs\nżółw\n");

        // The `diff3` style, an empty side and no newline at the end.
        let text = "<<<<<<< A\n1\n||||||| 123\n0\n=======\n>>>>>>> B";
        let [m] = &merges(text)[..] else { panic!() };
        assert_eq!((m.resolved(text, Side::Both).as_str(), m.resolved(text, Side::Bottom).as_str()), ("1\n", ""));
        assert_eq!(m.range, 0..text.len());

        for text in [
            "<<<<<<< A\n1\n=======\n2\n",
            "<<<<<<< A\n1\n>>>>>>> B\n",
            "<<<<<<< A\ntitle\n=======\n1\n=======\n2\n>>>>>>> B\n",
            "x <<<<<<< A\n=======\n>>>>>>> B\n",
            "<<<<<<<< A\n=======\n>>>>>>> B\n",
        ] {
            assert!(merges(text).is_empty(), "{text:?}");
        }
        assert_eq!(merges("<<<<<<< A\n<<<<<<< A\n1\n=======\n2\n>>>>>>> B\n")[0].range.start, 10);
    }
}
