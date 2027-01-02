# The AI Hub on your phone: `osmund-hub-link`

A small service on the desktop that gives a paired phone the [threads contract](AI-THREADS-API.md). It runs the hub's own
command for everything, so there is one store and one set of rules. **It is off until you turn it on**, and then
off for each phone until you turn it on for that phone.

- Desktop: `ai/crates/osmund-hub-link`. Settings: Super+Space, Connect, Phone companion, "AI Hub on your phone".
- Phone: `osmund_ai_core::link` in `ai/crates/osmund-ai-core`:
  `osmund-ai-core = { path = "...", default-features = false, features = ["link"] }`. Blocking, no `unsafe`, builds for
  `aarch64-unknown-linux-musl`.

## For the phone

```rust
let link = PairLink::parse(&text_of_the_qr)?;             // the companion's own pairing code
let pairer = Pairer::begin(link, DEFAULT_PORT)?;          // checks it is that computer
let client = pairer.finish("Pixel", &password)?;          // the login password of pairer.user()
client.pairing().save(&home.join(".config/osmund/hub-link.json"))?;   // 0600: it has the key in it

let client = Client::new(Pairing::load(&path)?)?;
let me = client.hello()?;                                 // what this phone may do
let list = client.list(false)?;
let id = client.new_thread(NewReq { prompt, project, client_id, ..Default::default() })?.id;

let mut cursor = None;                                    // keep it between starts
loop {
    let mut w = client.watch(cursor.take())?;             // back off when this fails
    for item in &mut w { /* Cursor, Event or Ping */ }
    cursor = Some(w.cursor().clone());                    // misses nothing, repeats nothing
}
```

After pairing, `hello` is refused with `not_allowed` until AI Hub is switched on for this phone on the desktop.

**Sending again is safe** when the message has a `client_id`: on `offline`, send the same request again.

### Requests

One connection each. `Request` in `link/proto.rs` is the full list, as `{"op": "...", ...}`:

| Op | Answer |
| --- | --- |
| `hello` | `Hello`: the desktop's name, this phone's permissions, limits |
| `list` `show` `groups` `diff` | as the contract, for threads in allowed projects only |
| `watch` `{after}` | `{"cursor"}`, then lines as the contract, and `{"ping"}` every 20 seconds |
| `new` `delegate` | `{id}` |
| `send` `queue` `steer` `switch` `cancel` `retry` `settle` `archive` `delete` `group` `rename` | `{ok, ...}` |
| `apply` `discard` | `{ok, ...}`; need the `answer` permission. `apply` `{id, seen}`: `seen` is the `id` of the diff the person was shown; refused for other changes, and when one of the files can run something |
| `projects` | `[{path, name}]`: folders this phone may use |
| `providers` `models` | as the contract, with the AIs that can run in the sandbox |
| `accounts` `usage` | as the contract |
| `rules_get` `rules_set` | `[Rule]`. scope `thread`, `group` or `global`; to set, a thread this phone started |
| `attach` `{name, kind, size, sha256}` | `{go}`; then one frame of bytes; then `{upload}`, good for an hour |
| `attachment` `{id, attachment}` | `Attachment` and `sha256`; then one frame of bytes |

Not there on purpose: signing in, adding accounts, importing other tools' sessions, changing this phone's own permissions.

### Refusals

`{"error": "words for a person", "code": "..."}`:

| Code | What to offer |
| --- | --- |
| `unpaired`, `revoked` | pair again |
| `wrong_password` | type it again (pairing) |
| `not_allowed` | say it is set on the desktop |
| `limited` | wait a minute |
| `not_found` | refresh the list. Also said of threads this phone may not see |
| `busy` | queue it, steer, or stop first |
| `too_big`, `bad_request`, `failed` | show the words |
| `offline` | try again later (made by the client) |

### Not in this version

