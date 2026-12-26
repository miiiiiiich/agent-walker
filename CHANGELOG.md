# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [Unreleased]

## [0.25.0] - 2026-12-26

### Added

- `agent-walker add <name>` counts Claude Code and Codex usage on your other machines too, read over your own ssh.
  `<name>` is what you type after `ssh`. The dashboard reads them again whenever you open it; `agent-walker remove <name>` stops that.
- The first start shows how much of your logs it has read instead of an empty terminal.

### Changed

- Linux builds no longer need the system's glibc, so they also start on Ubuntu 20.04, Debian 11, Amazon Linux 2023, Rocky Linux 9 and Alpine.

### Fixed

- Codex tool names no longer pick up other parts of a command, such as a file name or the `;` of `pwd;`.
  Agent Walker rebuilds the cache on the first run after this update.
- A session log kept in two places no longer counts its Codex turns twice or loses part of its Claude Code usage.

## [0.24.3] - 2026-12-25

### Changed

- `agent-walker session` and the Session tab in Claude Code now show the tokens used, with the cost beside them.
  `session --json` includes the token total too.

## [0.24.2] - 2026-12-22

### Fixed

- Aligned the Weekly summary columns, even when a percentage is missing.

## [0.24.1] - 2026-12-21

### Fixed

- Fixed missing cost estimates for renamed Antigravity models like Gemini Neon.

## [0.24.0] - 2026-12-21

### Added

- The new Weekly tab compares the seven full days ending yesterday with the previous seven.
  See both codenames, compare token usage, work time and estimated API cost, and explore changes by agent, weekday, model and skill.

## [0.23.3] - 2026-12-17

### Changed

- Dashboard reloads and CLI reports are faster with large log histories.
  Agent Walker reuses cached events without copying them and keeps your existing cache.

## [0.23.2] - 2026-12-17

### Fixed

- Relative log paths no longer reuse cached totals from another working directory.
  Agent Walker rebuilds the cache on the first run after this update.
- Linked logs are included when the target file is recent, even if the symlink is old.
- Codex archives under `CODEX_HOME` are included when `sessions` is a symlink.
- Pressing `r` keeps the selected tab when usage changes reorder the tabs.
  If the selected provider disappears, the dashboard switches to Total.
- Narrow terminals show both the missing-log hint and keyboard shortcuts.

### Changed

- The `session` command skips dashboard calculations it does not use.

## [0.23.1] - 2026-12-10

### Fixed

- `--render` and `--share` no longer crash when their output goes to a pipe
  that closes early, such as `| head`.

### Security

- Dependencies are updated past three advisories in serde_json and a
  soundness bug in pin-project-lite.

## [0.23.0] - 2026-11-29

### Added

- `agent-walker badge` prints a badge for your GitHub profile README: your
  codename animal on a black band, linking to agent-walker. Paste the line it
  prints; agent-walker sends nothing, and the image comes from shields.io.

## [0.22.2] - 2026-11-24

### Changed

- Claude Code's calls besides answering you now count: prompt suggestions,
  auto mode's permission checks, titles and the like. They come from Claude
  Code's own session totals, so a heavy user's total rises; docs/claude.md
  lists what they are.
- Codex's tools show the commands Code Mode ran instead of `exec`. Your pace
  shows again on current rollouts.
- Subagent work counts in the session it serves for Codex and Antigravity, as
  it already did for Claude Code, so their session counts drop. Antigravity's
  subagents show under subagents.
- The claude-mem observer's usage counts toward tokens and cost, without
  counting it as sessions or activity.
- A model the price table doesn't list yet shows as unpriced instead of
  borrowing an older version's rate.

### Fixed

- Copilot CLI's per-call usage records and split session logs are read, so a
  session the session store doesn't know no longer shows zero, and a call is
  no longer counted twice across forks, the session store and shutdowns.
- Antigravity no longer counts its model id as input, and reads thinking and
  response output the right way round.
- Codex counts the subagent rollouts its migration rewrote.
- OpenCode reads tools from its new parts table, and no longer counts turns
  without tokens as calls, nor Claude Agent turns that Claude Code already
  counts.
