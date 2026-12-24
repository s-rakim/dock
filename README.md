<img src="assets/dock.png" width="96" alt="">

# Dock

Hides the Windows taskbar and puts a Mac-style dock and menu bar in its place. One file, no installer, nothing to set up, and it keeps itself up to date. Quit it and your taskbar is back exactly as it was.

![The dock with the pointer resting on Notepad, showing its window](assets/screenshot.png)

![The island with a song playing](assets/island.png)

## Running it

Download [Dock.exe](https://github.com/s-rakim/dock/releases/latest/download/Dock.exe) and open it. (There is also a [native build for ARM PCs](https://github.com/s-rakim/dock/releases/latest/download/Dock_ARM64.exe), such as Snapdragon laptops. It won't open on any other.) The apps pinned to your taskbar move over, and so does anything you pin there later.

The file isn't signed, so SmartScreen will object the first time: **More info**, then **Run anyway**.

It copies itself to `%LOCALAPPDATA%\Programs\Dock` and starts with Windows from then on, so you can delete the download. If you don't want that, right-click the line near the right end of the dock and untick **Open at Login**. To remove it altogether, look for Dock under Installed apps. `Dock.exe --portable` runs it from where it is and changes nothing about how Windows starts.

### Updates

Every six hours the dock asks GitHub whether there is a new release. If so, it downloads it, compares its checksum with the one GitHub lists, and changes over once you have been away from the mouse and keyboard for three minutes, or the next time you sign in. You can also look for one yourself, or switch this off, in the settings under **General**.

Runs on Windows 11, and on Windows 10 1903 or later.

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
| Drag the menu bar's lower edge | Make it bigger or smaller |

An app that wants attention hops. The Windows logo opens Start, the gear opens Settings, and the date opens notifications and the calendar. The weather opens a forecast, once you have chosen a place.

The dock lives on your main display. Taskbars on other displays are hidden along with it.

If an app covers the whole screen, push the pointer against the bottom edge for a moment and the dock comes up over it. That can be switched off under **Windows** in the settings, for games.

### The menu bar

What else was on the taskbar is along the top of the screen: the arrow for hidden apps, tray icons that always show, the weather, Wi-Fi, search, Control Center, sound, battery, date and time. Click them and Windows' own flyouts open underneath. Each can be left out. Your own apps can go there too: right-click one on the dock and choose **Add to Menu Bar**. On the left are a Windows menu, with Sleep, Restart and the like, and the app you are in. It writes in black or white, whichever reads better on your wallpaper.

The black pill in the middle is the island. It shows what is playing, and tells you when the volume changes or the charger goes in. Click it for the player, or for a clock when nothing is on.

### Liquid glass

The dock is clear, and its rim bends whatever is behind it. That takes live pictures of the windows underneath, for which it uses a part of Windows that isn't documented. The dock tries it out in a separate process first, again after every Windows update, and falls back to frosted glass if it doesn't work. The pictures are drawn and forgotten, never saved or sent.

## Settings

![The settings window](assets/settings.png)

Right-click the line and choose **Dock Settings…**. Changes show on the dock as you make them.

- **Icons**: original, logos only, light, vivid, dark or tinted, for all of them at once. Logos only means no tiles anywhere, not even those an app has built into its icon. Pick a single icon to give it your own picture, tile color or name, or drop a picture on it.
- **Dock**: theme, background (liquid glass, frosted, or none, which leaves only the icons), size, magnification, spacing, distance from the edge, and which built-in icons to show.
- **Menu Bar**: whether there is one, its height, the island, and what is on it, your own apps included.
- **Windows**: whether the dock stays, hides, or only makes way for windows that reach it, whether it comes up over fullscreen apps, and when to show previews.
- **Weather**: the place and the unit. Forecasts come from [Open-Meteo](https://open-meteo.com), which is asked nothing until you search for a place.

It is all kept in `%APPDATA%\Dock\config.toml`, which you can edit by hand too.

## If something goes wrong

A second, idle copy of the program waits in the background. If the dock crashes, it restores the taskbar and starts the dock again, up to three times in a row. If you end the dock from Task Manager, you just get the taskbar back. Only when the computer shuts down does it stay hidden, so that you don't see it on the way to the dock the next time. If you ever do end up without one, run `Dock.exe --restore`, or restart Windows Explorer from Task Manager.

If an icon is wrong or won't open, **Show Report** in the settings, under General, writes down what the dock knows about every app and what happened lately. Nothing is sent anywhere. It does list window titles, so read it before you share it.

## Building

```
cargo build --release
```

Rust 1.85 or newer. Every push is built for x64 and ARM, then [run on a real desktop](tests): the scripts click and drag their way around the dock, open awkward apps, restart Windows Explorer, install an update, crash it, and check the taskbar comes back. When the version in `Cargo.toml` is new, the result is published as a release.

MIT licensed. The icon tiles and the look of the settings window are adapted from [Muelle](https://github.com/crafter-station/muelle), also MIT; see [THIRD-PARTY.md](THIRD-PARTY.md). Not affiliated with Apple or Microsoft.
