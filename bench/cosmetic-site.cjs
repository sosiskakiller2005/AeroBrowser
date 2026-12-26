const http = require('node:http');
const fs = require('node:fs');
const [file,host,port]=process.argv.slice(2);
http.createServer((req,res)=>{
  res.setHeader('Cache-Control','no-store');
  if (req.url==='/test'){
    res.setHeader('Content-Type','text/html; charset=utf-8');
    return res.end(`<!doctype html><meta charset="utf-8"><title>Aero CSS test</title>
      <style>body{font:18px system-ui;margin:2em}section{height:60px;background:#ffe5ca;margin:8px}article{padding:16px;background:#e1faf0}</style>
      <article>Article <input value="Draft"></article>
      <section class="ad-slot"></section>
      <section id="ad_banner">EasyList banner</section>
      <section class="bottom_serial_reklama">RuAdList</section>
      <script>
      function report(phase) {
        const hidden = s => {
          const el=document.querySelector(s);
          return el && getComputedStyle(el).display==='none' && el.getBoundingClientRect().height===0;
        };
        const data = [
          hidden('.ad-slot'), hidden('#ad_banner'), hidden('.bottom_serial_reklama'),
          hidden('.ad-unit'), hidden('article'), document.querySelector('input').value==='Draft'
        ];
        fetch('/result?phase='+phase+'&flags='+data.map(Number).join(''));
      }
      addEventListener('load',()=>{
        setTimeout(()=>{report('first');const node=document.createElement('section');node.className='ad-unit';node.textContent='Late';document.body.appendChild(node)},650);
        setTimeout(()=>report('late'),2700);
      });
      </script>`);
  }
  if(req.url.startsWith('/result?')){
    const u=new URL(req.url,'http://localhost');
    fs.appendFileSync(file,JSON.stringify(Object.fromEntries(u.searchParams))+'\n');
  }
  res.writeHead(204);res.end();
}).listen(Number(port),host);
