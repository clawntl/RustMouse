import sys,random,math; sys.path.insert(0,sys.argv[1])
from ex import *
R0=random.Random(int(sys.argv[2])); bad=0; N=int(sys.argv[3])
def rot(r):
  q=[r.gauss(0,1) for _ in range(4)]; n=math.sqrt(sum(x*x for x in q)); w,x,y,z=[a/n for a in q]
  return [1-2*(y*y+z*z),2*(x*y+z*w),2*(x*z-y*w),0,2*(x*y-z*w),1-2*(x*x+z*z),2*(y*z+x*w),0,2*(x*z+y*w),2*(y*z-x*w),1-2*(x*x+y*y),0]
for n in range(N):
  r=R0; P=dict(r.choice((ORTHO,PERSP))); m=rot(r)
  c=[r.uniform(-9,9) for _ in range(3)]; d=r.uniform(5,80); e=[c[i]+m[8+i]*d+r.uniform(-3,3) for i in range(3)]
  P['view.affine']='matrix:'+','.join(map(repr,m+e+[1]))
  s=[r.uniform(1,9) for _ in range(3)]; P['model.extents']='box:'+','.join(repr(c[i]-s[i]) for i in range(3))+','+','.join(repr(c[i]+s[i]) for i in range(3))
  k=r.choice([0,0]+list(range(2,13))+[0x22,0x23,0x24,0x25])
  b='cmd %d 1\ncmd %d 0\nframes 7 100\n'%(k,k) if k else M(*[r.randint(-300,300) for _ in range(6)])+'frames 4 16\n'+STOP+'frames 3 16\n'
  a=[sets(run(P,b,x)) for x in (STOCK,OURS)]
  a=[[y for y in x if y[0] in('view.affine','view.extents','motion','pivot.visible','pivot.position')] for x in a]
  f=lambda v:v if isinstance(v,list) else [v]
  ok=len(a[0])==len(a[1]) and all(x[0]==y[0] and all(abs(p-q)<1e-6*max(1,abs(p)) for p,q in zip(f(x[1]),f(y[1]))) for x,y in zip(*a))
  if not ok:
    bad+=1; i=next((i for i,(x,y) in enumerate(zip(*a)) if x[0]!=y[0] or any(abs(p-q)>1e-6*max(1,abs(p)) for p,q in zip(f(x[1]),f(y[1])))),'len')
    print('DIFF',n,'cmd',k,'persp' if 'view.frustum' in P else 'ortho',len(a[0]),len(a[1]),'at',i)
    if i!='len' and bad<4: print('  S',a[0][i][0],fmt(a[0][i][1]),'\n  O',a[1][i][0],fmt(a[1][i][1]))
print('bad',bad,'of',N)
