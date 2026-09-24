# AutoClicker

A tiny autoclicker for Windows.

Pick your CPS, toggle it with a configurable global bind, then hold left click. Let go and it stops.

That's basically the whole thing.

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

1. Open AutoClicker
2. Pick how many CPS you want
3. Use the global toggle bind (`V` by default) or the `Auto click` switch
4. Hold left click
5. Let go to stop clicking; use the bind again to disable the autoclicker

Click `Toggle bind` to capture another single key or mouse button. Right mouse, middle mouse, Mouse 4 and Mouse 5 are supported; `Esc` cancels bind capture.


## Under the hood

It's written in Rust and talks directly to Win32.

The binary is really simple and does not use any UI framework. The release binary is currently around 280 KB.

The app listens for the physical left mouse button and generates clicks only while you're holding it.

Some games or apps may block synthetic input, especially stuff running as Administrator or protected by anti-cheat.

## Building from source

If you actually want to mess with the code:

```text
cargo build --release
````

The project currently targets Windows x64.

## Made by

Paulo Pontarolo

## License

MIT