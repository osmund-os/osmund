# Wrong words in a hundred:  python score.py <folder from fetch.py> <output of examples/measure>...
# Needs jiwer and transformers (for Whisper's rules on what counts as the same word; its normalizer.json is fetched).
import collections, json, re, sys, urllib.request
import jiwer
from transformers.models.whisper.english_normalizer import EnglishTextNormalizer
N=EnglishTextNormalizer(json.loads(urllib.request.urlopen('https://huggingface.co/openai/whisper-base.en/resolve/main/normalizer.json').read()))
n=lambda t: re.sub(r'\b(um|uh|er|erm|ah|hmm|mm|mhm|eh)\b','',N(t)).split()
T={l.split('\t')[0].split('data/')[-1]: l.rstrip('\n').split('\t')[1:] for f in ('all','names') for l in open(f'{sys.argv[1]}/data/{f}.tsv')}
plain=lambda t: re.sub(r'[^a-z ]','',t.lower().replace('-',' '))
wrong,words,right,names=(collections.Counter() for _ in range(4))
for f in sys.argv[2:]:
    for l in open(f):
        p,setting,said=(l.rstrip('\n').split('\t')+[''])[:3]; p=p.split('data/')[-1]; true,who=T[p][:2]
        if p.startswith('names/'): names[setting]+=1; right[setting]+=plain(who) in plain(said); continue
        g='talking' if who.startswith('edacc') else who if who in('babble10','pink5') else 'read'
        a,b=n(true),n(said); o=jiwer.process_words(' '.join(a),' '.join(b) or '-')
        wrong[setting,g]+=o.substitutions+o.deletions+o.insertions if b else len(a); words[setting,g]+=len(a)
for k in sorted(words): print(*k,round(100*wrong[k]/words[k],1))
for s in names: print(s,'names',right[s],'of',names[s])
