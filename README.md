# Autoclicker

A Windows autoclicker that activates while you hold the left mouse button. No hotkeys, no complicated setup - just hold and click.

## Download

**[Baixar ultima versao](https://github.com/phpont/autoclickerPH/releases/latest)**

Clique no link acima e baixe o `autoclicker.exe`. Execute diretamente, nao precisa instalar nada.

## Features

- Hold left mouse button to auto-click
- Adjustable CPS (clicks per second) from 1 to 100
- Detects physical clicks only, ignores its own simulated clicks
- Minimal, clean interface

## Usage

1. Run `autoclicker.exe`
2. Set your desired CPS with the slider
3. Click "Enable"
4. Hold left mouse button anywhere to auto-click
5. Release to stop
6. Click "Disable" when done

## Requirements

- Windows 10/11

## Building from Source

Se preferir compilar voce mesmo:

```bash
git clone https://github.com/phpont/autoclickerPH.git
cd autoclickerPH
cargo build --release
```

Requer Rust 1.75+. O binario vai estar em `target/release/autoclicker.exe`.

## How it Works

The app installs a low-level Windows mouse hook to detect when you press/release the left button. When clicking is enabled and you're holding the button, it simulates clicks at your configured rate.

The trick is distinguishing your real clicks from the simulated ones. Windows marks injected input with a special flag (`LLMHF_INJECTED`), so we just ignore events with that flag set. This prevents the infinite feedback loop you'd normally get.

## Known Limitations

- Windows only (uses Win32 API directly)
- Some games with anti-cheat may block the input injection
- Very high CPS (80+) might not be perfectly consistent due to thread scheduling

## License

MIT