Text while it is being written (`watch` carries whole events; a kind of line you don't know is one to skip), and quantum-safe
pairing: a desktop with "Quantum-safe phones only" refuses this client, and says so on both screens.

## The wire

TCP, port 47811, on the desktop's Tailscale address. A frame is a 4-byte big-endian length and that many bytes.

One request is one connection:

1. The desktop asks Tailscale who is calling, before it reads anything. See *Who may connect*.
2. The phone sends one frame with an `Envelope`.
3. The desktop answers with one or more `Signed` frames. Only the bytes of an attachment are a frame without a signature; the
   signed frame before them (or the signed request, for an upload) has their size and SHA-256.

### What is signed

Two keys, both ECDSA on P-256 with SHA-256, signatures as the 64 bytes `r || s` in URL-safe base64. `auth.rs` has all of it.

| | Key | Public half known from |
| --- | --- | --- |
| Request | the phone's, made on the phone when pairing | the companion's `devices.json`, read for each connection |
| Answer | the desktop's identity key, `identity.pem` | pairing, checked against the fingerprint in the pairing code |

**A request.** The envelope is `{v, device, ts, nonce, epoch, body, sig}`, and `body` is the request's JSON *as a string*. Signed is
this text, seven lines joined by `\n`:

```
req
HUB
/hub/1
<ts: seconds since 1970>
<nonce>
<SHA-256 of body, lower-case hex>
<epoch>
```

It is the companion's request text (PROTOCOL.md, section 4) with `HUB` and `/hub/1` where that has a method and path, and `epoch`
for the session. The companion never has those two, so a signature for one service is no good at the other. Not in the text:
`v`, which has to be 1, and `device`, which only chooses whose key to check with; another one fails the check.

**An answer.** The frame is `{body, sig}`. Signed is this text, four lines:

```
resp
hub.<the request's nonce>
<which frame of this answer: 0, 1, 2 ...>
<SHA-256 of body, lower-case hex>
```

**The order of checks** on the desktop (`serve.rs`, `visit` and `request`), each ending it there: switched on; Tailscale's word;
the device is one of a paired phone's; the frame's size; the nonce's shape (16 to 64 of `A-Za-z0-9_-`); signature and version; this key
belongs with this Tailscale device; epoch, time and nonce; AI Hub is on for this phone; the body is a request we know; limits;
permissions.

### What is refused, and by what

| | |
| --- | --- |
| A changed body | Its SHA-256 isn't the signed one: `unpaired`. The body is only parsed after that, from the very string that was hashed |
| A changed time, nonce or epoch | In the signed text: `unpaired` |
| The same request again | The desktop keeps each `(device, nonce)` for 120 seconds, twice as long as its time can count: `stale` |
| The same request later | `ts` more than 60 seconds from the desktop's clock: `stale` |
| The same request after a restart, when nonces are forgotten | `epoch` is 128 random bits from each start, and in the signed text: `stale` |
| A full memory for nonces | At 20,000 it takes no more: `stale`, never "fine" |
| A changed answer | Its SHA-256 isn't the signed one: the phone ends the connection |
| Answers in another order, one left out of the middle, or one twice | The phone counts frames itself and checks each with its own count |
| An answer to another request | The nonce in it is another one |
| Changed bytes of a file | SHA-256, signed with the description |
| A cut at the end | Not a forgery but a break: the phone sees the connection end, and a watch goes on from its cursor |

`stale` carries the right epoch and the desktop's time, and is signed like any answer, so nobody else can set the phone's idea of them.
The desktop has done nothing; the client signs again, at most twice. Requests of one phone are not put in order between themselves: each
stands alone, and `client_id` makes sending one again harmless.

**Not signed**: a refusal before the phone could say who it is (`unpaired`, `revoked`, `limited`), and the two pairing steps, whose
answers are checked another way. The client takes an unsigned frame only as a refusal, and only as the first.

**Not secret by this**: signing hides nothing. Tailscale encrypts the connection.

**Pairing** is the companion's, with its rules and its one list of phones: `{"pairkey": true}`, then `{"pair": {...}}`, with
the bodies of [PROTOCOL.md](../../mobile/osmund-companion/PROTOCOL.md), section 3. Those need no TLS here: Tailscale encrypts the
connection, the desktop proves its key against the code, and the password is encrypted for that key.

## Threat model

Written for the person whose laptop this is. The threads run coding agents **as you**. What matters most is that nobody else can
start one, and that a phone in the wrong hands can do little.

### Who may connect

All of these, in this order:

1. **The service is on**, the phone companion is on, and organisation policy allows it.
2. **The address.** It listens on the Tailscale address only, never on the local network or all addresses.
3. **Tailscale says it is yours**: the same account, no tag. The same check as `osmund-headless dev share`, and the same code.
4. **A device you named**: the Tailscale device of a phone you paired. While a pairing code is showing, any of your own
   devices may use it, and only to pair. Then AI Hub has to be switched on for that phone.
5. **The phone's key** signs the request, and that phone is in the companion's list now. The key works from that one Tailscale
   device only.

`dev share` and this never switch each other on: opening a project's terminal in a sandbox and running AIs on your plans are
two permissions. A folder means the same in both: that folder and everything in it, and nothing next to it.

### What a phone may do

Set per phone, on the desktop. The first column is what a phone gets when you switch it on:

| | Start | Can be raised to |
| --- | --- | --- |
| Projects | none | folders you name, with what is in them |
| A thread may | read only, which the sandbox enforces | change a private copy. Never the folder itself |
| Threads without a project | no | yes, each in a copy of a new empty folder. Nothing lands there until it is applied |
| Answer "needs you" (apply, discard, carry on a stopped thread) | no | yes, where changes can be applied from a phone at all: see *Taking changes out*. More work on a finished thread it started itself is always allowed |
| Set rules | for threads it started itself | no more than that. Global and group rules are set at the computer |

It can't see threads outside its projects: they are "not found". Writing to a thread that may do more than this phone is refused.
Stopping, renaming and archiving a thread it can see are always allowed.

### A stolen phone

Unlocked, it can do what that phone was allowed: read those projects through an AI, spend your plans' allowance, and with
the `answer` permission change those projects, except where changes are for the computer only. What it puts in a project can still run later, when you
build or start that project. It can't reach other folders, sign in or out, see a key, raise its own permissions,
get a shell from us, or use the companion's other features beyond their own settings. **Remove it** in Phone companion: that
ends its connections within a second, and its key is worthless. Also remove it from Tailscale. Threads it started go on until
you stop them. `osmund-hub-link log` says what it did.

A key copied off the phone is no use from another device: step 4 and 5 fail.

### What we stop

| Threat | Answer |
| --- | --- |
| Someone on the same Wi-Fi, or the internet | Not listening there. A packet sent to the Tailscale address by another road fails step 3 |
| Another device on the tailnet | Step 3 and 4, before a word is read |
| Guessing the pairing code or password | The code is 128 bits, for two minutes, once. Five wrong passwords cancel it, and after that one try a minute. The companion counts its own five on its own port, so someone with the code has ten tries |
| Sending an old request again | Nonce, 60 seconds, epoch |
| A changed or invented answer | Every frame is signed and numbered |
| Too much of everything | 16 connections, 4 per device; 120 requests a minute, 20 that start or send; sizes checked before reading; slow senders cut off after 15 seconds |
| `../`, links and odd paths as a project | The path is resolved first, then compared folder by folder |
| Attachment names, types, sizes | See the contract. A phone sends bytes and never a path on the laptop |
| Hostile text in a title, message or file name | Goes to the hub as one argument or on standard input, never through a shell; words that look like options stay words |
| A title given by a phone | Shown to people. Other AIs are told the title the thread had before |
| Keys leaving | Answers are built from a list of known fields. Token shapes are blanked. No operation reads an account's files |
| A front end that lies about itself | Permissions are checked on the desktop, for every request |

### The sandbox

Every thread a phone starts or carries on runs in the sandbox of `osmund-headless dev`
([DEV-SANDBOX.md](../../os/headless/docs/DEV-SANDBOX.md)): the same code, with the thread's copy as the project. **There is no other way for
it to run.** If the sandbox can't start, the thread fails and the AI isn't started.

- **Inside**: the copy; a home folder of its own, kept with the thread; the system to read. Given to read: this message's rules and the
  thread's attachments. Your home folder, other projects, the hub's settings, rules, keys and threads, and the phone companion's are
  not there at all.
- **Internet**: the usual code, package and AI sites through the proxy. Not this computer, the local network or Tailscale.
- **For good**: once a phone's words are in a thread, it runs there for everyone, you at the desk too, and so do its sub-threads and the
  threads above it, which read its reports. A thread that works in a folder itself and not in a copy can't be
  carried on from a phone, and that includes threads without a project that were started at the desk. That a thread is a phone's is written down
  before the phone's words are, and every run looks for it after reading the words and before choosing how to start. A thread that
  was already running when the hub was updated has to end its turn before a phone can write to it or rename it.
- **The home folder in `box/`** is kept for the thread's next run. The AI wrote everything in it. Nothing of ours reads, runs or opens it.
- Inside, the project has no git history.

### Taking changes out

An AI wrote the copy, so nothing in it is trusted:

1. **git works on the copy only in a box of its own**, with no network and no home folder. That is so for every thread, also those at the desk
   (`sandbox.py`). What can't be read is refused. A phone's thread has no `.git` of the project's in its copy either.
2. **The project has to be readable throughout**, every folder and file: checked when it is added, when a thread starts and before changes from a phone go in.
3. **The changes are read a second time**, by a program of ours that refuses what it doesn't fully understand (`patch.rs`): every name has to lie in
   the project and be one that can be shown, no link may lead out, and no line may pass for a heading.
4. **What is shown is what is applied.** `diff` gives an `id` that stands for exactly these changes, and a phone has to give it back to `apply`.
   The store is locked from the check that no AI is at work until it is done.

5. **Nothing that would make a folder count as a git repository goes in**, from a phone or at the desk, when the thread is a phone's.

If any of these says no, the thread says why, and *Discard* puts the copy back to where it started.

**Files that can run something** are marked (`runs`, `look_at`): editor and AI settings, build files, package lists, workflows, programs, links, and
the files that tell an AI at the desk what to do (`CLAUDE.md`, `AGENTS.md` ...). The list is `runs.rs`, the same one `dev` uses. **No such list is complete**: any source file runs once you build it. So a phone has to show every changed name before it applies.

**For the computer only.** A phone can't apply, and `at_desk` says why, when:

- one of the changed files is marked, or a marked file leads to it through a link, or a file that tells an AI what to do (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md` ...)
  takes it in with `@path`, however many files deep;
- the project has anything that runs or reads its files by itself: hooks, servers or settings of an editor or AI tool, git hooks, or git settings of
  the project that start programs. Then no change at all is applied from a phone, because what those use in turn can't be worked out for certain;
- your own settings, outside the project, name a file of it, or a place that is only known when they run: global git settings, and the settings of your AI
  tools and editors (`own.rs`). `at_desk` says which settings;
- the phone wasn't shown everything: too many changes, something blanked because it looks like a key, a file whose contents git
  doesn't show (pictures and other binary files), or characters that a screen hides or turns round (`hidden.rs`). Ordinary emoji are fine.

At the computer the same changes can be applied after a look.

Look at the changes in the Hub, not by opening the copy. The Hub's *Folder* button opens your project for these threads.

**Signing in.** Nothing of an account is inside. The AI tool is told its service is at a port of its own; what it sends there comes out to
`osmund-hub-link box`, which adds the sign-in and passes it on with `curl`. Only asking a model passes (`POST /v1/messages` and its
token count), so what is inside can use the plan and nothing else of the account. The service's own tools would fetch addresses and run code
on its side, past our list of sites. Only the
fields of a question that we know pass, so nothing that costs extra, such as faster service, can be asked for. So web search, web fetch, code execution and connectors are taken out of every question, and one that wants a picture or
document fetched by its address, or a file stored in the account, is refused.

| AI | On a phone | |
| --- | --- | --- |
| Claude Code, each account | yes | `wall.rs` reads that account's own token, for each call |
| A local model (Ollama, through Claude Code) | yes | no account; models can't be changed or removed |
| Codex, OpenAI by key, Gemini, Antigravity, Grok, OpenCode | no | they keep their sign-in in files they need inside. Codex and OpenAI could work like Claude; that isn't built |

What stays exposed: the plan's allowance. A Claude sign-in lasts some hours after Claude Code was last used at the computer; when it has
run out the thread says so, and opening Claude Code there once renews it. We never renew it ourselves.

### What we don't stop

- **What the sandbox lets out.** The AI may send what it can see to the usual sites, and GitHub is one of them. What it can see is the
  copy of the project, the conversation, its attachments and your rules. Ignored files such as `.env` are left out of the copy when the
  project is a git repository; in any other folder everything is copied.
- **Instructions hidden in a project or attachment** can mislead an AI, as they can at the desk.
- **Whoever is already you on the laptop**, a program or an AI you run there, can change these settings.
- **What you apply.** Changes are harmless until they are in your folder. Read them first. See *Taking changes out*.
- **A fault in the Linux kernel or bubblewrap** can break the sandbox.
- **Tailscale's own servers** say which devices are yours. Step 5 does not depend on them.
- **Your allowance.** A phone may use up a plan. Limits slow it; they don't cap it.

## On the computer

```bash
sudo apt install osmund-hub-link      # starts nothing: off, and off for every phone
osmund-hub-link on                    # or the switch in Phone companion
osmund-hub-link phone Pixel on
osmund-hub-link phone Pixel add ~/code/shop
osmund-hub-link phone Pixel level sandbox
osmund-hub-link status
```

**To go back**: first `osmund-hub-link off` for each person who turned it on, because the link that starts it would stay behind; then `sudo apt remove osmund-hub-link`. Threads, accounts, and the phone companion with its
phones stay as they are. `rm -r ~/.config/osmund/hub-link.json ~/.local/state/osmund/hub-link` forgets the permissions and the log.

Checked by `cargo test -p osmund-hub-link` in `ai/crates`: the real service, hub command and companion pairing, with stand-in
AIs, a stand-in for Tailscale and a made-up home folder.

### Where things are

| | |
| --- | --- |
| `~/.config/osmund/hub-link.json` | on or off, and each phone's permissions (0600) |
| `~/.local/state/osmund/hub-link/log.jsonl` | what each phone asked for, without the words of it (0600, 1 MB, one older file) |
| `~/.local/state/osmund/hub-link/uploads/` | uploads waiting for their message, for an hour |
| `~/.config/obuntu/phone/` | the companion's: paired phones and this computer's keys. Read, never written |
