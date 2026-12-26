# agent-walker

[![npm](https://img.shields.io/npm/v/agent-walker)](https://www.npmjs.com/package/agent-walker)
[![downloads](https://img.shields.io/npm/dt/agent-walker)](https://tanstack.com/stats/npm?packageGroups=%5B%7B%22packages%22%3A%5B%7B%22name%22%3A%22agent-walker%22%7D%5D%7D%5D&range=30-days)
[![CI](https://github.com/miiiiiiich/agent-walker/actions/workflows/ci.yml/badge.svg)](https://github.com/miiiiiiich/agent-walker/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![agent-walker](https://img.shields.io/badge/agent--walker-000000?style=for-the-badge&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAxMjggMTI4Ij48cGF0aCBmaWxsPSIjYmE5NGZmIiBkPSJtOTMgNS01IDEtNCAzLTUgNS01IDEwLTkgNi03IDgtOSAxMy0xNSAxNy0yIDYgMCAxIDIgMS0xOCAxOS0zIDQtMSAzIDEyLTcgNTAtMzEgNS00IDUtNyA1LTExLTEgOC01IDgtMTAgMTAtNDYgMjktMTggMjMtMiAzIDQtMSA2LTUgMSAyIDQtMiA4LTggMTQtMTYgMTYtMTAgNSAwIDExIDEyLTEgMi01IDEtMSA0IDItMiA1IDAgMTMgMCA0IDEtMS0yLTEtMS03LTEtNC0yLTYtNy0xLTQgMi00IDktNSA2LTYgOC0xMiAzLTcgMS04IDEtMTYgMi01IDQtMiAxMi0yLTItMy0zLTItOS0zLTYtM3oiLz48L3N2Zz4%3D)](https://github.com/miiiiiiich/agent-walker)

**日本語: [README.ja.md](README.ja.md)**

![agent-walker codename card](docs/card.png)

![agent-walker dashboard](docs/demo.gif)

### Want to know how you use AI, not just how many tokens you burn?

agent-walker reads the logs Claude Code, Codex CLI and friends already leave on your machine, works out every metric it can, and puts them on one screen.
Compare with your friends, share it, have fun! #agent-walker

```sh
bunx agent-walker
# npx agent-walker
```

## What you learn

More than each agent's `status` or `usage` command tells you.

Every section reads the last 30 days. The Weekly tab compares the seven full days ending yesterday with the seven before.

| Question | Section |
|---|---|
| Which days you use it most, and at what hours | ACTIVITY / BY HOUR |
| How the daily burn splits across models | TOKENS PER DAY |
| Which projects, models and settings eat the tokens | PROJECTS / MODELS / MODES |
| Which tools and subagents do the work | TOOLS / SUBAGENTS |
| Which skills the tokens went to (Claude) | SKILLS |
| How many agents you run at once | PARALLEL AGENTS |
| How long you actually let an agent work | TURN LENGTH |
| How many hours the agent worked, and how fast you answer it | WORKING TIME |
| Whether you're wasting context | CONTEXT |
| What it would have cost on the API | COST |
| How close you got to the plan limit (Codex) | LIMITS |
| How many AI credits you spent (Copilot) | CREDITS |
| Your favourite model, best day, peak hour, longest session, streak | SIGNAL |
| How your week compares with the one before | Weekly tab |

## Share

Press `s` and a shareable image lands on your clipboard. Nothing private on it, no project names.

Your rank and animal change with token volume. The colour changes with the hours you work.

## Supported agents

Claude Code / Codex CLI / OpenCode / GitHub Copilot CLI / Grok Build / Antigravity. All auto-detected.

Each one has a page on what is read and how: [Claude Code](docs/claude.md) / [Codex](docs/codex.md) / [OpenCode](docs/opencode.md) / [Copilot](docs/copilot.md) / [Grok](docs/grok.md) / [Antigravity](docs/agy.md)

## More than one machine

```sh
npx agent-walker add <name>
npx agent-walker remove <name>
```

`<name>` is what you type after `ssh`: `mac-mini` for a machine you reach with `ssh mac-mini`.

Claude Code and Codex usage on your home server or second Mac joins the same numbers. It is read again whenever you open the screen.

Nothing to install there. agent-walker goes over your own ssh and brings back usage records, never conversations. Works with Linux and Apple silicon Macs.

## Privacy

agent-walker reads only the logs your agents write on this machine, and sends them nowhere. The only network use is fetching the price table (kept for the day once it lands). If you add another machine, it also connects to that machine over ssh and downloads the agent-walker build to run there.

## Keys

| Key | Action |
|---|---|
| digits | switch tab |
| `r` | reload |
| `s` | copy share image |
| `q` / `Esc` / `Ctrl-C` | quit |

<details>
<summary>Flags</summary>

| Flag | What it does |
|---|---|
| `summary` | print the codename and numbers, and exit; add `--json` for JSON (experimental) |
| `session <id>` | print how one session went, and exit; add `--json` for JSON (experimental) |
| `badge` | generate a static badge for GitHub, and exit |
| `add <name>` | count Claude Code and Codex usage on another machine too |
| `remove <name>` | stop counting that machine |
| `--share <path>` | write the share image to a PNG and exit |
| `--json` | export the summary and dated events as JSON (experimental) |
| `--days <N>` (with `--json` only) | window in days (default 30); TUI stays at 30 |
| `--no-cache` | reread every log |

</details>

## JSON

`--json` writes the same numbers as the TUI, plus the dated events behind them, as one JSON document. Experimental: the schema may change between minor releases.

```sh
agent-walker --json | jq '{schema_version, window, total}'
```

`agent-walker summary --json` writes only what `summary` shows, plus the share card's SVG.

## Inside Claude Code

```
/plugin install agent-walker --marketplace miiiiiiich/agent-walker
```

`/agent-walker` opens a pane; Tab switches to this session.

## Note

Costs are API-equivalent estimates, priced with [LiteLLM](https://github.com/BerriAI/litellm)'s table.

## Acknowledgements

[ccusage](https://github.com/ccusage/ccusage) pioneered local usage tracking for AI coding agents and first identified and solved problems that agent-walker also addresses. See [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES).

Reports from [tokscale](https://github.com/junhoyeo/tokscale), [agentsview](https://github.com/wesm/agentsview), [toktrack](https://github.com/mag123c/toktrack) and ccusage helped track agent log-format changes.

## License

MIT or Apache-2.0, at your option.