- Fast mode, US-only inference and Codex's priority and ultrafast tiers price
  at their own rates.

## [0.22.1] - 2026-11-09

### Changed

- The mod's session tab has its own layout in the Claude Code apps. Cost,
  working time and turns sit up top, and details wrap instead of being cut.

## [0.22.0] - 2026-11-08

### Added

- `summary` prints your codename and numbers. `--json` gives the same as
  data, with the share card's SVG.
- `session <id>` shows how one session went: turns, tools, subagents, cache.
  It reads every agent's logs from the last 30 days, and takes `--json` too.
- A Claude Code mod shows both in a pane. Install it with
  `/plugin install agent-walker --marketplace miiiiiiich/agent-walker`.

### Changed

- `--json` adds the token total, the 4+ agent share and the codename's art.
  Also tokens per working minute and the codename's colors; nothing is
  removed, so `schema_version` stays 3.

## [0.21.2] - 2026-10-29

### Changed

- The npm package carries the binary instead of downloading it when
  installed. Each platform's binary is its own package
  (`@agent-walker/darwin-arm64` and so on) that npm picks for your machine, so
  nothing runs at install and the binary is covered by npm's integrity check
  and provenance.

## [0.21.1] - 2026-10-27

### Changed

- The cost total adds up the models that have a price. One model missing from
  the price table used to blank the whole total; its tokens are still reported
  as unpriced. `--json` moves to `schema_version` 3: `cost.estimated_usd` is
  the priced sum, with `unpriced_tokens` beside it.

### Fixed

- Gemini 4 Argon is priced. LiteLLM lists it, like a few other Gemini models,
  only under the `gemini/` prefix.
- The longest session stays the same from run to run when two sessions are
  equally long.

## [0.21.0] - 2026-10-27

### Security

- Crafted log records can't crash it or exhaust memory. Out-of-range
  timestamps, FIFOs or device links in log folders, oversized lines, names and
  commands, and hostile SQLite stores are now bounded or skipped.
- Saving the card no longer follows a planted link. Images and caches are
  written to a fresh file and renamed into place; caches are private (0600 in a
  0700 folder).
- The price table is HTTPS-only and validated. Out-of-range rates are dropped
  on fetch and when the stored copy is read.
- `--json` escapes invisible and control characters. C1 controls, bidi,
  zero-width and tag characters in names from logs come out as `\uXXXX`.

### Changed

- The parse cache has a new format and is rebuilt once on the first run.

## [0.20.0] - 2026-10-25

### Added

- Antigravity app (IDE) conversations are read. They count under the same
  provider as the CLI.
- Compressed Codex rollouts and OpenCode 2 sessions are read.

### Changed

- Each model call is priced on its own, so long-context rates apply. Haiku 5.5
  prompts over 100K tokens and GPT prompts over 272K are priced at their
  higher tier.
- Claude turns count only prompts you typed. Work started by notifications or
  scheduled prompts still counts as working time.
- `--json` moves to `schema_version` 2: `cost.reported_usd` and the per-event
  `reported_cost_usd` are gone.

### Removed

- Cursor support. agent-walker reads only the logs your agents write on your
  machine, and Cursor keeps its token counts on cursor.com. The price table is
  now the only network request.

### Fixed

- Codex counts compaction calls, and forked threads no longer recount their
  parent's history, so all-history totals can drop. Subagent threads show
  under SUBAGENTS.
- Antigravity model names and per-row times are recovered after the agy
  update, so its tokens are priced again.
- Copilot counts each call from its session store and no longer counts cache
  writes twice.
- Grok cache writes are priced as cache writes.

## [0.19.1] - 2026-09-24

### Changed

- The npm package now carries provenance, linking each version to the commit
  and CI run that built it.

## [0.19.0] - 2026-09-23

### Changed

- Tokens, working time and cost lead the share card as large numbers with
  per-day rates. The strip below gains the turn count and tokens/min next to
  sessions and the cache share, and the Models panel shows how many models you used.
- The card's footer shows `bunx agent-walker` and the period it covers instead
  of the repository URL.

