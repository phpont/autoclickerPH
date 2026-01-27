# Autoclicker

A Windows autoclicker that activates while you hold the left mouse button. No hotkeys, no complicated setup - just hold and click.

## Features

- Hold left mouse button to auto-click
- Adjustable CPS (clicks per second) from 1 to 100
- Detects physical clicks only, ignores its own simulated clicks
- Minimal, clean interface

## Requirements

- Windows 10/11
- Rust 1.75+ (for building from source)

## Installation

### Pre-built Binary

Grab the latest release from the releases page and run `autoclicker.exe`.

### Building from Source

```bash
git clone https://github.com/youruser/autoclickerPH.git
cd autoclickerPH
cargo build --release
```

Binary will be at `target/release/autoclicker.exe`.

## Usage

1. Run `autoclicker.exe`
2. Set your desired CPS with the slider
3. Click "Enable"
4. Hold left mouse button anywhere to auto-click
5. Release to stop
6. Click "Disable" when done

## How it Works

The app installs a low-level Windows mouse hook to detect when you press/release the left button. When clicking is enabled and you're holding the button, it simulates clicks at your configured rate.

The trick is distinguishing your real clicks from the simulated ones. Windows marks injected input with a special flag (`LLMHF_INJECTED`), so we just ignore events with that flag set. This prevents the infinite feedback loop you'd normally get.

## Project Structure

```
src/
  main.rs        - entry point, window config
  app.rs         - UI logic
  clicker.rs     - click simulation thread
  error.rs       - error types
  input/
    mod.rs       - module exports
    hook.rs      - Windows mouse hook
```

## Testing

```bash
cargo test
```

Tests cover timing calculations and CPS bounds. The hook/click logic needs manual testing since it requires actual mouse input.

## Known Limitations

- Windows only (uses Win32 API directly)
- Some games with anti-cheat may block the input injection
- Very high CPS (80+) might not be perfectly consistent due to thread scheduling

## License

MIT
