fn main() {
    // Last.fm API credentials live in a gitignored `lastfm.keys` next to this file (the repo is
    // public — they must never be tracked). Format: `AURA_LASTFM_API_KEY=…` and
    // `AURA_LASTFM_API_SECRET=…`, one per line. Exported as compile-time env for `option_env!`
    // in lastfm.rs; missing file just means the scrobbler reports "not configured".
    println!("cargo:rerun-if-changed=lastfm.keys");
    if let Ok(keys) = std::fs::read_to_string("lastfm.keys") {
        for line in keys.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let (k, v) = (k.trim(), v.trim());
                if k == "AURA_LASTFM_API_KEY" || k == "AURA_LASTFM_API_SECRET" {
                    println!("cargo:rustc-env={k}={v}");
                }
            }
        }
    }
    // The commit this is built from, for the link to its own source in Settings ▸ About. Missing when
    // building from the source archive, which has no git: the link then goes to the repository.
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    if let Some(commit) = git(&["rev-parse", "HEAD"]) {
        println!("cargo:rustc-env=AURA_SOURCE_COMMIT={commit}");
        // Moves with every commit and checkout, unlike HEAD, which only names the branch.
        if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
            if std::path::Path::new(&log).exists() {
                println!("cargo:rerun-if-changed={log}");
            }
        }
    }

    // tauri-build watches tauri.conf.json but not the icons it embeds, so editing a PNG here
    // leaves `generate_context!` emitting the old `default_window_icon` (window, tray, taskbar).
    println!("cargo:rerun-if-changed=icons");

    // `tauri-build` links its app manifest into binaries only, so the lib test binary binds
    // comctl32 v5, which lacks `TaskDialogIndirect`, and dies at load with
    // STATUS_ENTRYPOINT_NOT_FOUND (0xC0000139). Link the manifest into every target instead.
    // `/MANIFEST:*` is link.exe syntax, so msvc only. Keep the file identical to tauri-build's
    // default; the shipped exe uses it too.
    let mut attributes = tauri_build::Attributes::new();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rerun-if-changed=windows-app-manifest.xml");
        let manifest =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("windows-app-manifest.xml");
        attributes = attributes
            .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    }
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}
