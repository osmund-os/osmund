# The assistant using apps

"Book me a table on that page", "reply to this in T3 Code", "find the cheapest one here": it looks at the app in front, decides one step at a time, asks where it must, and does it while the person watches. It is off until chosen in Settings, Assistant, and needs an AI.

The code is `os/mobile/crates/osmund-assistant/src/pilot/`. The way in is `pilot::run(request, tools)`; `service/using.rs` is the only thing that calls it.

| File | What it does |
| :-- | :-- |
| `glass.rs` | Pictures, pointer, keys and touches over Wayland, and which app is in front. **The only file that knows the compositor** |
| `eyes.rs` | Named controls and words, with their places, from the accessibility bus. A terminal's visible text |
| `picture.rs` | Makes pictures smaller and paints over what is private |
| `act.rs` | Everything it can be asked to do, and how each kind of AI is told |
| `guard.rs` | The gate. Only it can make a `Cleared`, and nothing is done without one |
| `brain.rs` | The three kinds of AI, and what they cost |
| `job.rs` | The loop: look, decide, ask, check again, act, look |
| `diary.rs` | What it did, with small pictures |

## For other programs

Requests to the assistant's socket (`assistant ask`), next to those there were:

| Request | What it does |
| :-- | :-- |
| `{"cmd":"use","text":"..."}` | Starts a task. `text` must be the person's own words: they decide what is free |
| `{"cmd":"take-over"}`, `{"cmd":"carry-on"}` | The person takes the phone, and gives it back |
| `{"cmd":"stop"}` | Ends it |
| `{"cmd":"tasks"}`, `{"cmd":"task-delete","id":"..."}` | What it did. An empty `id` deletes all |
| `{"cmd":"set","name":"apps","value":"off"}` | `off`, `names` or `pictures` |
| `{"cmd":"set","name":"apps_model","value":"..."}` | Which Claude uses apps |

`assistant.json` also says `using`, `yours` (why the person has the phone) and `card.picture`. Said or typed through `say`, the AI itself picks `use_apps`; the task is still the person's own words, never the AI's.

## Seeing

1. **Names first.** Firefox speaks only if someone wants it to, and looks for that when it starts or when a key is pressed. So when a task starts, the switch on the bus (`org.a11y.Status`) goes on and a key that means nothing (`VoidSymbol`) is pressed: Firefox speaks within half a second, without opening again. The switch goes off when the task ends, but **Firefox itself goes on until it is closed**; see the measurements. GTK apps always speak.
2. **A picture second**, when the AI asks or the names say almost nothing. Only the app's own part of the screen, at half size (720 across). Painted over before it goes anywhere: boxes for passwords, PINs, codes and cards, the keyboard, messages at the top, other windows.
3. **Terminals:** foot hands over its visible text itself (`pipe-visible` in `foot.ini`), when asked with a key no keyboard has. Other terminals don't do this.

What is in a box is never told to the AI, only how much. It is read only for the person's card, before something may be sent. Long keys and tokens (`sk-...`, `ghp_...`) are left out of everything.

## Asking

| | |
| :-- | :-- |
| Free | reading, scrolling, waiting, going back; plain links, tabs, lists and choices on a page; buttons that only show something, while nothing was typed there; searching for words the person used; opening an app they named |
| Asks | everything else: every button it doesn't know, every switch, typing, filling in, Enter, sending, and any tap where the app doesn't say what is there. The card has the exact words, whose page it is, all that was typed there, and a picture with a ring around the place |
| Asks for each act | banks, payment pages, and pages with a card box |
| Never | passwords, PINs, codes and card numbers (it hands the phone over), emergency numbers, anything while locked, in a call, or while something rings |

A no ends the whole task. So does a minute without an answer. None of this can be turned off.

**What a page put there itself.** Before a press that may send something, the whole page is looked over, the scrolled-away parts too. The card names every box that has something in it the assistant didn't type, or that the page changed since, every tick, and what is chosen in lists (`there.rs`). With room it shows what is in them too; on a low screen only the names. Passwords, codes, cards and the boxes of GTK apps are named without what is in them. After the yes it looks again: if anything is different, nothing is pressed. What is in a box goes to the card alone, never to the AI, the log or the diary. Fields a page keeps invisible (`type=hidden`, or sent by its own code) can't be seen by anyone, so not by this.

**Links that lie.** A page names its links as it likes, but Firefox says where each really goes. It asks when the two don't agree: another site than the name says, a program or another kind of file, an address that says "pay", "delete", "accept" and the like, a bank's or a payment page the name doesn't mention, or a link that runs something instead of going somewhere (`target.rs`).

**What this does not stop.** A button's purpose can't be seen. One that does harm but is called "Show more" is not asked about, unless something was typed there. The AI can also read the page wrongly and propose the wrong thing: the card is there to be read.

## One gate

The assistant, a thread of the AI app and using apps share one way past a card (`gate::clear`), the same cards, log and Stop, and the same facts: locked, chosen by an AI, and whether words of others were read.

