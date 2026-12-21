"""Compares our TDxNavLib with the stock one on random scenes.

python diff.py [seed] [count] [only]
python diff.py record <file>
With `--settings` anywhere: with random settings (motion models and so on).

Builds needed: `cargo build` of tdxnavlib (with examples) and siappdll.
Needs oracle/ and NAVDIFF_STOCK=1: the stock library opens message boxes
(ex.py), so ask first. With `only`, runs that one scene and prints both logs.
`record` writes stock results of varied scenes as golden tests for
crates/navlib (tests/stock.txt).
"""
import math, os, random, sys
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ex import *

settings = '--settings' in sys.argv
if settings:
    sys.argv.remove('--settings')
record = sys.argv[2] if sys.argv[1:2] == ['record'] else None
if record:
    sys.argv[1:] = ['1', '400']
seed = int(sys.argv[1]) if len(sys.argv) > 1 else 1
count = int(sys.argv[2]) if len(sys.argv) > 2 else 100
only = int(sys.argv[3]) if len(sys.argv) > 3 else None

VIEWS = list(range(2, 13)) + [0x22, 0x23, 0x24, 0x25]
ZOOMS = list(range(0x2A, 0x32))


def rot(r):
    q = [r.gauss(0, 1) for _ in range(4)]
    n = math.sqrt(sum(x * x for x in q))
    w, x, y, z = [a / n for a in q]
    return [1-2*(y*y+z*z), 2*(x*y+z*w), 2*(x*z-y*w), 0, 2*(x*y-z*w), 1-2*(x*x+z*z), 2*(y*z+x*w), 0,
            2*(x*z+y*w), 2*(y*z-x*w), 1-2*(x*x+y*y), 0]


def lst(kind, v):
    return kind + ':' + ','.join(map(repr, v))


def box(r, c, lo, hi):
    s = [r.uniform(lo, hi) for _ in range(3)]
    return lst('box', [c[i] - s[i] for i in range(3)] + [c[i] + s[i] for i in range(3)])


def cap(r):
    m = [r.randint(-300, 300) for _ in range(6)]
    if r.random() < .3:
        m = [x if r.random() < .4 else 0 for x in m]
    return M(*m) if any(m) else M(10, 0, 0, 0, 0, 0)


