"""Hosted lab only. Read exactly the live process supplied by its launcher.
No querying of class, title, text, control-specific messages, or other windows' geometry.
"""
import ctypes as C
import json
import os
from pathlib import Path
import sys
import time
sys.path.insert(0, str(Path(__file__).resolve().parent))
from uia import P, I, U, Rect, Reader, Problem, Sensitive, bind

def need(condition, reason):
    if not condition:
        raise Problem(reason)

def init():
    global k, u, d, a, close, tid, visible, same, rect, attr
    need(sys.platform == "win32" and C.sizeof(P) == 8 and
         os.getenv("RUNNER_ENVIRONMENT") == "github-hosted" and
         os.getenv("GITHUB_REPOSITORY") == "Sprink1eT/adaptive-window-manager" and
         os.getenv("GITHUB_REF") == "refs/heads/codex/688-blind-layout" and
         os.getenv("GITHUB_ACTOR") == os.getenv("GITHUB_TRIGGERING_ACTOR") == "Sprink1eT"
         and os.getenv("GITHUB_RUN_ATTEMPT") == "1" and os.getenv("GITHUB_EVENT_NAME") == "push",
         "environment")
    k,u,d,a = (C.WinDLL(n+".dll",winmode=0x800) for n in
               ("kernel32","user32","dwmapi","advapi32"))
    need(bind(u,"SetThreadDpiAwarenessContext",P,P)(P(-4)), "dpi")
    close=bind(k,"CloseHandle",I,P)
    tid=bind(u,"GetWindowThreadProcessId",U,P,P)
    visible=bind(u,"IsWindowVisible",I,P)
    same=bind(k,"WaitForSingleObject",U,P,U)
    rect=bind(u,"GetWindowRect",I,P,P)
    attr=bind(d,"DwmGetWindowAttribute",I,P,U,P,U)

def token(handle):
    tok=P()
    need(bind(a,"OpenProcessToken",I,P,U,P)(handle,8,C.byref(tok)), "token")
    try:
        vals=[]
        for key in (20,26):
            val,size=U(),U()
            need(bind(a,"GetTokenInformation",I,P,I,P,U,P)(
                tok,key,C.byref(val),4,C.byref(size)) and size.value == 4,"token")
            vals.append(val.value)
        need(not vals[1], "uiaccess")
        return vals[0]
    finally:
        close(tok)

def peer(handle):
    # Firefox can launch the actual browser with reduced privileges.
    # Verify same Windows account, no UIAccess and no upward boundary.
    current=bind(k,"GetCurrentProcess",P)()
    need(token(handle)<=token(current),"token")
    def account(proc):
        h=P()
        need(bind(a,"OpenProcessToken",I,P,U,P)(proc,8,C.byref(h)), "user-token")
        try:
            buf=C.create_string_buffer(256)
            size=U()
            need(bind(a,"GetTokenInformation",I,P,I,P,U,P)(
                h,1,buf,len(buf),C.byref(size)), "token-user")
            return buf
        finally:
            close(h)
    x,y=account(handle),account(current)
    need(bind(a,"EqualSid",I,P,P)(P.from_buffer(x),P.from_buffer(y)),"account")

def instance(handle):
    t=[C.c_uint64() for _ in range(4)]
    need(bind(k,"GetProcessTimes",I,P,P,P,P,P)(handle,*(C.byref(x) for x in t)), "instance")
    need(same(handle,0)==258,"exited")
    return t[0].value

def owner(h):
    pid=U()
    thread=tid(h,C.byref(pid))
    return pid.value,thread

