# Fetches the recordings the numbers in docs/SPEECH.md were measured with, and makes the noisy ones.
#     python -I fetch.py <empty folder>        needs numpy, scipy, soundfile, pyarrow; about 220 MB, two minutes
# Read sentences: OpenSLR 83, CC BY-SA 4.0. Conversation: EdAcc, CC BY-SA 4.0. Single files are read out of the archives.
# It makes all.tsv and names.tsv: file, what was said, and who or what it is.
import collections, csv, io, json, os, random, re, sys, time, urllib.request, zipfile
from concurrent.futures import ThreadPoolExecutor as T
from math import gcd
import numpy as np, pyarrow.parquet as pq, soundfile as sf
from scipy.signal import resample_poly

os.chdir(sys.argv[1])
for d in ("data/uk", "data/edacc", "data/names"): os.makedirs(d, exist_ok=True)

def web(u,**k):
    for i in range(6):
        try:
            r=urllib.request.urlopen(urllib.request.Request(u,**k),timeout=40); return r, (b'' if k.get('method') else r.read())
        except OSError:
            if i==5: raise
            time.sleep(2*(i+1))
class H(io.RawIOBase):
    def __init__(s,u):
        s.u=u; s.p=0; r,_=web(u,method='HEAD'); s.u=r.url; s.n=int(r.headers['content-length'])
    def seekable(s): return True
    def readable(s): return True
    def tell(s): return s.p
    def seek(s,o,w=0): s.p=o if w==0 else (s.p+o if w==1 else s.n+o); return s.p
    def readinto(s,b):
        if s.p>=s.n or not len(b): return 0
        e=min(s.n,s.p+len(b))-1
        d=web(s.u,headers={'Range':f'bytes={s.p}-{e}'})[1]
        b[:len(d)]=d; s.p+=len(d); return len(d)
def one(c):
    z=zipfile.ZipFile(io.BufferedReader(H(f'https://www.openslr.org/resources/83/{c}.zip'),1<<18))
    L=[[x.strip() for x in l] for l in csv.reader(io.TextIOWrapper(z.open('line_index.csv'),'utf8'))]
    out=[]
    for k in range(12):
        r=L[int((k+.5)*len(L)/12)]
        n=[i for i in z.namelist() if i.endswith(r[1]+'.wav')][0]
        f=f'data/uk/{c}_{k:02}.wav'; open(f,'wb').write(z.read(n)); out.append((f,r[2],c))
    return out

cs=[a+'_english_'+b for a in 'midlands northern scottish southern welsh'.split() for b in('male','female')]+['irish_english_male']
with T(5) as p, open('data/uk.tsv','w') as o:
    for x in p.map(one,cs):
        for r in x: o.write('\t'.join(r)+'\n')

# Conversation
fs=json.loads(web('https://huggingface.co/api/datasets/edinburghcstr/edacc/tree/main/data')[1])
fs=[f['path'] for f in fs if 'test-' in f['path']]
U='https://huggingface.co/datasets/edinburghcstr/edacc/resolve/main/'
def scan(p):
    f=pq.ParquetFile(io.BufferedReader(H(U+p),1<<20)); out=[]
    for g in range(f.num_row_groups):
        c=collections.Counter(str(x) for x in f.read_row_group(g,columns=['accent'])['accent'].to_pylist()); out.append((p,g,c))
    return out
UK=re.compile('British|Scottish|Irish|Welsh|English$'); 
with T(5) as p: S=[x for r in p.map(scan,fs) for x in r]
seen={}
for q,g,c in S:
    for a,n in c.items():
        if re.search('British|Scottish|Irish|Welsh',a) and n>30: seen.setdefault(a,(q,g))
print(seen)
def get(a):
    q,g=seen[a]; f=pq.ParquetFile(io.BufferedReader(H(U+q),1<<22)); t=f.read_row_group(g).to_pylist()
    r=[x for x in t if x['accent']==a and len(x['text'].split())>7 and '<' not in x['text']]
    n=min(20,len(r)); return [(a,r[int((k+.5)*len(r)/n)]) for k in range(n)]
import os
with T(6) as p, open('data/edacc.tsv','w') as o:
    k=0
    for L in p.map(get,seen):
        for a,r in L:
            f=f'data/edacc/{k:02}.wav'; open(f,'wb').write(r['audio']['bytes']); k+=1
            o.write(f+'\t'+' '.join(r['text'].split())+'\tedacc:'+a+'\n')