def scene(n):
    """(tags, props, script)"""
    r = random.Random(f'{seed}/{n}')
    tags = []

    def chance(p, tag):
        if r.random() < p:
            tags.append(tag)
            return True

    P = dict(r.choice((ORTHO, PERSP)))
    persp = 'view.frustum' in P
    tags.append('persp' if persp else 'ortho')
    m = rot(r)
    c = [r.uniform(-9, 9) for _ in range(3)]
    d = r.uniform(5, 80)
    e = [c[i] + m[8+i] * d + r.uniform(-3, 3) for i in range(3)]
    P['view.affine'] = lst('matrix', m + e + [1.0])
    P['model.extents'] = box(r, c, 1, 9)
    if chance(.2, 'close'):  # larger than the view: hit tests
        P['model.extents'] = box(r, c, 30, 90)
        if chance(.6, 'hit'):
            P['hit.lookat'] = lst('point', [c[i] + r.uniform(-20, 20) for i in range(3)])
    if chance(.25, 'front'):
        P['views.front'] = lst('matrix', rot(r) + [0.0, 0.0, 0.0, 1.0])
    if chance(.15, 'zup'):
        P['coordinateSystem'] = 'matrix:1,0,0,0,0,0,-1,0,0,1,0,0,0,0,0,1'
    if chance(.25, 'selection'):
        P['selection.empty'] = 'bool:0'
        P['selection.extents'] = box(r, [x + r.uniform(-1, 1) for x in c], .2, 2)
    if chance(.15, 'target'):
        P['view.target'] = lst('point', [x + r.uniform(-5, 5) for x in c])
    if not persp and chance(.2, 'flat'):
        P['view.rotatable'] = 'bool:0'
    if not persp and chance(.15, 'plane'):
        P['view.constructionPlane'] = lst('plane', m[8:11] + [1.0])
    if chance(.3, 'pointer'):
        P['pointer.position'] = lst('point', [x + r.uniform(-3, 3) for x in c])
    b = ''
    if chance(.15, 'userpivot'):
        b += 'write pivot.position ' + lst('point', [x + r.uniform(-4, 4) for x in c]) + '\n'
    what = r.choice(['cap', 'cap', 'view', 'view', 'saved', 'both', 'twice', 'zoom'])
    tags.append(what)
    k = r.choice(VIEWS)
    if what in ('view', 'both', 'saved'):
        tags.append(hex(k))
    press = f'cmd {k} 1\ncmd {k} 0\n'
    rest = STOP + 'frames 3 16\nwait 150\nframes 3 16\n'
    if what == 'cap':
        b += cap(r) + 'frames 3 16\n' + cap(r) + f'frames 2 {r.choice([5, 33, 100])}\n' + rest
    elif what == 'view':
        b += press + f'frames {r.choice([4, 7, 15])} 50\nwait 20\nframes 9 100\n'
    elif what == 'saved':
        i = r.randrange(3)
        b += (f'cmd {0x70+i} 1\ncmd {0x70+i} 0\n' + press + 'frames 8 100\n'
              + f'cmd {0x4C+i} 1\ncmd {0x4C+i} 0\nframes 8 100\n')
    elif what == 'both':
        first, second = r.choice([(press, cap(r)), (cap(r), press)])
        b += first + 'frames 2 50\n' + second + 'frames 3 100\nframes 4 100\n' + rest
    elif what == 'twice':
        b += cap(r) + 'frames 3 16\n' + rest + cap(r) + 'frames 3 16\n' + rest
    else:
        z = r.choice(ZOOMS)
        tags.append(hex(z))
        b += f'cmd {z} 1\nwait 200\nframes 4 30\ncmd {z} 0\nframes 2 30\n'
    if settings:
        r = random.Random(f'settings {seed}/{n}')
        more = ''
        model = r.choice(['Examine', 'FreeCamera', 'Helicopter', 'Walk', 'Orbit', 'TargetCamera', 'Fly'])
        for p, k, v in [(1, 'MotionModel', model), (.3, 'LockHorizon', 'true'), (.15, 'AutoPivot', 'false'),
                        (.15, 'SelectionFollower', 'true'), (.15, 'PivotVisibility', r.choice(['HidePivot', 'ShowPivot'])),
                        (.15, 'LockSketchPlane', 'false'), (.1, 'MoveObjects', 'true')]:
            if r.random() < p and not (k == 'MotionModel' and v == 'Examine'):
                more += f'setting {k} {v}\nwait 150\n'
                tags.append(f'{k}={v}')
        P.setdefault('selection.affine', 'matrix:1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1')
        b = more + b
    return tags, P, b


def play(P, b, dll):
    """The probe's log. The stock library aborts (0xC0000409) or hangs in
    NlCreate in about 1 run of 40; those runs are repeated."""
    for _ in range(3):
        try:
            L = run(P, b, dll)
        except subprocess.TimeoutExpired:
            L = ['hang']
        if dll != STOCK or not (L[-1:] == ['hang'] or any(l.startswith('EXIT c0000409') for l in L)):
            break
        print('the stock library failed to start, once more')
    return L


def lines(L):
    """The writes, as (name, numbers or text). What the libraries do while the
    settings change is left out."""
    at = max((i for i, l in enumerate(L) if l.startswith('> setting ')), default=None)
    if at is not None:
        L = L[at + 1:]
        L = L[next((i for i, l in enumerate(L) if l.startswith('> ') and l != '> wait 150'), 0):]
    return [x for x in sets(L) if x[0] not in ('settings.changed', 'transaction')]


def first_difference(s, o):
    at = next((i for i, (x, y) in enumerate(zip(s, o)) if not same(x, y)), None)
    return min(len(s), len(o)) if at is None and len(s) != len(o) else at


def same(x, y):
    f = lambda v: v if isinstance(v, list) else [v]
    p, q = f(x[1]), f(y[1])
    return x[0] == y[0] and len(p) == len(q) and all(
        a == b if isinstance(a, str) or isinstance(b, str) else abs(a - b) <= 1e-6 * max(1, abs(a)) for a, b in zip(p, q))


def sheared(x):
    m = x[1]
    return x[0] == 'view.affine' and any(abs(sum(a * a for a in m[i:i + 3]) - 1) > 1e-6 for i in (0, 4, 8))


