//! Before anything else of the build: the pages.
//!
//! The app's own pages (`ui/`) and the page for other devices (`remote/`) are written in
//! TypeScript. Here each `.ts` becomes the `.js` of the same name, with only the types
//! taken out, and everything else is copied beside it, into `pages/ui` and `pages/remote`.
//! (Those two folders are in the repository, empty but for a note: the Tauri command line
//! looks for the app's pages before it starts the build, and has to find the folder.)
//! The app is built from those two folders and from nothing else, and they are made
//! again whenever a file of a page changed. Because this is the build script of the
//! crate itself, every way of building goes through it first, on every system: `cargo
//! build`, `cargo test`, `npm run build`, `tauri build`. None can pick up an old page.
//!
//! What it needs is `npm ci` to have run once: the converting is done by esbuild's own
//! program from `node_modules`, called directly.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo names the folder"));
    let root = here.parent().expect("the crate sits in the repository").to_path_buf();
    pages(&root.join("ui"), &here.join("pages").join("ui"), &root);
    pages(&here.join("remote"), &here.join("pages").join("remote"), &root);
    tauri_build::build()
}

/// Makes `to` from `from`: scripts converted, the rest copied, nothing else left in it.
fn pages(from: &Path, to: &Path, root: &Path) {
    println!("cargo:rerun-if-changed={}", from.display());
    clear(to);
    let mut scripts = Vec::new();
    copy(from, to, &mut scripts);
    if scripts.is_empty() {
        return;
    }
    let esbuild = esbuild(root);
    println!("cargo:rerun-if-changed={}", esbuild.display());
    if !esbuild.is_file() {
        stop(&format!("The pages are converted from TypeScript with esbuild, which is not installed yet (looked for {}). Run `npm ci` in {} once, then build again.", esbuild.display(), root.display()));
    }
    // one file in, one file out, same name: no bundling, no minifying, the types taken out
    let done = Command::new(&esbuild)
        .args(&scripts)
        .arg(format!("--outdir={}", to.display()))
        .arg(format!("--outbase={}", from.display()))
        // `--tsconfig-raw={}`: the compiler's settings are for checking; here nothing is to be
        // added to a script, not even "use strict", which would change how it runs
        .args(["--target=es2022", "--charset=utf8", "--log-level=warning", "--tsconfig-raw={}"])
        .status()
        .unwrap_or_else(|e| stop(&format!("Could not run {}: {e}", esbuild.display())));
    if !done.success() {
        stop("A page's TypeScript could not be converted; what esbuild said is above.");
    }
}

/// Empties a folder the build makes, but for the note that keeps it in the repository.
fn clear(folder: &Path) {
    let Ok(list) = std::fs::read_dir(folder) else { return };
    for entry in list.flatten() {
        let path = entry.path();
        let gone = if path.is_dir() { std::fs::remove_dir_all(&path) } else if entry.file_name() == ".gitkeep" { Ok(()) } else { std::fs::remove_file(&path) };
        gone.unwrap_or_else(|e| stop(&format!("Could not clear {}: {e}", path.display())));
    }
}

/// Copies a folder of a page, collecting its scripts instead. Type declarations (`types/`,
/// `.d.ts`) are for the compiler only and are not part of a page.
fn copy(from: &Path, to: &Path, scripts: &mut Vec<PathBuf>) {
    std::fs::create_dir_all(to).unwrap_or_else(|e| stop(&format!("Could not make {}: {e}", to.display())));
    let list = std::fs::read_dir(from).unwrap_or_else(|e| stop(&format!("Could not read {}: {e}", from.display())));
    for entry in list.flatten() {
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
        if path.is_dir() {
            if name != "types" {
                copy(&path, &to.join(&name), scripts);
            }
        } else if name.ends_with(".d.ts") {
        } else if name.ends_with(".ts") {
            scripts.push(path);
        } else {
            std::fs::copy(&path, to.join(&name)).unwrap_or_else(|e| stop(&format!("Could not copy {}: {e}", path.display())));
        }
    }
}

/// esbuild's program for the computer that builds, where npm puts it.
fn esbuild(root: &Path) -> PathBuf {
    let system = if cfg!(windows) { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    let chip = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let folder = root.join("node_modules").join("@esbuild").join(format!("{system}-{chip}"));
    if cfg!(windows) { folder.join("esbuild.exe") } else { folder.join("bin").join("esbuild") }
}

fn stop(why: &str) -> ! {
    eprintln!("\n{why}\n");
    std::process::exit(1)
}
