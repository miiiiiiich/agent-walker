# Security Policy

## Reporting a vulnerability

Please report security issues privately via
[GitHub Security Advisories](https://github.com/miiiiiiich/agent-walker/security/advisories/new)
— do not open a public issue for vulnerabilities.

You can expect an initial response within a week.

## Scope notes

agent-walker reads local log/usage stores written by AI coding agents
(Claude Code, Codex CLI, GitHub Copilot CLI, Grok Build, Antigravity CLI and
app, OpenCode) and renders aggregate statistics. It never reads other apps'
credentials, keychains or browser cookies, and never calls vendor web APIs.

- **Network access.** By default only a fetch of public model-pricing metadata
  from [LiteLLM's pricing database](https://github.com/BerriAI/litellm) — never
  any telemetry, log content, or usage upload. A successful fetch is kept in
  `~/.cache/agent-walker/pricing.json` and reused for the rest of the UTC day;
  a failed one is retried next run.
- **Machines you add.** `agent-walker add <name>` connects to that machine and
  no other, with your own `ssh` and its config; so does opening the screen
  later, until `agent-walker remove <name>`. This release is copied there for
  the length of the visit, reads that machine's Claude Code and Codex logs,
  and is deleted. What comes back is one record per call, tool and turn: times,
  token counts, ids, settings such as effort, and the names of models, tools,
  skills, subagents and project folders. No prompt, answer, command line or
  file content does.
  The records stay in `~/.local/share/agent-walker/machines/`; what a machine
  sends is only ever read as numbers and names. For a machine on another
  platform its build comes from the npm registry and must match the checksum
  published inside the `agent-walker` package.
- Log lines and usage records are treated as untrusted input: malformed data is
  counted and skipped, never executed or evaluated. Numeric aggregation uses
  saturating arithmetic, and model labels are sanitized before they can reach the
  shareable card.
- Release binaries carry GitHub Artifact Attestations (SLSA build provenance);
  verify with `gh attestation verify <file> -R miiiiiiich/agent-walker`.
