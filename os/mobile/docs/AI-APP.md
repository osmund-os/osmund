# OSmund AI on the phone

The phone's version of the desktop's AI Hub: threads, sub-threads, a model picker, attachments and rules, for threads that live on the phone and for those on your computer. The pages are `core/ui/quickshell/panels/PhoneAi*.qml`. The work is done by `osmund-assistant`, next to the [assistant](ASSISTANT.md) and behind the same gate.

## Two places

| | This phone | My computer |
| :-- | :-- | :-- |
| Where a thread is | `~/.local/share/osmund/ai/<id>/`, 0600 | The AI Hub of the desktop, through [`osmund-hub-link`](../../../ai/docs/HUB-LINK.md) |
| What it can do | Talk, and use the phone through the gate | What the computer allows this phone: read, or change a private copy. Always in the computer's sandbox |
| Who answers | Claude with your plan, Claude with a key, a model on your computer | Claude Code and local models there, with the computer's own accounts |
| While the computer is off | Works (not with a model there) | The last 20 threads can be read. Messages wait, are marked, and can be taken back |

Threads are in the hub's format, with the types of `osmund-ai-core`. The rules for sub-threads are the hub's: three deep, eight to a thread, and a thread goes on by itself when they have all reported. Two things differ, because these threads have no project folder: "Ask again" asks the same model again, and a change of model counts from the next message.

## What leaves the phone

| Choice | What goes, and where |
| :-- | :-- |
| Claude, with your plan | Each message with what was said before and what is attached, to Anthropic, through your own Claude Code |
| Claude, with an API key | The same, with your key. The key is in `assistant.key` (0600) and is never shown again |
| A model on my computer | The same, to that computer over Tailscale |
| My computer's threads | What you write and attach, to your computer. Its AIs send what they always send |
| Simple commands ("set a timer for ten minutes") | Nothing |

"Keep threads on this phone" off: new threads are only in memory. Deleting a thread deletes its folder, its rules and its sub-threads. Flash storage may keep old blocks until they are used again; the phone's encryption is what protects those.

## Changes of a thread on the computer

A thread that waits has "See changes". It shows every file with what was added and removed, the ones that can run something first, and each opens to its lines. The page is `PhoneAiChanges.qml`; `changes.rs` reads the patches and decides what can be pressed.

- **Apply** is there only when all of it arrived and could be read, this phone may answer, and the computer doesn't want it done at the desk. Otherwise the reason is in its place. It sends the id of what was shown. If the changes are different by then, nothing is applied: the new ones are shown, and it asks again.
- **Discard** asks once. It also works for changes that can't be shown.
- With "Answer needs you" off on the computer, this phone may only look, and the page says so.
- If the line breaks while applying, the page says that it isn't known whether it was done.
- A patch is someone else's words: plain text, with hidden characters written out (`⟨U+202E⟩`). It is kept in memory only, and no AI on the phone gets it.

`CHANGES=1 os/mobile/tests/test-phone-ai.sh …` goes through all of this with a pretend computer, and with `HALF=1` on half a screen.

## What an AI may do

An answer may end in one action, in a block marked with a word that is made up for each thread. So no file, page or message can contain one that counts. It then goes through `gate.rs` like everything else: the same cards, which no program can press, and the same log. Once a thread has a file, a picture, picked text or the screen in it, everything it wants to change is asked about, for as long as the thread lasts. A sub-thread hands that on to its parent.

Markdown is read in `blocks.rs`. Nothing in an answer is fetched. A link whose words hide where it goes is asked about, with its host.

## Claude with a plan: a build-time choice

Anthropic's [terms for Claude Code](https://code.claude.com/docs/en/legal-and-compliance) (read on 31 December 2026) allow a person to sign in to the unmodified program with their own plan, and a product to have it installed. They don't allow other developers to offer Claude.ai login in their own apps, or to send their users' requests through plan logins. So:

- The phone opens Anthropic's own sign-in in a terminal, and never sees or stores the login.
- An image for other people is built without this choice until Anthropic has agreed in writing: `cargo build -p osmund-assistant --no-default-features`. The choice then doesn't exist, in the page or in the service.

Each further plan has a sign-in folder of its own (`CLAUDE_CONFIG_DIR`), as on the desktop.

## Notifications

The phone has no list of notifications yet. An answer nobody saw gives a line at the top, a 1 on the icon, and "1 answer from OSmund AI" on the lock screen, never the words. A real list needs a notification service in the shell.

## Build and test

```bash
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --manifest-path os/mobile/Cargo.toml -p osmund-assistant -p osmund-text --release --target aarch64-unknown-linux-musl
cargo test --manifest-path os/mobile/Cargo.toml -p osmund-assistant
os/mobile/tests/test-phone-ai.sh <osmund-shell> <osmund-assistant> <pretend> <osmund-text> [style]   # the pages
os/mobile/tests/test-ai-with-desktop.sh                                                            # the real desktop service, made-up home
```

`pretend` is this crate's example: AI servers that do what the question says, and a desktop.
