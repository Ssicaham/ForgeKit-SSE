#!/usr/bin/env python3
"""Транслятор определений xEdit (wbDefinitionsTES5.pas + wbDefinitionsCommon.pas) в схему ForgeKit.

  python3 xedit2schema.py wbDefinitionsTES5.pas wbDefinitionsCommon.pas ../crates/fk-core/schema/skyrimse.txt > generated.txt

Типы, описанные в skyrimse.txt вручную, пропускаются. Геометрия (навмеш, ландшафт) остаётся байтами,
но все ссылки внутри неё описываются. Результат — производная от файлов под MPL 2.0.
"""
import re, sys, collections

TOK = re.compile(r"""\s+|\{[^}]*\}|\(\*.*?\*\)|//[^\n]*|(?P<str>(?:'(?:[^']|'')*'|\#\d+)+)|(?P<num>\$[0-9A-Fa-f]+|\d+\.\d+|\d+)|(?P<id>[A-Za-z_]\w*)|(?P<op>:=|<>|<=|>=|\.\.|[-+*/=<>()\[\],;:.@^&])""", re.S)

def lex(s):
    out, i = [], 0
    while i < len(s):
        m = TOK.match(s, i)
        if not m:
            i += 1; continue
        i = m.end()
        k = m.lastgroup
        if k: out.append((k, m.group(k)))
    return out

class Sig(str): pass
class Name(str): pass  # неизвестный идентификатор (колбэк, флаг интерфейса)

class N(dict):
    """Узел определения."""
    __getattr__ = dict.get
    def __setattr__(s, k, v): s[k] = v
    def __deepcopy__(s, m): return N({k: v for k, v in s.items()})
def node(k, **a): return N(k=k, **a)

