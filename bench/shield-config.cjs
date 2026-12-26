const {DatabaseSync} = require('node:sqlite');
const mode=process.argv[2];
const db=new DatabaseSync(process.env.AEROBROWSER_DATA+'/browser.sqlite3');
db.exec('CREATE TABLE protection(id INTEGER PRIMARY KEY,enabled INTEGER NOT NULL,mask INTEGER NOT NULL,cosmetic INTEGER NOT NULL DEFAULT 1); CREATE TABLE protection_sites(host TEXT PRIMARY KEY NOT NULL);');
db.prepare('INSERT INTO protection VALUES(1,?,?,?)').run(mode==='off'?0:1,mode==='ads-only'?1:mode==='privacy-only'?2:['full','network','bypass','generic-exception'].includes(mode)?7:3,mode==='network'?0:1);
// The site exception case starts with the previous AeroBrowser schema.
if(mode==='exception'){
  db.prepare('INSERT INTO protection_sites VALUES(?)').run('127.0.0.1');
  db.exec('ALTER TABLE protection DROP COLUMN cosmetic');
}
if(mode==='bypass') db.prepare('INSERT INTO protection_sites VALUES(?)').run('127.0.0.2');
db.close();
