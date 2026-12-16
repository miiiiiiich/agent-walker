import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'

import { parseCard, parseSession, parseSummary } from '../claude-mod/hooks/parse.ts'

const read = (...args) => JSON.parse(execFileSync(process.argv[2], [...args, '--json'], {
  env: { ...process.env, AGENT_WALKER_DEMO: '1' },
  encoding: 'utf8',
  maxBuffer: 16 * 1024 * 1024,
}))

const summary = read('summary')
const id = read().providers[0].sessions[0].session_id
const session = read('session', id)

const total = parseSummary(summary)
assert.ok(total, 'The mod rejected summary --json')
assert.equal(total.tokens, summary.total.tokens.total)
assert.ok(parseCard(summary), 'The mod rejected the share card')

const current = parseSession(session)
assert.ok(current, 'The mod rejected session --json')
assert.equal(current.id, id)
assert.deepEqual(current.lengthsMs, session.total.turn_length.lengths_ms)
