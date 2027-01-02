# OSmund Mobile: what is left

Jordan's list, in the order we work on it. Nothing is merged before it has run on the phone in the sealed test copy.

| What | State on 1 January 2027 |
| --- | --- |
| Emergency calls from the locked phone | The button is there (999, 112, 111, 101). Never dialled for a test: it stays unproven |
| Calls and texts | Outgoing calls work. Someone ringing the phone, a text each way and long calls are still to be tried |
| OSmund AI app, computer use, voice | All three are on the phone (1 January 2027). In a sealed copy there, with a pretend AI and a recording: a form was filled in and sent after two questions, Stop and Take over work, and the keyboard's microphone key typed what was said. Still to do: a real AI, a real voice, a touch that stops the AI while it is still thinking (now it stops before the next act), and a card that also shows boxes the page had filled in itself |
| AI Hub from the main OS on the phone: threads, sub-threads, attachments, rules, model picker, local models, subscriptions | The app is on the phone. The desktop side, `feat/ai-hub-link`, is under security review; reading and applying changes: `feat/mobile-ai-changes` |
| Damaged screen | On the phone: Settings, Display, Damaged screen. Jordan still has to mark the line and try it |
| Damaged screen on every device, drawn the same way | Core leads the rules (#180). Proposed: the compositor keeps everything out of the broken part on Linux and Windows, the shell has the drawing page |
| The OSmund menu, installer and first-time setup, same flow as the desktop | On the phone. Installing a real app is still to be tried. How it works and what was left out: MENU.md |
| Home: apps anywhere, resizing, grid sizes, adding and removing screens | With the Shell thread |
| Flea, fast and made for touch, instead of our Files page | With the Flea thread |
| Our own compositor (osmund-wm) instead of Sway on the phone | Draws our screens in a sealed test. Before the switch: the lock screen through ext_session_lock, `goodPart` in DisplaySafeArea, and phone-apps without swaymsg |
| Camera | The ultrawide lens takes photos since 1 January 2027; its drivers don't load by themselves yet. A complete app: `feat/mobile-camera-app`. The other three lenses have no driver |
| Louder loudspeaker | The clearer sound is installed. Jordan said no loudness test (1 January 2027): do not run it
| Emoji, ordering the terminal keys, swipe typing | The keyboard is on the phone, swipe typing off by default. Colour emoji needs the shell to read CBDT fonts |
| Notifications: cards, pull-down and lock screen | Built and tested in a nested session: `feat/mobile-notifications`. Still to be tried on the phone. A chat app out of sight is frozen and can't notify yet. How it works: NOTIFICATIONS.md |
| Bluetooth page: pair, connect, call sound | Built, not yet on the phone: `feat/mobile-bluetooth`. The kernel needs low-energy and RFCOMM switched on for newer keyboards and watches, and for calls. Calls could go to a headset by wire; that is off, with steps to try it in BLUETOOTH.md |
| Battery life: real sleep, freezing, fewer wake-ups | Being built: `feat/mobile-battery-life`. Real sleep is worked out on paper first |
| Graphics chip | Passed every step on the phone on 1 January 2027: no wrong pixel, 92 pictures a second at 572 MHz ([GPU.md](GPU.md)). Sway, Firefox and web apps draw with it (`/etc/osmund/mobile/use-gpu`); other apps stay on the processor: `feat/mobile-gpu` |
| Android apps | Android begins to start in our sandbox. Needs CONFIG_USERFAULTFD and our own image |
| Fingerprint | Offline work done. The last step can't be undone and needs Jordan's yes |
| eSIM, 5G, 4G and Wi-Fi calling | Not started; Lebara's network refuses 4G calling on this SIM |
| Updates and backup | Next. Today's updater (off on the phone) replaces only the screens, in Python, and trusts the download's own checksum. Wanted: one signed update for screens, programs and system, tried before it is kept, with the way back; and a backup of the person's own things |
| App store | The installer and its menu are on the phone. A list of our own: not started |
| Calculator, notes, calendar, photos, weather | Built in `feat/mobile-everyday-apps`, tried only in sealed tests on a computer: EVERYDAY.md. Weather is made up until Jordan chooses a source: WEATHER.md. Still to do: playing the camera's own videos, two fingers in our engine |
| Maps | Not started |
| Room in our engine | It stops at 16,384 items without a word, and the phone's pages were at 14,700. Now 13,050 (1 January 2027). The limit should go up, and say so when it is reached |
| Distance sensor, auto-rotate, GPS, NFC | Not started |
