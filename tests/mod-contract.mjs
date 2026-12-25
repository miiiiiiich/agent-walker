import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { parseCard, parseSession, parseSummary } from '../claude-mod/hooks/parse.ts'

// Windows resolves the real profile even with a temporary HOME.
assert.notEqual(process.platform, 'win32', 'Run the isolated CLI test on Linux or macOS')
const home = mkdtempSync(join(tmpdir(), 'agent-walker-mod-'))
const read = (...args) => JSON.parse(execFileSync(process.argv[2], [...args, '--json'], {
  env: { HOME: home, TZ: 'UTC' },
  encoding: 'utf8',
}))

function checkMetrics(parsed) {
  assert.equal(parsed.turns, 2)
  assert.equal(parsed.workingMs, 180_000)
  assert.equal(parsed.cachedShare, 20 / 30)
  assert.equal(parsed.p50Ms, 60_000)
  assert.equal(parsed.p90Ms, 120_000)
  assert.equal(parsed.costUsd, 0.0004)
}

try {
  const cache = join(home, '.cache', 'agent-walker')
  mkdirSync(cache, { recursive: true })
  writeFileSync(join(cache, 'pricing.json'), JSON.stringify({
    _fetched: new Date().toISOString().slice(0, 10),
    _format: 5,
    models: { 'claude-opus-5': { input: 0.00001, output: 0.00002 } },
  }))

  const logs = join(home, '.claude', 'projects', 'example')
  mkdirSync(logs, { recursive: true })
  const start = new Date(Date.now() - 86_400_000).setUTCHours(12, 0, 0, 0)
  const rows = []
  for (const [id, from, to] of [['1', 0, 1], ['2', 2, 4]]) {
    rows.push(
      { type: 'user', uuid: 'u' + id, timestamp: new Date(start + from * 60_000),
        message: { role: 'user', content: 'Review' } },
      { type: 'assistant', uuid: 'a' + id, timestamp: new Date(start + to * 60_000),
        attributionSkill: 'review',
        message: {
          id: 'm' + id, model: 'claude-opus-5',
          usage: { input_tokens: 10, output_tokens: 5, cache_read_input_tokens: 20 },
          content: [{ type: 'tool_use', name: 'Agent', id: 't' + id, input: { subagent_type: 'Explore' } }],
        },
      },
    )
  }
  const lines = rows.map(row => JSON.stringify({ ...row, sessionId: 'example' }))
  writeFileSync(join(logs, 'example.jsonl'), lines.join('\n') + '\n')

  const summary = read('summary')
  const total = parseSummary(summary)
  assert.ok(total, 'The mod rejected summary --json')
  checkMetrics(total)
  assert.equal(total.tokens, 70)
  assert.equal(total.avgParallel, 1)
  assert.ok(parseCard(summary), 'The mod rejected the share card')

  const session = read('session', 'example')
  const current = parseSession(session)
  assert.ok(current, 'The mod rejected session --json')
  checkMetrics(current)
  assert.equal(current.id, 'example')
  assert.equal(current.tokens, 70)
  assert.deepEqual(current.lengthsMs, [60_000, 120_000])
  assert.deepEqual(current.tools, [{ name: 'Agent', calls: 2 }])
  assert.deepEqual(current.subagents, [{ name: 'Explore', calls: 2 }])
  assert.deepEqual(current.skills, ['review'])
  assert.deepEqual(current.models, [{ label: 'Opus 5', share: 1 }])
} finally {
  rmSync(home, { recursive: true, force: true })
}
