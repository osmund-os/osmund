# The menu on the phone

Super+Space on a computer and the search box on the phone open the same menu: one file,
`os/linux/overlay/usr/share/obuntu/menu/obuntu-menu.json`. The image puts it at the same place,
`/usr/share/obuntu/menu/obuntu-menu.json`. A live update, which replaces only the shell's folder, has the same file in
it. There is no second list to keep.

| In an entry | Means |
|---|---|
| no `phone` | for computers only |
| `"phone": "page:wifi"` | on both; on a phone it opens that page of Settings |
| `"phone": "open:files"` | opens a page of the phone (`OPENS` in `panels/PhoneMenu.js`) |
| `"phone": "get:brave"` | shows that app's install page; how it is installed is in `/usr/share/osmund/mobile/get-apps` |
| `"phone": "do:lock"` | does one thing (`DOES` in `panels/PhoneMenu.js`) |
| `"phone": "web:https://..."` | opens a web page |
| `phone_label` | the words on a phone, where the computer's would be wrong |
| `phone_needs` | shown once the phone has that page: `ai`, `install`, `appsettings`, `tasks` |
| `phone_items` in a section | entries only a phone has |

A section with nothing for a phone isn't shown. A section with one entry is that entry. Computers ignore all of it.
The order is the file's order. `os/mobile/tests/test-phone-menu.mjs` checks that each entry opens something that is
there, and that each one left out is in the list below.

## How it is opened

The search box on home; on iOS a swipe down too; the search box or Menu at the top of all apps (a swipe up, or left on iOS); and a
side button, when Settings, Buttons says so. A search finds, in this order: apps, contacts, settings, menu entries,
files, sums and units, and the web. As on a computer, things to install show when asked for ("install brave"), or when
no app on the phone has that name; removing shows when asked for.

## Installing

`apps get <id>` (see the top of `/usr/lib/osmund/apps`) says how far it is and ends in plain words: no internet, no
room, no version for phones, busy, stopped. Downloads can be stopped; putting a package in place can't. Ubuntu packages and Flathub
apps go through the root side, `apps-root`, which takes only names in `get-apps`. AI tools go into the person's own
folder with npm. Web apps open in Firefox, each with its own sign-in. `apps drop <id>`, or Uninstall on home, removes one.

## First-time setup

The desktop's wizard is Welcome & Profile, Desktop & Layout, Core Apps, Optional Modules, Disk & Account, Review. What
was different on the phone, and what it is now:

| Desktop | Phone before | Phone now |
|---|---|---|
| Language, keyboard and account are in the steps | Language was a small list under Welcome | Language is the first step; its rows are big enough for a finger |
| Wi-Fi is optional | the same | the same |
| Name and password | name, then PIN | the same |
| Layout and theme | two looks | style (OSmund, iOS, Android) and look on one step |
| Extras are opt-in, telemetry off | not there | Privacy: location, camera and microphone, with nothing sent |
| Local AI & Voice is opt-in | not there | AI: off unless chosen |
| Core Apps: pick a browser, and more | not there | Apps: nothing is ticked; what is ticked installs after the first unlock |
| Review & Install | straight to the end | a list of what was chosen, and the same words |
| Disk, encryption, file manager, Windows, antivirus, organisation | not there | left out: they have no part on a phone |
| | not there | SIM: whether the phone sees it |
| | not there | Damaged screen: first after language, as the rest may not be readable without it |

Setup stops by itself on a phone that is set up: the service has a condition, the helper refuses, and the screen closes.

## Putting it on a phone, and taking it off

The image build does all of this. By hand, as root, with a copy of each thing that is replaced:

1. `core/ui/quickshell/` to `/usr/share/osmund/mobile/quickshell/`
2. the menu file to `/usr/share/obuntu/menu/obuntu-menu.json`
3. `get-apps` to `/usr/share/osmund/mobile/`; `apps`, `apps-root`, `ai-clis`, `mobile-setup` and `osmund-mobile-keys` to `/usr/lib/osmund/`
4. `osmund-apps.socket` and `osmund-apps@.service` to `/etc/systemd/system/`, then `systemctl daemon-reload`,
   `systemctl restart osmund-apps.socket osmund-mobile-keys` and, when nobody is in a call, `systemctl restart osmund-phone`

To go back, put the copies back and do step 4 again. Apps that were installed stay; `apps drop <id>` removes them first.

## Left out

**A whole computer's windows, bars and desktop; a phone shows one app at a time.** `apps_grid` `layout_osmund`
`layout_windows_11` `layout_macos` `layout_omarchy` `layout_ubuntu` `icons` `corners` `cursor` `dock` `dock_spacedock`
`bar_toggle` `launcher_style` `dock_previews` `topbar` `spacedock_settings` `window_layout_mode` `morphglass` `titlebars` `gaps`
`opacity` `animations` `transparency` `win_pop` `win_aspect` `win_desktop` `win_closeall` `layout` `layout_float` `snap_left`
`snap_right` `snap_maximize` `snap_center` `window_focus` `hyprscroll` `cfg_hypr` `plugins` `lrn_hypr` `lrn_keys` `rs_bar` `upd_hypr`

