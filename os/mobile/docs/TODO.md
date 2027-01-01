# OSmund Mobile: what is left

Jordan's list, in the order we work on it. Nothing is merged before it has run on the phone in the sealed test copy.

| What | State on 1 January 2027 |
| --- | --- |
| Emergency calls from the locked phone | The button is there (999, 112, 111, 101). Never dialled for a test: it stays unproven |
| Calls and texts | Outgoing calls work. Someone ringing the phone, a text each way and long calls are still to be tried |
| OSmund AI app, computer use, voice | All three are on the phone (1 January 2027). In a sealed copy there, with a pretend AI and a recording: a form was filled in and sent after two questions, Stop and Take over work, and the keyboard's microphone key typed what was said. Still to do: a real AI, a real voice, a touch that stops the AI while it is still thinking (now it stops before the next act), and a card that also shows boxes the page had filled in itself |
| AI Hub from the main OS on the phone: threads, sub-threads, attachments, rules, model picker, local models, subscriptions | Being built: phone side in `feat/mobile-ai-app`, desktop side in `feat/ai-hub-link` |
| Damaged screen | On the phone: Settings, Display, Damaged screen. Jordan still has to mark the line and try it |
| Damaged screen on every device, drawn the same way | Core leads the rules (#180). Proposed: the compositor keeps everything out of the broken part on Linux and Windows, the shell has the drawing page |
| The OSmund menu, installer and first-time setup, same flow as the desktop | On the phone. Installing a real app is still to be tried. How it works and what was left out: MENU.md |
| Home: apps anywhere, resizing, grid sizes, adding and removing screens | With the Shell thread |
| Flea, fast and made for touch, instead of our Files page | With the Flea thread |
| Our own compositor (osmund-wm) instead of Sway on the phone | Draws our screens in a sealed test. Before the switch: the lock screen through ext_session_lock, `goodPart` in DisplaySafeArea, and phone-apps without swaymsg |
| Camera | Software ready. The first try needs the phone on the laptop's cable |
| Louder loudspeaker | The clearer sound is installed. Jordan said no loudness test (1 January 2027): do not run it
| Emoji, ordering the terminal keys, swipe typing | Being built: `feat/mobile-keyboard` |
| Notifications: pull-down and lock screen | Not started |
| Bluetooth page: pair, connect, call sound | Tile only |
| Battery life: real sleep, freezing, fewer wake-ups | Not started |
| Graphics chip | Not started; everything is drawn by the processor |
| Android apps | Android begins to start in our sandbox. Needs CONFIG_USERFAULTFD and our own image |
| Fingerprint | Offline work done. The last step can't be undone and needs Jordan's yes |
| eSIM, 5G, 4G and Wi-Fi calling | Not started; Lebara's network refuses 4G calling on this SIM |
| Updates, backup, app store | Not started |
| Calculator, notes, calendar, photos, weather | Built in `feat/mobile-everyday-apps`, tried only in sealed tests on a computer: EVERYDAY.md. Weather is made up until Jordan chooses a source: WEATHER.md. Still to do: playing the camera's own videos, two fingers in our engine |
| Maps | Not started |
| Room in our engine | It stops at 16,384 items without a word, and the phone's pages were at 14,700. Now 13,050 (1 January 2027). The limit should go up, and say so when it is reached |
| Distance sensor, auto-rotate, GPS, NFC | Not started |
