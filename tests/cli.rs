use std::process::{Command, Output, Stdio};

fn web_search(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_web-search"))
        .args(args)
        .env_remove("BRAVE_API_KEY")
        .env_remove("SEARX_URL")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run web-search")
}

static NEXT_CONFIG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn web_search_with_config(args: &[&str], contents: &str) -> Output {
    let dir = std::env::temp_dir().join(format!(
        "web-search-config-test-{}-{}",
        std::process::id(),
        NEXT_CONFIG.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("web-search")).unwrap();
    std::fs::write(dir.join("web-search/config.toml"), contents).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_web-search"))
        .args(args)
        .env("XDG_CONFIG_HOME", &dir)
        .env_remove("BRAVE_API_KEY")
        .env_remove("SEARX_URL")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run web-search");

    std::fs::remove_dir_all(&dir).unwrap();
    out
}

#[test]
fn help_and_version_are_plain() {
    let out = web_search(&["--help"]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Usage: web-search"));
    assert!(text.contains("--locale"));
    assert!(!text.contains('\u{1b}'));

    let out = web_search(&["--version"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("web-search "));
}

#[test]
fn rejects_conflicting_output_modes() {
    for args in [
        vec!["--json", "--urls", "rust"],
        vec!["--read", "1", "--json", "rust"],
        vec!["--pager", "--slow", "rust"],
        vec!["--slow", "--json", "rust"],
        vec!["--stealth", "rust"],
        vec!["--backend", "obscura", "--engine", "searx", "rust"],
        vec!["--backend", "obscura", "--no-reader", "rust"],
        vec!["--speak", "rust"],
        vec!["--speak", "--read", "1", "--pager", "rust"],
        vec!["--speak", "--read", "1", "--slow", "rust"],
        vec!["--speak", "--read", "1", "--locale", "tr", "rust"],
    ] {
        let out = web_search(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn rejects_bad_values() {
    for args in [
        vec!["-n", "0", "rust"],
        vec!["-n", "51", "rust"],
        vec!["-t", "0", "rust"],
        vec!["-e", "google", "rust"],
        vec!["--backend", "server", "rust"],
        vec!["--locale", "nope", "rust"],
        vec!["--locale", "tr-", "rust"],
    ] {
        let out = web_search(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn missing_engine_credentials_are_runtime_errors() {
    let out = web_search(&["--engine", "brave", "rust"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("BRAVE_API_KEY"));

    let out = web_search(&["--engine", "searx", "rust"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("SearXNG"));
}

#[test]
fn reading_without_a_previous_search_is_a_runtime_error() {
    let dir = std::env::temp_dir().join(format!(
        "web-search-cache-test-{}-{}",
        std::process::id(),
        NEXT_CONFIG.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let out = Command::new(env!("CARGO_BIN_EXE_web-search"))
        .args(["-r", "2"])
        .env("XDG_CACHE_HOME", &dir)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run web-search");

    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no previous search"));
}

#[test]
fn invalid_config_is_a_runtime_error() {
    let out = web_search_with_config(&["rust"], "locale = \"nope\"");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("locale"));
}

#[test]
fn explicit_empty_query_is_a_usage_error() {
    let out = web_search(&[""]);
    assert_eq!(out.status.code(), Some(2));
}
