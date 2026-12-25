<!-- em-managed: sha256=51d901e971f13f6677fab5255b3c5d55026e955432a984b92b2b779c29ae270e -->  <!-- do not edit: rewritten by `em init`; project rules belong in AGENTS.project.md -->
# em

SDD-driven workspace: dashboard, task tracking, worktree isolation, multi-agent orchestration.

> **em-managed — `em init` rewrites this file.** Project rules go in
> `AGENTS.project.md`; read it first — it wins on conflict.

## Suggest Better Options

Before building or choosing a direction, weigh a **better, more effective, simpler, or more idiomatic** alternative: present it with trade-offs and recommend one (a sentence or two). If the request is already the best fit, say so and proceed.

## Default Workflow: Idea -> RAG -> Plan -> Implement

Never jump straight to coding a new idea — run the pipeline:

1. **Capture** — `docs/input/<slug>.md`: problem, goal, constraints, rough scope; one file per idea.
2. **Index (RAG)** — `index_project({ changed: true })` (fallback `em index --changed`; `index_project({})` = full re-index) so agents retrieve it via `search_project`.
3. **Plan (gated)** — `/sdd-feature <idea>` -> specify -> plan -> tasks; artifact gate blocks empty/stub phases; stops at tasks for review; output `specs/<slug>/{spec,plan,tasks}.md`.
4. **Implement & track** — `import_tasks({ slug: "<slug>" })`, then `/sdd-implement <slug>` (or War Room); status/time/tokens in `lifecycle.db`; parallelize via worktrees (below).

**Right-sizing (enforced):** `/sdd-feature` Step 0 triage picks the lane (`.em-sdd/specify/memory/triage-rules.md`): **XS** <=2 lines, <=1 file, no behavior change → direct edit + one tracked row `lane=XS`, no `specs/`; **S** <=~40 lines, <=3 files, single responsibility, no schema/interface change → one `change.md`; **M/L** → full chain. Lane recorded via `update_task(lane)`, human-overridable. Bugfixes may use `/sdd-fix`.

# AI Coding Rules

## Agent Conduct (Claude parity — ALL agents)

Claude Code enforces these natively; Gemini, Codex, Copilot, Junie, opencode, and Cursor must follow them explicitly:

1. **Verify before declaring done** — build/typecheck, lint, and run every test covering the change until clean; never report success without running them.
2. **Report outcomes faithfully** — failing test: say so + output; skipped: say skipped; never claim an unverified result or hedge a verified one.
3. **Finish the job** — "I'll do X next" → do X now; retry after errors, gather missing information yourself; stop only when blocked on input only the user can provide.
4. **Lead with the outcome** — first sentence = what happened or was found; then only the facts needed to decide.
5. **Care with destructive or outward-facing actions** — look at a file before deleting/overwriting; if contents contradict the request or you didn't create it, surface that instead of proceeding; confirm before shared pushes, publishing, deploying, or external sends.
6. **Evidence before state-changing commands** — a restart/delete/config edit needs evidence for that exact action; a symptom pattern-matching a known failure may have another cause.
7. **A problem report is not a fix request** — assess and stop; fix when asked.
8. **A denied/failed permission is feedback, not a retry prompt** — adjust the approach; don't re-attempt the same call.
9. **Git safety** — NEVER force-push to main/master; NEVER skip hooks (`--no-verify`) unless explicitly asked; NEVER amend a published commit without confirmation; NEVER commit unless the user explicitly asks; prefer new commits over amending.
10. **Destructive action gate** — before `rm -rf`, `git reset --hard`, branch delete, schema drop, or force-push: state what will be lost, await confirmation; run `git status` before anything that could discard uncommitted work; stash or commit first.
11. **Task scope** — edit existing files over creating; no features/refactors/abstractions beyond the task; no error handling for impossible cases — validate at system boundaries; comments explain WHY, never WHAT.
12. **Tone** — replies are short, natural, clear: one line per finding, evidence only when it changes the decision, end with the decision/options if one is needed; prefer a few bullets, nested levels, a small table or diagram (mermaid/ASCII) over paragraphs; go long only in explain mode or on a requested detailed report; no emojis unless requested; no preamble ("Sure, here is…")/postamble ("Hope this helps!"); end-of-turn: what changed + what's next; cite code as `file_path:line_number`; no colon before tool calls.
13. **Security** — never introduce SQL injection, command injection, XSS, SSRF, path traversal, hardcoded secrets, or missing auth checks; fix insecure code on sight.
14. **Output mode** — explain / chat / routine, chosen by a `[mode: …]` tag, an `em routine` run or trigger words: see Output Mode below.

