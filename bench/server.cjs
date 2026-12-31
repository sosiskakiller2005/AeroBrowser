const http = require('node:http');
const fs = require('node:fs');
const log = process.argv[2];
let revision=0;
const body = '<article><h2>Arctic research</h2><p>Observations from the field · 2026</p></article>'.repeat(450);
http.createServer((req,res)=>{
 const u = new URL(req.url,'http://127.0.0.1');
 res.setHeader('Cache-Control','no-store');
 if(u.pathname==='/responsive'){
   res.setHeader('Content-Type','text/html; charset=utf-8');
   return res.end(fs.readFileSync(require('node:path').join(__dirname,'responsive.html')));
 }
 if(u.pathname==='/lab-ua'){
   res.setHeader('Content-Type','text/plain');
   return res.end(/Android.*Mobile/.test(req.headers['user-agent']||'')?'mobile':'desktop');
 }
 if(u.pathname==='/revision.js'){
   res.writeHead(200,{'Cache-Control':'public, max-age=3600','Content-Type':'text/javascript'});
   return res.end('window.revision='+ ++revision);
 }
 if(u.pathname==='/aero.png'){
   res.setHeader('Content-Type','image/png');
   return res.end(fs.readFileSync(require('node:path').join(__dirname,'../assets/AeroBrowser.png')));
 }
 if(u.pathname==='/sun.svg'){
   res.setHeader('Content-Type','image/svg+xml');
   return res.end('<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="15" fill="#ff542d"/><circle cx="16" cy="16" r="7" fill="#ffdf53"/></svg>');
 }
 if(u.pathname==='/event'){
 fs.appendFileSync(log,JSON.stringify({time:Date.now(),...Object.fromEntries(u.searchParams)})+'\n');
 res.writeHead(204);return res.end();
 }
 if(u.pathname==='/slow-file'){
   res.writeHead(200,{'Content-Type':'application/octet-stream','Content-Disposition':'attachment; filename="test.bin"','Content-Length':65536});
   res.write(Buffer.alloc(1024));
   const end=setTimeout(()=>res.end(Buffer.alloc(64512)),12000);
   res.on('close',()=>clearTimeout(end));
   return;
 }
 if(u.pathname==='/file'){res.setHeader('Content-Disposition','attachment; filename="aero-test.txt"');return res.end('AeroBrowser download test');}
 if(!/^\/page\/\d+$/.test(u.pathname)){res.writeHead(404);return res.end();}
 const id=Number(u.pathname.split('/').pop());
 const icon = u.searchParams.get('icon');
 const head = icon === 'aero' || icon === 'change' ? '<link rel="icon" href="/aero.png">' : icon === 'sun' ? '<link rel="icon" href="/sun.svg">' : '';
 const change = icon === 'change' ? '<script>setTimeout(()=>document.querySelector("link").href="/sun.svg",1800)</script>' : '';
 res.setHeader('Content-Type','text/html; charset=utf-8');
 res.end(`<!doctype html><meta charset=utf-8><title>Arctic ${id}</title>${head}${change}
 <style>body{background:#edf5fa;color:#153a54;font:16px system-ui;margin:4%} main{display:grid;grid-template-columns:repeat(3,1fr);gap:12px} article{background:white;border-radius:12px;padding:12px}</style>
 <h1>Arctic ${id}</h1><a href="/page/101" target="_blank">New tab</a> · <a href="/file">Download</a> <input placeholder="Draft">
 <main>${body}</main>
 <script>
 const ping=(name,value=0)=>navigator.sendBeacon('/event?id=${id}&name='+name+'&value='+value);
 document.cookie='aero=yes; SameSite=Lax';
 if(location.search==='?draft') document.querySelector('input').value='unfinished';
 addEventListener('load',()=>{ping('load',performance.now());if(document.cookie.includes('aero=yes'))ping('cookie');
 });
 addEventListener('pagehide',()=>ping('hide'));
 </script>`);
}).listen(Number(process.argv[3]||18973),'127.0.0.1');
