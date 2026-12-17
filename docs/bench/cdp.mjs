// cdp.mjs <port>: types 300 keys in the VS Code window; prints the times.
import { createRequire } from "node:module"; import http from "node:http"; import crypto from "node:crypto"; import net from "node:net";
const port=process.argv[2];
const get=u=>new Promise((r,j)=>http.get(u,x=>{let s="";x.on("data",d=>s+=d);x.on("end",()=>r(JSON.parse(s)))}).on("error",j));
const page=(await get(`http://127.0.0.1:${port}/json`)).find(t=>t.type==="page"&&t.url.includes("workbench"));
const path=new URL(page.webSocketDebuggerUrl).pathname;
const sock=net.connect(port,"127.0.0.1"); let buf=Buffer.alloc(0),up=false; const wait=new Map(); let id=0;
let parts=[];
sock.on("data",d=>{buf=Buffer.concat([buf,d]); if(!up){const i=buf.indexOf("\r\n\r\n"); if(i<0)return; up=true; buf=buf.subarray(i+4); ready();}
 for(;;){ if(buf.length<2)return; let n=buf[1]&127,o=2; if(n===126){if(buf.length<4)return;n=buf.readUInt16BE(2);o=4}else if(n===127){if(buf.length<10)return;n=Number(buf.readBigUInt64BE(2));o=10}
  if(buf.length<o+n)return; const fin=buf[0]&128; parts.push(buf.subarray(o,o+n)); buf=buf.subarray(o+n); if(fin){const m=JSON.parse(Buffer.concat(parts));parts=[]; if(wait.has(m.id)){wait.get(m.id)(m.result??m);wait.delete(m.id)}}}});
let ready; const opened=new Promise(r=>ready=r);
sock.write(`GET ${path} HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${crypto.randomBytes(16).toString("base64")}\r\nSec-WebSocket-Version: 13\r\n\r\n`);
await opened;
const send=(method,params={})=>new Promise(r=>{const p=Buffer.from(JSON.stringify({id:++id,method,params}));wait.set(id,r);const m=crypto.randomBytes(4);let h=p.length<126?Buffer.from([129,128|p.length]):Buffer.from([129,254,p.length>>8,p.length&255]);const q=Buffer.from(p.map((b,i)=>b^m[i&3]));sock.write(Buffer.concat([h,m,q]))});
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
await send("Performance.enable");
await send("Runtime.evaluate",{expression:`window.__k=[];window.addEventListener("keydown",()=>{const t=performance.now();requestAnimationFrame(()=>{const c=new MessageChannel();c.port1.onmessage=()=>window.__k.push(performance.now()-t);c.port2.postMessage(0)})},true);document.activeElement.className`}).then(r=>console.error("focus:",r.result?.value));
const task=async()=>(await send("Performance.getMetrics")).metrics.find(m=>m.name==="TaskDuration").value*1000;
const i0=await task(); await sleep(5000); const idle=(await task()-i0)/5000;
console.log("START"); const t0=Date.now(),a=await task(); const text="valore misura prova testo ";
for(let i=0;i<300;i++){const c=i<2&&process.argv[3]==="1"?"/":text[i%26],k=c==="/"?"Slash":c===" "?"Space":"Key"+c.toUpperCase(),v=c==="/"?191:c===" "?32:c.toUpperCase().charCodeAt(0);
 await send("Input.dispatchKeyEvent",{type:"keyDown",key:c,code:k,text:c,windowsVirtualKeyCode:v}); await send("Input.dispatchKeyEvent",{type:"keyUp",key:c,code:k,windowsVirtualKeyCode:v});
 const next=t0+(i+1)*100; await sleep(Math.max(0,next-Date.now()))}
const b=await task(),el=Date.now()-t0; console.log("STOP");
const k=(await send("Runtime.evaluate",{expression:"JSON.stringify(window.__k)"})).result.value;
const dirty=(await send("Runtime.evaluate",{expression:"document.querySelector('.view-line')?.textContent.slice(0,60)+' | '+document.title"})).result.value;
console.log(JSON.stringify({main:(b-a-idle*el)/300,lat:JSON.parse(k),line:dirty})); process.exit(0);
