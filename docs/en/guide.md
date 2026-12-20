# Getting started with SoundHotkeys

[README](../../README.md) · [На русском](../ru/guide.md) · [Profiles and troubleshooting](profile.md) · [Build from source](../development/build.md)

## Play a clip from another window

1. Install the application from [Releases](https://github.com/ttsbard/SoundHotkeys/releases) or [build it from source](../development/build.md).
2. In **Settings → Audio Devices**, choose headphones as the main device and leave the secondary device at **None**.
3. Select a board on the left or choose **Add Soundboard**. Use **Add sounds** to pick one short MP3, WAV or OGG clip, leave **Move sound** off and click **Add**.
4. **▶** on the card plays the clip, and **■** or the middle mouse button stops it. Click the name or the shortcut on the card to open the editor: click **Assign** in the hotkey field and press a combination such as Ctrl + Alt + 1. The field captures the combination as soon as you press the main key. Click **Save**.
5. Right-click the card, or its **⋮** button, for the menu: **Edit**, **Duplicate**, **Move**, **Show in Explorer**, **Delete**. Deleting asks for a confirmation: the clip leaves the application and the audio file stays on disk. Cancel or Escape changes nothing. Dragging rearranges the board without opening the editor.
6. Switch to another window and try the shortcut. In the hotkey field, **Change** records another combination and **Clear** removes the binding; a recording stops on **Cancel** or the first Esc, and the field keeps the combination it had. If another action uses that shortcut, the app identifies it and keeps the existing assignments. Choose another shortcut or clear the old assignment first.

## Hotkeys, quick settings and the tray

Hold Ctrl, Alt, Shift or Win for F1–F12. Windows may refuse F12 because it is reserved for debugging. Letters, top-row digits, Space, Tab and Enter need Ctrl, Alt or Win. Num Lock cannot be assigned.

You can assign keypad digits, decimal and arithmetic keys on their own. While a single-key shortcut is active, other apps lose normal input from that key. If NumPad 1 sends End, recording continues. Turn on Num Lock and check how Shift affects the key. An older End binding stays End until you record NumPad 1 again.

In **Settings → Hotkeys**, give **Stop all sounds** a shortcut of its own. The **Quick Settings** button next to **Stop All** opens the switches above the list: **Keybinds** turns the shortcuts on and off; **A new sound doesn't stop the previous one** is off by default — every launch stops the sound before it, and turning it on lets sounds play together; **Repeat the sound until stopped** keeps a clip going until it is stopped. **Stop All** stops everything at once. The tray menu has the same switches.

## Startup and window behavior

In **Settings → Startup and window behavior**:

- **Run at Windows sign-in** adds an autostart entry for the current user, with no administrator rights, and **Start minimized to the tray**, available while it is on, starts the app in the tray with no window. A start by hand always shows the window.
- **Process keybinds only on key release** is off by default. When enabled, the action runs as soon as you release any key in the shortcut. This setting does not affect recording.

The title bar buttons are configured independently:

| Setting | Options (default first) |
| --- | --- |
| **When minimized** | **On the taskbar** · **Hide in the tray** |
| **When the close button is clicked** | **Hide in the tray** · **Quit** |
| Always end the application | The **Quit** button, the close command in the tray menu, Alt+F4, the system close |

While the window is hidden in the tray, SoundHotkeys keeps running in the background — the hotkeys and the sounds keep working, and the tray icon brings the window back. The window remembers its position, size and maximized state and reopens centered if the saved position is no longer on a connected screen.

## Appearance and zoom

**Settings → Language and theme** picks the interface language and the theme, dark (the default) or light. Settings are saved as soon as they change — there is no Save button, the light theme applies at once, and **Back** or Esc only leaves the page. After a start and on the way back from the tray, the window opens in the saved theme and at the saved zoom. **Settings → Zoom factor** sets the zoom; the Ctrl shortcuts from the hint under it change it, and Ctrl + 0 resets it to 100%.

## Folders and moving the library

**Settings → Folders** shows the two profile folders, and **Open** on each row shows it in the file manager. The **Configuration folder** holds the profile files (`settings.json`, `soundboards.json`, `playbackState.json`, `windowState.json` and `logs\SoundHotkeys.log`); the **Sounds folder** is where imported sounds go.

**Change…** moves the sounds to another folder: pick one, check the summary — where the sounds are now, where they would go, how many there are — and click **Transfer**. The files are copied with the progress shown, the paths of the cards are rewritten, and playback is not interrupted. Nothing is deleted from the old folder until the copy is complete and the profile is saved. Clips whose files are outside the sounds folder, and the path of a linked folder, are not rewritten — keep linked folders outside the sounds folder. **Reset** moves the sounds back to the standard folder the same way and is available only while the sounds are somewhere else. If the target folder already holds files, nothing is merged: empty it first or pick another folder. While the move runs, the dialog cannot be closed; if it fails, the files are where they were and you can try again.

## Link a soundboard to a folder

In the editor of an empty soundboard, or of one already linked, set **Linked folder** (optional). On a linked board, **Add sounds** is hidden and **Open Folder** in the toolbar opens the folder. The MP3, WAV and OGG files directly in the folder are shown as sounds: a file added to the folder appears on the board, and a file removed from it disappears. Subfolders are not included. The folder controls which sounds the board contains; their names, volumes and shortcuts are still edited on the board. If the folder is temporarily unavailable, the board keeps its sounds and applies the changes once the folder can be read again. Clear **Linked folder** and save to unlink it; the audio files stay in the folder.

## Play a group with one key

Click **+** under Groups. Drag clips into the group or add files with its own **+**; dropping one sound on another also creates a group. Open **Edit** in the group menu, assign a shortcut for the whole group, pick a mode and save.

| Mode | What each press does |
| --- | --- |
| Sequence | Plays the next clip and wraps after the last one. |
| Random | Picks a clip at random; repeats are possible. |
| Shuffle | Plays each clip once per cycle, in random order. |
| First | Plays the first entry in the list. |
| Combine | Starts all clips together. |

For long clips, turn on **Skip While Playing**: another press does not interrupt the current one. **Reset progress** starts a fresh cycle, and **Ungroup** keeps the entries on the board. An entry inside a group is deleted with the × of its row in the Groups list: the confirmation names the entry and the group, and only the picked entry is deleted. Deleting a group removes its entries from the board and leaves the audio files on disk.

## Send clips to voice chat

1. In **Settings → Audio Devices**, keep headphones as the main device and choose the playback end of an installed virtual audio cable, such as CABLE Input, as the secondary device.
2. Select the matching recording end (CABLE Output) as the microphone in your chat app, and play a short clip to check the input meter.
3. The two volumes are adjusted separately. To send your voice as well, mix your microphone with the app output; the cable only carries audio routed into it.

For push-to-talk, set the same shortcut in **Settings → PTT keys to press** and test it in a private channel first.

## Keep SoundHotkeys up to date

SoundHotkeys checks [GitHub Releases](https://github.com/ttsbard/SoundHotkeys/releases). When a new version is out, a notification under the title bar says **Version X.Y.Z is available**: **Details** opens **About** with the release card, and **×** hides the notification for that version — until a newer one is out.

In **About**, **Check for updates** asks GitHub right away and shows when the last check ran. The result is **You are running the latest version**, an error message if the check failed, or the release itself with **On GitHub** and its notes.

Choose **Update** to download the installer. This option requires an installed copy of SoundHotkeys with a public verification key and a signed release. You can cancel during the download. After verifying the signature, SoundHotkeys exits and starts the installer. If **Update** is unavailable, download the installer from GitHub.

In **Settings → Updates**, choose whether to check at startup (on by default) or periodically every 1 to 7 days (off by default). You can also check manually at any time.
