# Вторая половина xedit2schema.py: выдача схемы. Отдельно не запускается.
import os
src_t = re.sub(r'\bwb<\w+>\.', '', open(sys.argv[1], encoding='latin1').read())
src_c = open(sys.argv[2], encoding='latin1').read()
hand = open(sys.argv[3], encoding='utf-8').read()
HAND = set(re.findall(r"^record (\S{4}) ", hand, re.M)) - {'????'}
RU = {}
for l in open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'ru.txt'), encoding='utf-8'):
    if '=' in l and l[0] != '#':
        a, b = l.rstrip('\n').split('=', 1); RU[a.strip().lower()] = b.strip()
load_funcs(src_c); load_funcs(src_t)
E_ = Ev()
i = re.search(r"^procedure TwbGameDefTES5\.ReferenceRecord\(.*?\nbegin", src_t, re.M | re.S).end()
ref_body = src_t[i:src_t.index('\nend;', i)]
def refrec(sig, name):
    E_.run(Parser(lex(ref_body.replace('aSignature', sig).replace('aName', "'" + name + "'"))).block(), E_.g)
E_.b_referencerecord = refrec
i = re.search(r"^procedure TwbGameDefTES5\.Define;\s*(?:var.*?)?^begin", src_t, re.M | re.S).end()
E_.run(Parser(lex(src_t[i:])).block(), E_.g, top=True)
print('неизвестные вызовы:', {k: v for k, v in E_.miss.items()}, file=sys.stderr)

CAT = {}
for c, l in {
    'Квесты и диалоги': 'QUST DLBR DIAL INFO SCEN PACK SMBN SMQN SMEN DLVW IDLE MESG',
    'Персонажи': 'RACE HDPT EYES VTYP RELA ASTP BPTD MOVT CLFM AVIF',
    'Мир': 'STAT ACTI TACT FURN DOOR FLOR TREE MSTT SCOL GRAS IDLM ADDN CELL WRLD LCTN LCRT ECZN REGN REFR ACHR PARW PBAR PBEA PCON PFLA PGRE PHZD PMIS LAND NAVM NAVI WATR LTEX LSCR PWAT',
    'Звук': 'SOUN SNDR SNCT SOPM ASPC REVB MUSC MUST FSTP FSTS',
    'Эффекты и вид': 'TXST EFSH ARTO RFCT SPGD IMGS IMAD WTHR CLMT LGTM IPCT IPDS MATT MATO DEBR DUAL ANIO CAMS CPTH COLL LENS VOLI RGDL',
}.items():
    for x in l.split(): CAT[x] = c
bad = []
# xEdit считает эти подзаписи неизвестными, но их размер постоянен во всех известных файлах.
SIZES = {('TACT', 'PNAM'): 'u32', ('TACT', 'FNAM'): 'u16', ('RACE', 'INDX'): 'u32'}
# Creation Kit пишет эти поля всегда; без них SNAM таймера не отличить от SNAM начальной фазы.
FORCE = {('SCEN', x) for x in ('INAM', 'FNAM', 'SNAM', 'ENAM')} | {('ECZN', 'DATA')}
CUR = ''

def key(n):
    n = re.sub(r"[#%]", ' ', n.replace("'", '').replace('1st', 'First').replace('2D', 'TwoD').replace('3D', 'ThreeD'))
    w = re.findall(r"[A-Za-z0-9]+", n)
    k = ''.join(x[0].upper() + x[1:] for x in w) or 'Value'
    return 'N' + k if k[0].isdigit() else k
def esc(s): return s.replace('"', '”').replace('\n', ' ')
def label(n): n = n.strip(); return esc(RU.get(n.lower(), n))
class Lv:
    def __init__(s): s.used = set()
    def __call__(s, n, sig=None):
        k = key(n or (sig or 'Value'))
        if k in ('Script', 'Property', 'Element'): k += 'Field'
        b, i = k, 2
        while k in s.used: k = b + str(i); i += 1
        s.used.add(k); return k
ENUMS = {}
def enum(f):
    c = (f.k, tuple((int(a), esc(RU.get(str(b).strip().lower(), str(b).strip()))) for a, b in f.v))
    return ENUMS.setdefault(c, f"X{len(ENUMS) + 1}")
