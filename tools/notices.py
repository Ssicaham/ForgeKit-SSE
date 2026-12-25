#!/usr/bin/env python3
"""Собрать licenses/THIRD-PARTY.txt: лицензии всех библиотек, которые входят в ForgeKit.exe и forgekit-cli.exe.

  python3 tools/notices.py          # записать
  python3 tools/notices.py --check  # проверить, что файл не устарел
"""
import collections, json, os, re, subprocess, sys
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
m = json.loads(subprocess.check_output(['cargo', 'metadata', '--format-version', '1', '--locked', '--filter-platform', 'x86_64-pc-windows-msvc'], cwd=root))
nodes = {n['id']: n for n in m['resolve']['nodes']}
P = {p['id']: p for p in m['packages']}
seen, todo = set(), [p['id'] for p in m['packages'] if p['name'] in ('fk-app', 'fk-cli')]
while todo:
    x = todo.pop()
    if x in seen: continue
    seen.add(x)
    todo += [d['pkg'] for d in nodes[x]['deps'] if any(k['kind'] is None for k in d['dep_kinds'])]
libs = sorted((P[i] for i in seen if P[i]['source']), key=lambda p: (p['name'].lower(), p['version']))
texts, bare = collections.OrderedDict(), []
for p in libs:
    d = os.path.dirname(p['manifest_path'])
    found = [f for f in sorted(os.listdir(d)) if re.match(r'(?i)(licen[cs]e|copying|copyright|notice|unlicense)', f) and os.path.isfile(os.path.join(d, f))]
    # Из двух лицензий на выбор берём MIT, если она есть: её текст короче и называет автора.
    mit = [f for f in found if 'mit' in f.lower()]
    if mit and re.search(r'\bOR\b|/', p['license'] or ''): found = mit
    if not found: bare.append(p); continue
    for f in found:
        t = open(os.path.join(d, f), encoding='utf8', errors='replace').read().replace('\r\n', '\n').strip()
        texts.setdefault(t, []).append(f"{p['name']} {p['version']}")
o = ['THIRD-PARTY SOFTWARE IN FORGEKIT', '', 'ForgeKit includes the libraries below. Each is used under the license stated next to its name.', '']
o += [f"  {p['name']} {p['version']} — {p['license'] or 'see text'} — {p['repository'] or 'crates.io'}" for p in libs]
o += ['', 'Font: DejaVu Sans, see DejaVuSans-LICENSE.txt.', 'Record layouts: derived from the definitions of xEdit (https://github.com/TES5Edit/TES5Edit), Mozilla Public License 2.0, see MPL-2.0.txt.']
if bare:
    o += ['', 'These packages do not ship a license file; the license named above applies:', '  ' + ', '.join(f"{p['name']} {p['version']}" for p in bare)]
for t, who in texts.items():
    o += ['', '=' * 100, 'Applies to: ' + ', '.join(who), '=' * 100, '', t]
out = '\n'.join(o) + '\n'
to = os.path.join(root, 'licenses', 'THIRD-PARTY.txt')
if '--check' in sys.argv: sys.exit(0 if open(to, encoding='utf8').read() == out else 'licenses/THIRD-PARTY.txt устарел: запустите tools/notices.py')
open(to, 'w', encoding='utf8', newline='\n').write(out)
print(f'{len(libs)} библиотек, текстов {len(texts)}, без файла {len(bare)}: {", ".join(p["name"] + " (" + (p["license"] or "?") + ")" for p in bare)}')
