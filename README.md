# AutoClicker

A tiny autoclicker for Windows.

Hold a mouse button or key and it repeats while you hold it. Or let a few of them repeat on their own. One global toggle turns everything on and off, and an emergency key always turns it off.

## Why does this exist?

When I was like 10, I used this Minecraft hacked client called Jigsaw.

It had an autoclicker I really liked because of one specific thing: there was no keybind to keep toggling it on and off. You just held the left mouse button, it clicked while you were holding it, and the second you let go, it stopped.

For some reason I never really found another standalone autoclicker that worked exactly like that.

So years later I just made one to satisfy my inner child lol.

## Download

Grab the latest `.exe` from the [Releases](https://github.com/phpont/autoclickerPH/releases) page.

No installer. Just download it and run it.

Windows 10 and 11, x64.

## How to use it

Out of the box it behaves like before: Left Mouse, Hold, 20 per second, toggle `V`.

1. Open AutoClicker
2. Press the toggle (`V` by default) or use the switch
3. Hold left click; let go to stop
4. Press the toggle again to turn it off. `F12` always turns it off

### Actions

Click `Edit` to change things. Repeating stops while you edit and stays off after you save.

- Up to 16 actions, each a mouse button or key
- **Hold** repeats the input only while you physically hold it
- **Continuous** repeats while AutoClicker is on. If you press that same input yourself, it pauses until you let go
- Rate is 1 to 100 pulses per second per action. A pulse is one press and release
- `+ Add action` and the input buttons wait for you to press something. `Esc` cancels

Supported action inputs: Left, Right and Middle Mouse, Mouse 4 and 5, A to Z, 0 to 9, Space, Enter, Tab, Backspace, arrows, Home, End, Page Up, Page Down, Insert, Delete, F1 to F24.

The toggle and the emergency stop can also use left/right Shift, Ctrl and Alt, and numpad keys. Left Mouse can't be a shortcut, and `Esc` is reserved. An input can only be used once across actions and shortcuts.

### Safety rules

- It always starts off, and never turns itself back on after a save, a lock, sleep or an error
- It never clicks or types into its own window. Enabling from the window waits until you switch to another one, and focusing the window again turns it off
- Locking Windows, signing out, disconnecting or sleeping turns it off
- If something fails, it stops and tells you why

## Settings

Settings live in `%LOCALAPPDATA%\AutoClicker\settings.ini`:

```ini
schema_version=2
toggle=keyboard.v
emergency=keyboard.f12
action=mouse.left,hold,20
action=keyboard.space,continuous,5
```

Old settings files from 0.3 are upgraded automatically. If the saved toggle isn't supported anymore it goes back to `V` and the app tells you. If the toggle was `F12`, the emergency stop becomes `F11`.

A broken file, or one from a newer version, is never overwritten silently. The app runs with defaults and offers `Reset`, which keeps the old file as `settings.ini.bak`. Saving writes a temporary file and swaps it in, so a failed save leaves the previous file alone.

## Limits

- Keys are logical keys, so letters follow your keyboard layout. Numpad keys with Num Lock off and numpad Enter are not the same as arrows or Enter
- Swapped primary/secondary mouse buttons are not supported when Left or Right Mouse is used; it refuses to start
- Windows may silently remove input hooks if the system is under heavy load. If that happens, shortcuts stop working; clicking the AutoClicker window always turns it off
- Some games or apps block synthetic input, especially stuff running as Administrator or protected by anti-cheat. Windows doesn't say why input was rejected
- Repeating a key you're physically holding changes what apps see, since Windows can't tell the two apart cleanly
- It doesn't work on the lock screen or UAC prompts

## Under the hood

It's written in Rust and talks directly to Win32. No UI framework.

Three threads: the window, a low-level hook thread that only forwards the inputs that matter, and an engine thread that owns all timing and emission. Timing uses QPC and a high-resolution waitable timer, one per app, with each action on its own fixed-rate schedule. Missed periods are skipped, never replayed.

## Building from source

```text
cargo build --release
```

The project targets Windows x64 (`x86_64-pc-windows-msvc`).

## Made by

Paulo Pontarolo

## License

MIT
