use hyprseatd::apps::{desktop_config, has_own_config, is_name, lua_string, Keyboard};
use std::path::Path;

#[test]
fn the_computers_keyboard_as_localectl_keeps_it() {
    let v = Keyboard::from_vconsole(
        "# Written by systemd-localed\nKEYMAP=it\nXKBLAYOUT=it\nXKBMODEL=pc105\nXKBOPTIONS=terminate:ctrl_alt_bksp\n",
    );
    assert_eq!(
        v,
        Keyboard {
            layout: "it".into(),
            model: "pc105".into(),
            variant: "".into(),
            options: "terminate:ctrl_alt_bksp".into()
        }
    );
    let x = Keyboard::from_xorg(
        "Section \"InputClass\"\n        Identifier \"system-keyboard\"\n        Option \"XkbLayout\" \"it,us\"\n        Option \"XkbVariant\" \",intl\"\nEndSection\n",
    );
    assert_eq!((x.layout.as_str(), x.variant.as_str()), ("it,us", ",intl"));
    assert_eq!(
        x.lua(),
        "hl.config({ input = { kb_layout = \"it,us\", kb_model = \"\", kb_variant = \",intl\", kb_options = \"\" } })\n"
    );
    // none said: Hyprland's own
    assert_eq!(Keyboard::default().lua(), "");
}

#[test]
fn lua_strings_and_program_names_cannot_break_out() {
    assert_eq!(lua_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\010\"");
    for good in [
        "foot",
        "gnome-terminal",
        "xfce4-terminal",
        "kitty.bin",
        "g++",
    ] {
        assert!(is_name(good), "{good}");
    }
    for bad in ["", "-e", "../x", "a/b", "a b", "x;y", ".hidden", "$(id)"] {
        assert!(!is_name(bad), "{bad}");
    }
}

#[test]
fn hyprseats_desktop_has_the_launcher_a_terminal_a_browser_and_the_keyboard() {
    let k = Keyboard {
        layout: "it".into(),
        ..Default::default()
    };
    let c = desktop_config(Path::new("/opt/hyprseat/bin/hyprseat-app"), &k);
    assert!(
        c.contains("local app = \"/opt/hyprseat/bin/hyprseat-app\""),
        "{c}"
    );
    assert!(
        c.contains("local cli = \"/opt/hyprseat/bin/hyprseat\""),
        "{c}"
    );
    for want in [
        "app .. \" --launcher\"",
        "app .. \" --terminal\"",
        "app .. \" --browser\"",
        "cli .. \" sign-out\"",
        "cli .. \" lock\"",
        "kb_layout = \"it\"",
    ] {
        assert!(c.contains(want), "{want} in\n{c}");
    }
    // nothing of Hyprland's example that may not be installed
    for not in ["kitty", "dolphin", "hyprlauncher"] {
        assert!(!c.contains(not), "{not} in\n{c}");
    }
}

#[test]
fn a_user_with_a_configuration_keeps_it() {
    let d = std::env::temp_dir().join(format!("hyprseat-apps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join(".config/hypr")).unwrap();
    assert!(!has_own_config(&d));
    std::fs::write(d.join(".config/hypr/hyprland.conf"), "").unwrap();
    assert!(has_own_config(&d));
    std::fs::remove_file(d.join(".config/hypr/hyprland.conf")).unwrap();
    std::os::unix::fs::symlink("/nowhere", d.join(".config/hypr/hyprland.lua")).unwrap();
    assert!(
        has_own_config(&d),
        "a link of their own counts, wherever it goes"
    );
    std::fs::remove_dir_all(&d).unwrap();
}
