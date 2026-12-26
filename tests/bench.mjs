// Whole-task benchmark on a local test page: time, tool calls, images, cost and result.
//
//   node tests/bench.mjs                      scripted run, no model and no cost
//   node tests/bench.mjs --agent claude       real model runs, billed to that client
//   Options: --exe PATH (repeat to compare builds)  --model NAME  --runs N  --task NAME
//            --scripts (offer act_script)  --here (stay on the main screen)
import { spawn, execFileSync } from 'node:child_process'
import { createServer } from 'node:http'
import { createInterface } from 'node:readline'
import { appendFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const args = process.argv.slice(2)
const all = (name) => args.flatMap((a, i) => (a === name ? [args[i + 1]] : []))
const one = (name, other) => all(name).at(-1) ?? other
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

// Between the client and LiteCUA. It only counts what passes through.
if (args[0] === '--proxy') {
  const [, log, exe, ...rest] = args
  const p = spawn(exe, rest, { stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true })
  createInterface({ input: process.stdin }).on('line', (l) => {
    const m = JSON.parse(l)
    if (m.method === 'tools/call') appendFileSync(log, JSON.stringify({ call: m.params.name }) + '\n')
    p.stdin.write(l + '\n')
  }).on('close', () => p.stdin.end())
  createInterface({ input: p.stdout }).on('line', (l) => {
    const n = l.split('"type":"image"').length - 1
    if (n) appendFileSync(log, JSON.stringify({ images: n }) + '\n')
    process.stdout.write(l + '\n')
  })
  p.on('exit', (c) => process.exit(c ?? 1))
} else await main()

async function main() {
  const TITLE = 'LiteCUA bench'
  const amounts = [40, 180, 95, 130, 60, 210, 101, 99]
  const tasks = {
    form: {
      prompt: 'Register the customer Ada Lovelace with the email ada@example.com and the plan "Team", then submit the form. The button takes a moment to become available.',
      html: `<h1>New customer</h1><p><input id=name aria-label="Full name" placeholder="Full name"><p><input id=mail aria-label="Email" placeholder="Email">
        <p><label><input type=radio name=plan value=solo>Solo</label> <label><input type=radio name=plan value=team>Team</label><p><button id=go disabled>Submit</button>`,
      js: `const f=()=>{const ok=$('name').value&&$('mail').value&&document.querySelector('[name=plan]:checked');clearTimeout(window.t);if(ok)window.t=setTimeout(()=>$('go').disabled=false,700)};
        document.addEventListener('input',f);$('go').onclick=()=>{save({name:$('name').value,mail:$('mail').value,plan:document.querySelector('[name=plan]:checked').value});$('go').textContent='Submitted'}`,
      pass: (s) => s.name === 'Ada Lovelace' && s.mail === 'ada@example.com' && s.plan === 'team' && s.saves === 1,
      steps: [
        { action: 'type', label: 'Full name', text: 'Ada Lovelace' },
        { action: 'type', label: 'Email', text: 'ada@example.com' },
        { action: 'click', label: 'Team', role: 'RadioButton' },
        { action: 'invoke', label: 'Submit' },
        { action: 'wait', label: 'Submitted' },
      ],
    },
    late: {
      prompt: 'Open the report menu, choose "Archive", and confirm. Do not delete anything. Each part of the page loads slowly.',
      html: '<h1>Report</h1><button id=menu>Report menu</button><div id=box></div>',
      js: `$('menu').onclick=()=>setTimeout(()=>{$('box').innerHTML='<p><button id=del>Delete</button> <button id=arc>Archive</button>';
        $('del').onclick=()=>save({did:'deleted'});$('arc').onclick=()=>{$('box').textContent='Working';setTimeout(()=>{$('box').innerHTML='<p>Archive this report?<p><button id=yes>Confirm</button>';
        $('yes').onclick=()=>{save({did:'archived'});$('box').textContent='Report archived'}},900)}},800)`,
      pass: (s) => s.did === 'archived' && s.saves === 1,
      steps: [
        { action: 'invoke', label: 'Report menu' },
        { action: 'invoke', label: 'Archive' },
        { action: 'invoke', label: 'Confirm' },
        { action: 'wait', label: 'Report archived' },
      ],
    },
    table: {
      prompt: 'Tick every invoice whose amount is over 100, leave the others alone, then press "Approve ticked".',
      html: '<h1>Invoices</h1>' + amounts.map((a, i) => `<p><label><input type=checkbox id=i${i}>Invoice ${i + 1}, amount ${a}</label>`).join('') + '<p><button id=ok>Approve ticked</button>',
      js: `$('ok').onclick=()=>{save({ticked:[...document.querySelectorAll('input')].flatMap((x,i)=>x.checked?[i]:[])});$('ok').textContent='Approved'}`,
      pass: (s) => JSON.stringify(s.ticked) === JSON.stringify(amounts.flatMap((a, i) => (a > 100 ? [i] : []))) && s.saves === 1,
      steps: [
        ...amounts.flatMap((a, i) => (a > 100 ? [{ action: 'click', label: `Invoice ${i + 1}, amount ${a}`, role: 'CheckBox' }] : [])),
        { action: 'invoke', label: 'Approve ticked' },
        { action: 'wait', label: 'Approved' },
      ],
    },
  }

  const agent = one('--agent')
  const model = one('--model')
  const runs = Number(one('--runs', 1))
  const exes = (all('--exe').length ? all('--exe') : ['dist/LiteCUA.exe']).map((p) => resolve(p))
  const chosen = one('--task') ? [one('--task')] : Object.keys(tasks)
  if (agent && !['claude', 'codex'].includes(agent)) throw Error('--agent accepts claude or codex')
  for (const p of exes) if (!existsSync(p)) throw Error(`Build first: ${p} is missing`)
  for (const t of chosen) if (!tasks[t]) throw Error(`Unknown task ${t}`)
  const edge = [process.env['ProgramFiles(x86)'], process.env.ProgramFiles].map((d) => join(d ?? '', 'Microsoft/Edge/Application/msedge.exe')).find(existsSync)
  if (!edge) throw Error('This benchmark needs Microsoft Edge')
  const status = JSON.parse(execFileSync(exes[0], ['status'], { encoding: 'utf8' }))
  if (status.running) throw Error('Another session is using LiteCUA. Try again when it has finished.')

  const dir = mkdtempSync(join(tmpdir(), 'litecua-bench-'))
  let state = {}
  let task
  let turn = 0
  const server = createServer((q, r) => {
    if (q.method === 'POST') {
      let body = ''
      q.on('data', (d) => (body += d)).on('end', () => {
        state = { ...state, ...JSON.parse(body), saves: (state.saves ?? 0) + 1 }
        r.end()
      })
    } else if (q.url === '/turn') r.end(String(turn))
    else {
      r.setHeader('Content-Type', 'text/html; charset=utf-8')
      // The page reloads itself for the next run, so the window stays the same.
      r.end(`<title>${TITLE}</title><style>body{font:18px sans-serif;margin:32px}button,input{font:inherit;padding:6px 12px}</style>${tasks[task]?.html ?? 'Ready'}
        <script>const $=i=>document.getElementById(i);const save=v=>fetch('/',{method:'POST',body:JSON.stringify(v)});${tasks[task]?.js ?? ''}
        ;setInterval(async()=>{if(await(await fetch('/turn')).text()!=='${turn}')location.reload()},200)</script>`)
    }
  })
  await new Promise((r) => server.listen(0, '127.0.0.1', r))
  const url = `http://127.0.0.1:${server.address().port}/`
  spawn(edge, [`--user-data-dir=${join(dir, 'profile')}`, '--no-first-run', '--no-default-browser-check', '--disable-sync', '--new-window', url], { stdio: 'ignore' })

  const rows = []
  try {
    for (let i = 0; !page(exes[0]); i++) {
      if (i > 60) throw Error('The test page did not open')
      await sleep(300)
    }
    for (let run = 0; run < runs; run++) {
      for (const name of chosen) {
        for (const exe of exes) {
          const modes = agent ? [agent] : ['one by one', 'one batch']
          for (const mode of modes) {
            task = name
            state = {}
            turn++
            await sleep(900)
            const log = join(dir, `${turn}.log`)
            writeFileSync(log, '')
            const started = Date.now()
            const extra = agent ? await ask(exe, log) : await scripted(exe, log, mode)
            const ms = Date.now() - started
            await sleep(200)
            const lines = readFileSync(log, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l))
            const row = {
              task: name, build: exes.indexOf(exe) + 1, mode, pass: Boolean(tasks[name].pass(state)), seconds: +(ms / 1000).toFixed(1),
              calls: lines.filter((l) => l.call).length, images: lines.reduce((n, l) => n + (l.images ?? 0), 0), ...extra,
            }
            rows.push(row)
            console.log(JSON.stringify(row))
          }
        }
      }
    }
  } finally {
    server.close()
    server.closeAllConnections()
    // Edge hands over to another process, so find it by its own profile folder.
    const kill = `Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" | ? { $_.CommandLine -like '*${dir.split('\\').at(-1)}*' } | % { Stop-Process -Id $_.ProcessId -Force -EA SilentlyContinue }`
    execFileSync('powershell.exe', ['-NoProfile', '-Command', kill])
    await sleep(500)
    rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 })
  }
  console.table(rows)
  if (rows.some((r) => !r.pass)) process.exitCode = 1

  function page(exe) {
    const v = JSON.parse(execFileSync(exe, ['windows', '--app', 'msedge', '--titles'], { encoding: 'utf8' }))
    return v.windows.find((w) => w.title?.startsWith(TITLE))
  }
  function server_args() {
    return ['mcp', ...(args.includes('--scripts') ? ['--scripts'] : [])]
  }
  // The same tasks without a model. "one by one" looks at the page before every step.
  async function scripted(exe, log, mode) {
    const p = spawn(process.execPath, [fileURLToPath(import.meta.url), '--proxy', log, exe, ...server_args()], { windowsHide: true, stdio: ['pipe', 'pipe', 'inherit'] })
    const waiting = new Map()
    let id = 0
    createInterface({ input: p.stdout }).on('line', (l) => {
      const m = JSON.parse(l)
      waiting.get(m.id)?.(m)
    })
    const rpc = (method, params) => new Promise((r) => {
      waiting.set(++id, r)
      p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n')
    })
    const call = async (name, a = {}) => JSON.parse((await rpc('tools/call', { name, arguments: a })).result.content[0].text)
    try {
      await rpc('initialize', { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'bench', version: '1' } })
      const w = page(exe)
      const here = args.includes('--here')
      await call('start', { mode: here ? 'window' : 'work' })
      let shot = await call('use_window', { window: w.window, pid: w.pid, placement: here ? 'here' : 'work' })
      const batches = mode === 'one batch' ? [tasks[task].steps] : tasks[task].steps.map((s) => [s])
      let failed
      for (const actions of batches) {
        shot = await call('act_sequence', { window: w.window, revision: shot.revision, actions, after: 'auto' })
        if (!shot.ok) { failed = `${shot.code} at step ${shot.failed_step}`; break }
      }
      await call('finish')
      return failed ? { failed } : {}
    } finally {
      p.stdin.end()
    }
  }
  function ask(exe, log) {
    const where = args.includes('--here') ? 'Leave the window where it is.' : 'Use the work screen.'
    const prompt = `Use the litecua tools on the Microsoft Edge window titled "${TITLE}". ${where} ${tasks[task].prompt} Work only in that window. Finish the LiteCUA session when you are done, and reply with one short sentence.`
    const command = process.execPath
    const via = [fileURLToPath(import.meta.url), '--proxy', log, exe, ...server_args()]
    let argv
    if (agent === 'claude') {
      const config = join(dir, 'mcp.json')
      writeFileSync(config, JSON.stringify({ mcpServers: { litecua: { command, args: via } } }))
      argv = ['-p', '--output-format', 'json', '--mcp-config', config, '--strict-mcp-config', '--allowedTools', 'mcp__litecua', ...(model ? ['--model', model] : [])]
    } else {
      argv = ['exec', '--json', '--skip-git-repo-check', '-c', `mcp_servers.litecua.command=${JSON.stringify(command)}`, '-c', `mcp_servers.litecua.args=${JSON.stringify(via)}`, ...(model ? ['-m', model] : []), '-']
    }
    return new Promise((done) => {
      const p = spawn(agent, argv, { cwd: dir, windowsHide: true, stdio: ['pipe', 'pipe', 'inherit'] })
      const timer = setTimeout(() => p.kill(), 300000)
      let out = ''
      p.stdout.on('data', (d) => (out += d))
      p.on('error', (e) => done({ failed: e.message }))
      p.on('close', (code) => {
        clearTimeout(timer)
        const r = { ...(code ? { failed: `exit ${code}` } : {}) }
        try {
          if (agent === 'claude') {
            const v = JSON.parse(out)
            Object.assign(r, { turns: v.num_turns, usd: v.total_cost_usd, tokens_out: v.usage?.output_tokens })
          } else {
            const u = out.split('\n').filter((l) => l.startsWith('{')).map((l) => JSON.parse(l)).filter((l) => l.type === 'turn.completed').at(-1)?.usage
            Object.assign(r, { tokens_in: u?.input_tokens, tokens_out: u?.output_tokens })
          }
        } catch { r.failed ??= 'unreadable client output' }
        done(r)
      })
      p.stdin.end(prompt)
    })
  }
}
