"""No application configuration, labels, target counts or target role IDs."""
from collections import Counter
from hashlib import sha256
import json
import os
from subprocess import run, PIPE, DEVNULL

def hide(nodes,w,h):
    rows=[]
    tokens={}
    for i,n in enumerate(nodes[1:],1):
        if n.get("off") is True or not n.get("box"):
            continue
        x,y,a,b=n["box"]
        if a<=0 or b<=0 or x<0 or y<0 or x+a>w or y+b>h:
            continue
        # Never use a missing type as proof of equality for two UIA nodes.
        role=n.get("role")
        tag=tokens.setdefault(role if role else ("missing",i),len(tokens)+1)
        rows.append([i,n["parent"],tag,x,y,a,b])
    return rows

def ranking(binary,w,h,rows):
    inp="".join(" ".join(map(str,r))+"\n" for r in [[w,h],*rows])
    r=run([binary],input=inp.encode(),stdout=PIPE,stderr=DEVNULL,timeout=2,check=True,
          env={k:os.environ[k] for k in ("SystemRoot","WINDIR") if k in os.environ})
    head,*rank=[list(map(int,line.split())) for line in r.stdout.splitlines()]
    assert head[0]==len(rows) and len(rank)==min(3,head[2])
    return head,rank

def digest(obj):
    return sha256(json.dumps(obj,sort_keys=True,separators=(",",":")).encode()).hexdigest()[:16]

def reduce_pair(binary,w,h,pair):
    tabs=[]
    for tree in pair:
        nodes=tree["nodes"]
        rows=hide(nodes,w,h)
        head,rank=ranking(binary,w,h,rows)
        # No feedback to the scorer. Resolve equality tokens only after both rankings.
        tabs.append((nodes,rows,head,rank))
    def matches(entry):
        ns,rows,_,_=entry
        return Counter((ns[i]["role"],*r) for i,_,_,*r in rows)
    nodes,rows,(full,unique,num),g=tabs[0]
    visible=[nodes[i] for i,*_ in rows]
    groups=[a[:-1] for a in g]
    ranks=[nodes[a[-1]]["role"] for a in g]
    groups2=[a[:-1] for a in tabs[1][3]]
    ranks2=[tabs[1][0][a[-1]]["role"] for a in tabs[1][3]]
    counts=Counter(n["role"] or 0 for n in visible)
    summary=dict(n=[len(z[0])-1 for z in tabs],ms=[x["ms"] for x in pair],
                 errors=sum(x["errors"] for x in pair),partial=int(any(x["limited"] for x in pair)),
                 full=[z[2][0] for z in tabs],boxes=unique,
                 repeat=sum((matches(tabs[0]) & matches(tabs[1])).values()),
                 off=sum(n.get("off") is True for n in nodes[1:]),
                 unknown=sum("off" not in n for n in visible),
                 equal=int(nodes==tabs[1][0]),code=digest(nodes),
                 scroll=sum(n.get("v_scroll") is True or n.get("h_scroll") is True for n in visible),
                 state=sum(n.get("state") in (0,1,2) for n in visible),
                 ng=num,top=groups,agree=int(groups==groups2 and ranks==ranks2))
    reveal=dict(tags=ranks,roles=dict(sorted(counts.items())))
    return summary,reveal
