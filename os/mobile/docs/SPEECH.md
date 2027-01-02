# Words from speech, on the phone

`crates/osmund-speech` turns speech into words on the phone's own processor. The program is ours, in Rust, with no `unsafe`, no C and no other runtime. Only the weights (the numbers a model learned) are someone else's. Nothing it hears is written down or sent.

On a Pixel 6 Pro it keeps up with live speech on 8.5% of one core.

## For the one who installs it

| File | Where it goes |
| :-- | :-- |
| the program, 1 MB | `/usr/lib/osmund/speech/osmund`. The assistant then lists it as `osmund` |
| `osmund.live`, empty | beside it. It tells the assistant that this engine gives words while someone speaks |
| `model`, 69 MB, with its licence and notice | `/usr/share/osmund/speech/` |

How fast it is on the phone, from a file, with no microphone and no sound played:

    OSMUND_SPEECH_MODEL=./model ./osmund bench sample.wav

Building both:

    RUSTFLAGS="-C target-cpu=cortex-a76 -C linker=rust-lld" cargo build --release -p osmund-speech --target aarch64-unknown-linux-musl
    cargo run --release -p osmund-speech --bin osmund-speech-convert -- <folder> model

`<folder>` holds `model.safetensors`, `config.json` and `tokens.json` from `checkpoints/float32/en-ru-uk` of [TinyASR](https://huggingface.co/TelegramMessenger/TinyASR), commit `0b8ad96`. Without `target-cpu` it works, several times slower: the phone's 8-bit dot product (`sdot`) is then not used.

## Which model, and why

Wrong words in a hundred (fewer is better), all measured here on the same 324 recordings:

| Model | Licence | Numbers in it | Read aloud | Talking | People talking behind | Hiss and rumble |
| :-- | :-- | --: | --: | --: | --: | --: |
| Parakeet 110M (NVIDIA) | CC BY 4.0 | 110 M | 5.1 | 15.9 | 9.9 | 8.2 |
| **TinyASR English** | Apache-2.0 | 61 M | 6.6 | 17.7 | 12.3 | 10.7 |
| **the same, our engine, 8 bits** | | | 6.6 | 15.5 | 12.4 | 9.8 |
| Moonshine v2 Small | MIT | 123 M | 6.4 | 19.2 | 26.0 | 13.6 |
| Whisper base.en | Apache-2.0 | 73 M | 6.6 | 23.3 | 16.2 | 13.2 |
| Moonshine v2 Tiny | MIT | 34 M | 9.3 | 27.5 | 47.8 | 22.7 |

- **The recordings:** 132 sentences read by people from Scotland, Wales, Ireland, the Midlands, the north and the south ([OpenSLR 83](https://www.openslr.org/83/), CC BY-SA 4.0), and 60 pieces of real conversation by Scottish, southern and Irish speakers ([EdAcc](https://huggingface.co/datasets/edinburghcstr/edacc), CC BY-SA 4.0). The last two columns are the read ones with noise added: six other voices 10 dB quieter, or pink noise 5 dB quieter. That is small: a difference of one or two in a hundred proves little. How to fetch them and measure again: `crates/osmund-speech/tests/measure`.
- **Why not Moonshine:** with voices behind, it makes up smooth sentences nobody said. That is the worst mistake for something that acts on what it hears. TinyASR ties every word to a moment in the sound.
- **Why not Parakeet,** which made the fewest mistakes: every moment needs the whole recording, so it can't give words while someone speaks, and it is twice the size. It is the one to try if TinyASR isn't good enough.
- **Not measured here:** Moonshine v2 Medium and the first Moonshine, and Whisper tiny.en. Their makers' averages over public test sets are 6.65, 10 to 13, and worse than base.en.
- **Ruled out by licence:** VoxNexus 24M. Each business that sells it has to register first.
- **Never tried:** Whistle (17 MB, Apache-2.0), Cohere Transcribe 2 Nano (450 M numbers, too large for here).

All of them may be sold in a product. TinyASR asks for its licence and notice to come with it. Its makers trained it mainly on YODAS v3, speech that people put on YouTube under Creative Commons (CC BY 3.0).

## Is our engine right?

Compared with the published PyTorch code on real recordings, with the weights as published: the same best choice at every moment, and no score off by more than 0.00002. `tests/engine.rs` does the same with a tiny random model, whole and live, so CI needs no download and no Python.

In 8 bits, one best choice in 155 changed, and the mistakes stayed the same (the table). The first convolutions stay as they are, because they are small and everything after them depends on them.

## How much work it is

| | Multiplications |
| :-- | --: |
| a second of sound | 890 million |
| each guess kept open, for a second of sound (4 for the final words) | 14 million |
| each piece of a word | 2.6 million |

Measured on the phone with a recording of 7.3 s (Pixel 6 Pro, nice 5, 4 cores allowed):

| | |
| :-- | --: |
| reading the model | 58 ms |
| hearing it whole | 746 ms |
| the words, with 4 guesses | 105 ms |
| live | 8.5% of one core; the slowest step took 37 of the 320 ms it has |
| the final words, begun 0.3 s after the last one | 908 ms |
| most memory | 98 MB |

The inner loop is two `sdot` for 32 products, written by the compiler from plain Rust. `unsafe` code could at most halve that, so there is none. It works on one thread, kept off the four small cores by the rule the camera measured.

## How it is used

- **The assistant:** a WAV file on stdin, the words on stdout. Nothing in the assistant had to change.
- **Live:** `osmund listen` takes 16-bit sound at 16 kHz on stdin and writes lines of JSON: `{"so_far": "..."}` while someone speaks, then `{"words": "..."}` when they have finished (0.8 s of quiet, or no new words for 1.8 s where it is never quiet). The final words are worked out after 0.3 s of quiet, so they are ready by then. The assistant uses it for an engine with a file called `<name>.live` beside it, and shows the words in its sheet as they come.
- **Cancel:** kill the program that asked. All work for it stops.
- **Memory:** the first request starts `osmund serve`, which reads the model (about 110 MB in all) and answers over `$XDG_RUNTIME_DIR/speech.sock`, for its owner only. A minute after the last request it ends, and everything it held is gone. It asks the kernel for no crash dumps.

### Names

A guess that is spelling a likely name gets a little help, and loses it again if the name isn't finished. The names are, in this order and 600 at most: everyone in Contacts by their whole and first names, the installed apps, and places in the UK with the lines of the Tube (`data/places`). The engine asks `telephony` for the contacts itself when listening starts, and waits 0.7 s at most. They stay in memory, and no file or log gets them.

Measured with 237 names to expect, on 49 read sentences with names in them (Farringdon, Gaiman, Kayleigh, Seth Bolster): 22 names right without help, 40 with the help it gives (1.5 a piece), 44 with more (2.5). The names that were said were on the list, so this is the best case. The ordinary recordings got no clearer and no worse with the same list: 6.6, 15.5, 12.4 and 9.8 wrong words in a hundred, against 6.5, 15.0, 13.0 and 9.2 without.

**Lines of the Tube.** "Victoria Line" came out as "Victoria Lowe". With the ten lines in the list, written both ways, 80 of 81 sentences that name one are right, against 64 before (Piccadilly 9 of 9 instead of 2, Bakerloo 8 instead of 0). The 324 ordinary recordings got no worse: 6.5, 15.4, 12.2 and 8.9 wrong words in a hundred (in the order of the table above), against 6.6, 15.4, 12.4 and 9.3 without the lines.

## Voice typing

The microphone key on the keyboard. It is there when the engine chosen for the assistant can do it (`<name>.live`), in boxes for text, names and searches. While it listens, the strip above the keys is red, moves with the voice and shows what it hears. Done keeps what was said, the cross throws it away. It ends by itself after 10 s without a voice.

**It belongs to one box.** `osmund-keys` starts it, reads it and types, because it is the one that knows which box that is and whether it is private.

- It is not offered, and can't be started, for a password, a PIN, a number, an address, a terminal, or a box marked private.
- It ends at once, microphone and all, when the box changes, the keyboard goes, the phone locks or goes dark, or a call rings or runs. What wasn't typed yet is thrown away.
- **Boxes that hide their text without saying so:** one letter is typed first. The rest follows when the box has shown that letter. If it shows dots, or nothing, the letter is taken back and voice typing ends. A program that never says what is in its boxes, and calls one ordinary, is believed.
- "New line" works only where the box takes more than one line. Elsewhere Enter could send a message, so nothing is typed for it.

Said, and typed as a mark: full stop, comma, question mark, exclamation mark, colon, semicolon, hyphen, open and close brackets, open and close quotes, new line, new paragraph. After "a", "the" and the like they stay words ("came to a full stop").

**What an engine has to do:** `<name> type [lines]` opens the microphone, if the switch in quick settings allows it, and writes lines of JSON: `level`, `so_far` (shown, not typed), `put` (typed), and last `over` or `problem`. The word `finish` on its stdin ends it and keeps what was said. Killing it cancels.

The shell's requests are `talk`, `talk` with `"on": false`, and `hush` (see [`KEYBOARD.md`](./KEYBOARD.md)). Tests: `test-keyboard.py` types into real programs, `test-keyboard-voice.sh` presses the key in the real phone session. Both use a stand-in for the engine: no microphone, no sound.

## Spoken answers

Off until its owner turns on "Say short answers aloud" in Settings, Assistant. Our own engine, `osmund-voice`, in the same crate: no `unsafe`, no C, nothing sent.

**When it is quiet:** in Silent, in a call, while something rings, while a microphone listens (the assistant's or the keyboard's), and when the shell can't say what is going on. A finger anywhere on the screen, the power button, Stop, closing the sheet or a new request ends it, program and all. `osmund-assistant/src/aloud.rs` looks every 50 ms; the shell is asked in a thread of its own, so that a slow answer can't keep a finger waiting.

**What is said:** up to about 220 letters, in whole sentences. Of a longer answer the beginning, and then "The rest is on the screen". `src/reading.rs` turns figures into words the British way: 7:30, £3.50, 3/4/2026 (the third of April), 07700 900123. Links and signs for the eye are left out. Answers in the AI app's threads are not said. The text goes to the voice on its stdin: it is in no list of programs, and in no file but the assistant's own log.

### The model

[Phonon 31M](https://huggingface.co/gradium/phonon-31m-en) for English, commit `a924866d`, with two British voices from [phonon-voices](https://huggingface.co/gradium/phonon-voices), Maeve and Alfie. **Both are Apache-2.0: selling is allowed**, with the licence and notice that go with them (`data/NOTICE-VOICE`). There are 15 British voices; each more is 6 MB.

| | |
| :-- | --: |
| Model file, 8 bits, two voices | 48 MB |
| Program | 0.7 MB |
| Memory while it speaks, and none after | 65 MB |
| Products for a second of speech | 3.6 thousand million |

**Is our engine right?** In full, without chance in it, it made the same number of steps as the published network, and sound that differs by 51 to 81 dB less than it is loud (three sentences). `tests/voice.rs` checks it in CI with a tiny random model.

**Can it be understood?** 40 typical answers, 290 words, were written to files and read by our own speech engine: 11 words wrong for each voice, in 8 bits and in full alike. About half of those are the listener's spelling ("reign" for "rain"). Nobody has listened to it yet: nothing was played.

**Speed.** Not measured on the phone. The speech engine managed 9 thousand million products a second there, so a second of speech should take about 0.4 s, and the first word should come 0.2 to 0.3 s after the answer. If the phone is too busy to keep ahead, it makes more before it begins, so words don't break up. To measure, without a sound:

    OSMUND_VOICE_MODEL=./model ./osmund bench

| File | Where it goes |
| :-- | :-- |
| the program | `/usr/lib/osmund/voice/osmund` |
| `voices`, their names, one to a line | `/usr/lib/osmund/voice/voices` |
| `model`, with its licence and notice | `/usr/share/osmund/voice/` |

To make the model again: `osmund-voice-convert <folder> model maeve=<file> alfie=<file>`, with `model.safetensors`, `config.json` and `tokenizer.json` of Phonon, and `voices/6PWnV0Nq4wu7RVBT.safetensors` and `voices/X6NceqF285Gr04gb.safetensors`.

## Not tested

- On the phone: heat, battery, and its own microphone with this model.
- Real noise: a car, a street, wind, music. Far away from the phone. Children.
- Voice typing with a real voice on the phone.
- Spoken answers on the phone, and how they sound to a person.
- More than English. Names from outside Britain were only tried in small numbers.
