"""Bounded x64 UIAutomation client. No calls until read_tree in a disposable worker.
Uses only SDK IUIAutomation, IUIAutomationTreeWalker, IUIAutomationElement and
IUIAutomationCacheRequest vtables. No Name, Value, text, AutomationId or help fields.
"""
import ctypes as C
from collections import deque
import math,uuid
from functools import lru_cache

P,I,U=C.c_void_p,C.c_int32,C.c_uint32
class Rect(C.Structure):
    _fields_=[(s,I) for s in ("left","top","right","bottom")]
class Value(C.Union):
    _fields_=[("number",I),("boolean",C.c_int16),("real",C.c_double),
              ("ptr",P),("record",C.c_uint64*2)]
class Variant(C.Structure):
    _fields_=[("vt",C.c_uint16),("reserved",C.c_uint16*3),("v",Value)]

ATTRS={"off":30022,"enabled":30010,"state":30070,
       "h_percent":30053,"h_view":30054,"v_percent":30055,"v_view":30056,
       "h_scroll":30057,"v_scroll":30058}
IDS=(30000,30001,30002,30003,30019,*ATTRS.values())
UIA_CLASS="ff48dba4-60ef-4201-aa87-54103eef594e"
UIA_IID="30cbe57d-d9d0-452a-ab13-7ac5ac4825ee"
class Problem(Exception): pass
class Sensitive(Problem): pass

def bind(dll,name,result,*args):
    f=getattr(dll,name)
    f.restype=result
    f.argtypes=args
    return f

@lru_cache(maxsize=128)
def signature(address,types):
    return C.WINFUNCTYPE(I,P,*types)(address)
def call(obj,index,types=(),*args):
    if not obj:raise Problem("null-interface")
    fn=C.cast(obj,C.POINTER(C.POINTER(P)))[0][index]
    if not fn:raise Problem("null-method")
    return signature(fn,types)(obj,*args)
def ok(hr):
    if hr<0:raise Problem("provider-failure")
def output(obj,index,types=(),*args):
    p=P()
    ok(call(obj,index,(*types,P),*args,C.byref(p)))
    return p.value
def guid(txt):
    return (C.c_ubyte*16).from_buffer_copy(uuid.UUID(txt).bytes_le)

class Reader:
    def __init__(self,expected_pid):
        self.expected_pid=expected_pid
        if C.sizeof(P)!=8 or C.sizeof(Variant)!=24:raise Problem("x64-required")
        ole=C.WinDLL("ole32.dll",winmode=0x800)
        aut=C.WinDLL("oleaut32.dll",winmode=0x800)
        self.init=bind(ole,"CoInitializeEx",I,P,U)
        self.uninit=bind(ole,"CoUninitialize",None)
        self.create=bind(ole,"CoCreateInstance",I,P,P,U,P,P)
        self.clear=bind(aut,"VariantClear",I,P)
        self.dims=bind(aut,"SafeArrayGetDim",U,P)
        self.size=bind(aut,"SafeArrayGetElemsize",U,P)
        self.lb=bind(aut,"SafeArrayGetLBound",I,P,U,P)
        self.ub=bind(aut,"SafeArrayGetUBound",I,P,U,P)
        self.at=bind(aut,"SafeArrayGetElement",I,P,P,P)
        self.owned=[]
        self.errors=0
    def own(self,p):
        if p:self.owned.append(p)
        return p
    def rid(self,arr):
        # Ephemeral equality only. Never serialize the returned values to disk.
        if not arr or self.dims(arr)!=1 or self.size(arr)!=4:return None
        lo,hi=I(),I()
        if self.lb(arr,1,C.byref(lo))<0 or self.ub(arr,1,C.byref(hi))<0:return None
        if not 0<=hi.value-lo.value<64:return None
        values=[]
        for j in range(lo.value,hi.value+1):
            item=I()
            if self.at(arr,C.byref(I(j)),C.byref(item))<0:return None
            values.append(item.value)
        return tuple(values)
    def cached(self,e,key):
        v=Variant()
        try:
            if call(e,13,(I,I,P),key,1,C.byref(v))<0:
                self.errors+=1
                return None
            if key==30000:return self.rid(v.v.ptr) if v.vt==0x2003 else None
            if v.vt==11:return bool(v.v.boolean)
            if v.vt==3:return v.v.number
            if v.vt==5 and math.isfinite(v.v.real):return round(v.v.real,3)
            return None
        finally:
            self.clear(C.byref(v))
    def observe(self,e,parent,origin):
        if self.cached(e,30002)!=self.expected_pid:
            if parent is None:raise Problem('root-process-unknown')
            return None
        if self.cached(e,30019) is True:raise Sensitive("password-control")
        role=self.cached(e,30003)
        rect=Rect()
        box=None
        if call(e,75,(P,),C.byref(rect))>=0 and rect.right>rect.left and rect.bottom>rect.top:
            box=[rect.left-origin[0],rect.top-origin[1],rect.right-rect.left,rect.bottom-rect.top]
        row={"parent":parent,"role":role,"box":box,"_rid":self.cached(e,30000)}
        for k,ident in ATTRS.items():
            val=self.cached(e,ident)
            if val is not None:row[k]=val
        return row
    def walk(self,root,walker,request,origin,limit,depth,check):
        nodes=[self.observe(root,None,origin)]
        q=deque([(root,0,0)])
        incomplete=False
        visits=1
        while q:
            obj,parent,level=q.popleft()
            if level>=depth:
                incomplete=True
                continue
            child=None
            while True:
                if visits>=limit:
                    incomplete=True
                    q.clear()
                    break
                if visits%12==0:check()
                try:
                    child=self.own(output(walker,12 if child else 10,(P,P),child or obj,request))
                except Problem:
                    self.errors+=1
                    incomplete=True
                    break
                if not child:break
                visits+=1
                idx=len(nodes)
                child_record=self.observe(child,parent,origin)
                if child_record is None:
                    incomplete=True
                    continue
                nodes.append(child_record)
                q.append((child,idx,level+1))
        check()
        return {"nodes":nodes,"limited":incomplete,"errors":self.errors}
    def read_tree(self,hwnd,origin,limit,depth,check,raw=False):
        check()
        ok(self.init(None,0))  # COINIT_MULTITHREADED
        try:
            p=P()
            ok(self.create(guid(UIA_CLASS),None,1,guid(UIA_IID),C.byref(p)))
            automation=self.own(p.value)
            request=self.own(output(automation,20))
            ok(call(request,7,(I,),1))  # TreeScope_Element
            for key in IDS:ok(call(request,3,(I,),key))
            walker=self.own(output(automation,16 if raw else 14))
            root=self.own(output(automation,10,(P,P),hwnd,request))
            return self.walk(root,walker,request,origin,limit,depth,check)
        finally:
            for ptr in reversed(self.owned):call(ptr,2)
            self.owned.clear()
            self.uninit()