class Parser:
    def __init__(s, toks): s.t, s.i = toks, 0
    def pk(s, d=0): return s.t[s.i + d] if s.i + d < len(s.t) else ('eof', '')
    def isop(s, v, d=0): return s.pk(d) == ('op', v)
    def kw(s, v, d=0): return s.pk(d)[0] == 'id' and s.pk(d)[1].lower() == v
    def nx(s): s.i += 1; return s.t[s.i - 1]
    def need(s, v):
        if s.pk()[1].lower() != v: raise SyntaxError(f"ждали {v}, есть {s.t[max(0,s.i-6):s.i+4]}")
        s.i += 1
    def expr(s):
        l = s.cmp()
        while s.pk()[0] == 'id' and s.pk()[1].lower() in ('and', 'or', 'xor'):
            o = s.nx()[1].lower(); l = ('bin', o, l, s.cmp())
        return l
    def cmp(s):
        l = s.add()
        while s.pk()[1] in ('=', '<>', '<', '>', '<=', '>=') or s.kw('in') or s.kw('is') or s.kw('as'):
            o = s.nx()[1].lower(); l = ('bin', o, l, s.add())
        return l
    def add(s):
        l = s.un()
        while s.pk()[1] in ('+', '-', '*', '/') or (s.pk()[0] == 'id' and s.pk()[1].lower() in ('div', 'mod', 'shl', 'shr')):
            o = s.nx()[1].lower(); l = ('bin', o, l, s.un())
        return l
    def un(s):
        if s.isop('-'): s.nx(); return ('neg', s.un())
        if s.isop('@'): s.nx(); return s.un()
        if s.kw('not'): s.nx(); return ('not', s.un())
        return s.post()
    def args(s, end):
        a = []
        while not s.isop(end):
            if s.isop(','): s.nx(); continue
            a.append(s.expr())
            if s.isop(':'):  # формат числа
                s.nx(); s.expr()
        s.nx(); return a
    def post(s):
        k, v = s.nx()
        if k == 'str':
            e = ('lit', ''.join(chr(int(x[1:])) if x[0] == '#' else x[1:-1].replace("''", "'") for x in re.findall(r"'(?:[^']|'')*'|#\d+", v)))
        elif k == 'num': e = ('lit', int(v[1:], 16) if v[0] == '$' else float(v) if '.' in v else int(v))
        elif (k, v) == ('op', '('): e = s.expr(); s.need(')')
        elif (k, v) == ('op', '['): e = ('arr', s.args(']'))
        elif k == 'id' and v.lower() in ('function', 'procedure') : s.skip_anon(); e = ('anon',)
        elif k == 'id': e = ('id', v)
        else: raise SyntaxError(f"неожиданно {v!r} в {s.t[max(0,s.i-8):s.i+3]}")
        while True:
            if s.isop('('): s.nx(); e = ('call', e, s.args(')'))
            elif s.isop('['): s.nx(); e = ('index', e, s.args(']'))
            elif s.isop('.') : s.nx(); e = ('mem', e, s.nx()[1])
            elif s.isop('^'): s.nx()
            else: return e
    def skip_anon(s):
        d = 0
        while True:
            k, v = s.nx()
            if k == 'eof': raise SyntaxError('eof')
            l = v.lower() if k == 'id' else ''
            if l in ('begin', 'case', 'try', 'asm'): d += 1
            elif l == 'end':
                d -= 1
                if d == 0: return
    def block(s):
        """До end/else на своём уровне."""
        out = []
        while not (s.kw('end') or s.pk()[0] == 'eof'):
            if s.isop(';'): s.nx(); continue
            out.append(s.stmt())
        return out
    def stmt(s):
        if s.kw('begin'):
            s.nx(); b = s.block(); s.need('end'); return ('block', b)
        if s.kw('if'):
            s.nx(); c = s.expr(); s.need('then'); a = s.stmt() if not s.isop(';') and not s.kw('else') else ('block', []); b = None
            if s.kw('else'): s.nx(); b = s.stmt() if not s.isop(';') else None
            return ('if', c, a, b)
        if s.kw('var') or s.kw('const'):
            s.nx()
            if s.pk(1) == ('op', ':'):  # объявление с типом
                n = s.nx()[1]; s.nx()
                while not (s.isop(':=') or s.isop('=') or s.isop(';')): s.nx()
                if s.isop(';'): return ('block', [])
                s.nx(); return ('set', n, s.expr())
        if s.kw('for') or s.kw('while') or s.kw('raise') or s.kw('case') or s.kw('try') or s.kw('repeat'):
            d = 0
            while True:
                if s.isop(';') and d == 0: return ('skip',)
                if s.kw('begin') or s.kw('case') or s.kw('try'): d += 1
                if s.kw('end'):
                    if d == 0: return ('skip',)
                    d -= 1
                if s.pk()[0] == 'eof': return ('skip',)
                s.nx()
        e = s.expr()
        if s.isop(':='):
            s.nx(); r = s.expr()
            return ('set', e[1] if e[0] == 'id' else None, r)
        return ('expr', e)

FUNCS = collections.defaultdict(list)
def load_funcs(src):
    for m in re.finditer(r"^function\s+(?:TwbGameDef\w+\.)?(\w+)\s*(\([^)]*\))?\s*:\s*[\w ]+;(?!\s*forward)", src, re.M):
        body = src[m.end():]
        head = re.match(r"\s*(?:(?:overload|override|virtual|inline)\s*;\s*)*(?:var\b.*?)?(?=^begin)", body, re.S | re.M)
        if not head: continue
        ps = []
        if m.group(2):
            for p in m.group(2)[1:-1].split(';'):
                q = re.match(r"\s*(?:const|var|out)?\s*([\w\s,]+?)\s*:\s*([\w ]+?)\s*(?:=\s*(.+))?$", p.strip(), re.S)
                if q:
                    for n in q.group(1).split(','): ps.append((n.strip(), q.group(2).strip(), q.group(3)))
        FUNCS[m.group(1).lower()].append((ps, body, head.end()))

TRUE = {'istes5', 'isskyrim', 'issse', 'isskyrimse'}
GAMES = {'istes4', 'isfo3', 'isfo4plus', 'issf1', 'isfo76', 'isstarfield', 'isoblivion', 'isfallout3', 'istes4fo3', 'isfnv', 'istes3',
         'ismorrowind', 'isfalloutnv', 'isfallout76', 'isfallout4', 'iscs', 'isfo4'}
INT = {'itU8': 'u8', 'itS8': 'i8', 'itU16': 'u16', 'itS16': 'i16', 'itU24': 'bytes(3)', 'itU32': 'u32', 'itS32': 'i32', 'itU64': 'bytes(8)', 'itS64': 'bytes(8)'}

