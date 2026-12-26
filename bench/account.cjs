// Loopback-only synthetic account. Never log the body or a field value.
const http = require('node:http');
const {randomBytes}=require('node:crypto');
const fs=require('node:fs');
const port=Number(process.argv[2]);
const origin='http://127.0.0.1:'+port;
const interactive=process.argv[4]==='manual';
const pass=interactive ? String(100000+require('node:crypto').randomInt(900000)) : randomBytes(16).toString('hex');
const cookie=randomBytes(16).toString('hex');
const log=event=>fs.appendFileSync(process.argv[3],event+'\n');
let visits=0;
let verified=false;
const server=http.createServer((req,res)=>{
 res.setHeader('Cache-Control','no-store');
 res.setHeader('Content-Security-Policy',"default-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'none'; form-action 'self'");
 if(req.headers.host!==origin.slice(7)){res.writeHead(403);return res.end();}
 function html(title,content){
    res.setHeader('Content-Type','text/html; charset=utf-8');
    res.end(`<!doctype html><meta charset=utf-8><title>Aero QA · ${title}</title>
    <style>body{background:#edf5fa;font:16px system-ui;color:#122d46;max-width:510px;margin:6% auto}input,button{display:block;font:inherit;width:100%;margin:12px 0;padding:10px;box-sizing:border-box}button{background:#00796d;color:white;border:0;border-radius:8px}input[type=password]:-webkit-autofill+span{display:block;background-image:url('/autofill');height:3px}</style>
    <h2>${title}</h2><p>Локальный тест AeroBrowser. Не вводите личные данные.</p>${content}`);
 }
 if(req.method==='POST' && req.url==='/session' && req.headers.origin===origin){
    let body='';
    req.on('data',part=>{body+=part;if(body.length>2048)req.destroy()});
    req.on('end',()=>{
       const form=new URLSearchParams(body);
       if(form.get('username')!=='aero-demo' || form.get('password')!==pass){
           log('rejected');res.writeHead(403);return res.end();
       }
       log(verified?'repeat-login':'initial-login');
       verified=true;
       res.writeHead(303,{'Set-Cookie':'qa='+cookie+'; HttpOnly; SameSite=Strict; Max-Age=3600',Location:'/success'});
       res.end();
    });return;
 }
 if(req.url==='/submit.js'){
    res.setHeader('Content-Type','application/javascript');
    return res.end('setTimeout(()=>document.forms[0].requestSubmit(),4000)');
 }
 if(req.url==='/autofill'){
    if(verified)log('autofill-style');
    res.writeHead(204);return res.end();
 }
 if(req.url==='/success' && verified){
    const persisted=req.headers.cookie?.includes('qa='+cookie);
    log(persisted?'cookie-present':'cookie-absent');
    if(++visits===2){res.writeHead(302,{Location:'/login'});return res.end()}
    return html('Тестовый вход выполнен','<p>Если WebView2 предложит сохранить пароль, подтвердите только для aero-demo. В этом профиле нет других аккаунтов.</p><a href="/login">Повторить вход</a>');
 }
 if(req.url==='/login'){
    log(verified?'return-form':'initial-form');
    if(verified && req.headers.cookie?.includes('qa='+cookie))log('return-cookie');
    return html(verified?'Проверка автозаполнения':'Одноразовый аккаунт',
    `<form action=/session method=post>
     <label>Тестовый логин<input autocomplete=username name=username required value="${verified?'':'aero-demo'}"></label>
     <label>Одноразовый пароль<input type=password name=password autocomplete=current-password required value="${verified||interactive?'':pass}"><span></span></label>
     <button>Войти</button></form>
     <p>${verified?'Если появились сохранённые данные, нажмите «Войти». Не вводите личный пароль.':'Форма отправится автоматически через 4 секунды.'}</p>
     ${verified||interactive?'':'<script src="/submit.js"></script>'}`.replace('Форма отправится автоматически через 4 секунды.',interactive?'Введите тестовый код '+pass+' и нажмите «Войти».':'Форма отправится автоматически через 4 секунды.'));
 }
 res.writeHead(404);res.end();
});
server.listen(port,'127.0.0.1',()=>log('ready'));
