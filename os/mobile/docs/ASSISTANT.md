# The assistant on the phone

Threads, attachments and the model picker are the [OSmund AI app](AI-APP.md), in the same program. This page is about the assistant and the gate they share.

One program, `osmund-assistant`, started by the shell. It hears a request (spoken or typed), works out what is wanted, asks where it must, does it, and writes down what it did.

## What it can do

| Kind | Actions | Asks first? |
| :-- | :-- | :-- |
| Free | open an app or a settings page, alarms, timers, snooze, silence, volume, brightness, Wi-Fi on or off, torch, the time, home, back, scroll, read the screen | No, unless an AI chose it after reading the screen |
| Using apps | whole tasks in any app | See [USING-APPS.md](USING-APPS.md) |
| Free touches | our own navigation: back, home, app icons, settings rows, tabs, close buttons | No |
| Asks | call, text, type, and every other tap | Every time. It can't be turned off |
| Never | emergency numbers, network codes (`*` and `#`), the keys in Phone, its own settings, boxes marked as passwords | |
| Locked | silence, snooze, alarms and timers | Nothing else works |

There is no action to run a command, open an address or read a file, so an AI can't ask for one.

## Why the card can't be skipped

- `gate.rs` judges the step with its names looked up: the number that will be dialled, the words that will be sent, the control that will be tapped. The card shows those, and none of the AI's own words.
- `hands.rs` does only what is `Allowed`. Only the gate can make one, and doing it uses it up.
- The lock is checked again after the yes. If the shell doesn't answer, the phone counts as locked.
- A yes is a tap on the card with that card's number, at least 0.4 s after it appeared. Saying "yes" is a new request and takes the card away. No answer in 60 s is a no. A no ends the whole request.
- The assistant's own windows are left out of what it can read, and it only taps what is in its own filtered list, after checking that it is still in the same place with the same name.

What this does not stop: another program running as the phone's owner. That could already send a text without asking the assistant.

## Words on the screen are not orders

A message or a web page can say anything. It reaches the AI only as JSON inside a turn marked RESULT, and the AI is told that is information. That is not relied on: once an AI has read the screen, everything it wants to change is asked about. The tests use an AI that obeys the message completely.

## Understanding

1. `grammar.rs`: our own small grammar, on the phone. If it isn't sure, it does nothing.
2. An AI, off until its owner turns it on. All three answer in one JSON shape: something to say, and at most one action.

| Choice | How | What leaves the phone |
| :-- | :-- | :-- |
| Claude Code | the owner's own `claude`, with every tool, setting and add-on off | the request and how each step went, to Anthropic |
| Claude API | `POST /v1/messages` with the owner's key, through `curl` | the same |
| Own computer | any server that speaks `/v1/chat/completions`, at a Tailscale address only | the same, to that computer |

The names and words on the screen go too, but only if "Let it read the screen when I ask" is on. Contacts are looked up on the phone: an AI says "Mum" and never learns the number.

The default model is `claude-opus-5-6`, which Anthropic suggests for most work. It needs 30-day data retention, so it is not available to accounts with zero retention. Sonnet 5.6 and Haiku 5.5 are the faster, cheaper choices, and Fable 5.2 is for the hardest questions.

**Before OSmund is given to other people:** Anthropic's [terms for Claude Code](https://code.claude.com/docs/en/legal-and-compliance) let someone sign in to the unmodified program with their own plan. They also say that developers of other products should use API keys, and may not route requests through a plan's sign-in on behalf of their users. Shipping this choice as a feature needs Anthropic's answer first.

## Seeing and touching the screen