DEC = {'wbtypedecider': 'LocValue', 'wbnvnmparentdecider': 'NavParent', 'wbnaviparentdecider': 'NavParent', 'wbnaviislanddatadecider': 'Byte0',
       'wbpubpackcnamdecider': 'PackValue', 'wbcoedownerdecider': 'CoedOwner'}
def ty(n, sub=False):
    if n.k == 'leaf':
        if n.fmt and n.fmt.v: return f"{n.fmt.k}({n.ty},{enum(n.fmt)})"
        if n.ty == 'marker' and not sub: return 'nothing'
        return n.ty
    if n.k == 'struct': return 'struct { ' + fields(n.m) + ' }'
    if n.k == 'array':
        c, e = n.c, n.e
        if isinstance(c, list):
            return 'struct { ' + fields([N({**e, 'name': str(x)}) for x in c]) + ' }'
        t = ty(e)
        if c in (0, None): return f'array({t})'
        if c == -1: return f'carray({t})'
        if c == -2: return f'carray2({t})'
        if isinstance(c, int) and c > 0: return f'narray({c},{t})'
        bad.append(f'массив со счётчиком {c}'); return 'bytes'
    if n.k == 'union':
        d = n.d
        if isinstance(d, N) and d.k == 'ver': h = f'vunion({d.v})'
        elif str(d).lower() in DEC: h = f'union({DEC[str(d).lower()]})'
        else: bad.append(f'union {d}'); return 'bytes'
        return h + ' { ' + ' '.join(f'{i}: {ty(x, sub) if isinstance(x, N) else "nothing"}' for i, x in enumerate(n.m)) + ' }'
    bad.append('тип ' + n.k); return 'bytes'
def ver(n): return (f' since({n.since})' if n.since else '') + (f' until({n.until})' if n.until else '')
def dflt(n): 
    d = n['def'] if 'def' in n else None
    if d is None or n.k != 'leaf' or n.ty in ('zstr', 'lstr'): return ''
    if d == 0xFFFFFFFF and n.ty == 'i32': d = -1
    return f'={d}'
def fields(m):
    lv, o = Lv(), []
    m = [x for x in m if isinstance(x, N)]
    for i, x in enumerate(m):
        t = ty(x)
        # «Пустые» поля xEdit места не занимают.
        if t == 'nothing' or (t == 'bytes' and (x.unused or x.name.startswith('Unused')) and i + 1 < len(m)): continue
        if x.unused or (x.k == 'leaf' and x.name == '' and x.ty.startswith('bytes')): o.append(f'_ {x.ty}{ver(x)}'); continue
        if x.k == 'leaf' and (x.name == 'Unknown' or x.name.startswith('Unused')) and x.ty.startswith('bytes'): o.append(f'_ {x.ty}{ver(x)}'); continue
        o.append(f'{lv(x.name)} "{label(x.name or "Значение")}" {ty(x)}{dflt(x)}{ver(x)}')
    return ' '.join(o)
def sigs(n):
    if n.sig: return [n.sig]
    if n.k in ('rstruct', 'runion'): return [y for x in n.m for y in sigs(x)]
    if n.k == 'rarray': return sigs(n.e)
    return []
def has_rec(n):
    return n.k == 'rec' or any(has_rec(x) for x in (n.m or []) if isinstance(x, N)) or (n.k == 'rarray' and has_rec(n.e))
def is_cond(n): return n.k == 'rarray' and sigs(n)[:1] == ['CTDA']
def flat_rec(ms):
    """Члены дерева процедур одним списком: ветви идут в файле подряд."""
    out, seen = [], set()
    for x in ms:
        for y in (flat_rec(x.m) if x.k in ('rstruct', 'runion') else [] if has_rec(x) else [x]):
            s = tuple(sigs(y))
            if s not in seen: seen.add(s); out.append(y)
    return out
def rest(allsig, own):
    r = list(allsig)
    for x in own: r.remove(x)
    return r