# Names, each said once by someone
def idx(c):
    z=zipfile.ZipFile(io.BufferedReader(H(f'https://www.openslr.org/resources/83/{c}.zip'),1<<18))
    return c,[[x.strip() for x in l] for l in csv.reader(io.TextIOWrapper(z.open('line_index.csv'),'utf8'))]
with T(5) as p: L=dict(p.map(idx,cs))
random.seed(5)
N=['Hans Castor','Seth Bolster','Serge Semenenko','Hidetoshi Nakata','Gaiman','Birkett','Hagenbeck','Edgware Road','Farringdon','Hillingdon','Ruislip','Turnham Green','Holborn','Southwark','Bernard Peters','Douglas Herrick','Naomi','Zak','Libby','Kayleigh','Ripon','Leamington Spa','Baldrick','Joel Grey','Emma Stone','Courtney','Moorgate','Katy','Merton','Mike Vernon','Aldgate East','Sloane Square','Roy Travers','Bigwig','Frank Claire','Nathaniel','Jade','Fenchurch Street','Croydon','Hackney','Truro','Galway','Kim','Ed Kramer','Coyer','Michael Moorcock','Steve Reich','Halifax','Great Portland Street','Ulster']
P=[]
for n in N:
    c=[(s,r) for s,rows in L.items() for r in rows if re.search(r'\b'+n+r'\b',r[2])]
    if c: P.append((n,)+random.choice(c))
by={}
for n,s,r in P: by.setdefault(s,[]).append((n,r))
def go(s):
    z=zipfile.ZipFile(io.BufferedReader(H(f'https://www.openslr.org/resources/83/{s}.zip'),1<<18)); o=[]; nl=z.namelist()
    for n,r in by[s]:
        b=z.read([i for i in nl if i.endswith(r[1]+'.wav')][0]); x,fr=sf.read(io.BytesIO(b),dtype='float32'); x=resample_poly(x,1,3)
        f=f"data/names/{n.replace(' ','_')}.wav"; sf.write(f,x,16000,subtype='PCM_16'); o.append(f'{f}\t{r[2]}\t{n}\t{s}\t{len(x)/16000:.1f}')
    return o
with T(5) as p, open('data/names.tsv','w') as o:
    for l in p.map(go,by): o.write('\n'.join(l)+'\n')

# All at 16 kHz, and the read ones again with noise
rng=np.random.default_rng(7)
def load(f):
    x,r=sf.read(f,dtype='float32'); x=x.mean(1) if x.ndim>1 else x; g=gcd(r,16000); return resample_poly(x,16000//g,r//g).astype('float32')
R={}
for s in('uk','edacc'):
    R[s]=[l.rstrip('\n').split('\t') for l in open(f'data/{s}.tsv')]; os.makedirs(f'data/16k/{s}',exist_ok=True)
A={s:[load(r[0]) for r in R[s]] for s in R}
def put(s,k,x): p=f'data/16k/{s}/{k:03}.wav'; sf.write(p,np.clip(x,-1,1),16000,subtype='PCM_16'); return p
os.makedirs('data/16k/noisy',exist_ok=True)
with open('data/all.tsv','w') as o:
    for s in R:
        for k,(r,x) in enumerate(zip(R[s],A[s])): o.write('\t'.join([put(s,k,x),r[1],r[2]])+'\n')
    for k,(r,x) in enumerate(zip(R['uk'],A['uk'])):
        if k%2==0: # six other people talking, 10 dB below
            n=np.zeros(len(x),'float32'); 
            for j in rng.choice(len(A['uk']),6,replace=False):
                if j!=k: n+=np.resize(A['uk'][j],len(x))
            db=10; t='babble10'
        else: # street-like rumble: pink noise, 5 dB below
            f=np.fft.rfft(rng.normal(size=len(x))); f/=np.sqrt(np.maximum(np.arange(len(f)),20)); n=np.fft.irfft(f,len(x)).astype('float32'); db=5; t='pink5'
        n*=np.sqrt((x**2).mean()/(n**2).mean()/10**(db/10)); o.write('\t'.join([put('noisy',k,(x+n)*.7),r[1],t])+'\n')
print(sum(len(a) for s in A for a in A[s])/16000,'s')
