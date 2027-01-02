# AI threads: the contract

What every front end of the AI Hub uses: the Threads tab, `osmund-hub-link` for a phone, anything
else you write. There is one set of rules and one store, behind one command:

```
obuntu-ai threads <verb> ...        (osmund-ai where it is installed under that name)
```

Every verb prints JSON and exits 0. A refusal prints `{"error": "words for a person"}` and exits 1.
Add `--json` where shown. A prompt of `-` is read from standard input; prefer that, because a
command line can be read by other users of the computer.

The Rust types are in `ai/crates/osmund-ai-core` (`model.rs`). Readers must ignore fields and event
kinds they don't know. How a phone gets the same answers is in [HUB-LINK.md](HUB-LINK.md).

## Reading

| Verb | Answer |
| --- | --- |
| `list [--all] --json` | `[Summary]`, newest first; `--all` adds archived ones |
| `show ID [--after SEQ] --json` | `Summary` and `events`, `rules`, `prompt`, `attempts`; only events after `SEQ` |
| `watch --jsonl [--cursor] [--after JSON\|-]` | one line per event, for ever; see below |
| `groups --json` | `[{name, threads, running, waiting, failed, done}]` |
| `providers --json` | `[Provider]`: every provider and account, ready or not, with its models |
| `models --json` | `[Model]`: all of those models in one list, local ones first |
| `diff ID --json` | `{sandbox, files: [{path, status, add, del, patch}], truncated, look_at: [paths], at_desk, id}`; each file also has `runs`. `look_at`: the names that can run something. `at_desk`: why a phone can't apply these changes, or empty; show it in place of *Apply*. Both are filled for a phone's thread, or with `--marks` |
| `rules [ID \| --global \| --group NAME] --json` | `[Rule]`; for a thread, all that apply |
| `attachments ID --json` | `[Attachment]`, oldest first |
| `attachment ID ATTACHMENT --out PATH\|-` | the bytes; to a file, `{"ok": true}` |
| `obuntu-ai accounts --json` | `[{id, provider, label, signed_in, default, usage_id, plan}]` |
| `obuntu-ai-usage --json --paid` | `{providers: [...]}`: what is left on each plan |

## Doing

| Verb | Answer |
| --- | --- |
| `new --prompt TEXT\|- [--project DIR] [--title T] [--group G] [--sandbox\|--direct] [--mode edit\|plan] [--pin] [--tier T] [--orchestrate]` + *route* + *message* | `{id}` |
| `send ID --prompt TEXT\|-` + *message* | `{ok}`; an error while the thread is working |
| `queue ID --prompt TEXT\|-` + *message* | `{ok, queued}`: after this run, or now if idle |
| `steer ID --prompt TEXT\|-` + *message* | `{ok, steered}`: interrupts this run |
| `delegate ID --prompt TEXT\|- [--title T] [--mode M] [--tier T]` + *route* + *message* | `{id, parent, tier}` |
| `switch ID` + *route* | `{ok}` |
| `pin ID` + *route*, or `--unpin` | `{ok}` |
| `stop ID` · `cancel ID [--no-children]` | `{ok, status}` · `{ok, cancelled: [ids]}` |
| `retry ID` | `{ok, tier}`: again, one model size up |
| `apply ID [--seen DIFF_ID]` · `discard ID` | `{ok, applied, root}` · `{ok, discarded}` |
| `settle ID [--force]` | `{ok, settled, sandboxes_freed}`; refuses unapplied changes without `--force` |
| `archive ID` · `unarchive ID` · `delete ID` | `{ok}` |
| `group ID [NAME]` · `rename ID TITLE` | `{ok}` |
| `rules [ID \| --global \| --group NAME] --set TEXT\|-` or `--clear` | `[Rule]` after the change |

*route*: `[--provider auto|P] [--account A] [--model M] [--effort E]`.

*message*: `[--attach PATH]... [--selection TEXT]... [--selection-file PATH]... [--client-id ID]`.

**`--walled`**, on `new`, `send`, `queue`, `steer`, `delegate`, `switch`, `retry` and a thread's `rules --set`: from now on this thread, those
above it and those it starts run only in the sandbox for phones ([HUB-LINK.md](HUB-LINK.md)). There is no way back. It is refused
while a helper from before an update is at work on one of them ("has to end its turn first"). On `providers` and
`models` it leaves only what can run there. **`--origin`**, on `new`, `delegate` and `rename`, says who asked, as `phone:<id>`.

