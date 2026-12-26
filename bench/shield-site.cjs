// Isolated HTTP fixture. Never log query strings, headers or submitted data.
const http = require('node:http');
const fs = require('node:fs');
const [file,port] = process.argv.slice(2);
http.createServer((req,res)=>{
 const path = new URL(req.url,'http://127.0.0.1').pathname;
 fs.appendFileSync(file,path+'\n');
 res.setHeader('Cache-Control','no-store');
 if (path==='/test'){
   res.setHeader('Content-Type','text/html; charset=utf-8');
   return res.end(`<!doctype html><meta charset="utf-8"><title>Shield test</title>
   <style>body{margin:8%;font:16px system-ui;color:#254665}h1{font-size:28px}</style>
   <h1>AeroBrowser · Проверка фильтрации</h1>
   <p id="normal">Обычный скрипт не загружен</p><p id="ads">Рекламный скрипт не загружен</p>
   <form action="/submit" method="post"><input name="field" value="local"><button>Отправить</button></form>
   <script src="/article.js"></script><script src="/bottomads.js"></script>
   <img width="16" src="/banner_ads/banner.png"><img width="1" src="/track.gif?data=abc">
   <img width="16" src="/normal.png">
   <script>fetch('/ok');fetch('/submit',{method:'POST',body:'local-test'})</script>`);
 }
 if(path.endsWith('.js')){
   res.setHeader('Content-Type','text/javascript');
   return res.end(path==='/article.js'?"document.getElementById('normal').textContent='Обычный скрипт загружен'":"document.getElementById('ads').textContent='Рекламный скрипт загружен'");
 }
 if(path.endsWith('.png') || path.endsWith('.gif')){
   res.setHeader('Content-Type','image/png');
   return res.end(fs.readFileSync(require('node:path').join(__dirname,'../assets/AeroBrowser.png')));
 }
 res.writeHead(204);res.end();
}).listen(Number(port),'127.0.0.1');
