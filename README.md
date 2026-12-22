<img src="assets/dock.png" width="96" alt="">

# Dock

Hides the Windows taskbar and puts a Mac-style dock in its place. One file, no installer, nothing to set up. Quit it and your taskbar is back exactly as it was.

![The dock with the pointer resting on Notepad, showing its window](assets/screenshot.png)

## Running it

Download [Dock.exe](https://github.com/s-rakim/dock/releases/latest/download/Dock.exe) and open it. (There is also a [native build for ARM PCs](https://github.com/s-rakim/dock/releases/latest/download/Dock_ARM64.exe), such as Snapdragon laptops. It won't open on any other.) The apps pinned to your taskbar move over on first run.

The file isn't signed, so SmartScreen will object the first time: **More info**, then **Run anyway**.

To keep it, right-click the line near the right end of the dock and tick **Open at Login**. That copies the program to `%LOCALAPPDATA%\Programs\Dock` and adds it to Installed apps, which is also where you uninstall it.

Made for Windows 11. It should run on Windows 10 1903 or later, with a solid background instead of frosted glass, but that is untested.

## Using it

| | |
|---|---|
| Click an app | Open it, or bring it forward. Click again to minimise, or to step through its windows |
| Middle-click, Shift-click | New window |
| Drag along the dock | Rearrange. Dragging a running app keeps it there for good |
| Drag off the dock | Remove |
| Drop a program on the dock | Pin it |
| Drop a file on an app | Open the file with that app |
| Drop a file on the bin | Recycle it |
| Right-click an app | Its windows, Keep in Dock, Show in File Explorer, Quit |
| Rest the pointer on an app | Live previews of its windows. Click one to switch to it, or its red dot to close it |
| Right-click any icon | **Change Icon…** |
| Right-click the line | Hiding, magnification, size, settings, quit |

An app that wants attention hops. The Windows logo opens Start, the switches open Quick Settings, and the date opens notifications and the calendar. The weather opens a forecast, once you have chosen a place.

The dock lives on your main display. Taskbars on other displays are hidden along with it.

Tray icons still live on the real taskbar. **Show Tray Icons** in the right-click menu brings it up until you click elsewhere.

## Settings

![The settings window](assets/settings.png)

Right-click the line and choose **Dock Settings…**. Changes show on the dock as you make them.

- **Icons**: original, light, vivid, dark or tinted, for all of them at once. Pick a single icon to give it your own picture, tile color or name, or drop a picture on it.
- **Dock**: theme, size, magnification, spacing, distance from the edge, and which built-in icons to show.
- **Windows**: whether the dock stays, hides, or only makes way for windows that reach it, and when to show previews.
- **Weather**: the place and the unit. Forecasts come from [Open-Meteo](https://open-meteo.com), which is asked nothing until you search for a place.

It is all kept in `%APPDATA%\Dock\config.toml`, which you can edit by hand too.

## If something goes wrong

A second, idle copy of the program waits in the background and restores the taskbar if the dock crashes or gets killed. If you ever do end up without one, run `Dock.exe --restore`, or restart Windows Explorer from Task Manager.

## Building

```
cargo build --release
```

Rust 1.85 or newer. Every push is built for x64 and ARM, then [run on a real desktop](tests/desktop.ps1): the script clicks and drags its way around the dock, crashes it, and checks the taskbar comes back. When the version in `Cargo.toml` is new, the result is published as a release.

MIT licensed. The icon tiles and the look of the settings window are adapted from [Muelle](https://github.com/crafter-station/muelle), also MIT; see [THIRD-PARTY.md](THIRD-PARTY.md). Not affiliated with Apple or Microsoft.
