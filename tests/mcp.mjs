// Node 20+, no libraries or credentials. Exercise the public executable as a
// client, including image transport, stale input, cancellation and owner loss.
import { spawn, execFileSync } from 'node:child_process'
import { createInterface } from 'node:readline'
import { once } from 'node:events'
import assert from 'node:assert/strict'
import { mkdtempSync, writeFileSync, readFileSync, existsSync } from 'node:fs'
import { setTimeout as wait } from 'node:timers/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const project = fileURLToPath(new URL('..', import.meta.url))
const exe = resolve(process.env.LITECUA_BIN || join(project, 'dist', 'LiteCUA.exe'))
const virtual = process.argv.includes('--virtual')
const fixture = join(project, 'work-screen/tests/Fixture/bin/Release/net8.0-windows/LiteControlFixture.exe')
const folder = mkdtempSync(join(tmpdir(), 'litecua-'))
const smoke = process.argv.includes('--smoke')
const app = smoke ? null : spawn(fixture, [folder], { windowsHide: true, stdio: 'ignore' })
const path = join(folder,'state.json')
const state = () => JSON.parse(readFileSync(path,'utf8'))
const status = () => JSON.parse(execFileSync(exe, ['status'], {encoding:'utf8', windowsHide:true}))
const clients = []
async function until(fn, message, n=90) {
  for(let i=0;i<n;i++){
    if(fn()) return
    await wait(100)
  }
  throw Error('Timed out: '+message)
}

