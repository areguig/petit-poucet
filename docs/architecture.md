# How petit-poucet works

For readers who want to know what happens under the hood. The design and its decisions are in [PLAN.md](PLAN.md); the tools, skills and commands in the [reference](reference.md).

## Overview

```
Claude Code ─┐
Copilot     ─┤
Codex       ─┤
Cursor      ─┼─ MCP tools + hooks ─▶ petit-poucet ─▶ ~/agent-memory/ (Markdown + git)
Antigravity ─┤
OpenCode    ─┤
omp         ─┘
```

One binary plays three parts:
- **Session start (a hook):** gives the agent the memory rules and the Index of what applies here (your preferences and the current repo's notes, one line each), plus a line for you when a cleanup is due or a release is out.
- **During the session (an MCP server):** the agent opens only the notes a task needs, searches, and saves new facts on purpose, one per note, with their source. Every change is checked, rewrites the Index and makes a local git commit. A stop hook asks now and then whether the session produced something worth remembering.
- **Cleanup (a skill and a subagent):** `tidy-memory` hands a review to the `memory-cleanup` subagent, which reads the notes and the problems code found, and proposes fixes; your agent applies only what you confirm.

## Files in the vault
| Path | What | Synced and committed |
|---|---|---|
| `Preferences/`, `Projects/<key>/`, `Topics/<topic>/` | notes, one fact each | yes |
| `Projects/<key>/_project.md` | the project's identity: git remotes and folder names | yes |
| `Index.md` | generated from each note's `summary`; never edited by hand | committed, never synced: each machine regenerates it |
| `.last-cleanup` | when the last cleanup review was read to its end | yes |
| `.usage/<machine-id>.json` | what one machine read and loaded | yes, with the next commit |
| `.petit-poucet/` | this machine only: the vault lock, the machine id, the latest release seen, each project's checkout | no |
| `.stignore` | what Syncthing leaves on each machine: `.git`, `Index.md`, `.petit-poucet/` ([several machines](syncthing.md)) | committed, never synced |

Dot-files and dot-folders are skipped by the vault loader and by Obsidian.

## Usage
Each machine writes only its own `.usage/<machine-id>.json`, so two machines never write the same file under Syncthing or git. It records:
- per note: reads (`memory_read`) and the last read day;
- per project: the last day a session loaded it;
- the first day it counted (`since`).

Readers sum every machine's file: reads add up, the latest days win, the earliest `since` wins. A read never makes a commit of its own; the usage files ride along with the next commit that happens (a save, a move, a delete, a cleanup). A move or a delete updates every machine's file.

## The cleanup review (`memory_review`)
The `memory-cleanup` agent reads it page by page:
1. the notes, one line each under their folder: `slug | type | created[/updated] | reads | summary`;
2. the problems found in the whole vault, always, never cut: what `check` finds, then the notes nobody opens (`## unused`).

Page 1 builds the review and the agent's server keeps it: the following pages come from it, so a page number means the same notes whatever was read, saved or recorded meanwhile (reading the last page records the cleanup, which alone would change the next review). Asking for page 1 again, or for the other extent (`full`), builds a new one.

A note is unused when it wasn't read, written or updated in the last `unused_days` (90). `feedback` notes are never listed: they apply from their Index line without being read. Nothing is listed until usage has counted for `unused_days`, so an upgrade doesn't call every old note unused.

Which notes:
- **small vault** (at most `full_review_max_notes`, 300): every note, at every cleanup;
- **on demand** (`full: true`, when the user asks to review their whole memory): every note;
- **bigger vault:** whole folders, in this order, until the review reaches `review_max_pages` (10):
  1. `Preferences`, always: most load in every session, and the situational ones are reviewed here too (the review shows their `(when: …)`);
  2. every folder with a note changed since `.last-cleanup` (every folder at the first cleanup), always;
  3. folders used in the last `active_days` (30), from reads and session loads in `.usage/`, most recent first;
  4. the other folders, while pages last.

A folder comes whole so a note is judged next to its neighbours. Reading the last page records the cleanup in `.last-cleanup`; once the fixes are applied, `tidy-memory` records it again with `done: true`, so they don't count towards the next reminder. Pages hold at most 3 KiB: an older Antigravity CLI saved a tool result over about 4 KB to a file, the smallest limit measured; 1.5.3 passes at least 7,825 bytes inline, so 3 KiB stays until it is re-measured. Each page names the next one.

Why the limits: each tool call re-sends the pages already read, so k pages cost about k²/2 pages of input. 10 pages of 200-character summaries hold about 300 notes, about 37k tokens of input per cleanup.

## Index budget and summary length (`check`)
Every session loads the preferences and its project's notes, one Index line each, so their size is a cost paid in every session.
- The session-start text (rules, warnings, Index lines, topic names, sync conflicts) never passes `session_start_max_bytes` (8,000 UTF-8 bytes). Past it, whole lines are left out in order (preferences, then the project's notes, then the topics line, then conflict details), one "Not loaded" line names what, and `memory_index` with `page` reads the whole Index in pages within the same budget. `Index.md` on disk stays complete.
- A preference with `applies_when` (situational) is not an Index line of the session: one line says how many there are and that `memory_search` finds them. That line is the first chunk loaded, so an over-budget Preferences list can't push it out, and the situational preferences are never counted among the notes left out. `memory_search` and `memory_index` still show them, with `(when: …)` after the summary, and so does `Index.md`.
- The Index lines the agent sees name a note by its short name, the first four words of its file name, extended until no other note's name starts the same way; the folder is in the section heading. Tools resolve a short name to its note across the whole vault, and refuse one that fits several notes. `Index.md` on disk keeps full paths, as Obsidian links.
- `check`, `setup --check`, the session-start line and a `memory_save` that tips a session over the budget all say how many notes a session leaves out and ask for a tidy-up.
- `check` warns about a summary over `summary_max_chars` (200 characters): one short fact per note keeps the Index and the review small.
- `check` warns when a note's title no longer holds at least half of its file name's words (an update never renames the file) and names the `memory_move` target; a few reworded words don't count.

## Cleanup reminder (session start)
Session start says a cleanup is due when more than `cleanup_reminder_notes` (30) notes changed since `.last-cleanup`, the last cleanup was more than `cleanup_reminder_days` (30) days ago, or the vault holds more than 30 notes and was never cleaned. Agents that show hook messages (Claude Code) put it in the line shown to the user; the others get it in the context, to tell the user once. The release notice goes the same way.

## OpenCode save reminder

After a completed user turn, the plugin queues any reminder due for that session. Every primary model call of the next user turn carries it in the system context. If the session ends before that message, the reminder expires.

## Settings
The limits live in `~/.config/petit-poucet/config.toml`. `init` writes every setting; reading a config written by an older version writes in the settings it lacks, keeping the user's own lines and comments, so the file always shows the values in effect.

## Paths gone from the checkout (`check`)
- **Checkout:** identifying a project (session start, or a tool given the agent's directory) records its git root on this machine in `.petit-poucet/checkouts.json`. Each machine has its own, so it is never synced; a project never opened on this machine is skipped.
- **Paths:** words joined by slashes in backticks in a project note's body, that name a file (`src/main.rs`) or a folder (`docs/`). Branches (`feat/x`), remotes (`github.com/me/app`), climbs (`../x`), absolute and home paths are left out.
- **Missing:** not at that place in the project's checkout, nor in any other project's checkout known on this machine (a note often names the repo next door), nor deeper in one of them (`prompts/system.txt` for `src/main/resources/prompts/system.txt`). Deeper is looked up in the files git tracks or doesn't ignore, so a build folder is never searched.
- **Report only:** a warning per missing path; the note may be right about history, so nothing is changed.

## Near-duplicates (`check`)
- **Words:** a note's title and summary, lowercased, split on anything that isn't a letter or digit (Unicode), words of 3+ characters, without the filler words ("the", "for", "les", "pour"…) of the note's language. The language is detected on the whole note (`whatlang`), the fillers come from NLTK's lists (`stop-words`, about 30 languages); English when the language can't be told reliably.
- **Rule:** two notes are near-duplicates when they share at least 2 words, covering at least half of the shorter one's words. `memory_save`'s "similar notes" warning uses the same rule.
- **Groups:** notes linked by near-duplicate pairs form a group (union-find, `petgraph`); `check` writes one line per note after the group's first.
- **Cost:** a word-to-notes index means only notes sharing a word are compared: about 0.16 s of CPU for 5,000 notes.
- **When:** computed in memory from the notes on every `check` and every review; nothing is stored.

Limits:
- shared words, not meaning: a paraphrase is not matched;
- word forms differ: "commit" and "commits" are two words;
- notes in two languages share no words; Chinese or Japanese text, written without spaces, counts as one word per sentence;
- two very short summaries sharing two ordinary words can match by accident.
