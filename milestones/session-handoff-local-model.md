# Handoff — Local Model + Fact-Checking Pipeline

**Date:** 2026-05-22  
**Project:** `~/Documents/private/notes` (personal tooling / Pi setup)  
**Next session focus:** Implement the local model + enforced fact-checking plan

---

## What was decided

After a grill-me session, the goal and plan were fully resolved:

### Goal
Use **Qwen3.6 27B dense** (via `pi-llamacpp`) as the primary Pi model for daily tasks, with **SearXNG web search closing the knowledge/freshness gap**, falling back to frontier (Claude Sonnet 4) only when quality degrades.

The secondary goal is **structural fact-checking enforcement** — the current `APPEND_SYSTEM.md` instructs the model to cite sources, but the instruction is discretionary and often skipped. This needs to become a structural output requirement.

### Why this model
- **Qwen3.6 35B MoE** (already downloaded at `~/.pi/llamacpp/models/havenoammo/Qwen3.6-35B-A3B-MTP-GGUF/`) OOM'd — `kIOGPUCommandBufferCallbackErrorOutOfMemory` in the log
- **Qwen3.6 27B dense** (`llamacpp/qwen-3.6-dense-4bit`) has never been tried — fits more comfortably in 48 GB M4 Pro RAM
- Previous disappointing experiment was a **Flappy Bird benchmark** — unrepresentative of real tasks. Actual daily tasks (TypeScript fixes, test writing, docs editing) are short, structured, pattern-following — the opposite of what failed

### Real task profile (from session analysis of 922 messages)
| Priority | Task | Characteristics |
|---|---|---|
| 1 | TypeScript / lint fixes | Short, 1 file, clear pattern |
| 2 | Test writing (Vitest) | Conventions doc in context, structured output |
| 3 | Docs / RFC editing | Section-by-section, markdown |
| 4 | Codebase explanation | "What does this do?" |
| 5 | Mock / fixture generation | Pattern-following |

---

## Current environment state

| Item | State |
|---|---|
| Hardware | Apple M4 Pro, 14 cores, 48 GB RAM |
| `pi-llamacpp` | Installed from `https://github.com/mitsuhiko/pi-llamacpp` |
| MoE model | Downloaded: `~/.pi/llamacpp/models/havenoammo/Qwen3.6-35B-A3B-MTP-GGUF/Qwen3.6-35B-A3B-MTP-GGUF-UD-Q4_K_XL.gguf` |
| Dense model | **NOT downloaded yet** — needs `llamacpp/qwen-3.6-dense-4bit` |
| `enabledModels` | No `llamacpp/` entries in `~/.pi/agent/settings.json` — local models never enabled |
| `APPEND_SYSTEM.md` | Exists at `~/.pi/agent/APPEND_SYSTEM.md` with fact-checking block — but citations are discretionary |
| `rpiv-advisor` (`@juicesharp/rpiv-advisor`) | Installed |
| SearXNG | Available via `searxng_search` tool |
| Wiki | 110+ concept pages, 4 SWE books ingested, `qmd` for semantic search |

---

## The plan (4 steps, in order)

### Step 1 — Enable the dense model
Add `llamacpp/qwen-3.6-dense-4bit` to `enabledModels` in `~/.pi/agent/settings.json`.  
On first use Pi will download the dense GGUF and start llama-server.  
Verify with `/llamacpp status` inside Pi.

### Step 2 — Smoke test on real tasks
Run 3–5 actual daily-task prompts with the local model selected:
- "Fix this TypeScript cast to use `satisfies`" (paste a small real file)
- "Write a Vitest unit test for this function" (paste a small real function)
- "What does this file do?" (paste `src/services/resolvePage.ts` or similar)

Do NOT benchmark with creative generation (Flappy Bird, etc.).

### Step 3 — Strengthen APPEND_SYSTEM.md for mandatory citations
Current instruction is: *"use searxng_search when practical"* — model skips this.  
Change to require a **mandatory `Sources` section** at the bottom of every non-trivial factual response.  
Draft to add to `~/.pi/agent/APPEND_SYSTEM.md`:

```md
### Mandatory evidence trail
Every response that asserts a fact, recommends a library, cites a version, or makes a technical claim MUST end with a `## Sources` section listing what was checked (web search results, Context7 docs, wiki pages, or local files). If nothing was checked, write `## Sources — none checked` so the gap is visible. Omitting this section is an error.
```

### Step 4 — Build a small golden dataset
Once the local model is running, capture 10–15 real input/output pairs from actual sessions.  
Reference article: `~/Documents/private/notes/wiki/sources/how-to-ship-local-model-frontier-performance.md`  
Use these to run structured capability evals before declaring the local model fit for daily use.

---

## Key reference files

| File | Purpose |
|---|---|
| `~/.pi/agent/settings.json` | Pi config — add `llamacpp/qwen-3.6-dense-4bit` to `enabledModels` |
| `~/.pi/agent/APPEND_SYSTEM.md` | Fact-checking instructions — needs mandatory `Sources` section |
| `~/.pi/agent/git/github.com/mitsuhiko/pi-llamacpp/README.md` | Model names, runtime layout, debug commands |
| `~/.pi/llamacpp/log` | llama-server log — check for OOM or startup errors |
| `wiki/sources/how-to-ship-local-model-frontier-performance.md` | Rachel Nabors SAGE framework — the methodology to follow |

---

## Suggested skills for next session

- **`pi-fact-checking-setup`** (`~/.pi/agent/pi-hermes-memory/skills/pi-fact-checking-setup/SKILL.md`) — for strengthening `APPEND_SYSTEM.md` (Step 3). Already has a smoke test suite.
- **`diagnose`** (`~/.agents/skills/diagnose/SKILL.md`) — if the dense model OOMs or llama-server fails to start.
- **`recall`** (`~/.agents/skills/recall/SKILL.md`) — to reload this context at the start of next session.

---

## Open questions (not resolved in grilling)

1. Does `pi-llamacpp` pass Pi's tool definitions (SearXNG, Defuddle, etc.) to llama-server? Tool calling by the local model has not been verified.
2. Should the golden dataset be built manually or automated via Arize Phoenix (as in Rachel Nabors' setup)?
3. The wiki is not currently consulted automatically during Pi sessions — only on explicit `qmd` calls. Should local model responses cross-check against wiki too?