**`--client-id`** is the front end's own id for a message: 1 to 64 of `A-Za-z0-9_-`. The same id again
gives the first answer again and starts nothing. It comes back as `data.client_id` in the user event.
Use it wherever an answer can get lost on the way.

## Shapes

**Summary**: `id`, `title`, `project`, `provider`, `account`, `model`, `effort`, `status`, `state`
(`running`, `waiting`, `done`, `failed`), `reason`, `needs_user` (null, or why a person is needed),
`mode`, `sandbox`, `sandbox_kind`, `pinned`, `parent`, `children`, `group`, `archived`, `cancelled`, `tier`,
`tokens` and `tokens_total` (`{in, out, estimated}`), `queued`, `walled`, `origin`,
`created_at`, `updated_at`, `last_text`, `last_seq`.

`status` is one of `queued`, `preparing`, `starting`, `running`, `handing_off`, `waiting` (for sub-threads),
`limited`, `stopped`, `done`, `failed`.

**Event**: `{seq, ts, kind, text, data}`. `seq` only goes up within a thread. `kind`: `user`, `assistant`,
`tool`, `diff`, `swap` (moved to another AI), `needs_user`, `status`, `error`, `child` (a sub-thread's report).
Titles and texts come from people, AIs and files: show them as text, never as markup or commands.

**Provider**: `{id, provider, account, account_label, label, ready, why, limited, remaining_pct, resets_at,
plan, model, kind, models: [Model]}`. **Model**: `{id, label, efforts: [least first], local, provider, ready}`.
`local` means it runs on this computer and nothing leaves it.

**Attachment**: `{id, name, kind, mime, size, text}`. `kind` is `picture`, `file` or `text` (selected text; its words
are in `text`). A user event lists its own in `data.attachments`.

**Rule**: `{scope, target, text, updated_at}`. See below.

## Watch

Without options it starts from now and prints `{"thread_id", "event"}` lines. For a front end that comes
and goes:

- `--cursor` makes the first line `{"cursor": {"<thread id>": <last seq>, ...}}`, and adds `project` to each line.
- `--after` takes a cursor. Every event after it is printed first: in threads it names, and in threads it
  doesn't name, which are new. A thread in it that is gone gives a `deleted` line.

A deleted thread is `{"event": {"kind": "status", "data": {"status": "deleted"}}}`.

## Attachments

Files are copied into the thread's private folder when the message is sent, and go when the thread is deleted.
The original is not touched and not needed again.

- **Pictures**: PNG, JPEG, GIF, WebP, told by their contents and not by their name.
- **Files**: PDF, and anything that is text.
- **Selected text**: up to 64 KB, put in the message itself.
- At most 20 MB each, 10 on a message, 200 MB in a thread. Anything else is refused with the reason.
- Only ordinary files. On disk each has a name we make; the name you see is cleaned of paths, control
  characters and characters that reverse text.

How each AI gets them:

| AI | Pictures | PDF | Text files |
| --- | --- | --- | --- |
| Claude Code | its Read tool | its Read tool | its Read tool |
| Codex | `--image` | reads the path with its own tools | reads the path |
| Gemini CLI | `@path` | `@path` | `@path` |
| Antigravity | reads the path (`--add-dir`) | reads the path | reads the path |
| Grok | reads the path (`--add-dir`) | reads the path | reads the path |
| OpenCode | `--file` | `--file` | `--file` |
| Ollama without Claude Code | path in the prompt, for models that see | **can't** | put in the message, up to 64 KB |

When an AI can't take one, the thread says so in a `status` event and the message goes without it.

## Rules

Standing instructions in plain text, at most 16 KB each:

| Scope | Where it is kept |
| --- | --- |
| everything | `~/.config/osmund/ai-rules/global.md` |
| a group | `~/.config/osmund/ai-rules/groups/` |
| a thread | in the thread's folder; its sub-threads have it too |

A run gets all that apply, outermost first: global, group, the threads above it, its own. They are read when a
run starts, so a change counts from the next message. `show` lists them in `rules`.

**With a project's own CLAUDE.md, AGENTS.md or GEMINI.md**: those files are never changed. Each AI still reads
the one it knows by itself. Ours go in beside them, with this order for when they disagree: your message, then
these rules (a later one over an earlier one), then the project's file. Your rules come before the project's
because a project's file can come from someone else.

Claude Code gets them with `--append-system-prompt-file`; the others at the top of the prompt.