def state(handle,pid,h):
    need(same(handle,0)==258, "exited")
    p,thread=owner(h)
    need(thread and p==pid and visible(h) and
         bind(u,"GetAncestor",P,P,U)(h,2)==h and not bind(u,"GetWindow",P,P,U)(h,4) and
         not bind(u,"IsIconic",I,P)(h) and not bind(u,"IsZoomed",I,P)(h), "identity")
    affinity,cloak=U(),U()
    need(bind(u,"GetWindowDisplayAffinity",I,P,P)(h,C.byref(affinity)) and not affinity.value,
         "affinity")
    need(attr(h,14,C.byref(cloak),4)==0 and not cloak.value,"cloaked")
    frame,outer=Rect(),Rect()
    need(attr(h,9,C.byref(frame),16)==0 and rect(h,C.byref(outer)), "geometry")
    dpi=bind(u,"GetDpiForWindow",U,P)(h)
    mon=bind(u,"MonitorFromWindow",P,P,U)(h,0)
    w,ht=frame.right-frame.left,frame.bottom-frame.top
    need(w>0 and ht>0 and dpi and mon and owner(h)==(pid,thread) and same(handle,0)==258,
         "changed")
    return [h,thread,frame.left,frame.top,w,ht,outer.right-outer.left,outer.bottom-outer.top,dpi,mon]

def locate(handle,pid):
    found=[]
    callback=C.WINFUNCTYPE(I,P,P)
    @callback
    def visit(h,_):
        if owner(h)[0]==pid and visible(h) and not bind(u,"GetWindow",P,P,U)(h,4):
            found.append(h)
        return 1
    need(bind(u,"EnumWindows",I,callback,P)(visit,None),"enumeration")
    need(len(found)==1,"multiple" if found else "no-window")
    return state(handle,pid,found[0])

def await_window(handle,pid,end):
    previous=None
    why="no-window"
    while time.monotonic()<end:
        need(same(handle,0)==258,"exited")
        try:
            snapshot=locate(handle,pid)
            if previous!=snapshot:
                since=time.monotonic()
                previous=snapshot
            elif time.monotonic()-since>=1.15:
                return snapshot
            why="unstable"
        except Problem as e:
            previous=None
            why=str(e)
        time.sleep(.1)
    raise Problem(why)

def native(pid,stamp,check):
    h,_,x,y=stamp[:4]
    get=bind(u,"GetWindow",P,P,U)
    nodes=[dict(parent=None,role=0,box=[0,0,*stamp[4:6]])]
    seen=set()
    queue=[(get(h,5),0)]
    limited=False
    while queue:
        cur,parent=queue.pop()
        if not cur:
            continue
        if cur in seen or len(seen)>=256:
            limited=True
            break
        seen.add(cur)
        if len(seen)%12==1:
            check()
        need(bind(u,"GetAncestor",P,P,U)(cur,2)==h,"changed")
        queue.append((get(cur,2),parent))
        if owner(cur)[0]!=pid:
            limited=True
            continue
        if not visible(cur):
            continue
        r=Rect()
        need(rect(cur,C.byref(r)) and owner(cur)[0]==pid,"changed")
        queue.append((get(cur,5),len(nodes)))
        nodes.append(dict(parent=parent,role=1,
                          box=[r.left-x,r.top-y,r.right-r.left,r.bottom-r.top],off=False))
    return dict(nodes=nodes,limited=limited,errors=0)

def sample(handle,pid,born,stamp,source):
    h=stamp[0]
    def check():
        need(instance(handle)==born and state(handle,pid,h)==stamp,"changed")
    check()
    shots=[]
    for i in range(2):
        if i:
            time.sleep(.28)
        check()
        start=time.perf_counter()
        if source=="win":
            tree=native(pid,stamp,check)
        else:
            tree=Reader(pid).read_tree(h,stamp[2:4],256,22,check,source=="raw")
        check()
        tree["ms"]=round(1000*(time.perf_counter()-start),1)
        for n in tree["nodes"]:
            n.pop("_rid",None)
        shots.append(tree)
    return shots

if __name__=="__main__":
    try:
        init()
        pid,born,stamp,source=json.load(sys.stdin)
        hproc=bind(k,"OpenProcess",P,U,I,U)(0x101000,0,pid)
        need(hproc,"process")
        try:
            peer(hproc)
            result=sample(hproc,pid,born,stamp,source)
        finally:
            close(hproc)
        print(json.dumps(result,separators=(",",":")))
    except Problem as e:
        print(json.dumps({"error":str(e)}))
    except Exception as e:
        print(json.dumps({"error":type(e).__name__}))
