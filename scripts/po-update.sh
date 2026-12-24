#!/usr/bin/env bash
# Collects the app's words (tr in gui/src, the tray icon's menu; tr in overlay/src, the splash's; T.tr, T.f, T.n, T.p in the Quickshell interface,
# quickshell/hyprseat) into gui/po/hyprseat.pot and merges them
# into each gui/po/<lang>.po: new ones come untranslated, gone ones become obsolete (#~).
# Also the service's messages (hyprseatd's, in daemon/src: what the app shows when it refuses or
# fails), as `msgctxt "service"`: the app translates a message by the one it matches, its `{…}`
# holes filled with what they held (`i18n::service`). Messages only a developer would read
# (protocol errors, udev rules, log lines) are left out by TECHNICAL below.
#   scripts/po-update.sh          then translate what is new, and `cargo test -p hyprseatd`
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
python3 - <<'PY'
import re
from pathlib import Path
LIT = r'"((?:[^"\\]|\\.)*)"'
pat = re.compile(r'\b(?:tr|n_)\(\s*' + LIT + r'|\btrf!\(\s*' + LIT + r'|\btrn\(\s*' + LIT + r'\s*,\s*' + LIT)
seen, out = {}, []
for f in sorted(list(Path('gui/src').rglob('*.rs')) + list(Path('overlay/src').rglob('*.rs'))):
    if f.name == 'words.rs':
        continue
    text = f.read_text()
    for m in pat.finditer(text):
        line = text.count('\n', 0, m.start()) + 1
        one, fmt, s, p = m.group(1), m.group(2), m.group(3), m.group(4)
        key = (one or fmt or s, p)
        if key not in seen:
            seen[key] = []
            out.append(key)
        seen[key].append(f'{f}:{line}')
# the interface's: T.tr("…"), T.f("…", {…}), T.n("one", "many", n); in T.qml itself root.tr("…")
qml = re.compile(r'\b(?:T|root)\.(?:tr|f)\(\s*' + LIT + r'|\bT\.n\(\s*' + LIT + r'\s*,\s*' + LIT)
for f in sorted(Path('quickshell/hyprseat').rglob('*.qml')):
    text = f.read_text()
    for m in qml.finditer(text):
        if m.group(0).startswith('root.') and f.name != 'T.qml':
            continue
        line = text.count('\n', 0, m.start()) + 1
        key = (m.group(1) or m.group(2), m.group(3))
        if key not in seen:
            seen[key] = []
            out.append(key)
        seen[key].append(f'{f}:{line}')
# T.p("context", "…"): a word that needs one (Italian's genders: "internal" of a keyboard, of a touchpad)
qmlp = re.compile(r'\bT\.p\(\s*' + LIT + r'\s*,\s*' + LIT)
ctx = {}
for f in sorted(Path('quickshell/hyprseat').rglob('*.qml')):
    text = f.read_text()
    for m in qmlp.finditer(text):
        key = (m.group(2), None, m.group(1))
        if key not in seen:
            seen[key] = []
            out.append(key)
        seen[key].append(f'{f}:{text.count(chr(10), 0, m.start()) + 1}')
# the service's messages: string literals of daemon/src (not its tests, logs or commands)
def literals(text):
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if text.startswith('//', i):
            i = text.find('\n', i)
            i = n if i < 0 else i
        elif text.startswith('/*', i):
            i = text.find('*/', i) + 2
        elif c == 'r' and re.match(r'r#*"', text[i:i + 5]) and not (text[i - 1].isalnum() or text[i - 1] == '_'):
            m = re.match(r'r(#*)"', text[i:])
            i = text.find('"' + m.group(1), i + len(m.group(0))) + 1 + len(m.group(1))
        elif c == "'":
            m = re.match(r"'(\\.[^']*|[^\\'])'", text[i:])
            i += len(m.group(0)) if m else 1
        elif c == '"':
            j, buf = i + 1, []
            while text[j] != '"':
                if text[j] == '\\' and text[j + 1] == '\n':
                    j += 2
                    while text[j] in ' \t\n':
                        j += 1
                elif text[j] == '\\':
                    buf.append(text[j:j + 2])
                    j += 2
                else:
                    buf.append(text[j])
                    j += 1
            yield i, ''.join(buf)
            i = j + 1
        else:
            i += 1