def items(ms, ind, lv=None, outer=(), first=False, opt=False):
    lv = lv or Lv(); o = []; ms = [x for x in ms if isinstance(x, N)]
    cnts = {str(x.cnt) for x in ms if x.k == 'rarray' and isinstance(x.cnt, str) and re.fullmatch(r"\w{4}", x.cnt)} - {'CITC'}
    # счётчик может лежать внутри вложенной структуры того же уровня
    ctype = {x.sig: x.ty for x in ms if x.sig in cnts}
    P = '  ' * ind
    allsig = [y for x in ms for y in sigs(x)] + list(outer)
    for x in ms:
        if x.sig in cnts: continue
        if x.k == 'rec': continue
        s, q = x.sig, '!' if (x.req and not opt) or (first and not o) or (CUR, x.sig) in FORCE else ''
        if x.k == 'leaf' and s == 'EDID': lv.used.add('EditorID'); o.append(P + f'EDID{q} EditorID "EditorID" zstr'); continue
        if s == 'VMAD': o.append(P + 'use Vmad'); lv.used.add('Scripts'); continue
        if s == 'OBND': o.append(P + 'use Obnd'); lv.used.add('Bounds'); continue
        if s == 'FULL': o.append(P + f'FULL{q} {lv("Name")} "Имя" {x.ty}'); continue
        if s == 'KWDA' or (x.k == 'rstruct' and sigs(x) == ['KSIZ', 'KWDA']): o.append(P + 'use Kw'); lv.used.add('Keywords'); continue
        if x.k == 'rstruct' and sigs(x)[:1] == ['MODL'] and x.name == 'Model' and allsig.count('MODL') == 1:
            o.append(P + 'use Model'); lv.used |= {'Model', 'ModelInfo', 'ModelTextures'}; continue
        if x.k == 'rstruct' and sigs(x)[:1] == ['DEST']: o.append(P + 'use Dest'); lv.used |= {'Destructible', 'DestStages'}; continue
        if is_cond(x): o.append(P + f'repeat {lv(x.name)} "{label(x.name)}" {{ use CondItems }}'); continue
        if s and (CUR, s) in SIZES and x.k == 'leaf' and x.ty == 'bytes':
            n = 'Index' if s == 'INDX' else x.name
            o.append(P + f'{s}{q} {lv(n, s)} "{label(n)}" {SIZES[CUR, s]}'); continue
        if s:
            o.append(P + f'{s}{q} {lv(x.name, s)} "{label(x.name or str(s))}" {ty(x, True)}{dflt(x)}'); continue
        if x.k == 'rarray':
            e = x.e; c = ''
            if isinstance(x.cnt, str) and str(x.cnt) in ctype: c = f' count {x.cnt}:{ctype[str(x.cnt)]}'
            if e.sig: o.append(P + f'each {e.sig} {lv(x.name, e.sig)} "{label(x.name)}" {ty(e, True)}{dflt(e)}{c}'); continue
            alts = e.m if e.k == 'runion' else [e]
            for a in alts:
                n = a.name if len(alts) > 1 and a.name else x.name
                an = ' any' if a.any or (a.m and a.m[0].k == 'runion') else ''
                if len(a.m) == 1 and a.m[0].sig and a.m[0].k != 'rstruct':
                    y = a.m[0]; o.append(P + f'each {y.sig} {lv(n)} "{label(n)}" {ty(y, True)}{dflt(y)}{c}'); continue
                if sigs(a) == ['CNTO', 'COED']: o.append(P + 'use Items'); lv.used.add('Items'); continue
                o.append(P + f'repeat {lv(n)} "{label(n)}"{an}{c} {{'); o += items(a.m, ind + 1, first=not a.any); o.append(P + '}')
            continue
        if x.k == 'rstruct' and any(y.k == 'rarray' and has_rec(y) for y in x.m) or (x.k == 'rstruct' and has_rec(x)):
            o.append(P + f'repeat {lv(x.name)} "{label(x.name)}" {{'); o += items(flat_rec(x.m), ind + 1, first=True); o.append(P + '}'); continue
        if x.k == 'rstruct' and len(x.m) == 1 and is_cond(x.m[0]):
            o.append(P + f'repeat {lv(x.name)} "{label(x.name)}" {{ use CondItems }}'); continue
        if x.k == 'rstruct':
            m = sigs(x); clash = any(allsig.count(y) > 1 for y in m)
            if clash and x.name == 'Unused': 
                # остатки старых версий CK: порядок важен, имена — нет
                o += items(x.m, ind, lv, rest(allsig, sigs(x)), opt=opt or not x.req); continue
            if clash: o.append(P + f'section {lv(x.name)} "{label(x.name)}"{" any" if x.any else ""} {{'); o += items(x.m, ind + 1, first=not x.any); o.append(P + '}')
            else: o += items(x.m, ind, lv, rest(allsig, m), opt=opt or not x.req)
            continue
        if x.k == 'runion': o += items(x.m, ind, lv, rest(allsig, sigs(x)), opt=opt or not x.req); continue
        bad.append(f'член {x.k} {x.name}')
    return o

