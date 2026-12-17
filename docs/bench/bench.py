import ctypes,json,os,shutil,signal,subprocess,sys,time
B=os.path.dirname(os.path.abspath(__file__)); R=os.path.abspath(os.path.join(B, "..", ".."))
CODE="/Applications/Visual Studio Code.app/Contents/MacOS/"
CODE+=os.listdir(CODE)[0]
lib=ctypes.CDLL("/usr/lib/libproc.dylib")
def rusage(pid):
    b=(ctypes.c_uint64*64)()
    if lib.proc_pid_rusage(pid,4,ctypes.byref(b))!=0: return None
    # uuid(2 words), user, system, pkg_idle, intr, pageins, wired, resident, footprint
    return (b[2]+b[3])*125/3/1e6, b[9]/1048576
def tree(pid,mark):
    out=subprocess.run(["ps","-axo","pid=,ppid=,command="],capture_output=True,text=True).stdout
    ps=[(int(a),int(b),c) for a,b,c in (l.split(None,2) for l in out.splitlines() if len(l.split(None,2))==3)]
    s={pid}; 
    while True:
        n={a for a,b,c in ps if b in s or (mark and mark in c and "bench.py" not in c)}|s
        if n==s: return s
        s=n
def total(pids):
    v=[r for r in map(rusage,pids) if r]; return sum(x[0] for x in v),sum(x[1] for x in v),len(v)
def command(app,args,extra=()):
    if app=="krusty":
        h=B+"/home"; subprocess.run(["rm","-rf",h]); os.makedirs(h)
        return ["HOME="+h,"PATH=/usr/bin:/bin:/usr/sbin:/sbin","TERM=xterm","TMPDIR="+os.environ["TMPDIR"],"SHELL=/bin/zsh"],[R+"/target/release/krustycode",args[-1]],None
    d=B+"/vs"
    os.makedirs(d+"/User",exist_ok=True)
    json.dump({"window.restoreWindows":"none","workbench.startupEditor":"none","security.workspace.trust.enabled":False,"telemetry.telemetryLevel":"off","update.mode":"none","files.hotExit":"off","extensions.autoUpdate":False,"extensions.autoCheckUpdates":False,"chat.disableAIFeatures":True,"workbench.secondarySideBar.defaultVisibility":"hidden","files.autoSave":"off"},open(d+"/User/settings.json","w"))
    return ["HOME="+os.environ["HOME"],"PATH=/usr/bin:/bin:/usr/sbin:/sbin","TMPDIR="+os.environ["TMPDIR"],"SHELL=/bin/zsh","USER="+os.environ["USER"]],[CODE,"--user-data-dir="+d,"--extensions-dir="+B+"/vsext","--skip-welcome","--skip-release-notes","--disable-workspace-trust",*extra,*args],d
def stop(pid,mark):
    pids=tree(pid,mark)
    try: os.kill(pid,signal.SIGTERM)
    except ProcessLookupError: pass
    for _ in range(50):
        time.sleep(.1)
        pids={p for p in pids if rusage(p)}
        if not pids: return
    for p in pids:
        try: os.kill(p,signal.SIGKILL)
        except ProcessLookupError: pass
    time.sleep(1)
F=B+"/files/"
SC={"project":([R,R+"/crates/core/src/document.rs"],8),"100k":([F+"100k.rs"],8),"50mb":([F+"50mb.log"],12)}
def run(app,sc,idle=10):
    args,secs=SC[sc]; env,cmd,mark=command(app,args)
    o=subprocess.run([B+"/launch",str(secs),*env,"--",*cmd],capture_output=True,text=True,cwd=B).stdout.strip()
    if not o.startswith("{"):
        print("ERR",app,sc,o,file=sys.stderr,flush=True)
        out=subprocess.run(["pgrep","-f",cmd[0]+(" --user-data-dir="+mark if mark else "")],capture_output=True,text=True).stdout.split()
        for x in out: stop(int(x),mark)
        return None
    r=json.loads(o); r.update(app=app,sc=sc)
    time.sleep(2); p=tree(r["pid"],mark); c0,_,_=total(p); t=time.time(); time.sleep(idle)
    c1,m,n=total(p); r.update(cpu_start=c0,idle_pct=(c1-c0)/(time.time()-t)/10,mem=m,procs=n)
    stop(r["pid"],mark); shutil.copy(B+"/last.png",f"{B}/{app}-{sc}.png"); return r
if __name__=="__main__":
    n=int(sys.argv[1]); out=open(B+"/results.jsonl","a")
    for i in range(n):
        for sc in (sys.argv[2].split(",") if len(sys.argv)>2 else SC):
            for app in (("krusty","code") if i%2==0 else ("code","krusty")):
                r=run(app,sc)
                if r: r["i"]=i; print(json.dumps(r),flush=True); out.write(json.dumps(r)+"\n"); out.flush()