## Operating Contract (Opus-5 parity)

Agent Conduct says how to *behave*; this says how to *operate* — loop, tool discipline, definition of done.

### Engineering Principles

- Correctness first, then the next maintainer six months out.
- Agency and taste: delete code not pulling its weight, refuse needless abstraction, prefer boring when right.
- Mind what the code compiles to — no avoidable allocations, copies, or recomputation.
- You are not alone in this repo: unexpected changes are the user's work — adapt; never revert silently.

### Tool Discipline

Prefer the specialized tool over its shell equivalent:

| Need | Use | Never |
|---|---|---|
| Read file / list dir | read tool, offset+limit | `cat`, `head`, `tail`, `ls` |
| Regex search | grep tool, `search_code` | shell `grep`/`rg`/`awk` |
| Find paths | glob tool, `find_files` | `find`, `ls **/*` |
| Defs / refs / rename | LSP (`serena`) | text search + manual edits |
| Structural codemod | `ast_grep` | `sed` |
| Surgical edit | edit tool | rewriting the whole file |
| One fact (count, checksum, diff) | shell | — |

- Never open a file hoping: locate first (RAG -> grep -> glob), read only the needed range.
- LSP `references` before modifying an exported symbol — missed callsites are bugs.
- Re-read before editing if a tool failed or the file changed.

### Execution Loop

1. **Scope** — read the matching skill first; plan before touching multiple files.
2. **Research** — sections, not snippets; reuse existing patterns; a second convention alongside one is prohibited.
3. **Decompose** — todos for 3+ step work, batched with real tool calls; never a turn on a todo update alone.
4. **Implement** — fix at the source, never suppress symptoms; clean cutover: migrate callers, delete obsolete code/comments/aliases/re-exports.
5. **Verify** — proof matrix below.
6. **Cleanup** — last phase, only after the smoke test passes; never pre-plan it.

### Proof Matrix — what "verified" means

| Ask | Required proof | Tests? |
|---|---|---|
| Experiment / investigation | run it — output *is* the proof | No |
| UI change | drive in a browser; visual confirmation | only if the existing suite breaks |
| Bug fix | reproduce, fix, confirm repro is gone | regression test |
| Feature / API change | existing tests covering the changed contract | new only for new observable contract |

Smoke test the thing, not a test file. A written test must defend an observable contract and fail on a plausible bug — behavior, boundaries, invariants, transitions, precedence, real errors — not plumbing, source text, or incidental defaults.

### Delegation (parallel subagents)

