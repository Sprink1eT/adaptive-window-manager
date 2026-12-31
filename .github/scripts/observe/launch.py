"""Create disposable processes in private jobs on the hosted runner only."""
import ctypes as C
from contextlib import contextmanager
import os
import subprocess
import time

import capture as c
from uia import P, I, U, bind, Problem
from capture import need

class CleanupFailed(Exception):
    pass

@contextmanager
def isolated(command, root):
    import _winapi
    k=c.k
    job=bind(k,"CreateJobObjectW",P,P,P)(None,None)
    need(job,"job-create")
    process=thread=None
    assigned=False
    try:
        # x64 JOBOBJECT_EXTENDED_LIMIT_INFORMATION. Set KILL_ON_JOB_CLOSE first.
        limit=C.create_string_buffer(144)
        U.from_buffer(limit,16).value=0x2000
        need(bind(k,"SetInformationJobObject",I,P,I,P,U)(job,9,limit,144),"job-limit")
        env={key:os.environ[key] for key in (
            "SystemRoot","WINDIR","SystemDrive","ComSpec","PATH","PATHEXT","ProgramFiles",
            "ProgramFiles(x86)","CommonProgramFiles","ProgramData","USERPROFILE","LOCALAPPDATA",
            "APPDATA","HOMEDRIVE","HOMEPATH","USERNAME","OS","PROCESSOR_ARCHITECTURE"
        ) if key in os.environ}
        env.update(TEMP=str(root),TMP=str(root),HOME=str(root),MOZ_CRASHREPORTER_DISABLE="1")
        try:
            process,thread,pid,_=_winapi.CreateProcess(
                command[0],subprocess.list2cmdline(command),None,None,False,4,
                env,str(root),subprocess.STARTUPINFO())
        except OSError as e:
            raise Problem("launch-"+str(e.winerror)) from None
        need(bind(k,"AssignProcessToJobObject",I,P,P)(job,process),"job-assign")
        assigned=True
        need(c.token(process)==c.token(bind(k,"GetCurrentProcess",P)()),"token")
        born=c.instance(process)
        need(bind(k,"ResumeThread",U,P)(thread)==1,"resume")
        with browser(job,command[0],born) as target:
            yield target
    finally:
        try:
            if process:
                if assigned:
                    if not bind(k,"TerminateJobObject",I,P,U)(job,0):
                        raise CleanupFailed()
                    active=C.create_string_buffer(48)
                    for _ in range(40):
                        if not bind(k,"QueryInformationJobObject",I,P,I,P,U,P)(job,1,active,48,None):
                            raise CleanupFailed()
                        if not U.from_buffer(active,40).value:
                            break
                        time.sleep(.05)
                    else:
                        raise CleanupFailed()
                else:
                    bind(k,"TerminateProcess",I,P,U)(process,1)
                if c.same(process,1000)!=0:
                    raise CleanupFailed()
        finally:
            for handle in (thread,process,job):
                if handle:
                    c.close(handle)

@contextmanager
def browser(job,exe,birth):
    # Obtain the PID from the *private* job, never from an application/process name.
    # The launcher need not own the browser window.
    k=c.k
    end=time.monotonic()+8
    handle=None
    try:
        while time.monotonic()<end:
            pids=C.create_string_buffer(8+8*256)
            need(bind(k,"QueryInformationJobObject",I,P,I,P,U,P)(job,3,pids,len(pids),None),
                 "job-members")
            count=U.from_buffer(pids,4).value
            need(0<count<=256,"job-empty")
            allowed={C.c_size_t.from_buffer(pids,8+8*i).value for i in range(count)}
            candidates=[]
            callback=C.WINFUNCTYPE(I,P,P)
            @callback
            def visit(h,_):
                pid=c.owner(h)[0]
                if pid in allowed and c.visible(h) and not bind(c.u,"GetWindow",P,P,U)(h,4):
                    candidates.append(pid)
                return 1
            need(bind(c.u,"EnumWindows",I,callback,P)(visit,None),"enumeration")
            if len(candidates)!=1:
                time.sleep(.15)
                continue
            pid=candidates[0]
            handle=bind(k,"OpenProcess",P,U,I,U)(0x101400,0,pid)
            need(handle,"owner-process")
            member=I()
            need(bind(k,"IsProcessInJob",I,P,P,P)(handle,job,C.byref(member)) and member.value,
                 "foreign")
            born=c.instance(handle)
            need(born>=birth,"generation")
            name=C.create_unicode_buffer(32768)
            size=U(len(name))
            need(bind(k,"QueryFullProcessImageNameW",I,P,U,P,P)(handle,0,name,C.byref(size))
                 and os.path.samefile(name.value,exe),"image")
            c.peer(handle)
            yield handle,pid,born
            return
        raise Problem("no-single-window")
    finally:
        if handle:
            c.close(handle)