async function connect() {
  const child = spawn(exe,['mcp'],{windowsHide:true,stdio:['pipe','pipe','inherit']})
  clients.push(child)
  let id=0
  const pending=new Map()
  createInterface({input:child.stdout}).on('line',line=>{
    const msg=JSON.parse(line)
    assert.equal(msg.jsonrpc,'2.0')
    const cb=pending.get(msg.id)
    if(!cb) throw Error('Unexpected response: '+JSON.stringify(msg).slice(0,150))
    pending.delete(msg.id)
    cb(msg)
  })
  const send = payload=>child.stdin.write(JSON.stringify({jsonrpc:'2.0',...payload})+'\n')
  function request(method,params,idValue=++id) {
    return new Promise((accept,reject)=>{
      const timer=setTimeout(()=>reject(Error('Timeout: '+method)),35000)
      pending.set(idValue,msg=>{
        clearTimeout(timer)
        if(msg.error) reject(Error(JSON.stringify(msg.error)))
        else accept(msg.result)
      })
      send({method,params,id:idValue})
    })
  }
  const info = await request('initialize',{protocolVersion:'2025-11-25',capabilities:{},clientInfo:{name:'test',version:'1'}},'start')
  assert.equal(info.protocolVersion,'2025-11-25')
  assert.equal(info.serverInfo.name,'litecua')
  send({method:'notifications/initialized'})
  const list = (await request('tools/list',{})).tools
  assert.ok(list.length>=8 && list.every(t=>t.inputSchema.type==='object'))
  async function call(name,args={},error=null) {
    const r=await request('tools/call',{name,arguments:args})
    const data=JSON.parse(r.content[0].text)
    if(error){
      assert.equal(r.isError,true)
      assert.equal(data.code,error,JSON.stringify(data).slice(0,300))
    } else {
      assert.equal(r.isError,false,JSON.stringify(data).slice(0,300))
      assert.equal(data.ok,true)
    }
    if(!error && ['capture','use_window'].includes(name)){
      const img=r.content[1]
      assert.equal(img.type,'image')
      assert.equal(img.mimeType,'image/png')
      const bytes=Buffer.from(img.data,'base64')
      assert.equal(bytes.readUInt32BE(0),0x89504e47)
      assert.equal(bytes.readUInt32BE(16),data.width)
      assert.equal(bytes.readUInt32BE(20),data.height)
      assert.ok(data.revision)
    }
    return data
  }
  async function disconnect(kill=false) {
    const end=once(child,'exit')
    if(kill) child.kill()
    else child.stdin.end()
    const timer=setTimeout(()=>child.kill(),12000)
    const [code]=await end
    clearTimeout(timer)
    if(!kill) assert.equal(code,0)
  }
  return {call,send,request,disconnect}
}
if(smoke){
  const client=await connect()
  try{
    const s=await client.call('status')
    assert.equal(s.running,false)
    await client.call('capture',{window:1},'not_started')
    console.log('PASS MCP initialize, discovery, status and structured error')
  }finally{await client.disconnect()}
}else try{
  await until(()=>existsSync(path),'test window')
  const orig=state()
  assert.equal(app.pid,orig.pid)
  const rect=()=>{const s=state();return [s.x,s.y,s.width,s.height]}
  const initial=rect()
  const target={pid:orig.pid,window:orig.window}
  const window=orig.window
  const mode=virtual?'work':'window'
  const c=await connect()
  assert.ok((await c.call('windows',{app:'LiteControlFixture'})).windows.some(w=>w.window===window))
  await c.call('capture',{window},'not_started')
  await c.call('use_window',target,'not_started')
  await c.call('start',{mode})
  const other=await connect()
  await other.call('start',{mode},'workspace_busy')
  await other.disconnect()
  await c.call('act',{action:'stop',window,revision:'1'},'invalid_action')
  await c.call('capture',{window,output:'X:/not-allowed'},'invalid_argument')
  const first=await c.call('use_window',target)
  assert.equal(first.target.pid,app.pid)
  if(virtual){
    assert.notDeepEqual(rect(),initial)
    const full=await c.call('capture',{display:'virtual'})
    assert.ok(full.windows.some(w=>w.window===window))
  }
  const hit={action:'click',window,revision:first.revision,x:70,y:168}
  await c.call('act',hit)
  await c.call('act',hit,'stale_observation')
  assert.equal(state().downs,1)
  for (const action of ['double_click','right_click','key']){
    const obs=await c.call('capture',{window})
    const extra=action==='key'?{key:'F4'}:{x:80,y:180}
    await c.call('act',{window,revision:obs.revision,action,...extra})
  }
  assert.equal(state().rightUps,1)
  assert.equal(state().doubleClicks,1)
  assert.equal(state().navigationUps,1)
  const editor=await c.call('inspect',{window,labels:true})
  const field=editor.fields.find(f=>f.role==='edit')
  const typed=await c.call('act',{window,revision:editor.revision,action:'type',field:field.field,text:'LiteCUA 中文 ✓'})
  assert.equal(typed.effect,'verified')
  assert.equal(state().edit,'LiteCUA 中文 ✓')
  const image=await c.call('capture',{window})
  await c.call('act',{window,revision:image.revision,action:'scroll',x:80,y:180,steps:-2})
  assert.equal(state().wheel,-2)
  if(virtual) {
    await c.call('release',{...target,primary:true})
    await until(()=>String(rect())===String(initial),'human handoff')
    await c.call('capture',{window},'not_attached')
    await c.call('use_window',target)
  }
  console.log('PASS MCP handshake, image, ownership, delivery, verification, handoff')
  await c.call('finish')
  await until(()=>String(rect())===String(initial),'return')
  await c.disconnect()
  for (const how of ['cancel','eof','crash']) {
    const s=await connect()
    await s.call('start',{mode})
    const snap=await s.call('use_window',target)
    if(how==='cancel'){
      const downs=state().downs
      s.send({id:'gesture',method:'tools/call',params:{name:'act',arguments:{
        window, revision:snap.revision,action:'drag',path:'M50 162 '+ 'L355 170 L50 162 '.repeat(6)
      }}})
      await until(()=>state().downs>downs,'held gesture')
      s.send({method:'notifications/cancelled',params:{requestId:'gesture',reason:'test'}})
      await s.request('ping',{})
      await until(()=>state().downs===state().ups,'released gesture')
      await until(()=>!status().running && status().ok,'cancel cleanup',18)
    }
    await s.disconnect(how==='crash')
    await until(()=>String(rect())===String(initial),'return after '+how)
    await until(()=>status().ok && !status().running,'idle after '+how,18)
    console.log('PASS '+how+' restores this session')
  }
}finally{
  for(const c of clients) if(c.exitCode===null && !c.killed) c.kill()
  writeFileSync(join(folder,'close'),'done')
}