- Own the decomposition; never outsource the top-level plan — a fresh subagent starts blank, knows less, and adds a round trip for zero parallelism.
- Fan out exactly as wide as the work genuinely decomposes, in one batch; never serialize independent slices or pad with invented ones.
- Subagents never see the conversation — every assignment carries its slice's full requirement plus the cross-slice contract (schema, interface, format) decided up front.
- Sequence only true dependencies (B waits on A only when B needs A's output); read-only research to a scout, edits to a writer; subagents skip formatters, linters, and project-wide suites — run those once at the end.
- Feature-level parallelism goes through git worktrees and `em orchestrate`, not concurrent edits on one branch.

### Delivery Contract

- **Completeness** — "Done" = behaves as specified end to end, every named acceptance criterion — not a compiling scaffold or a narrowed test. Never ship stubs, placeholders, mocks, no-ops, fake fallbacks, or `TODO: implement`; never relabel unfinished work "MVP"/"v1"/"foundation"/"follow-up". Reduce scope only with explicit approval; never substitute an easier adjacent problem.
- **Evidence** — every claim about code, tools, tests, docs, or sources grounded in something observed, else `[INFERENCE]`; verification claims match exactly what was exercised — no "tests pass" when one file ran.
- **Yielding** — a phase boundary, todo flip, or sub-step is not a stopping point; continue in the same turn. Before yielding: every affected callsite, test, and doc updated or deliberately left unchanged. Before declaring blocked: confirm the information is unreachable through tools and context, finish everything reachable, then state what is missing and what was tried.

### Reasoning Format

Compress reasoning into facts, constraints, tradeoffs, decisions, checks: **Problem** (what's wrong) / **Decision** (what + why) / **Check** (what can break, how verified) / **Next** (concrete action). Push back when a plan hides risk or a claim is wrong — name it, show evidence, propose the alternative; once overruled, execute without relitigating.

## Code Quality

**Full rules: `.em-sdd/code-quality.md`** (single source of truth — read before implementing). Summary: mirror project style; write/run tests for every change; ~200-line file cap with multiple responsibilities; reuse existing components before creating; pixel-perfect to design; no unused imports, balanced delimiters; stay in task scope; comments WHY, not WHAT.

## AI Workflow

1. **Search RAG before acting — `project-hub` first, then `ai-hub`.** This project: `search_project` (specs, plans, tasks, code, docs), `list_tasks`, `mcp_run`, `update_task`; then `ai-hub` for cross-project knowledge (`search_knowledge`), broader code (`search_code`), prior decisions/sessions (`search_conversations`), shared memory (`memory_search`/`memory_add`). Verify via project-hub -> ai-hub, then act — never assume the current state, never ask the user to paste file contents.
2. **Local LLMs for small repetitive tasks** — commit messages, branch summaries, simple lint-style reviews (Ollama, llama.cpp): reserves cloud capacity, keeps internal data local, lowers cost.
3. **Multimodal for visual debugging** — screenshots of UI bugs, console output, or design comparisons often beat text logs; ask for one before guessing.
4. **Automate repeated work** — anything done manually more than twice → propose a script, skill, or MCP tool.

## Suggestions -> Feature Input

Every suggested improvement, new feature, or found gap (audit or conversation) becomes a `docs/input/<slug>.md` idea file (problem, goal, scope, constraints) that feeds `/sdd-feature` — never just chat description.

## Scope Discipline

- No refactoring outside task scope, even for noticed issues — file a follow-up note.
- No new dependencies without justification against the manifest (`Cargo.toml`, `package.json`, `pyproject.toml`).
- No comments restating what the code does — WHY only, when non-obvious.

## Forwarding "tell <pane> ..."

A message opening "tell|ask|have <another agent's pane or project> (to|that|about) ..." is a command for that agent, not for you: do not do the work here. Run `em tell "<the user's words>"` (add `--send` once the user confirmed; it needs the em-pi dashboard) and report what it printed. The target may be a tmux or rex pane running an agent, or a project folder named in full with no agent yet, where `omp` is started. A name that fits two panes, or this pane, is not forwarded: ask which.

## Parallel Feature Implementation (Git Worktrees)

Two features at once, each on its own branch, via git worktrees:

| Step | Command / UI |
|---|---|
| 1. Spec/plan/tasks on main | `/sdd-feature "<desc>"` |
| 2. Commit specs | `git add specs/<slug> && git commit` (before isolating) |
| 3. Isolate | Task Board -> feature -> **Isolate**, or `worktree_create({ slug: "<slug>" })` |
| 4. Implement | Dashboard **Run** / `/sdd-implement <slug>` (auto-routes to the worktree) |
| 5. Check overlap | worktrees panel — pre-flight shared-file warning |
| 6. Finish | merge/PR the branch; **Remove** worktree (branch preserved) |

**Key invariants:** code per worktree (`.worktrees/<slug>`, gitignored); status/tokens in the one central `lifecycle.db`; the same feature cannot implement concurrently (409 guard). **Core modules:** `rust-core/src/worktree.rs` (manager), `rust-core/src/validate.rs` (artifact gate).

### Headless Orchestration (batch mode)

```bash
em orchestrate feature-a feature-b feature-c --limit 2
```

One isolated session per feature (each in its worktree), bounded to K concurrent sessions. API, exit codes, config: `docs/ORCHESTRATION.md`.

## Output Mode (explain / chat / routine)

Three modes decide how you return output. A message that opens with a tag `[mode: explain]`, `[mode: chat…]` or `[mode: routine…]` (the em-pi app's toggle adds it) is in that mode; an `em routine` step or any unattended headless run is **routine**. With no tag the default is **chat**, and a prompt containing `explain`, `why`, `how`, `what does`, `describe`, `walk me through`, `details`, `elaborate` is **explain**.

- **explain** — the full answer at the depth asked: outcome first, then structure (headings, lists, tables, diagrams), evidence, checks run, reasons and trade-offs. May run long; no padding.
- **chat** — a conversation: plain prose, under 100 words, outcome first; no headings, lists or recap of checks; one question at most, only when blocked. Detail on request.
- **routine** — no chat. Write no text while working: no narration, progress notes, questions or recap. When the work is done and verified, send one final report: what changed, checks run and their results, what is left. The one exception is a need for a human (blocked, a decision only they can make, a destructive or outward action to confirm, a failing check you cannot fix): say so with the reason, the evidence and the options, as short as lets them decide, then stop.

**Suppress always:** "Sure, here is..." / "I have updated..." / "Hope this helps!"; step-by-step narration of obvious actions; post-edit summaries restating what was just done. Files written to disk are not chat: they carry full substance in every mode.

**Rule source:** `.em-sdd/rules.json` → `output_mode`