NOT_SHOWN = re.compile(r'(\blog\(|eprintln!\(|println!\(|write!\(|writeln!\(|\.arg\(|\.args\(|\.env\(|Command::new\(|assert)\s*(format!\(\s*)?$')
TECHNICAL = re.compile(r"""ENV\{\{|ATTRS|SUBSYSTEMS?==|^bt:\{address\} did not|^bad (NOTIFY_SOCKET|claim \{c:\?\})$|^bad seat name \{:\?\}$|^\{\} is not a socket of theirs$|^their PipeWire does not answer|^\{\}: (not a file of root|no layout version)|^its (pidfd|compositor ended|supervisor channel|login screen.s socket)|^no account \{account\}$|^no user \{n\}$|^named twice$|^Secret\(|^bad (magic|agent magic|UTF-16|confdir|service name|environment|node path|socket path|request)|^expected |^unexpected |^malformed |^strings serialize|^string of|^short send|^poll:|^udevadm|^setfacl|^pam_start|^hyprctl|^hyprlock:|^greeter (socket|config)|^compositor log|descriptors|^unknown (message|request)|^message too large|^unsupported version|user namespace|^no agent channel|^watching the|^starting the session helper|^a compositor to give input|^the agent$|^a kept map$|^a seat$|^and the desktop (there ends|it was part of is over)$|^left behind there by|^not used$|^line \{\}|^\{p\}: |^\{\}: (port outside|no device nodes|still assigned|must be root|not a regular)|^\{what\}: |^no reply|^an answer to |^got \{|^no \{\} yet|^bridge of|^\{output\} \(Hyprseat\)|^\{\} \(|^\{name\} \(|^ \(|^follows its monitor$|^just mounted$|^with a login screen$|^SDDM's own$|^its (owner|outputs)|^the greeter command|^\{c\} did not|^stop requested$|^, now |^ transition |^ notices |^ countdown |^ hue |^signed out$|^time is up$|^Not charging$|^starts \{s|^it does not end its answer$|^(told|refused): $|^j/monitors|^\{socket\} answers as uid|factory\.name = |^\{\} audio$|^desktop config$|^ terminal \{v:\?\}$|^(cryptsetup|sfdisk): \{|^\{name\}: \{|^start=2048|^a key of it is down$|^another program holds it|^not held for|^\{what\} \(|^holding its input|^held for the seat|^\{path\}: \{e|^the compositor refused \{path""")
service, where = [], {}
for f in sorted(Path('daemon/src').glob('*.rs')):
    if f.name == 'i18n.rs':
        continue
    text = f.read_text()
    cut = text.find('#[cfg(test)]')
    text = text if cut < 0 else text[:cut]
    for pos, s in literals(text):
        if NOT_SHOWN.search(text[max(0, pos - 80):pos]) or ' ' not in s or not re.search(r'[a-z]{3}', s):
            continue
        if s.startswith(('/', '-', '#', '[', 'hl.', 'u ', 'polkit', 'Hyprseat:')) or '\\n' in s or 'function' in s:
            continue
        if TECHNICAL.search(s):
            continue
        if s not in where:
            where[s] = []
            service.append(s)
        where[s].append(f'{f}:{text.count(chr(10), 0, pos) + 1}')
po = ['msgid ""', 'msgstr ""', '"Content-Type: text/plain; charset=UTF-8\\n"', '']
for key in out:
    po.append('#: ' + ' '.join(seen[key]))
    if any(re.search(r'\{[a-z_]+\}', k or '') for k in key[:2]):
        po.append('#, rust-format')
    if len(key) > 2:
        po.append(f'msgctxt "{key[2]}"')
    po.append(f'msgid "{key[0]}"')
    if key[1] is not None:
        po += [f'msgid_plural "{key[1]}"', 'msgstr[0] ""', 'msgstr[1] ""']
    else:
        po.append('msgstr ""')
    po.append('')
for s in service:
    po.append('#: ' + ' '.join(where[s]))
    po.append('#, rust-format')
    po += ['msgctxt "service"', f'msgid "{s}"', 'msgstr ""', '']
Path('gui/po/hyprseat.pot').write_text('\n'.join(po))
print(f'{len(out)} strings of the app, {len(service)} of the service')
PY
for po in gui/po/*.po; do
    msgmerge --quiet --update --backup=none --no-fuzzy-matching --width=100 "$po" gui/po/hyprseat.pot
    msgfmt --check-format --statistics -o /dev/null "$po"
done