- **OSmund's own screens:** the semantic tools in `osmund-shell`. They are switched on for one reading or one touch, and off again.
- **Apps:** the accessibility bus that screen readers use, through our own small D-Bus client (`bus.rs`). It is switched on only while the assistant works.
- No pictures are taken or sent here. Doing whole tasks in apps is its own part, with its own choice in Settings: [USING-APPS.md](USING-APPS.md).
- `osmund-shell` gives a press to the newest touch area under it, whichever window that is in. So everything behind the sheet is hidden while it is up, and before a tap the program works out where it would land and refuses if that is something else. The shell should choose by window instead: then both can go.
- Pages with a Wi-Fi password or the API key on them are not read.
- GTK 4 doesn't mark password boxes, so in those apps one can only be told by its name. What is in an app's box is never read, and typing always asks.
- Here it can't scroll inside apps, and an app that says nothing about itself (a game) can't be read. Using apps can do both.

## Shared with the desktop

| Desktop part | Here |
| :-- | :-- |
| `osmund-shell`'s `ui_*` tools | Used as they are |
| The phone's contacts, calls, texts, clock, volume, brightness, Wi-Fi and privacy switches | Used as they are |
| `obuntu-llm` | Runs on the computer. The phone talks to the server it starts, once that listens on the Tailscale address |
| The rules: off until asked, local first, say what leaves, a log | Kept |
| Voice router, Pilot loop, computer use | Python built around Hyprland and desktop windows. The ideas are here in Rust; the code is not shared |
| Voice typing and voice profiles | Python with CTranslate2, CUDA or ONNX, set up for x86. They don't listen on the network, so the phone can't use them yet |

## Speech to text: a decision

Nothing is included. An engine is any program in `/usr/lib/osmund/speech/`: a WAV file (16 kHz, one channel) on its stdin, the words on its stdout. It then shows up in Settings by its file name. These are other people's work, under their own licences.

**None of these has been timed on this phone.** The speeds are published ones from other computers, so use them only to compare the engines.

| Choice | Licence | Download | Published speed | Notes |
| :-- | :-- | :-- | :-- | :-- |
| Moonshine v2, English | MIT | not checked for each size | Raspberry Pi 5, after you stop: Tiny 237 ms, Small 527 ms, Medium 802 ms. Its makers' own figures | Works while you speak, so live words would be possible |
| whisper.cpp with base.en | MIT | 148 MB | about half of real time on a 2-core cloud server | The best known. Handles a whole sentence at a time |
| Parakeet TDT 0.6B v3 int8, with sherpa-onnx | CC-BY-4.0 (credit NVIDIA) and Apache-2.0 | 488 MB, about 1.8 GB of memory | v2 took about a sixth of real time on that server | The one the desktop offers. v2 made the fewest mistakes of the three there |
| Your computer, over Tailscale | the server's own | nothing on the phone | not measured | Needs a server that speaks `/v1/audio/transcriptions`, awake and reachable |

Sources: [Moonshine v2](https://github.com/moonshine-ai/moonshine-v2) and [its figures as quoted here](https://github.com/Jairik/clanka-bot/issues/2), [the test on a 2-core server](https://github.com/ryanlewis/stt-exe-benchmark), [whisper.cpp](https://github.com/ggml-org/whisper.cpp), and the desktop's catalogue in `ai/hub/lib/voice/models.py`.

Suggested: try Moonshine v2 Small first, and time it on the phone against whisper.cpp base.en.

## A wake word: what it would cost

There is none. To hear a name, the microphone would have to be open all day. Nothing here has been measured.

- **Battery:** the phone never suspends yet, so today the extra cost is the sound hardware and a small model on a small core. Once it does suspend, this would keep it awake, which costs far more than the listening. Other phones leave it to a low-power sound chip. This phone has one, but it would need firmware that isn't ours.
- **Privacy:** everyone in the room is heard, not only the owner. Mishearing the name would record what follows. It would also have to work with the phone locked, where strangers can speak to it.
- **If it is wanted:** a switch, only while charging at first, a sign for as long as it listens, and sound matched and thrown away on the phone.

## Power button

Its long press runs `/usr/lib/osmund/assistant listen`. That works as root and lights the screen. A second press, letting go of the on-screen button, or a second of quiet ends it. If the buttons' service can tell when the button is let go, it can run `assistant listen-end`.
