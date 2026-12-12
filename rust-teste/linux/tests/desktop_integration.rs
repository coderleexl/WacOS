use std::{
    fs,
    os::unix::fs::PermissionsExt,
    thread,
    time::{Duration, Instant},
};
use wacos_linux_preview::catalog;

// One process-local test so GIO's environment/cache is initialized only after
// the temporary XDG fixture is ready. No installed application is launched.
#[test]
fn xdg_discovery_and_real_launch_preserve_desktop_entry_semantics() {
    let temp = tempfile::tempdir().unwrap();
    let local = temp.path().join("local");
    let system = temp.path().join("system");
    fs::create_dir_all(local.join("applications")).unwrap();
    fs::create_dir_all(system.join("applications")).unwrap();
    std::env::set_var("XDG_DATA_HOME", &local);
    std::env::set_var("XDG_DATA_DIRS", &system);
    std::env::set_var("XDG_CURRENT_DESKTOP", "WacOSTest");
    let base = "[Desktop Entry]\nType=Application\nName=Fixture\nExec=/bin/true\n";
    fs::write(system.join("applications/override.desktop"), base).unwrap();
    for (id, extra) in [
        ("override", "Hidden=true\n"),
        ("hidden", "NoDisplay=true\n"),
        ("other", "OnlyShowIn=OtherDesktop;\n"),
        ("missing", "TryExec=/nonexistent/wacos-test\n"),
        ("visible", "OnlyShowIn=WacOSTest;\nComment=中文搜索\n"),
    ] {
        fs::write(
            local.join(format!("applications/{id}.desktop")),
            format!("{base}{extra}"),
        )
        .unwrap();
    }
    let script = temp.path().join("capture executable");
    let marker = temp.path().join("launch result");
    fs::write(&script, "#!/bin/sh\nprintf '%s' \"$1\" > \"$2\"\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(local.join("applications/launch.desktop"), format!(
        "[Desktop Entry]\nType=Application\nName=Launch test\nExec=\"{}\" \"literal; argument with spaces\" \"{}\"\n",
        script.display(), marker.display())).unwrap();
    let apps = catalog::discover();
    assert_eq!(
        apps.len(),
        2,
        "XDG visibility and user overrides must be respected"
    );
    let visible = apps.iter().find(|a| a.id == "visible.desktop").unwrap();
    assert!(visible.matches("FIXTURE 中文"));
    assert!(!visible.matches("nonexistent"));
    apps.iter()
        .find(|a| a.id == "launch.desktop")
        .unwrap()
        .launch()
        .unwrap();
    let start = Instant::now();
    while !marker.exists() && start.elapsed() < Duration::from_secs(3) {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(marker).unwrap(),
        "literal; argument with spaces"
    );
}
