// Run with the DeepSeek Harness npm dependencies installed in a local test workspace.
// Point DSH_HOME, HOME and USERPROFILE at an isolated installation.
import assert from 'node:assert/strict'
import { FileSystemSkillProvider } from '@deepseek-ai/dsh-skill-filesystem'
import { Context } from '@deepseek-ai/cordis'
import { McpClientHost } from '@deepseek-ai/dsh-mcp-client'
import { readFileSync } from 'node:fs'
import { parse } from 'yaml'

const [layer] = parse(readFileSync(process.env.DSH_HOME + '/cordis.patch.yml', 'utf8'))
const client = new McpClientHost(new Context())
const ctrl = new AbortController()
try {
  const result = await client.probe(client.validate(layer.insert[0].config,['litecua']))
  assert.ok(result.ok && result.toolNames.includes('act') && result.closeConfirmed)
  const provider = new FileSystemSkillProvider(new Context(), {invalidate:()=>{}, signal:ctrl.signal}, {watch:false})
  const items = await provider.list({cwd:process.cwd()})
  const list = Array.isArray(items) ? items : items.candidates
  assert.ok(list.some(c=>c.name==='litecua'))
  console.log('PASS DSH skill and MCP tools:',result.toolNames.join(', '))
} finally { ctrl.abort() }
