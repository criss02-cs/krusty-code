import sys,time,json,subprocess,os,statistics as st
from bench import *
def med(v): v=sorted(v); return v[len(v)//2]
out=open(B+"/typing.jsonl","a")
for i in range(int(sys.argv[1])):
  for f,cm in (("small.rs",1),("small.rs",0),("100k.rs",1),("100k.rs",0),("50mb.log",0)):
    env,cmd,mark=command("krusty",[F+f]); cmd=list(cmd); cmd[0]=B+"/target/release/krustycode"; kl=B+"/keys.txt"
    if os.path.exists(kl): os.remove(kl)
    e=dict(x.split("=",1) for x in env); e["KEYLOG"]=kl; e["COMMENT"]=str(cm)
    p=subprocess.Popen(cmd,env=e,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,cwd=B)
    t0=time.time(); time.sleep(5); a=total({p.pid})[0]; ta=time.time(); time.sleep(max(0,t0+7.9-time.time()))
    b=total({p.pid})[0]; tb=time.time(); idle=(b-a)/(tb-ta)
    open(kl,"w").close(); time.sleep(max(0,t0+39.5-time.time())); c=total({p.pid}); el=time.time()-tb
    v=[float(x) for x in open(kl)]; v=v[:300]
    r=dict(app="krusty",f=f,cm=cm,cpu_key=(c[0]-b-idle*el)/300,mem=c[1],n=len(v),med=med(v),p95=sorted(v)[int(len(v)*.95)],max=max(v)); print(json.dumps(r),flush=True); out.write(json.dumps(r)+"\n")
    p.kill(); p.wait(); time.sleep(1)
    env,cmd,mark=command("code",[F+f],["--remote-debugging-port=9333"])
    s=json.load(open(mark+"/User/settings.json")); s.update({"editor.quickSuggestions":{"other":"off","comments":"off","strings":"off"},"editor.wordBasedSuggestions":"off","editor.suggestOnTriggerCharacters":False}); json.dump(s,open(mark+"/User/settings.json","w"))
    p=subprocess.Popen(cmd,env=dict(x.split("=",1) for x in env),stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,cwd=B); time.sleep(12)
    n=subprocess.Popen(["node",B+"/cdp.mjs","9333",str(cm)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    time.sleep(1.5); ps=tree(p.pid,mark); a=total(ps)[0]; ta=time.time()
    n.stdout.readline(); b=total(ps)[0]; tb=time.time(); idle=(b-a)/(tb-ta)
    n.stdout.readline(); time.sleep(1.5); ps2=tree(p.pid,mark); c=total(ps2); el=time.time()-tb
    d=json.loads(n.stdout.readline()); v=d["lat"]
    r=dict(app="code",f=f,cm=cm,cpu_key=(c[0]-b-idle*el)/300,mem=c[1],n=len(v),main=d["main"],med=med(v),p95=sorted(v)[int(len(v)*.95)],max=max(v),line=d["line"]); print(json.dumps(r),flush=True); out.write(json.dumps(r)+"\n"); out.flush()
    stop(p.pid,mark)
