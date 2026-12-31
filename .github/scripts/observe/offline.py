"""All inputs synthetic. Does not load a Windows library or start an application."""
from pathlib import Path
import sys
from copy import deepcopy
sys.path.insert(0,str(Path(__file__).resolve().parent))
from reduce import hide,reduce_pair

def mock():
    ns=[dict(role=47,parent=None,box=[0,0,400,260])]
    ns.extend(dict(role=38,parent=0,box=[4+i*50,5,45,15],off=False) for i in range(5))
    ns.append(dict(parent=0,role=38,box=[254,5,45,15],off=True))
    ns.append(dict(parent=0,role=38,box=[380,5,45,15],off=False))
    ns.append(dict(parent=0,role=38,box=None,off=False))
    return dict(nodes=ns,errors=0,ms=1,limited=False)

def main(binary):
    t=mock()
    old=hide(t["nodes"],400,260)
    assert len(old)==5 and all(len(x)==7 and x[2]==1 for x in old)
    x,y=reduce_pair(binary,400,260,[t,t])
    assert x["top"]==[[0,5,45,45,245,5875]] and x["repeat"]==5 and x["agree"]==1
    assert y["tags"]==[38]
    b=deepcopy(t)
    for n in b["nodes"]:
        n["role"]+=9
    assert hide(b["nodes"],400,260)==old
    z,_=reduce_pair(binary,400,260,[b,b])
    assert z["top"]==x["top"]
    b=deepcopy(t)
    b["nodes"][3]["off"]=True
    d,_=reduce_pair(binary,400,260,[t,b])
    assert d["repeat"]==4 and not d["agree"] and not d["equal"]
    b["nodes"]=b["nodes"][:1]
    d,_=reduce_pair(binary,400,260,[b,b])
    assert d["repeat"]==0 and not d["top"]
    print("Anonymous input, clipping, rank, instability, and empty checks passed")

if __name__=="__main__":
    main(sys.argv[1])
