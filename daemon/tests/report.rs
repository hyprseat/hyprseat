use hyprseatd::report::Scrub;

const PASSWD: &str = "root:x:0:0::/root:/bin/bash
nobody:x:65534:65534:Kernel Overflow User:/:/usr/bin/nologin
hyprseat-greeter:x:968:968::/var/lib/hyprseat-greeter:/usr/bin/nologin
ada:x:1000:1000:Ada:/home/ada:/bin/zsh
lab2:x:1001:1001::/home/lab2:/bin/bash
";

#[test]
fn a_report_tells_nothing_of_who_uses_the_computer() {
    let s = Scrub::from_passwd(PASSWD, Some("adas-pc".into()));
    assert_eq!(s.names, ["lab2", "ada"]);
    let text = "\
2026-12-23T21:58:13+01:00 adas-pc hyprseatd[900]: seat-hyprseat-tv started for ada (uid 1001)
user lab2 at /home/lab2/.config/hypr and /home/ada/code, a guest's /home/guest-x/.cache, /var/home/bo/z
bt:02:00:00:5E:00:01 taken; wlan 0a:1b:2c:3d:4e:5f; at 21:58:13
root runs hyprseat-greeter; adamant, ada.conf, lab2x, /data/home/ada stay
";
    let out = s.apply(text);
    assert_eq!(
        out,
        "\
2026-12-23T21:58:13+01:00 <host> hyprseatd[900]: seat-hyprseat-tv started for <user> (uid 1001)
user <user> at <home>/.config/hypr and <home>/code, a guest's <home>/.cache, <home>/z
bt:<address> taken; wlan <address>; at 21:58:13
root runs hyprseat-greeter; adamant, ada.conf, lab2x, /data/home/<user> stay
"
    );
}

#[test]
fn nothing_to_hide_changes_nothing() {
    let s = Scrub::from_passwd("root:x:0:0::/root:/bin/bash\n", Some("localhost".into()));
    let text = "3-7:1532:0098 keyboard Removable Test device\ncard0: i915 8086:7d67 (boot)\n";
    assert_eq!(s.apply(text), text);
}
