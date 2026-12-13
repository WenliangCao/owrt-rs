// Pin and run *only* invokeIncludesLoad/load in an empty vm. No DOM,
// network, application, credentials, render or upgrade oneshot.
'use strict';
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const { createHash } = require('node:crypto');
assert.ok(process.permission && !process.permission.has('child') &&
          !process.permission.has('fs.write'), 'run under node --permission');
const base = process.argv[2] + '/www/luci-static/resources/view/status/';
const pins = {
  index: 'fa570cf1ea56ff36bc9e50c39ce29c0ee69c63b341ff7a842be4c45896d9d0e4',
  'include/10_system': '8f51f3dbdcfb93c06a348fa88f0bb7b39a83d35b416579a190a92adac86b2640',
  'include/11_upgrades': '4242ec25708e01a55ad448c4d4f7e4e3b094403e28ec8558e00d63d376cf0a56',
  'include/20_memory': '6866fd4d1a2b607a34a55cd7efc2a4260d52040aedcd24a7d59deff44844a728',
  'include/25_storage': 'ecd87b67c0b3be6a318b19c49186bcfcca7cd39a495df7e09f1569048b7f401b',
};
const sources = Object.entries(pins).map(([name, hash]) => {
  const s = fs.readFileSync(base + name + '.js', 'utf8');
  assert.equal(createHash('sha256').update(s).digest('hex'), hash);
  return s;
});

// Only exact, zero-argument calls in the four verified load methods.
// No global RPC overrides. Results belong to one tick and one identity.
// Followers retry their own read if the leading request fails.
function makeReader(tick, mode) {
  const table = new Map();
  return function read(key, request) {
    if (mode === 'baseline' || !(key === 'board' || (mode === 'both' && key === 'info')))
      return request();
    const id = JSON.stringify([tick.identity, key]);
    const follower = table.has(id);
    if (!follower) table.set(id, request());
    const copy = table.get(id).then(v => structuredClone(v));
    return follower ? copy.catch(() => tick.cancelled ? Promise.reject(Error('cancelled')) : request()) : copy;
  };
}

function app(mode) {
  let active;
  const context = vm.createContext({
    _:s => s, view:{extend:x=>x}, baseclass:{extend:x=>x},
    L:{resolveDefault:(p,d)=>p.catch(()=>d),bind:(f,a,...b)=>f.bind(a,...b)},
    uci:{load: async name => {active.uci.push(name); return name;}},
    rpc:{declare:({object,method})=>(...args)=>{
      assert.equal(args.length,0);
      const t=active, key=object+'.'+method;
      t.calls.push(key);
      const seq=t.calls.filter(c=>c===key).length;
      const result={key, epoch:t.epoch, identity:t.identity, nested:{value:t.volatile ? seq : 1}};
      if (t.switchAt===t.calls.length) t.identity='other';
      return Promise.resolve(t.wait).then(()=>{
        if (t.cancelled || (key==='system.info' && t.fail===seq)) throw Error('rejected');
        return result;
      });
    }},
  }, {codeGeneration:{strings:false,wasm:false}});
  const [page,...panels] = sources.map((source,i)=>{
    if (i && mode !== 'baseline')
      source=source.replace('load:function(){','load:function(read){')
                   .replace('callSystemBoard()', "read('board',callSystemBoard)")
                   .replace('callSystemInfo()', "read('info',callSystemInfo)");
    return vm.runInContext('(function(){'+source+'\n})()',context,{timeout:1000});
  });
  return async (opts={})=>{
    const t={calls:[],uci:[],identity:'lab',epoch:1,...opts};
    active=t;
    const read=makeReader(t,mode);
    // Bind only the known panels. An unrelated plugin never receives the cache.
    const includes=panels.map((p,i)=>({hide:!!(t.hidden & (1<<i)),load:()=>p.load(read)}));
    const rows=await page.invokeIncludesLoad(includes,!!t.first);
    assert.ok(!includes.some(i=>i.failed));
    return {calls:t.calls,uci:t.uci,rows,view:JSON.stringify(rows)};
  };
}

async function check() {
  const old=app('baseline'), board=app('board'), both=app('both');
  let layouts=0;
  for (const first of [true,false]) for (let hidden=0;hidden<16;hidden++) {
    const input={first,hidden};
    const a=await old(input), b=await board(input), c=await both(input);
    assert.deepEqual(a.uci,b.uci);
    assert.deepEqual(a.uci,c.uci);
    assert.equal(a.view,b.view);
    assert.equal(a.view,c.view);
    for (const [run,keys] of [[b,['system.board']],[c,['system.board','system.info']]])
      assert.deepEqual(run.calls,a.calls.filter((key,i,calls)=>!keys.includes(key)||calls.indexOf(key)===i));
    layouts++;
  }
  const a=await old(), b=await board(), c=await both();
  assert.deepEqual([a.calls.length,b.calls.length,c.calls.length],[8,7,5]);
  c.rows[0][1].nested.value=9;
  assert.equal(c.rows[2].nested.value,1);
  assert.equal(c.rows[3][0].nested.value,1);
  assert.equal((await both({switchAt:4})).view,(await old({switchAt:4})).view);
  assert.equal((await both({fail:1})).view,(await old({fail:1})).view);
  assert.equal((await both({cancelled:true})).view,(await old({cancelled:true})).view);
  let release;
  const previous=both({wait:new Promise(resolve=>{release=resolve;})});
  const next=await both({epoch:2});
  release();
  assert.equal((await previous).view,a.view);
  assert.equal(next.view,(await old({epoch:2})).view);
  // Counterexamples: independent second failure and volatile readings.
  // Shared success masks a later rejection. Do not ship this by default.
  for (const scenario of [{fail:2},{volatile:true}])
    assert.notEqual((await both(scenario)).view,(await old(scenario)).view);
  console.log(JSON.stringify({layouts,baseline:a.calls,board:b.calls,both:c.calls,
    reject:['second read failed','per-read freshness']}));
}
check().catch(err=>{console.error(err);process.exit(1);});