**The phone does it somewhere else.** In the keyboard: `clipboard` `emoji` `input_method`. In the entry beside it:
`mode_toggle` `and_remove` `rem_wa` `rem_show` `rem_clear` `inst_pkg` `ai_setup` `ai_connect` `ai_provs` `ai_pilot_bar` `sec_ceplus`. In first-time
setup: `inst_appset` `sys_customize` (it must not run again on a phone in use). Already true: `svc_ts` (Tailscale comes with the phone) `priv_harden` `priv_brw`.

**No such page or service on the phone yet.** `theme` `theme_back` `theme_cycle` `theme_install` `wallpaper` `wall_next` `wall_add`
`wall_theme` `fonts` `nightlight` `notif_history` `notif_restore` `notif_clear` `screensaver` `ss_preview` `net_vpn` `net_vpn_file` `net_settings`
`net_dns` `net_host` `wifi_powersave` `spd_net` `reg_tz` `reg_loc` `formats` `hw_power` `perf_mode` `perf_battery_limit` `perf_status` `perf_zram`
`hw_mem` `record_screen` `shot_last` `ocr` `qr` `color` `transcode` `purge` `clip_wipe` `priv_redact` `sec_fp` (the reader is in `feat/mobile-fingerprint`)
`sec_fido2` `voice_handsfree` `ai_dict_set` `voice_train` `voice_models` `ai_vis` `ai_sel` `ai_voice_c` `ai_voice_lv` `ai_guide` `ai_route` `ai_triage`
`net_conn` `inst_web` `def_sync` `sys_snap` `upd_time` `rs_audio` `rs_wifi` `rs_bt` `rs_night` `rs_input` `svc_problems` `ai_diag` `cfg_terminal`
`git` `ssh_github` `dev_env` `dev_new` `dev_proj` `dev_skills` `tui_apps` `test_dbs`

**No version for a phone's processor.** `dropbox` `gm_steam` `gm_lutris` `minecraft` `mac_compat` `rem_mac_compat`

**It would install, and not be usable.** `heroic` (its games are for PCs) `sunshine` (streams a PC's screen) `gfn` `xcloud` (they refuse
Firefox) `ed_zed` (needs the graphics chip, which the phone doesn't draw with yet) `cli_docker` `dev_kvm` (need kernel parts the phone hasn't)

**Installed by running a script from the web, which the phone doesn't do.** `ai_cursor` `ai_agy` `ai_kiro` `ai_aider` `dev_bun` `dev_deno`
`dev_mise` `ai_ollama` `ai_whisper` `ai_owhisp` `def_voice_models` `svc_gliff` `svc_console`

**Would install what nothing has checked.** `inst_deb` `inst_appimg` `rem_appimg` `and_store`

**Windows programs and the desktop's Android runtime.** `win_run` `win_store` `win_ms_store` `win_add` `win_file` `win_settings` `win_setup` `win_vm`
`win_remove` `win_check` `and_setup` `and_runtime` `and_doctor`

**For a PC that talks to a phone.** `net_phone` `net_remote` `net_gliff` `dev_phone_vscreen`

**Hardware of a PC.** `fine_brightness` `kbd_light` `input` `touchpad` `touchscreen` `hw_gpu` `gpu_mode` `gpu_accel` `hw_quirks` `hibernation`
`hibernate` `awake` `sys_susp` `sys_bios` `sys_windows` `sys_disk` `sec_secureboot` `sec_sb` `sec_tpm` `upd_fw` `upd_kernel`

**An Ubuntu desktop's upkeep, and things for administrators.** `preinstalled` `rem_gnome` `priv_canon` `priv_net` `priv_cli` `sec_ufw` `sec_login`
`sec_sudo` `sec_backports` `sec_pro` `sec_trivy` `sec_confine` `sec_aa` `svc_trivy` `svc_malware` `svc_usb` `svc_aide` `cli_lynis` `sec_docker`
`sec_usb` `sec_enterprise_center` `sec_org` `sec_policy` `sec_directory` `def_profile` `migrations` `upd_sync` `sys_logout` `sys_lock_ai` `lrn_ceplus`
`rem_ts` (the phone needs it) `sec_evid` `sec_compl` `sec_qualys` `sec_qualys_mode` `sec_qualys_now`

**Made for a computer's own AI tools.** `ai_scratch` `ai_cua_mac` `ai_setloc` `ai_loccl` `ai_sandbox` `ai_cua_doc` `ai_bench` `ai_cua_bnc` `ai_cua_mod`
`ai_cua_brw` `ai_syncmcp` `ai_mcp` `ai_disc` `sys_speed_bench` `spd_disk`