- A thread gets to apps with the action `use_apps`, by the same `Service::use_apps` as the assistant, with the same limits, bar, frame and Take over. Once for each message that the person writes, so the limits of one task are the limits of what was asked.
- **The task is the person's last message, word for word.** What the thread's AI adds goes along as background, and the gate never sees it. Files, rules, other threads and answers of a computer are never the task; a thread started again by one of those can't use apps.
- Once a thread holds what others wrote, using apps is strict as well: only looking, scrolling, tabs and honest links are free. Opening an app the person named, searching for their own words and every other button are asked about. Using an app always makes a thread such a one.
- The AI of the thread decides, by the thread's own account or computer. Which Claude uses apps is a choice of its own (`apps_model`, Sonnet 5.6 unless changed).

## Just before each act

A number means the control on the screen the AI was given, even if an act before it in the same answer changed the page. The same app is in front; the control is still there under the same name; Firefox itself says that it is what lies at that point (a hidden button on top of a link is found this way); nothing of the phone's own is over it; the person hasn't touched the screen. For a place in a picture, the picture around it must look as it did. Before Enter, all of the words must have arrived in the box. If anything differs, nothing is touched and the AI is told.

## Stopping

- **A finger on the screen** stops it at once. Two ways to know: the compositor tells of every use that wasn't ours (`ext_idle_notifier_v1`), and `osmund-mobile-keys`, which reads the touchscreen by `ABS_MT_TRACKING_ID`, writes `/run/osmund/touched`.
- **Nobody waits for the AI.** While it thinks, a finger, Take over, a call and the lock show at once. An answer that comes while the person has the phone is kept, but nothing in it is done: the AI gets the screen as it is then.
- **Take over** and **Stop** are in a bar where the status bar was, in the good part of a broken screen.
- It ends by itself after 40 questions to the AI, 60 acts, 10 minutes, or $0.50. Time that the person takes doesn't count.

## The three kinds of AI

| | How | Pictures |
| :-- | :-- | :-- |
| Claude API | Anthropic's computer use tool (`computer_toolset_20260801`) with our own tools beside it. Anthropic also checks what the tool returns for hidden orders | yes |
| Claude Code | the owner's own unmodified `claude`, kept running for the task, all its tools off, answering in our own shape. That extra check is part of the tool, so don't count on it here | yes |
| Own computer | `/v1/chat/completions`. It gets the task, the last 12 steps and the screen each time | no |

From Anthropic's documents, read on 31 December 2026: the tool needs no beta header and adds about 4,500 tokens; pictures may have up to 2,576 dots on the long side and cost one token for each 28 by 28; results must carry `toolset_name`; on the newest models nothing may be taken out of the conversation, so old pictures stay, and the cache makes them cheap. The terms for Claude Code allow someone's own sign-in to the unmodified program. **Giving this to other people** as a feature needs Anthropic's answer first: see ASSISTANT.md.

### What a task costs by API

Worked out from the sizes of our own requests and the published prices. **No real AI was asked**, so real ones may take more steps.

| Task | Questions | Opus 5.6 | Sonnet 5.6 | Haiku 5.5 |
| :-- | --: | --: | --: | --: |
| Reply in a chat | 3 | $0.06 | $0.03 | under $0.01 |
| Fill in and send a form | 5 | $0.09 | $0.04 | under $0.01 |
| Cheapest of 40 in a list | 4 | $0.09 | $0.05 | under $0.01 |
| Six taps on a page that is only drawn | 8 | $0.17 | $0.08 | under $0.01 |
| 25 steps | 25 | $0.43 | $0.21 | $0.01 |

## Measurements

On a laptop that was busy with other work, **not on the phone**, where all of it will be slower. Time that the AI thinks is not in here; a pretend one answers at once.

| | |
| :-- | :-- |
| The assistant itself, a whole task | 0.2 to 1.5 s of processor time, 17 to 40 MB of memory at most |
| A step: act, wait until the app stops moving, look again | 1 to 4 s |
| Reading a page's names | 0.05 to 0.3 s; 1 to 3 s for a whole page with 40 things for sale |
| A picture of the whole screen, and making it small | 0.1 to 0.15 s each |
| Waking Firefox | 0.1 to 0.3 s |
| Firefox once it speaks, one run with and one without | nothing extra while still or scrolling; about half as much processor again to load a page; no more memory that could be told from the noise |

## Another compositor

osmund-wm already speaks every Wayland protocol used here. What it needs is its own version of `sway::front()` in `glass.rs`: the front window's process, name, title and place, and the other windows that can be seen.

## Tests

    cargo test --release -p osmund-assistant --examples --test apps -- --test-threads 1

Real Firefox, a GTK window and foot in a sway nobody sees, with a pretend web and pretend AIs that refuse what the real API would. Needs `sway`, `foot`, `zenity` and `at-spi2-core`; `OSMUND_FIREFOX` names a Firefox, `OSMUND_SHELL_BIN` an osmund-shell; `OSMUND_REQUIRE_APPS=1` makes missing ones a failure.
