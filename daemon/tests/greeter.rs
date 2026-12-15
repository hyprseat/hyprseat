use hyprseatd::greeter::*;
use std::path::Path;

#[test]
fn reads_sddm_settings_like_sddm() {
    // the main file is read last and wins
    let c = SddmConfig::parse(
        [
            "[Theme]\nCurrent=breeze\n",
            "[General]\nGreeterEnvironment=GreeterEnvironment=QML2_IMPORT_PATH=/t/c/,QT_IM_MODULE=qtvirtualkeyboard\n[Theme]\nCurrent=silent\n",
        ]
        .into_iter(),
    );
    assert_eq!(
        c.theme.as_deref(),
        Some(Path::new("/usr/share/sddm/themes/silent"))
    );
    assert_eq!(
        c.env,
        [
            ("QML2_IMPORT_PATH".to_string(), "/t/c/".to_string()),
            ("QT_IM_MODULE".to_string(), "qtvirtualkeyboard".to_string())
        ]
    );
    let none = SddmConfig::parse(["[Theme]\nCurrent=\n"].into_iter());
    assert_eq!(none, SddmConfig::default());
    let odd = SddmConfig::parse(["[Theme]\nCurrent=../x\n"].into_iter());
    assert_eq!(odd.theme, None);
    let dir = SddmConfig::parse(["[Theme]\nThemeDir=/opt/t\nCurrent=a\n"].into_iter());
    assert_eq!(dir.theme.as_deref(), Some(Path::new("/opt/t/a")));
}

#[test]
fn the_login_screen_runs_the_greeter_and_nothing_else() {
    let c = SddmConfig::parse(
        ["[Theme]\nCurrent=silent\n[General]\nGreeterEnvironment=A=b\n"].into_iter(),
    );
    let cmd = c.command(
        Path::new("/usr/bin/sddm-greeter-qt6"),
        Path::new("/run/hyprseat/s.greeter"),
    );
    assert_eq!(
        cmd,
        [
            "env",
            "QT_QPA_PLATFORM=wayland",
            "A=b",
            "/usr/bin/sddm-greeter-qt6",
            "--socket",
            "/run/hyprseat/s.greeter",
            "--theme",
            "/usr/share/sddm/themes/silent"
        ]
    );
    let lua = compositor_config(&cmd).unwrap();
    assert!(lua.contains(
        "hl.exec_cmd([==['env' 'QT_QPA_PLATFORM=wayland' 'A=b' '/usr/bin/sddm-greeter-qt6'"
    ));
    assert!(!lua.contains("bind"), "no key bindings on a login screen");
    assert_eq!(compositor_config(&["it's".into()]), None);
    assert_eq!(compositor_config(&["a]==]b".into()]), None);
    assert_eq!(compositor_config(&["a\nb".into()]), None);
}
