// #99: the two facts about a binary that only the tree it was compiled from can answer.
//
// They live in one small file because two very different places need them: `build.rs`
// runs them at compile time and bakes the answers into the exe with `cargo:rustc-env`,
// and the test below runs them against a real throwaway repository, because a count that
// cannot be wrong is not evidence.
//
// `run-release.ps1` is the reason a count is printed at all. Its #80 finding: at
// dad7a3a, 31 of 120 tracked files had a working copy that was not their blob while
// `git status` stayed clean — so a sha alone cannot say whether it names a commit or
// merely a folder. `git diff --name-only HEAD` is the measure that script records, and
// using the same measure here is what lets the two agree.

use std::path::Path;
use std::process::Command;

/// Short HEAD, or `None` when git could not be asked at all (no git, no repository, a
/// checkout git refuses to read). `None` is not `Some("")`: the caller prints "no commit"
/// and the app claims nothing.
pub fn head_short(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .args([
            "-C",
            &root.display().to_string(),
            "rev-parse",
            "--short",
            "HEAD",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Tracked files whose content differs from HEAD — the same question `run-release.ps1`
/// asks. A new untracked file is not counted, so this is "the tree disagrees with the
/// commit", not "the folder is untidy". `None` means the question was never answered,
/// which the app renders as *unknown* rather than as a clean tree.
pub fn diff_from_head(root: &Path) -> Option<usize> {
    let out = Command::new("git")
        .args([
            "-C",
            &root.display().to_string(),
            "diff",
            "--name-only",
            "HEAD",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.lines().filter(|l| !l.trim().is_empty()).count())
}