out = []
for sig, r in E_.recs.items():
    if r.flags and sig != 'TES4':
        out.append(f'headerflags {sig} {{ ' + ' '.join(f'{int(a)} "{label(str(b))}"' for a, b in r.flags.v if int(a) not in (18,)) + ' }')
for sig, r in E_.recs.items():
    if sig in HAND or sig in ('TES4', 'PLYR'): continue
    n0 = len(bad); CUR = sig
    if sig == 'FSTS':  # пять списков подряд, границы заданы счётчиками XCNT
        r.m = [N({**x, 'm': None, 'k': 'array', 'e': x.m[0].e, 'c': 0}) if x.sig == 'DATA' else x for x in r.m]
    b = items(r.m, 1)
    for x in bad[n0:]: print(f'{sig}: {x}', file=sys.stderr)
    out.append(f'record {sig} "{label(r.name)}" "{CAT.get(sig, "Служебные")}" {{'); out += b; out.append('}')
# Уточнения по оригинальным файлам игры: в определениях xEdit этого не видно.
text = '\n'.join(out)
def fix(a, b):
    global text
    assert text.count(a) == 1, a
    text = text.replace(a, b)
# Переопределение флагов стоит после номеров входных данных: «ANAM CITC PNAM FNAM PKC2 PFO2».
i = text.index('  repeat ProcedureTree '); j = text.index('  repeat DataInputs ', i); tree = text[i:j].split('\n')
pfo = [l for l in tree if l.lstrip().startswith(('PFOR ', 'PFO2 '))]; assert len(pfo) == 2
tree = [l for l in tree if l not in pfo]; k = next(n for n, l in enumerate(tree) if ' PKC2 ' in l) + 1
# Второе значение подряд относится к охватывающей ветви: оно пишется после её детей.
pfo = [l.replace('    PFO', '    each PFO', 1) for l in pfo]
text = text[:i] + '\n'.join(tree[:k] + pfo + tree[k:]) + text[j:]
# В самых старых ячейках (версии формы 18 и 19) флаги занимают один байт.
m = re.search(r'  DATA! Flags "[^"]*" flags\(u16,(X\d+)\)', text[text.index('record CELL '):])
fix(m.group(0), m.group(0).replace(f'flags(u16,{m.group(1)})', f'union(Size) {{ else: flags(u16,{m.group(1)}) 1: flags(u8,{m.group(1)}) }}'))
out = text.split('\n')

print('# Создано tools/xedit2schema.py из определений TES5Edit. This Source Code Form is subject to the terms of')
print('# the Mozilla Public License, v. 2.0 (https://mozilla.org/MPL/2.0/). Вручную не править.')
for (k, v), n in ENUMS.items(): print(f'{k} {n} {{ ' + ' '.join(f'{a} "{b}"' for a, b in v) + ' }')
print('\n'.join(out))
print('записей', len(E_.recs), 'перечислений', len(ENUMS), file=sys.stderr)
if os.environ.get('LABELS'):
    c = collections.Counter(re.findall(r'"([^"]*)"', '\n'.join(out)))
    open(os.environ['LABELS'], 'w').write('\n'.join(f'{n}\t{x}' for x, n in c.most_common()))