## [0.18.1] - 2026-09-19

### Changed

- Faster start-up.

### Fixed

- Cursor is auto-detected again, as it was before 0.18.0. `--cursor` is gone.

## [0.18.0] - 2026-09-17

### Changed

- Cursor is opt-in: pass `--cursor` to read its usage.
- The TUI no longer redraws while idle.
- README trimmed to match.

### Removed

- Most command-line flags. `--help` is down to five; logs are read from
  wherever each tool keeps them.

## [0.17.0] - 2026-09-16

### Added

- Experimental `--json` exports summaries and dated events for charts and
  LLMs, with `--days <N>` to widen the window. The schema may still change
  between minor releases.

### Changed

- The parse cache no longer keeps a copy per version; old copies are removed
  on startup.
- The price table is kept on disk and reused for the day, so costs still
  price offline.
- Claude turns carry their session id, so exported turns join to sessions on
  every provider. The parse cache rebuilds once.

### Removed

- `--days` for the TUI, share and render modes: every section reads the same
  30 days.
- The hidden `--snapshot` text output, replaced by `--json`.

## [0.16.0] - 2026-09-14

### Added

- WORKING TIME: how many hours the agent actually worked, not how long the
  session was open. It also shows context read per working minute, your peak
  day, and how fast you answer.
- WORKING TIME says what those hours are made of, model versus tools. A long
  batch wait is time the agent spent asleep, and now reads that way.

### Changed

- COMPLETION is renamed TURN LENGTH, and no longer counts the time you spent
  answering a question mid-turn.
- Sections reorder below the charts, pairing what you compare.
- Claude turns copied into a fork child no longer count twice, and are dated
  by when they ended.

### Fixed

- CONTEXT bars no longer stretch wider than other sections on a wide terminal.

## [0.15.0] - 2026-08-30

### Added

- CONTEXT: where your input-equivalent cost actually goes. Cache re-reads by
  context size, resumes after the cache expired, cold starts and ordinary new
  input all sit on one scale, so "keep going" and "start fresh" compare.
- The share card shows the cached share next to the cost, and the caption fits
  what X allows.

### Changed

- The right column reads CONTEXT, MODES, then COST, SIGNAL. How you drive the
  agent sits above the bookkeeping.

## [0.14.0] - 2026-08-19

### Added

- MODES: how much rope you give the agent, an autonomy mix by permission mode,
  next to the effort mix.
- COMPLETION: how many turns you cut short. Interrupted turns no longer skew
  the duration percentiles.

### Changed

- Share-card text may shift by a sub-pixel, from a new text-rendering stack.

### Fixed

- Cost shows a dash instead of `$0` when pricing is unknown, so an unpriced
  model never reads as free.
- Release tweets no longer cut sentences mid-word.

## [0.13.2] - 2026-08-14

### Added

- MODES on the Claude tab: the reasoning-effort mix, including the turns you
  hand to subagents.

### Changed

- Release notes are written from this changelog instead of installer
  boilerplate, and every release is announced on X automatically.

### Removed

- Intel macOS prebuilt binaries. Apple Silicon remains supported.

## [0.13.1] - 2026-07-30

### Added

