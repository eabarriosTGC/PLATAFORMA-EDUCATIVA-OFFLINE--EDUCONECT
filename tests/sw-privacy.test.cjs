const {test} = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const source = fs.readFileSync('edu-conect-rural-server/static/sw.js', 'utf8');
function fixture() {
  const handlers = {};
  const deleted = [];
  let reads = 0, writes = 0, online = true;
  const cache = {match: async () => { reads++; return new Response('old'); }, put: async () => { writes++; }};
  const ctx = {URL, Response, JSON, Promise, self: {location: {origin:'https://node.test'}, addEventListener:(n,f)=>handlers[n]=f, clients:{claim:async()=>{}}}, caches:{open:async()=>cache, keys:async()=>['educonect-v2','educonect-v3','unrelated'], delete:async k=>deleted.push(k)}, fetch:async(req,opts)=>{if(!online)throw Error('offline'); assert.equal(opts.cache,'no-store'); return new Response(req.headers.get('Authorization') || 'public');}};
  vm.runInNewContext(source,ctx);
  return {deleted, offline:()=>online=false, counts:()=>[reads,writes], activate:()=>{let p;handlers.activate({waitUntil:x=>p=x});return p;}, request:(path,token,method='GET')=>{let p;handlers.fetch({request:new Request('https://node.test'+path,{method,headers:token?{Authorization:token}:{}}),respondWith:x=>p=x});return p;}};
}
test('private API never reuses another account response', async()=>{
  const f=fixture();
  assert.equal(await (await f.request('/api/usuarios/me/intentos','Bearer A')).text(),'Bearer A');
  f.offline();
  assert.equal((await f.request('/api/usuarios/me/intentos','Bearer B')).status,503);
  assert.deepEqual(f.counts(),[0,0]);
});
test('anonymous progress, teacher and admin routes bypass cache',async()=>{
  const f=fixture();f.offline();
  for(const p of ['/api/progreso/alumno','/profesor/reporte','/admin/dashboard','/api/report.json']) assert.equal((await f.request(p)).status,503);
  assert.deepEqual(f.counts(),[0,0]);
});
test('activation removes legacy cache but preserves unrelated caches',async()=>{
  const f=fixture();await f.activate();assert.deepEqual(f.deleted,['educonect-v2']);
});
