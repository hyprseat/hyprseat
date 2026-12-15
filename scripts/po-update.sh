#!/usr/bin/env bash
# Collects the app's words (tr, trf!, trn, n_ in gui/src) into gui/po/hyprseat.pot and merges them
# into each gui/po/<lang>.po: new ones come untranslated, gone ones become obsolete (#~).
#   scripts/po-update.sh          then translate what is new, and `cargo test -p hyprseat-app`
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
python3 - <<'PY'
import re
from pathlib import Path
LIT = r'"((?:[^"\\]|\\.)*)"'
pat = re.compile(r'\b(?:tr|n_)\(\s*' + LIT + r'|\btrf!\(\s*' + LIT + r'|\btrn\(\s*' + LIT + r'\s*,\s*' + LIT)
seen, out = {}, []
for f in sorted(Path('gui/src').rglob('*.rs')):
    if f.name == 'i18n.rs':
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
po = ['msgid ""', 'msgstr ""', '"Content-Type: text/plain; charset=UTF-8\\n"', '']
for key in out:
    po.append('#: ' + ' '.join(seen[key]))
    if any(re.search(r'\{[a-z_]+\}', k or '') for k in key):
        po.append('#, rust-format')
    po.append(f'msgid "{key[0]}"')
    if key[1] is not None:
        po += [f'msgid_plural "{key[1]}"', 'msgstr[0] ""', 'msgstr[1] ""']
    else:
        po.append('msgstr ""')
    po.append('')
Path('gui/po/hyprseat.pot').write_text('\n'.join(po))
print(f'{len(out)} strings')
PY
for po in gui/po/*.po; do
    msgmerge --quiet --update --backup=none --no-fuzzy-matching --width=100 "$po" gui/po/hyprseat.pot
    msgfmt --check-format --statistics -o /dev/null "$po"
done