- `THIRD_PARTY_NOTICES` carries ccusage's copyright and MIT license, in
  recognition of its prior work on problems agent-walker also addresses (#50).
  It ships in every release archive, the npm package and the cargo source
  package.

## [0.13.0] - 2026-07-29

### Changed

- Every column chart now renders one character per column, and stat bars share
  one shape across sections. Purely visual; no numbers change.

## [0.12.0] - 2026-07-28

### Added

- Grok Build (xAI) support: a new auto-detected tab with per-model token
  splits. Fork copies are deduplicated, and subagent sessions are left to the
  coordinator that already counts them.

## [0.11.0] - 2026-07-28

### Added

- GitHub Copilot CLI support: a new auto-detected tab, with a CREDITS panel
  for daily AI-credit spend. Tokens come from the totals the CLI writes on
  exit, so a session that never exits cleanly shows activity but no tokens
  until it closes.

### Fixed

- Claude advisor calls were billed under their own model but missing from the
  top-level counters, and were silently dropped. They now surface as their own
  usage events.

## [0.10.1] - 2026-07-21

### Fixed

- Codex fork and spawn children replay their parent's history with rewritten
  timestamps, and the replay was counted again — inflating token totals,
  LIMITS samples and the effort mix (#36). Events are now deduplicated by
  content, so a replay contributes nothing.

## [0.10.0] - 2026-07-13

### Changed

- Retuned the top of the codename ladder so it is realistically reachable.
  Lower ranks are unchanged; nobody moves down.

## [0.9.0] - 2026-07-08

### Added

- SKILLS on the Claude tab: token volume per skill. The subtitle carries the
  honest denominator, since most tokens flow outside skills.
- LIMITS on the Codex tab: the daily peak of your plan's rolling window.
  History only, by design — this dashboard looks back, it doesn't monitor.
- MODES on each provider tab: Claude shows how often extended thinking fired,
  Codex shows the reasoning-effort mix.

### Fixed

- Duplicate Claude log lines for the same message merge their metadata instead
  of keeping only one line's fields.
- `codex-auto-review` sessions are priced as the Codex default model instead of
  silently costing nothing.

## [0.8.0] - 2026-07-08

### Changed

- The codename becomes a rank you climb. Rank comes from 30-day token
  throughput alone, and each rank splits into steps with one animal per step,
  so all 24 animals are milestones on a single climb from Ant to Lion.
- The rank is now shown: a pill on the share card, a nameplate under the TUI
  badge, and a line in the caption. The step inside a rank stays hidden — the
  animal is the step.
- Rank colours run from purple at the top down to ink at the bottom, adjusted
  for the dark card. The animal watermark keeps its own colour.
- Provider tabs rank on their own volume instead of inheriting one rank.
- Sharing from the dashboard always exports the Total card, whichever tab is
  open — one canonical card per person.

### Removed

- The orchestration tier from the codename. Parallelism stays on the card and
  dashboard as plain stats.

## [0.7.0] - 2026-06-26

### Added

- `--no-cursor` disables the Cursor collector, the only one that sends a
  credential off your machine.

### Changed

- Model labels are sanitized before they can reach the card or clipboard, so a
  crafted log can't smuggle a repo name or a path onto an artifact meant to
  carry none. Legitimate names survive, including local-model tags and known
  provider namespaces.
- SECURITY.md documents the Cursor cookie egress and lists every provider read.

### Fixed

- The Cursor fetch no longer follows redirects, so the session cookie can only
  ever reach Cursor itself. The token is redacted in debug output.
- A Cursor row with an unreadable or truncated token cell now drops as a parse
  error instead of silently recording zero — degrade to less data, never a
  wrong number.

## [0.6.0] - 2026-06-26

### Added

- Cursor support. Cursor keeps no usage on disk, so reading it reaches the
  network: agent-walker reads your local session token and asks Cursor's own
  dashboard. Nothing is sent unless you are signed in.
- Antigravity token usage, previously activity-only. Each row is self-verified,
  so a future format change degrades to less data rather than wrong numbers.
- Usage events can carry a cost the provider reported, preferred over the
  price table when present.

### Changed

- Any model in the LiteLLM table is priced, Gemini included, so new providers
  cost out with no per-provider code.
- The no-data codename floor renders as Ant.

### Fixed

- Codex archived sessions are now scanned. Archiving moves a session out of the
  live directory, so archived work silently dropped out of the totals.

## [0.5.0] - 2026-06-23

### Added

- OpenCode support. Its local store is auto-detected and read read-only —
  never locking or writing your live database — contributing tokens, models,
  tools, projects, durations and activity.

## [0.4.0] - 2026-06-23

### Changed

- Reworked how the codename's working-style word is chosen, so it lines up
  with how people actually run their agents. Most codenames will change.
- The grid reads as how much you use against how well you orchestrate. The
  tier is the same on every tab; each tab's animal follows that provider's
  volume.
- Only agents you actually use get a tab, ordered by how much you use them.
- Antigravity is auto-detected. It stays activity-only, so it never moves the
  token totals.
- Renamed the "Combined" tab to "Total".

### Removed

- The `--agy` flag, now that Antigravity is detected automatically.

## [0.3.1] - 2026-06-22

### Changed

- Internal codename scoring tweaks. Most people see no change to their earned
  title.

## [0.3.0] - 2026-06-21

### Added

- Windows support, with prebuilt binaries and log discovery under the Windows
  user profile.
- `CODEX_HOME` and `CLAUDE_CONFIG_DIR` are honoured, so relocated agent state
  shows up instead of a blank dashboard.

### Changed

- No part of the codebase reads `HOME` directly anymore. WSL installs keep
  working with their existing paths.

## [0.2.1] - 2026-06-21

### Changed

- Refreshed the README recording so the preview matches the current ladder.

## [0.2.0] - 2026-06-21

First public release, with the codename system and the shareable stats card.

### Added

- A terminal dashboard over your local Claude Code and Codex CLI logs, parsed
  in parallel and cached per file so warm starts only reparse what changed.
- API-equivalent cost windows, cache-aware and priced from the LiteLLM
  database.
- Per-repository tokens, stacked per-model daily bars, an activity grid and an
  hour-of-day profile in your timezone.
- A turn-duration histogram weighted toward the unattended end.
- A shareable codename card you can copy or save. Repository names never
  appear on it.
- Opt-in Antigravity collection via `--agy`, activity only — its logs carry no
  token usage.
- Shell completions and card export via `--share <path>`.
- Dual MIT / Apache-2.0 licensing, distributed via npm with attestations on
  the release binaries.
- A Japanese README, cross-linked with the English one.

## [0.1.0] - 2026-06-20

Initial npm packaging.

[0.25.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.24.3...v0.25.0
[0.24.3]: https://github.com/miiiiiiich/agent-walker/compare/v0.24.2...v0.24.3
[0.24.2]: https://github.com/miiiiiiich/agent-walker/compare/v0.24.1...v0.24.2
[0.24.1]: https://github.com/miiiiiiich/agent-walker/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.23.3...v0.24.0
[0.23.3]: https://github.com/miiiiiiich/agent-walker/compare/v0.23.2...v0.23.3
[0.23.2]: https://github.com/miiiiiiich/agent-walker/compare/v0.23.1...v0.23.2
[0.23.1]: https://github.com/miiiiiiich/agent-walker/compare/v0.23.0...v0.23.1
[0.23.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.22.2...v0.23.0
[0.22.2]: https://github.com/miiiiiiich/agent-walker/compare/v0.22.1...v0.22.2
[0.22.1]: https://github.com/miiiiiiich/agent-walker/compare/v0.22.0...v0.22.1
[0.22.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.21.2...v0.22.0
[0.21.2]: https://github.com/miiiiiiich/agent-walker/compare/v0.21.1...v0.21.2
[0.21.1]: https://github.com/miiiiiiich/agent-walker/compare/v0.21.0...v0.21.1
[0.21.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.19.1...v0.20.0
[0.19.1]: https://github.com/miiiiiiich/agent-walker/compare/v0.19.0...v0.19.1
[0.19.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.18.1...v0.19.0
[0.18.1]: https://github.com/miiiiiiich/agent-walker/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.13.2...v0.14.0
[0.13.2]: https://github.com/miiiiiiich/agent-walker/compare/v0.13.1...v0.13.2
[0.13.1]: https://github.com/miiiiiiich/agent-walker/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/miiiiiiich/agent-walker/compare/v0.10.1...v0.11.0
[0.10.1]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.10.1
[0.10.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.10.0
[0.9.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.9.0
[0.8.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.8.0
[0.7.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.7.0
[0.6.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.6.0
[0.5.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.5.0
[0.4.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.4.0
[0.3.1]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.3.1
[0.3.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.3.0
[0.2.1]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.2.1
[0.2.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.2.0
[0.1.0]: https://github.com/miiiiiiich/agent-walker/releases/tag/v0.1.0
