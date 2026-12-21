// #99: a running window has to be able to say which bytes it is, and two of the facts
// that answer that question only exist at compile time.
//
// The commit, and the count of tracked files that disagreed with it, describe the tree
// these sources came from. Nothing at runtime can recover them once the tree moves on,
// so they are captured here and read back with `env!` in `lib.rs`. The sha256 of the
// exe itself is measured at runtime, because a sha taken from a folder that disagreed
// with its commit names the folder and not the commit (#80) — so the app prints both and
// lets the reader see which of the two it is holding.
//
// When git cannot be asked, the variable is left empty and the app says "unknown" rather
// than claiming a clean tree. A number that cannot be wrong is not evidence.

include!("src/gitstamp.rs");

fn main() {
    tauri_build::build();

    // The manifest lives at <repo>/apps/desktop/src-tauri, so three levels up is the
    // checkout the sources came from.
    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.ancestors().nth(3).unwrap_or(manifest.as_path());

    let commit = head_short(root).unwrap_or_default();
    let dirty = diff_from_head(root);
    let built_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    println!("cargo:rustc-env=GOON_GIT_COMMIT={commit}");
    println!(
        "cargo:rustc-env=GOON_GIT_DIRTY={}",
        dirty.map(|n| n.to_string()).unwrap_or_default()
    );
    println!("cargo:rustc-env=GOON_BUILT_AT={built_at}");

    // Without these two lines cargo can keep an old commit: tauri's own build script
    // registers its own rerun rules, and a fresh `git checkout` that changes no source
    // file it watches rebuilds nothing. A path cargo cannot stat (a worktree's `.git`
    // file, or no git at all) makes it rerun this script every build, which is the safe
    // direction.
    println!("cargo:rerun-if-changed={}/.git/HEAD", root.display());
    println!("cargo:rerun-if-changed={}/.git/index", root.display());
}
