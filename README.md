<img src="assets/dock.png" width="96" alt="">

# Dock

Hides the Windows taskbar and puts a Mac-style dock in its place. One file, no installer, nothing to set up. Quit it and your taskbar is back exactly as it was.

![The dock with the cursor over Notepad](assets/screenshot.png)

## Running it

Download [Dock.exe](https://github.com/s-rakim/dock/releases/latest/download/Dock.exe) ([ARM version](https://github.com/s-rakim/dock/releases/latest/download/Dock-arm64.exe)) and open it. The apps pinned to your taskbar move over on first run.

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
| Right-click the line | Hiding, magnification, size, settings, quit |

An app that wants attention hops. The coloured grid opens Start, the switches open Quick Settings, and the date opens notifications and the calendar.

The dock lives on your main display. Taskbars on other displays are hidden along with it.

Tray icons still live on the real taskbar. **Show Tray Icons** in the right-click menu brings it up until you click elsewhere.

## Settings

`%APPDATA%\Dock\config.toml`, or **Dock Settings…** in the menu. Saved changes apply straight away.

```toml
size = 52.0            # icon size
magnify = true
zoomed = 88.0          # icon size under the cursor
autohide = false
click_minimizes = true
tiles = true           # same rounded tile behind every icon
theme = "auto"         # auto, light or dark
launchpad = true
control_center = true
calendar = true

[[pin]]
name = "Notes"
target = 'C:\Windows\notepad.exe'
args = ""
```

## If something goes wrong

A second, idle copy of the program waits in the background and restores the taskbar if the dock crashes or gets killed. If you ever do end up without one, run `Dock.exe --restore`, or restart Windows Explorer from Task Manager.

## Building

```
cargo build --release
```

Rust 1.85 or newer. Every push is built for x64 and ARM, then [run on a real desktop](tests/desktop.ps1): the script clicks and drags its way around the dock, crashes it, and checks the taskbar comes back. When the version in `Cargo.toml` is new, the result is published as a release.

MIT licensed. Not affiliated with Apple or Microsoft.
