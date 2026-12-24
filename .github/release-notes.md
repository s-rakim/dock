The dock is still there after a restart, and from now on it updates itself. Also fixes icons that changed by themselves, apps that wouldn't open, and pins that went missing.

**Download `Dock.exe`** and open it. You don't have to quit the old one: the new one takes over. This is the last time you need to download it by hand. `Dock_ARM64.exe` is only for PCs with an ARM chip, such as Snapdragon laptops.

**New**
- Starts with Windows without being told to. Untick **Open at Login** if you'd rather it didn't
- Updates itself while you're away from the computer. Look for updates yourself, or switch this off, in the settings under General
- Starts again by itself after a crash
- **Show Report** in the settings, under General, for when an icon misbehaves

**Fixed**
- An app that was slow to start or stuck turned into "Desktop Window Manager", which couldn't be opened
- Icons flickered when an app changed its window title or showed a splash screen first
- Apps that had updated themselves since they were pinned said "not found"
- Pins for Store apps could be missing, and anything pinned to the taskbar later never arrived
- After signing in, some icons could stay blank

The file isn't signed, so SmartScreen will object the first time: **More info**, then **Run anyway**. Tested on Windows 11 and Windows Server 2025; Windows 10 should work but is untested.
