"""ex.py: run probe experiments. Helper module."""
import ctypes,subprocess,re,os,tempfile
# No console windows and no crash dialogs on the user's screen. The error
# mode (FAILCRITICALERRORS | NOGPFAULTERRORBOX) passes on to the probes.
QUIET=0x08000000 # CREATE_NO_WINDOW
ctypes.windll.kernel32.SetErrorMode(3)
R='C:/dev/Tidy3DMouse/'
STOCK=R+'oracle/System32/TDxNavLib.dll'
OURS=R+'target/debug/TDxNavLib.dll'
ORTHO={'coordinateSystem':'matrix:1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1','views.front':'matrix:1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1',
'view.affine':'matrix:1,0,0,0,0,1,0,0,0,0,1,0,0,0,100,1','view.extents':'box:-20,-10,-1000,20,10,1000','view.perspective':'bool:0','view.rotatable':'bool:1',
'model.extents':'box:-5,-5,-5,5,5,5','selection.empty':'bool:1','pivot.user':'bool:0','frame.timingSource':'long:1'}
PERSP=dict(ORTHO); PERSP.update({'view.perspective':'bool:1','view.fov':'double:0.8','view.frustum':'frustum:-0.4,0.4,-0.3,0.3,1,1000'}); PERSP.pop('view.extents')
def script(props,body,options=0):
    s=''.join(f'prop {k} {v}\n' for k,v in props.items())
    return s+f'options {options}\ncreate\nwrite frame.timingSource {props.get("frame.timingSource","long:0")}\nwrite focus bool:1\nwrite active bool:1\nwait 300\n'+body+'\nclose\n'
def run(props,body,dll=STOCK,options=0):
    # The stock library puts its own message boxes on the screen ("STR_HINT",
    # "... saved", for the saved-view commands), over whatever the user does.
    if dll==STOCK and os.environ.get('NAVDIFF_STOCK')!='1':
        raise SystemExit('This runs the stock library, which opens message boxes. Ask whoever uses this computer, then set NAVDIFF_STOCK=1.')
    f=tempfile.NamedTemporaryFile('w',suffix='.nav',delete=False); f.write(script(props,body,options)); f.close()
    o=subprocess.run([R+'target/debug/examples/navprobe.exe',dll,R+'target/debug/siappdll.dll',f.name],capture_output=True,text=True,timeout=15,stdin=subprocess.DEVNULL,creationflags=QUIET)
    os.unlink(f.name)
    L=o.stdout.splitlines()
    if o.returncode: L.append('EXIT %x %s'%(o.returncode&0xffffffff,o.stderr[-400:]))
    i=[k for k,l in enumerate(L) if l=='> wait 300']
    return L[i[0]+1:] if i else L
def sets(L,*names):
    out=[]
    for l in L:
        m=re.match(r'set (\S+) (\w+):(.*)',l)
        if m and (not names or m[1] in names):
            v=[float(x) if x not in('',) and not x.startswith('"') else x for x in m[3].split(',')]
            out.append((m[1],v if len(v)>1 else v[0]))
    return out
def fmt(v):
    f=lambda x:('%.7f'%x).rstrip('0').rstrip('.')
    if isinstance(v,list):
        if len(v)==16:
            r=v[:3]+v[4:7]+v[8:11]; R='I' if r==[1,0,0,0,1,0,0,0,1] else '['+' '.join(f(x) for x in r)+']'
            return R+' @'+' '.join(f(x) for x in v[12:15])
        return ' '.join(f(x) if not isinstance(x,str) else x for x in v)
    return str(v)
def brief(L,gets=True,skip=('transaction',)):
    out=[]
    for l in L:
        m=re.match(r'(get|set) (\S+) (.*)',l)
        if m:
            if m[2] in skip or (m[1]=='get' and not gets): continue
            t=m[3]
            if ':' in t and not '"' in t:
                k,x=t.split(':',1)
                try: x=[float(y) for y in x.split(',')]; x=x if len(x)>1 else x[0]
                except: pass
                t=fmt(x)
            if m[1]=='get': t='' if t!='none' else 'none'
            out.append(('  ' if m[1]=='get' else '* ')+m[2]+' '+t)
        elif l!="= 0x0": out.append(l)
    return out
def show(title,props,body,gets=True,options=0,dll=STOCK,skip=('transaction',)):
    print('####',title)
    r=[]
    for l in brief(run(props,body,dll,options),gets,skip):
        if l.startswith('  '):
            if r and r[-1].startswith('  '): r[-1]+=','+l.strip()
            else: r.append(l)
        else: r.append(l)
    print('\n'.join(r))
def M(*m): return 'motion %s\n'%' '.join(map(str,m))
STOP=M(0,0,0,0,0,0)
