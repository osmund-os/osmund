# xdg-desktop-portal-osmund

Zero-unsafe Rust XDG Desktop Portal backend for OSmund Linux (`osmund-wm` + `osmund-shell`), replacing `xdg-desktop-portal-hyprland` (issue #212).

## Interfaces
- `org.freedesktop.impl.portal.Screenshot` (`Screenshot`, `PickColor`) via `grim` (`zwlr_screencopy_manager_v1`) and `slurp`.
- `org.freedesktop.impl.portal.ScreenCast` (`CreateSession`, `SelectSources`, `Start`) delegating selection and per-app remembrance to `/usr/local/bin/obuntu-share-picker`.
- `org.freedesktop.impl.portal.GlobalShortcuts` (`CreateSession`, `BindShortcuts`, `ListShortcuts`, `Activated`/`Deactivated`) with `hyprland_global_shortcuts_manager_v1` wire encoding.

## Activation
Installed side by side with `xdg-desktop-portal-hyprland`. Selected only when `XDG_CURRENT_DESKTOP` starts with `osmund` (`OSMUND_OWN_SESSION=1`), leaving existing Hyprland sessions untouched.

## Testing
```bash
cargo test --manifest-path os/linux/rust/xdg-desktop-portal-osmund/Cargo.toml
```
