// An isolated Codex app-server check. No turn/start or model calls.
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import assert from 'node:assert/strict'
import { join, resolve } from 'node:path'

const home = resolve(process.argv[2])
const p = spawn(process.argv[3] || 'codex.exe',['app-server','--listen','stdio://'], {
  cwd: home, windowsHide:true, stdio:['pipe','pipe','pipe'],
  env: {...process.env, HOME:home, USERPROFILE:home, CODEX_HOME:join(home,'.codex')}
})
let sequence=0
const pending=new Map()
const timer=setTimeout(()=>p.kill(),60000)
const send=(m)=>p.stdin.write(JSON.stringify(m)+'\n')
createInterface({input:p.stdout}).on('line',line=>{
  const msg=JSON.parse(line)
  if (msg.method) {
    if(msg.id!==undefined) send({id:msg.id,error:{code:-32601,message:'No interactive actions'}})
    return
  }
  const done=pending.get(msg.id)
  if(done){pending.delete(msg.id);done(msg)}
})
p.stderr.resume()
function call(method,params){
  const id=++sequence
  return new Promise((ok,fail)=>{
    pending.set(id,m=>m.error ? fail(Error(m.error.message)) : ok(m.result))
    send({id,method,params})
  })
}
try{
  await call('initialize',{clientInfo:{name:'litecua_compat',version:'0.1.0'},capabilities:{experimentalApi:true}})
  send({method:'initialized'})
  const data=await call('skills/list',{cwds:[home],forceReload:true})
  const skills=data.data.flatMap(s=>s.skills).filter(s=>s.name==='litecua')
  console.log('skills',skills.length)
  assert.ok(skills.some(s=>s.enabled))
  const {thread}=await call('thread/start',{cwd:home,ephemeral:true,approvalPolicy:'never'})
  const list=await call('mcpServerStatus/list',{threadId:thread.id,serverName:'litecua'})
  const tools=Object.keys(list.data.find(x=>x.name==='litecua')?.tools??{})
  console.log('tools',tools.join(','))
  assert.ok(tools.includes('capture'))
  const response=await call('mcpServer/tool/call',{threadId:thread.id,server:'litecua',tool:'status',arguments:{}})
  const status=JSON.parse(response.content[0].text)
  assert.equal(status.ok,true)
  console.log('PASS Codex app-server → LiteCUA',status.version)
}finally{
  clearTimeout(timer)
  p.stdin.end()
  setTimeout(()=>p.kill(),1200).unref()
}