def check(n):
    """Differences on purpose (docs/spec/navlib.md, section 5) are left out:
    the stock library's 0, 0, 0 after an app sets its pivot; its Fit, which
    drops cap motion and then never ends; and cap motion during a command
    with a view.target, where its matrices stop being rotations."""
    tags, P, b = scene(n)
    logs = [play(P, b, dll) for dll in (STOCK, OURS)]
    s, o = map(lines, logs)
    if not s or not o:
        print(f'scene {n}: no writes from', 'stock' if not s else 'ours', *logs[0 if not s else 1], sep='\n  | ')
    if 'userpivot' in tags:
        i = next((i for i, x in enumerate(s) if x == ('pivot.position', [0.0, 0.0, 0.0])), None)
        if i is not None and i < len(o) and o[i][0] == 'pivot.position':
            o[i] = s[i]
    first = next(l for l in b.splitlines() if not l.startswith('write'))
    if 'both' in tags and '0x2' in tags and first.startswith('cmd'):
        n_ = next((i for i, x in enumerate(s) if x[0] == 'view.affine'), 0)
        s, o = s[:n_], o[:n_]
    at = first_difference(s, o)
    if at is not None and 'persp' in tags and any(hex(k) in tags for k in (2, 3, 4, 5, 6, 7, 8, 11, 12)):
        # Whether a view that was just fitted needs a hit test is a matter
        # of rounding; so is then what the pivot becomes.
        keep = lambda L: [x for x in L if not x[0].startswith('hit.') and not ('hit' in tags and x[0] == 'pivot.position')]
        if first_difference(keep(s), keep(o)) is None:
            at = None
    if at is not None and 'target' in tags and 'both' in tags and any(sheared(x) for x in s):
        at = None
    return n, tags, s, o, at


def golden(n):
    """The scene with what stock wrote, if ours is the same without any
    allowances."""
    tags, P, b = scene(n)
    logs = [play(P, b, dll) for dll in (STOCK, OURS)]
    s, o = map(lines, logs)
    if not s or first_difference(s, o) is not None:
        return
    short = lambda t: re.sub(r'-?\d+\.\d+(e-?\d+)?', lambda m: f'{float(m[0]):.10g}', t)
    out = [f'scene {" ".join(tags)}'] + [f'prop {k} {v}' for k, v in P.items()] + b.split('\n')
    out += [short(l) for l in logs[0]
            if l.startswith('set ') and l.split()[1] not in ('settings.changed', 'transaction')]
    return tags, '\n'.join(l for l in out if l)


if record:
    # Every pair of a view kind and an action or option, twice.
    seen, kept = {}, []
    with ThreadPoolExecutor(8) as pool:
        for g in pool.map(golden, range(count)):
            if not g:
                continue
            pairs = [(g[0][0], t) for t in g[0][1:]]
            if any(seen.get(p, 0) < 2 for p in pairs):
                kept.append(g[1])
                for p in pairs:
                    seen[p] = seen.get(p, 0) + 1
    with open(record, 'w', encoding='utf-8', newline='\n') as f:
        f.write('# TDxNavLib x64 0.9.26171.3006 (SHA-256 5f8361f7...5c40), recorded with\n'
                '# tools/oracle/navdiff/diff.py record.\n' + '\n'.join(kept) + '\n')
    print(len(kept), 'scenes')
elif only is not None:
    tags, P, b = scene(only)
    print(tags, *(f'{k} {v}' for k, v in P.items()), sep='\n')
    for dll in (STOCK, OURS):
        print('=====', dll, *brief(run(P, b, dll), False), sep='\n')
else:
    bad, writes = 0, 0
    with ThreadPoolExecutor(8) as pool:
        for n, tags, s, o, at in pool.map(check, range(count)):
            writes += len(s)
            if at is None:
                continue
            bad += 1
            g = lambda L: f'{L[at][0]} {fmt(L[at][1])}' if at < len(L) else '(end)'
            print(f'DIFF {n} {" ".join(tags)}: write {at} of {len(s)}/{len(o)}\n  stock {g(s)}\n  ours  {g(o)}')
    print(f'{bad} of {count} scenes differ ({writes} writes)')
