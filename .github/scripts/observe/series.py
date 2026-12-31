"""Assign the fixtures, supervise acquisition, seal numeric records, then reveal."""
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import time
HERE=Path(__file__).resolve().parent
sys.path.insert(0,str(HERE))
import capture as c
from uia import Problem
from launch import isolated
from reduce import reduce_pair,digest

def trials(batch):
    if batch in ("chrome","firefox"):
        return [(batch,n,width) for n,width in
                [(3,960),(5,960),(5,960),(5,760),(5,570),(3,570)]]
    assert batch=="mixed"
    return [("seven",3,0),("notepad",2,0),("ise",0,0),("cmake",0,0),
            ("idle",0,0),("charmap",0,0),("notepad",120,0),("seven",11,0)]

def program(app):
    pf=Path(os.environ["ProgramFiles"])
    system=Path(os.environ["SystemRoot"])/"System32"
    choices={
        "chrome":[pf/"Google/Chrome/Application/chrome.exe"],
        "firefox":[pf/"Mozilla Firefox/firefox.exe"],
        "seven":[pf/"7-Zip/7zFM.exe"],
        "notepad":[system/"notepad.exe"],
        "ise":[system/"WindowsPowerShell/v1.0/powershell_ise.exe"],
        "idle":[Path(sys.executable).with_name("pythonw.exe")],
        "charmap":[system/"charmap.exe"],
        "cmake":[pf/"CMake/bin/cmake-gui.exe"],
    }
    cm=shutil.which("cmake.exe")
    if cm:
        choices["cmake"].append(Path(cm).with_name("cmake-gui.exe"))
    for exe in choices[app]:
        if exe.is_absolute() and exe.is_file():
            return str(exe)
    raise Problem("unavailable")

def prepare(app,n,width,folder):
    exe=program(app)
    profile=folder/"profile"
    profile.mkdir()
    if app=="chrome":
        return [exe,"--no-first-run","--no-default-browser-check","--disable-background-networking",
                "--disable-background-mode","--disable-default-apps","--disable-extensions",
                "--disable-component-update","--disable-sync","--disable-domain-reliability",
                "--no-pings","--disable-quic","--metrics-recording-only",
                "--proxy-server=http://127.0.0.1:9","--host-resolver-rules=MAP * ~NOTFOUND",
                "--window-size="+str(width)+",620","--window-position=8,8",
                "--user-data-dir="+str(profile)]+["about:blank"]*n
    if app=="firefox":
        prefs={
            "browser.shell.checkDefaultBrowser":False,"browser.aboutwelcome.enabled":False,
            "browser.startup.homepage_override.mstone":"ignore","browser.startup.page":0,
            "browser.newtabpage.enabled":False,"browser.startup.firstrunSkipsHomepage":True,
            "datareporting.policy.dataSubmissionEnabled":False,"network.captive-portal-service.enabled":False,
            "browser.startup.windowsLaunchOnLogin.enabled":False,"toolkit.telemetry.enabled":False,
            "network.proxy.type":1, "network.proxy.http":"127.0.0.1","network.proxy.http_port":9,
            "network.proxy.ssl":"127.0.0.1","network.proxy.ssl_port":9,
        }
        (profile/"user.js").write_text("".join(
            'user_pref("'+key+'", '+json.dumps(value)+');\n' for key,value in prefs.items()),
            encoding="ascii")
        return [exe,"-no-remote","-new-instance","-wait-for-browser","-offline","-profile",str(profile),"-width",str(width),
                "-height","620"]+["about:blank"]*n
    if app=="seven":
        data=folder/"items"
        data.mkdir()
        for i in range(n):
            (data/("item%02d.txt"%i)).touch()
        return [exe,str(data)]
    if app=="notepad":
        data=folder/"sample.txt"
        data.write_bytes(b"\r\n".join([b"x"*12]*n))
        return [exe,str(data)]
    if app=="ise":
        return [exe,"-NoProfile"]
    if app=="idle":
        data=folder/"blank.py"
        data.touch()
        return [exe,"-I","-B","-m","idlelib","-n","-e",str(data)]
    return [exe]

def emit(kind,*args):
    print("LAB "+kind+" "+json.dumps(args,separators=(",",":")),flush=True)

def take(binary,handle,pid,born,stamp,source,deadline):
    c.need(c.instance(handle)==born and c.locate(handle,pid)==stamp,"changed")
    request=json.dumps([pid,born,stamp,source]).encode()
    try:
        ret=sp.run([sys.executable,"-I","-B",str(HERE/"capture.py")],
                   input=request,stdout=sp.PIPE,stderr=sp.DEVNULL,
                   timeout=max(.1,min(7,deadline-time.monotonic())))
    except sp.TimeoutExpired:
        return {"error":"timeout"},{}
    c.need(c.instance(handle)==born and c.locate(handle,pid)==stamp,"changed")
    if ret.returncode:
        return {"error":"worker","exit":ret.returncode},{}
    data=json.loads(ret.stdout)
    if isinstance(data,dict):
        if data["error"] in ("provider-failure","root-process-unknown","null-interface","null-method"):
            return data,{}
        raise Problem(data["error"])
    return reduce_pair(binary,*stamp[4:6],data)

def main(batch,root,binary):
    c.init()
    start=time.monotonic()
    deadline=start+95
    current=c.bind(c.k,"GetCurrentProcess",c.P)()
    emit("host",c.token(current),[c.bind(c.u,"GetSystemMetrics",c.I,c.I)(i) for i in (0,1)])
    proofs=[]
    cleaned=0
    for number,(app,n,width) in enumerate(trials(batch),1):
        obs={}
        key={}
        try:
            c.need(time.monotonic()<deadline-5,"budget")
            folder=root/str(number)
            folder.mkdir()
            cmd=prepare(app,n,width,folder)
            with isolated(cmd,folder) as (handle,pid,born):
                stamp=c.await_window(handle,pid,min(deadline,time.monotonic()+8))
                obs["frame"]=stamp[4:9]
                obs["elevation"]=c.token(handle)
                for source in ("win","control","raw"):
                    if time.monotonic()>deadline-1:
                        obs[source]={"error":"budget"}
                        continue
                    obs[source],key[source]=take(binary,handle,pid,born,stamp,source,deadline)
            cleaned+=1
        except Problem as exc:
            obs={"error":str(exc)}
            key={}
        except (OSError,ValueError,sp.SubprocessError,AssertionError) as exc:
            obs={"error":type(exc).__name__}
            key={}
        emit("blind",number,obs)
        proofs.append((number,app,n,width,digest(obs),key))
    emit("sealed",len(proofs),digest([p[4] for p in proofs]))
    for proof in proofs:
        emit("key",*proof)
    emit("end",len(proofs),cleaned,round(time.monotonic()-start,2))
    if not cleaned:
        sys.exit(4)

if __name__=="__main__":
    try:
        main(sys.argv[1],Path(sys.argv[2]),sys.argv[3])
    except Exception as e:
        import traceback
        emit("fatal",type(e).__name__,[x.lineno for x in traceback.extract_tb(e.__traceback__)])
        sys.exit(3)
