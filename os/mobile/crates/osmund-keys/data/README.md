# Word lists

| File | Made from | Licence |
| --- | --- | --- |
| `en-GB.words` | Spellings: SCOWL 2020.12.07 (Ubuntu packages `wbritish`, `wbritish-small`, `wamerican`), Copyright 2000-2020 Kevin Atkinson and others | SCOWL's own: use, copy, change, distribute and sell for any purpose with its notice, which is in `SCOWL-NOTICE` |
| `en-GB.words`, `en-GB.next` | How often words, and words after each other, occur: counted in the English sentences of [Tatoeba](https://tatoeba.org), December 2026 | CC BY 2.0 FR. Credit: Tatoeba and its contributors. Only counts and runs of up to three words are kept |
| `emoji` | Unicode's `emoji-test.txt` 16.0 and CLDR 48.2 annotations (Ubuntu packages `unicode-data`, `unicode-cldr-core`), made by `examples/make-emoji.rs` | Unicode License v3, in `UNICODE-NOTICE` |
| `not-suggested` | Written for OSmund | MIT |

`en-GB.words` is `word<TAB>how common` (0 to 200, ten times the logarithm of the count; 0 is known but never
guessed). `en-GB.next` is `one or two words<TAB>what often follows, most common first`; `^` stands for the start
of a sentence. `examples/make-words.rs` makes both.