# Возможности формата Skyrim SE по wbInterface.pas (ComputeCapabilities).
CAPS = set('''gcArchivePrivateIni gcBoolGameSettings gcCanSortINFO gcConditionWrapsCTDA gcDeletedRecordKeepsBaseRecord gcFormVersionInRecordHeader gcLargeReferenceLOD gcLightPlugins gcMasterFlagFromExtension gcNPCRelationships gcOffsetDataPerFile gcOrderFromPluginsTxt gcQuestScenesAndDialogue gcResourceKeyCRC32NoExtension gcWeatherExtendedColors gcWeatherFogMax gcWeatherFogPower gcWorkbenchRecipes'''.split())

class Ret(Exception):
    def __init__(s, v): s.v = v

class Ev:
    def __init__(s): s.g = {}; s.recs = collections.OrderedDict(); s.miss = collections.Counter()
    # ── выражения ──
    def ev(s, e, l):
        k = e[0]
        if k == 'lit': return e[1]
        if k == 'anon': return Name('anon')
        if k == 'neg': return -s.ev(e[1], l)
        if k == 'not': return not s.truth(s.ev(e[1], l))
        if k == 'arr': return [s.ev(x, l) for x in e[1]]
        if k == 'id': return s.id(e[1], l)
        if k == 'bin':
            a, o = s.ev(e[2], l), e[1]
            b = s.ev(e[3], l)
            if o == 'and': return s.truth(a) and s.truth(b)
            if o == 'or': return s.truth(a) or s.truth(b)
            if o == '=': return a == b
            if o == '<>': return a != b
            if o == 'as': return a
            if o == '+': return a + b if type(a) == type(b) or not isinstance(a, (N, list)) else a
            if o == '-': return a - b
            if o == '*': return a * b
            if o == '/': return a / b if isinstance(b, (int, float)) and not isinstance(a, Name) else 1
            if o == 'in' and str(a).startswith('gc'): return str(a) in CAPS
            if o in ('in', 'is'): return False
            if o in ('<', '>', '<=', '>='): return False if isinstance(a, Name) else eval(f"a{o}b")
            return Name('?')
        if k == 'mem':
            if e[1] == ('id', 'DefineOptions'): return e[2] == 'SimpleRecords'
            v = s.ev(e[1], l)
            return s.method(v, e[2], []) if isinstance(v, N) else Name(e[2])
        if k == 'index':
            v = s.ev(e[1], l); i = s.ev(e[2][0], l)
            return v[i] if isinstance(v, list) and isinstance(i, int) else Name('?')
        if k == 'call':
            f = e[1]
            if f[0] == 'mem': return s.method(s.ev(f[1], l), f[2], [s.safe(a, l) for a in e[2]])
            if f[0] == 'id':
                n = f[1]
                if n.lower() == 'ifthen' or n.lower() == 'iff':
                    c = s.truth(s.ev(e[2][0], l)); return s.ev(e[2][1 if c else 2], l) if len(e[2]) > 2 or c else None
                if n.lower() in TRUE and e[2]: return s.ev(e[2][0], l)
                if n.lower() in GAMES and e[2]: return s.ev(e[2][1], l) if len(e[2]) > 1 else None
                return s.call(n, [s.ev(a, l) for a in e[2]])
        raise ValueError(e)
    def safe(s, e, l):
        try: return s.ev(e, l)
        except Exception: return None
    def truth(s, v): return bool(v) and not isinstance(v, Name)
    def id(s, n, l):
        k = n.lower()
        if k in l: return l[k]
        if k in s.g: return s.g[k]
        if k == 'true': return True
        if k in ('false',): return False
        if k == 'nil': return None
        if k in TRUE: return True
        if k in GAMES: return False
        if hasattr(s, 'b_' + k): return s.call(n, [])
        if k in FUNCS and any(all(p[2] is not None for p in f[0]) for f in FUNCS[k]) and not k.endswith(('tostr', 'toint', 'decider', 'dontshow', 'afterload', 'afterset', 'counter')): return s.call(n, [])
        if re.fullmatch(r"_[0-9A-F]{2}_[A-Z0-9]{3}", n) or re.fullmatch(r"[A-Z0-9_]{4}", n): return Sig(n)
        return Name(n)
    # ── вызовы ──
    def call(s, n, a):
        k = n.lower()
        if hasattr(s, 'b_' + k): return getattr(s, 'b_' + k)(*a)
        for ps, body, off in FUNCS.get(k, []):
            if len(a) > len(ps) or any(p[2] is None for p in ps[len(a):]): continue
            if ps and a and (ps[0][1] == 'TwbSignature') != isinstance(a[0], Sig): continue
            l = {'result': None}
            for i, (pn, pt, pd) in enumerate(ps):
                l[pn.lower()] = a[i] if i < len(a) else s.ev(Parser(lex(pd)).expr(), {})
            p = Parser(lex(body[off:off + 60000])); p.need('begin')
            try: s.run(p.block(), l)
            except Ret as r:
                if r.v is not None: return r.v
            return l['result']
        s.miss[n] += 1
        return Name(n)
    def run(s, b, l, top=False):
        for st in b:
            try: s.st(st, l)
            except Ret: raise
            except Exception as x:
                if not top: raise
                print('!!', type(x).__name__, x, str(st)[:160], file=sys.stderr)
    def st(s, st, l):
        k = st[0]
        if k == 'block': s.run(st[1], l)
        elif k == 'if':
            if s.truth(s.ev(st[1], l)): s.st(st[2], l)
            elif st[3]: s.st(st[3], l)
        elif k == 'set':
            v = s.ev(st[2], l)
            if st[1]: (s.g if l is s.g else l)[st[1].lower()] = v
        elif k == 'expr':
            e = st[1]
            if e == ('id', e[1]) and str(e[1]).lower() == 'exit' or e[0] == 'call' and e[1][0] == 'id' and e[1][1].lower() == 'exit':
                raise Ret(s.ev(e[2][0], l) if e[0] == 'call' and e[2] else None)
            s.ev(e, l)
    def method(s, o, m, a):
        if not isinstance(o, N): return o
        o = N(o)
        if m == 'SetRequired': o.req = not a or a[0] is not False
        elif m == 'SetDefaultNativeValue' and a and isinstance(a[0], (int, float)): o['def'] = a[0]
        elif m == 'SetCountPath': o.cnt = a[0]
        elif m == 'SetUnordered': o.unord = True
        elif m == 'IncludeFlag' and a and a[0] == 'dfAllowAnyMember': o.any = True
        return o
    # ── примитивы ──
    def sn(s, a):
        a = list(a); sig = a.pop(0) if a and isinstance(a[0], Sig) else None
        name = a.pop(0) if a and isinstance(a[0], str) and not isinstance(a[0], (Name, Sig)) else ''
        return sig, name, a
    def leaf(s, ty, a, req=None, **x):
        sig, name, r = s.sn(a)
        return node('leaf', sig=sig, name=name, ty=ty, req=(len(r) > req and r[req] is True) if req is not None else False, **x)
    def b_wbinteger(s, *a):
        sig, name, r = s.sn(a); t = INT.get(r[0], None)
        if r[0] == 'it0': return None
        if t is None: raise ValueError(f'тип {r[0]}')
        f = r[1] if len(r) > 1 else None
        n = node('leaf', sig=sig, name=name, ty=t, req=len(r) > 3 and r[3] is True)
        if '(' in t: return n
        if isinstance(f, N):
            if f.k in ('enum', 'flags'): n.fmt = f
            elif f.k == 'div': n.ty = f"div({t},{f.v})"
        return n
    def b_wbdiv(s, v, *a): return node('div', v=v)
    def b_wbdivf(s, v, *a): return None
    def b_wbfloat(s, *a): return s.leaf('f32', a, 1)
    def b_wbfloatangle(s, *a): return s.leaf('f32', a, 1)
    def b_wbtexturedmodel(s, name, sg, ex):
        m = [node('leaf', sig=sg[0], name='Model Filename', ty='zstr'), node('leaf', sig=sg[1], name='Model Information', ty='bytes')]
        return node('rstruct', name=name, m=m + [x for x in ex if isinstance(x, N)], any=True, unord=True)
    def b_wbstringenum(s, *a):
        sig, name, r = s.sn(a); return node('leaf', sig=sig, name=name, ty='zstr')
    def b_wbstring(s, *a):
        sig, name, r = s.sn(a); n = r[0] if r and isinstance(r[0], int) else 0
        return node('leaf', sig=sig, name=name, ty=f'bytes({n})' if n else 'zstr', req=len(r) > 2 and r[2] is True)
    def b_wbstringforward(s, *a): return s.b_wbstring(*a)
    b_wbstringkc = b_wbstringt = b_wbstring
    def b_wblstring(s, *a): return s.leaf('lstr', a, 2)
    b_wblstringkc = b_wblstring
    def b_wblenstring(s, *a):
        sig, name, r = s.sn(a); p = r[0] if r and isinstance(r[0], int) else 4
        return node('leaf', sig=sig, name=name, ty={4: 'lenstr4', 2: 'lenstr2', -4: 'lenstr4'}[p])
    def b_wbbytearray(s, *a):
        sig, name, r = s.sn(a); n = r[0] if r and isinstance(r[0], int) else 0
        if n == -1: raise ValueError('bytearray -1')
        return node('leaf', sig=sig, name=name or 'Unknown', ty=f'bytes({n})' if n else 'bytes')
    def b_wbunknown(s, *a):
        if a and isinstance(a[0], int): return s.b_wbbytearray('Unknown', a[0])
        sig = a[0] if a and isinstance(a[0], Sig) else None
        n = next((x for x in a[1:] if isinstance(x, int) and not isinstance(x, bool)), 0)
        return node('leaf', sig=sig, name='Unknown', ty=f'bytes({n})' if n else 'bytes', req=True in a)
    def b_wbunused(s, *a):
        sig = a[0] if a and isinstance(a[0], Sig) else None
        n = next((x for x in a if isinstance(x, int)), 0)
        if sig in ('SCRO', 'QNAM', 'TNAM'): return node('leaf', sig=sig, name='Unused', ty='form()')
        return node('leaf', sig=sig, name='Unused' if sig else '', ty=f'bytes({n})' if n > 0 else 'bytes', unused=not sig)
    def b_wbempty(s, *a): return s.leaf('marker', a, 1)
    def b_wbmarkerreq(s, sig): return node('leaf', sig=sig, name='Marker', ty='marker', req=True)
    def b_wbmarker(s, sig): return node('leaf', sig=sig, name='Marker', ty='marker')
    def b_wbformid(s, *a): return s.leaf('form()', a)
    def b_wbformidck(s, *a):
        sig, name, r = s.sn(a)
        sigs = [x for x in r[0] if x != 'NULL' and isinstance(x, str)] if isinstance(r[0], list) else []
        sigs = ['REFR,ACHR' if x == 'PLYR' else x for x in sigs]
        l = list(dict.fromkeys(','.join(sigs).split(','))) if sigs else []
        return node('leaf', sig=sig, name=name, ty=f"form({','.join(l) if len(l) <= 40 else ''})", req=len(r) > 3 and r[3] is True)
    b_wbformidcknoreach = b_wbformidck
    def col(s, a): return s.leaf('rgba', a)
    def b_wbbytecolors(s, *a): return s.leaf('rgba', a or ('Color',))
    b_wbbytergba = b_wbbyteabgr = b_wbbytebgra = b_wbbytecolors
    def b_wbmodelinfo(s, sig, name=''): return node('leaf', sig=sig, name='Model Information', ty='bytes')
    def b_wbstruct(s, *a):
        sig, name, r = s.sn(a); return node('struct', sig=sig, name=name, m=[x for x in r[0] if isinstance(x, N)], req=len(r) > 2 and r[2] is True)
    def b_wbstructsk(s, *a):
        a = list(a)
        if isinstance(a[0], Sig): del a[1]
        else: del a[0]
        return s.b_wbstruct(*a)
    def b_wbstructexsk(s, *a):
        a = list(a)
        if isinstance(a[0], Sig): del a[1:3]
        else: del a[0:2]
        return s.b_wbstruct(*a)
    def b_wbarray(s, *a):
        sig, name, r = s.sn(a); c = r[1] if len(r) > 1 else 0
        if c == [] or (sig and isinstance(c, Name)): c = 0  # счётчик управляет только показом
        return node('array', sig=sig, name=name, e=r[0], c=c, req=len(r) > 4 and r[4] is True)
    b_wbarrays = b_wbarray
    def b_wbrstruct(s, *a):
        sig, name, r = s.sn(a); return node('rstruct', name=name, m=[x for x in r[0] if isinstance(x, N)], any=False)
    def b_wbrstructsk(s, _, *a): return s.b_wbrstruct(*a)
    def b_wbrstructexsk(s, _, __, *a): return s.b_wbrstruct(*a)
    def b_wbrarray(s, *a):
        sig, name, r = s.sn(a)
        if not isinstance(r[0], N): raise ValueError(f'rarray {name}: {r[0]!r}')
        return node('rarray', name=name, e=r[0])
    b_wbrarrays = b_wbrarray
    def b_wbrunion(s, *a):
        sig, name, r = s.sn(a); d = r[0] if isinstance(r[0], Name) else None; m = r[1] if d else r[0]
        return node('runion', name=name, d=d, m=[x for x in m if isinstance(x, N)])
    def b_wbunion(s, *a):
        sig, name, r = s.sn(a); d = r[0]
        return node('union', sig=sig, name=name, d=d, m=r[1])
    def b_wbrrecursive(s, *a): return node('rec')
    def b_wbformversiondecider(s, v, *a): return node('ver', v=v)
    def b_wbfromversion(s, v, *a):
        a = [x for x in a if x is not None and not isinstance(x, Name)]
        if isinstance(a[0], Sig): n = N(a[1]); n.sig = a[0]
        else: n = N(a[0]); n.since = v
        return n
    def b_wbbelowversion(s, v, *a):
        a = [x for x in a if x is not None and not isinstance(x, Name)]
        if isinstance(a[0], Sig): n = N(a[1]); n.sig = a[0]
        else: n = N(a[0]); n.until = v
        return n
    def b_wbformaterunion(s, *a): return next((x for x in a[1] if isinstance(x, N)), None) if len(a) > 1 else None
    def b_wbflags(s, *a):
        if isinstance(a[0], N): return a[0]
        if len(a) > 1 and isinstance(a[1], list) and a[1] and isinstance(a[1][0], str): a = (a[1],)
        return node('flags', v=[(i, x) for i, x in enumerate(a[0]) if isinstance(x, str) and x and not x.startswith('Unknown')])
    def b_wbflagslist(s, l, *a): return node('flags', v=[(l[i], l[i + 1]) for i in range(0, len(l) - 1, 2) if l[i + 1]])
    b_wbsparseflags = b_wbflagslist
    def b_wbenum(s, *a):
        v = [(i, x) for i, x in enumerate(a[0]) if isinstance(x, str)]
        if len(a) > 1 and isinstance(a[1], list):
            l = a[1]; v += [(l[i], l[i + 1]) for i in range(0, len(l) - 1, 2)]
        return node('enum', v=v)
    def b_wbenumsummary(s, *a):
        v = [(i // 2, x) for i, x in enumerate(a[0]) if i % 2 == 0]; return node('enum', v=v)
    def b_sig2int(s, x): return int.from_bytes(x.encode(), 'little') if isinstance(x, str) and len(x) == 4 else 0
    def b_int64(s, x): return x
    def b_assigned(s, x): return isinstance(x, N) or isinstance(x, Name) and x.lower() in FUNCS
    def b_sametext(s, a, b): return str(a).lower() == str(b).lower()
    def b_ord(s, x): return ord(x) if isinstance(x, str) and len(x) == 1 else 0
    def b_makevarrecs(s, x): return x
    def b_wbmakevarrecs(s, x): return x
    def b_wbcombinevarrecs(s, a, b): return a + b
    def b_addgrouporder(s, *a): return None
    def b_referencerecord(s, *a): return None
    def b_registerrecorddef(s, sig, name, *r):
        fl = r[0] if isinstance(r[0], N) and r[0].k == 'flags' else None
        m = next(x for x in r if isinstance(x, list) and any(isinstance(y, N) for y in x))
        s.recs[str(sig)] = node('record', name=name, flags=fl, m=[x for x in m if isinstance(x, N)])
        return s.recs[str(sig)]
    def b_registerrefrecorddef(s, sig, name, *r): return s.b_registerrecorddef(sig, name, *r)

exec(open(__file__.replace('xedit2schema.py', 'emit_schema.py'), encoding='utf-8').read())
