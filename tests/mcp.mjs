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
const feedback = process.argv.includes('--feedback')
const sequence = process.argv.includes('--sequence')
const targeting = process.argv.includes('--targeting')
const nativeInput = process.argv.includes('--native-input')
const pointerModes = process.argv.includes('--pointer-modes')
const flags = [folder]
if (pointerModes) flags.push('--primary','--activatable','--test-mouse')
if (process.argv.includes('--system-dpi')) flags.push('--system-dpi')
if (nativeInput) flags.push('--primary','--activatable','--tree')
if (feedback || sequence || targeting) flags.push('--feedback')
if (!virtual && !feedback) flags.push('--topmost')
const app = smoke ? null : spawn(fixture, flags, { windowsHide: true, stdio: 'ignore' })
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
    if(!error && (['capture','use_window'].includes(name) || args.after || args.image) && !data.frame_unavailable){
      const img=r.content[1]
      assert.equal(img.type,'image')
      const bytes=Buffer.from(img.data,'base64')
      const size=[data.image_region?.width ?? data.width,data.image_region?.height ?? data.height]
      if(img.mimeType==='image/jpeg'){
        // The frame header holds the size. Walk the segments up to it.
        assert.equal(bytes.readUInt16BE(0),0xffd8)
        let at=2
        while(![0xc0,0xc1,0xc2].includes(bytes[at+1])) at+=2+bytes.readUInt16BE(at+2)
        assert.deepEqual([bytes.readUInt16BE(at+7),bytes.readUInt16BE(at+5)],size)
      } else {
        assert.equal(img.mimeType,'image/png')
        assert.equal(bytes.readUInt32BE(0),0x89504e47)
        assert.deepEqual([bytes.readUInt32BE(16),bytes.readUInt32BE(20)],size)
      }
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
async function verifyDisplaySequence(c,window){
  const image=await c.call('capture',{display:'virtual'})
  const client=image.windows.find(w=>w.window===window).client
  const x=client.x+350,y=client.y+270
  const actions=[
    {action:'click',x,y},
    {action:'drag',path:`M ${x} ${y+8} L ${x+45} ${y+18}`},
    {action:'drag',path:`M ${x+5} ${y+32} L ${x+65} ${y+34}`},
    {action:'scroll',x,y,steps:-1}
  ]
  const args={display:'virtual',revision:image.revision,actions,after:'auto'}
  const response=await c.call('act_sequence',args)
  assert.equal(response.completed,4)
  assert.equal(response.frame.scope,'virtual')
  assert.ok(response.revision!==image.revision)
  assert.equal(state().downs,3)
  assert.equal(state().ups,3)
  assert.equal(state().wheel,-1)
  assert.ok(state().maxY<state().height,'drag stayed inside the client at the target DPI')
  await c.call('act_sequence',{...args,after:undefined},'stale_observation')
  console.log('PASS composed work display, independent gestures, final image and stale sequence rejection')
  await c.call('finish')
  await c.disconnect()
}

async function verifySequence(c,window,first) {
  const send=(revision,actions,options={},error=null)=>c.call('act_sequence',{window,revision,actions,...options},error)
  const click={action:'click',x:395,y:288}
  const bad=await send(first.revision,[click,{action:'drag',path:[[1,2],[2,3]]}],{},'invalid_step_type')
  assert.match(bad.error,/SVG string/)
  assert.equal(bad.completed,0)
  const invalid=await send(first.revision,[click,{action:'drag',path:'M1 2'}],{},'invalid_path')
  assert.equal(invalid.completed,0)
  assert.equal(invalid.failed_step,2)
  const outside=await send(first.revision,[{action:'drag',path:'M366 290 L403 290 M400 299 L-5 300'}],{},'outside_window')
  assert.equal(outside.completed,0)
  assert.equal(state().downs,0)
  const mix=await send(first.revision,[click,{action:'scroll',steps:-1,x:397,y:296},{action:'key',key:'F4'},{action:'double_click',x:398,y:286}],{after:'auto'})
  assert.equal(mix.completed,4)
  assert.equal(state().downs,2)
  assert.equal(state().wheel,-1)
  assert.equal(state().navigationUps,1)
  assert.equal(state().doubleClicks,1)
  assert.ok(mix.revision && mix.wait.matched)
  await send(first.revision,[click],{},'stale_observation')
  const steps=Array.from({length:6},(_,i)=>({action:'drag',path:'M 368 '+(290+i*5)+' L 433 '+(290+i*5)}))
  const before=state().ups
  const beforeDown=state().downs
  const begin=performance.now()
  let revision=mix.revision
  for (const step of steps) {
    await c.call('act',{window,revision,...step})
    revision=(await c.call('observe',{window})).revision
  }
  const single=performance.now()
  const group=await send(revision,steps)
  const end=performance.now()
  assert.equal(group.completed,steps.length)
  await until(()=>state().ups===before+steps.length*2,'paired drags')
  assert.equal(state().downs-beforeDown,state().ups-before)
  const next=await c.call('observe',{window})
  const two=await send(next.revision,[{action:'drag',path:'M368 290 Q385 288 398 290 M410 307 L433 307 M433 307'}])
  assert.equal(two.results[0].completed_subpaths,2)
  await until(()=>state().ups===before+steps.length*2+2,'two disjoint drags, empty trailing move')
  assert.equal(state().downs-beforeDown,state().ups-before)
  console.log('PASS disjoint SVG paths, empty terminal move and preflight of all subpaths')
  console.log('PASS mixed inputs and six drags, single+observe '+Math.round(single-begin)+' ms, sequence '+Math.round(end-single)+' ms')
  let ui=await c.call('inspect',{window,labels:true,image:true})
  const field=name=>ui.fields.find(f=>f.label===name).field
  const form=await send(ui.revision,[{action:'type',field:field('ProbeField'),text:'alpha'},{action:'toggle',field:field('Options'),value:'on'},{action:'type',field:field('Second'),text:'beta'}],{after:'auto'})
  assert.equal(form.effect,'verified')
  assert.equal(state().edit,'alpha')
  ui=await c.call('inspect',{window,labels:true})
  assert.equal((await c.call('read',{window,field:field('Second'),revision:ui.revision})).text,'beta')
  const shifted=state().downs
  const pending=send(ui.revision,[click,{...click,delay_ms:550}],{},'target_changed')
  await until(()=>state().downs===shifted+1,'first click')
  writeFileSync(join(folder,'shift'),'once')
  const stopped=await pending
  assert.equal(stopped.completed,1)
  assert.equal(stopped.failed_step,2)
  assert.equal(state().downs,shifted+1)
  ui=await c.call('inspect',{window,labels:true})
  const popup=await send(ui.revision,[{action:'invoke',field:field('Dialog')},click],{after:'auto'},'windows_changed')
  assert.equal(popup.completed,1)
  assert.equal(popup.failed_step_attempted,false)
  assert.ok(popup.wait.appeared.length)
  assert.ok(popup.appeared_windows.some(w=>w.pid===app.pid && w.owner_window===window && !w.attached))
  assert.equal(popup.frame.target.window,window)
  assert.equal(state().downs,shifted+1)
  console.log('PASS UIA, moved window, popup interruption, partial progress')
  await c.call('finish')
  await c.disconnect()
}

async function verifyClickedFields(c,window){
  const inspect=()=>c.call('inspect',{window,labels:true})
  const ui=await inspect()
  function click(name){
    const b=ui.fields.find(f=>f.label===name).bounds
    return {action:'click',x:b.x+8,y:b.y+8}
  }
  const first=click('ProbeField'),second=click('Second')
  const actions=[first,{action:'type',text:'箱号42'},second,{action:'type',via:'message',text:'3'}]
  const delivered=await c.call('act_sequence',{window,revision:ui.revision,actions,after:'auto'})
  assert.equal(delivered.completed,4)
  assert.equal(delivered.results[1].effect,'verified')
  assert.equal(delivered.results[3].effect,'verified')
  const current=await inspect()
  for(const [name,text] of [['ProbeField','箱号42'],['Second','3']]){
    const field=current.fields.find(f=>f.label===name).field
    const read=await c.call('read',{window,revision:current.revision,field})
    assert.equal(read.text,text)
  }
  const stopped=await c.call('act_sequence',{window,revision:current.revision,
    actions:[first,{action:'type',text:'overwrite'},{action:'click',x:392,y:32}]},'occupied_field')
  assert.equal(stopped.completed,1)
  assert.equal(stopped.failed_step_attempted,false)
  assert.equal(state().clicks,0)
  assert.equal(state().edit,'箱号42')
  await c.call('finish')
  await c.disconnect()
  console.log('PASS native click/type sequence, verified readback and occupied field interruption')
}

async function verifyFeedback(c,window) {
  const inspect=()=>c.call('inspect',{window,labels:true})
  let ui=await inspect()
  const field=name=>ui.fields.find(f=>f.label===name)?.field
  const action=(action,props,error)=>c.call('act',{action,window,revision:ui.revision,...props},error)
  const a=field('ProbeField'), b=field('Second')
  assert.ok(a && b, JSON.stringify(ui.fields))
  await action('fill',{entries:[{field:a,text:'a'},{field:a,text:'b'}]},'invalid_entries')
  assert.equal(state().edit,'')
  ui=await inspect()
  const filled=await action('fill',{entries:[{field:field('ProbeField'),text:'first'},{field:field('Second'),text:'next'}],after:'auto'})
  assert.equal(filled.effect,'verified')
  assert.equal(filled.wait.matched,true)
  assert.equal(state().edit,'first')
  await action('key',{key:'F4'},'stale_observation')
  ui=await inspect()
  const read=await c.call('read',{window,revision:ui.revision,field:field('Second')})
  assert.equal(read.text,'next')
  const toggled=await action('toggle',{field:field('Options'),value:'on',after:'changed',crop:true})
  assert.ok(toggled.wait.matched && toggled.effect==='verified', JSON.stringify(toggled))
  const box=toggled.image_region
  assert.ok(box.x>=0 && box.y>=0 && box.x+box.width<=toggled.frame.width && box.y+box.height<=toggled.frame.height)
  assert.ok(box.width*box.height < toggled.frame.width*toggled.frame.height, JSON.stringify(toggled))
  const returned=await c.call('act',{window,revision:toggled.revision,action:'key',key:'F4',after:'element_enabled',label:'Second'})
  assert.ok(returned.wait.matched)
  const timeout=await c.call('capture',{window,after:'element_appeared',label:'No such control',timeout_ms:180})
  assert.equal(timeout.wait.matched,false)
  writeFileSync(join(folder,'slow-uia'),'once')
  const slow=await c.call('capture',{window,after:'element_enabled',label:'Second',timeout_ms:150})
  assert.equal(slow.wait.error,'uia_timeout')
  assert.ok(slow.revision && !slow.wait.matched)
  ui=await inspect()
  if(field('Volume')){
    const range=await action('range',{field:field('Volume'),value:'4',after:'stable'})
    assert.equal(range.effect,'verified')
    ui=await inspect()
  }
  const appeared=await action('invoke',{field:field('Dialog'),after:'window_appeared'})
  assert.ok(appeared.wait.matched && appeared.wait.appeared.length>0)
  await c.call('finish')
  await c.disconnect()
  console.log('PASS verified fill, preflight, field read, toggle, changed crop, revision, element wait, UIA timeout fallback and popup')
}

if(smoke){
  const cli=(...args)=>JSON.parse(execFileSync(exe,args,{encoding:'utf8',windowsHide:true}))
  const file=join(folder,'本机 请求.json')
  writeFileSync(file,'\ufeff'+JSON.stringify({command:'status'}))
  assert.equal(cli('request',file).running,false)
  assert.equal(cli('request','--file',file).running,false)
  assert.deepEqual(cli('help','request'),cli('request','--help'))
  assert.deepEqual(cli('windows','--app','NonexistentTestApp-202612','--titles','true').windows,[])
  console.log('PASS CLI request files, UTF-8 BOM, help and explicit boolean flags')
  const client=await connect()
  try{
    const s=await client.call('status')
    assert.equal(s.running,false)
    await client.call('capture',{window:1},'not_started')
    console.log('PASS MCP initialize, discovery, status and structured error')
  }finally{await client.disconnect()}
}else await runFixture()

async function runFixture(){
  try{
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
    if(pointerModes){
      assert.equal(first.target.foreground,true,'foreground test requires the blank fixture to be active')
      const point={x:260,y:206}
      const drag={action:'drag',path:'M 60 159 L 260 206'}
      const run=async(step,error=null)=>{
        const {revision}=await c.call('observe',{window})
        return c.call('act',{window,revision,via:'foreground',...step},error)
      }
      for (const step of [{action:'click',...point},{action:'scroll',...point,steps:-1},drag]){
        const result=await run(step)
        console.log(step.action, result.pointer_recovery)
        assert.equal(result.pointer_recovery,'restored')
        await until(()=>state().atOrigin,'independent pointer returns',5)
      }
      const shared=await c.call('start',{mode,pointer:'shared'})
      assert.equal(shared.pointer_mode,'shared')
      const result=await run(drag)
      assert.equal(result.pointer_recovery,'shared')
      await until(()=>state().atEndpoint,'shared endpoint',5)
      const obs=await c.call('observe',{window})
      await c.call('act',{action:'click',window,revision:obs.revision,x:100,y:160})
      assert.ok(state().atEndpoint,'shared background click leaves physical pointer in place')
      await c.call('start',{mode,pointer:'independent'})
      writeFileSync(join(folder,'intervene'),'once')
      const {revision}=await c.call('observe',{window})
      const rpc=await c.request('tools/call',{name:'act',arguments:{window,revision,via:'foreground',...drag}})
      const stopped=JSON.parse(rpc.content[0].text)
      assert.ok(['target_changed','pointer_changed'].includes(stopped.code),JSON.stringify(stopped))
      await until(()=>state().atTakeover && state().ups===state().downs,'takeover and balanced buttons',8)
      console.log('PASS shared endpoint, background click, physical interference abort and no snap-back')
      await c.call('finish')
      await c.disconnect()
      return
    }
    if(nativeInput){
      const ui=await c.call('inspect',{window,tree:true,labels:true,image:true})
      assert.ok(ui.tree.nodes.some(n=>n.role==='Text' && n.label==='Static sample'))
      assert.ok(ui.tree.nodes.some(n=>n.field>0 && n.label==='ProbeField'))
      const marker=await c.call('act',{window,revision:ui.revision,action:'cursor',x:90,y:185})
      assert.equal(marker.screen_x,ui.target.client.x+90)
      const hovered=await c.call('act',{window,revision:ui.revision,action:'hover',x:90,y:185,after:'auto'})
      assert.equal(hovered.route,'window_message')
      assert.equal(state().downs,0)
      const typing={window,action:'type',via:'foreground',text:'native-input',revision:hovered.revision}
      if(!hovered.frame.target.foreground){
        await c.call('act',typing,'not_foreground')
        assert.equal(state().edit,'')
        console.log('PASS tree, cursor, hover and refusal on inactive test window')
      }else{
        const typed=await c.call('act',{...typing,after:'auto'})
        assert.equal(state().edit,'native-input')
        const result=await c.call('act_sequence',{window,revision:typed.revision,actions:[
          {action:'key',key:'Ctrl+A',via:'foreground'},
          {action:'type',text:'verified',via:'foreground'}
        ]})
        assert.equal(result.completed,2)
        assert.equal(state().edit,'verified')
        console.log('PASS tree, cursor, hover, foreground typing and Ctrl+A on the focused test editor')
      }
      await c.call('finish')
      await c.disconnect()
      return
    }
    if(targeting){
      await verifyClickedFields(c,window)
      return
    }
    if(sequence && virtual){
      await verifyDisplaySequence(c,window)
      await until(()=>String(rect())===String(initial),'return after display sequence')
      return
    }
    if(sequence){
      await verifySequence(c,window,first)
      return
    }
    if(feedback){
      await verifyFeedback(c,window)
      return
    }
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
    for (const how of ['cancel','cancel_sequence','eof','crash']) {
      const s=await connect()
      await s.call('start',{mode})
      const snap=await s.call('use_window',target)
      if(how==='cancel' || how==='cancel_sequence'){
        const downs=state().downs
        const drag={action:'drag',path:'M50 162 '+ 'L355 170 L50 162 '.repeat(6)}
        const args={window, revision:snap.revision}
        const params=how==='cancel'
          ? {name:'act',arguments:{...args,...drag}}
          : {name:'act_sequence',arguments:{...args,actions:[drag,{action:'click',x:95,y:150}]}}
        s.send({id:'gesture',method:'tools/call',params})
        await until(()=>state().downs>downs,'held gesture')
        s.send({method:'notifications/cancelled',params:{requestId:'gesture',reason:'test'}})
        await s.request('ping',{})
        await until(()=>state().downs===state().ups,'released gesture')
        await until(()=>!status().running && status().ok,'cancel cleanup',18)
        assert.equal(state().downs,downs+1)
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
}
