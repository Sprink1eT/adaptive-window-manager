// Isolated stub, never opens a window or reads the desktop.
#![windows_subsystem = "windows"]
use std::{env, fs, path::PathBuf};
fn main() {
    if env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
        || env::var("GITHUB_REPOSITORY").as_deref() != Ok("Sprink1eT/adaptive-window-manager")
        || env::var("GITHUB_REF").as_deref() != Ok("refs/heads/codex/458-window-check")
    {
        return;
    }
    let base = PathBuf::from(env::var_os("AWM_TEST_ROOT").unwrap())
        .canonicalize()
        .unwrap();
    let temp = PathBuf::from(env::var_os("RUNNER_TEMP").unwrap())
        .canonicalize()
        .unwrap();
    let file = env::current_exe().unwrap().canonicalize().unwrap();
    if base != temp && base.starts_with(temp) && file.starts_with(&base) {
        let good = env::args_os()
            .skip(1)
            .eq([std::ffi::OsString::from("--smart-tray")]);
        let marker = file.with_file_name("started");
        let ok = fs::File::create_new(marker).is_ok();
        if !good || !ok {
            fs::write(file.with_file_name("invalid"), b"x").unwrap();
        }
    }
}
