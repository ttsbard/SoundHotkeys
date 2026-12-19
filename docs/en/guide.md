# Your first SoundHotkeys shortcut

[README](../../README.md) · [На русском](../ru/guide.md) · [Profiles and troubleshooting](profile.md)

## Play a clip from another window

1. Run the installer from [Releases](https://github.com/ttsbard/SoundHotkeys/releases) or [build from source](build.md).
2. Open **Settings → Audio Devices**. Choose headphones as the main device and leave the secondary device at **None** for this test.
3. Select a board on the left or choose **Add Soundboard**. Use **Add sounds** to select one short MP3, WAV or OGG clip. Leave **Move sound** off and click **Add**.
4. Click **▶** on the clip's card to listen, and **■** (or the middle mouse button) to stop. Click the name or the shortcut on the card to open its editor: click **Assign** in the hotkey field and press a combination such as Ctrl + Alt + 1. The field takes the combination in as soon as every key is released. Click **Save**. Right-click the card, or its **⋮** button, for the rest: **Edit**, **Duplicate**, **Move**, **Show in Explorer** and **Delete**. Deleting asks for a confirmation first: the record leaves the application and the audio file on disk stays where it is, and a cancel or an Escape leaves the board untouched. Dragging a card rearranges the board without opening the editor.
5. Switch to another window and try your shortcut. In the hotkey field, **Change** records another combination and **Clear** removes the binding. A recording is stopped with **Cancel** or the first press of Esc, which keeps the combination the field had.

In **Settings → Hotkeys**, give **Stop all sounds** a separate shortcut. To keep it working in the background, pick **Hide in the tray** under **When closed with ×** in **Settings → Startup and window behavior** and close the window with its cross; the tray icon brings it back. While the window is hidden, SoundHotkeys keeps running in the background — the hotkeys and the sounds keep working, and quitting completely is done from the tray menu, with Alt+F4 or the close of the system. The two buttons of the title bar are set by two independent lists: **When minimized** is **On the taskbar** (the default) or **Hide in the tray**, and **When closed with ×** is **Hide in the tray** (the default) or **Quit**. The same block turns starting with Windows on: the **Run at Windows sign-in** flag adds an autostart entry for the current user, with no administrator rights, and **Start minimized to the tray** — available while the first is on — begins such a start with no window, in the tray alone. A start by hand always shows the window. **Quit**, in the app and in the tray, always ends the application.

The **Quick Settings** button next to **Stop All** opens the switches above the list. **Keybinds** turns the shortcuts on and off. **A new sound doesn't stop the previous one** is off by default: every launch stops the sound before it, and turning it on lets sounds play over each other. **Repeat the sound until stopped** keeps a clip going until it is stopped. **Stop All** quiets everything at once. The tray menu has the same switches.

The look of the window is picked in **Settings → Language and theme**: the language of the interface and the theme, dark (the default) or light. Every setting is saved as soon as it is changed — there is no Save button, and **Back** or Esc only leaves the page. The light theme applies from the moment it is picked; after a start and on the way back from the tray, the window opens in the theme and at the zoom that were saved.

## Where the files are

**Settings → Folders** says where the two folders of the profile are, and opens either of them: the **Configuration folder** holds `settings.json`, `soundboards.json` and the logs, and the **Sounds folder** is where imported sounds go. Each row has **Open**, which shows the folder in the file manager.

The sounds move to another folder with **Change…**, which asks for a folder and shows what it is about to do: where the sounds are now, where they would go, and how much of them there is. **Transfer** copies every file of the sounds folder into the new one, says how far it is, and rewrites the paths of the cards — the sounds keep playing, and nothing is deleted from the old folder until the copy is whole and the profile is saved. Sounds whose files are outside the sounds folder, and the linked folder of a soundboard, are never touched. **Reset** moves the sounds back to the standard folder the same way; it is only on while the sounds are somewhere else. If the target folder already holds sounds of its own, nothing is merged: empty it first, or pick another folder. While the move is running, the dialog cannot be closed, and if it fails, nothing is lost — the files are where they were, and the dialog offers to try again.

## Play a group with one key

Click **+** under Groups. Drag three clips into the group or add files with its own **+** button. Choose **Edit** from the group menu, assign a shortcut for the whole group, pick a mode and save.

| Mode | What each press does |
| --- | --- |
| Sequence | Plays the next clip in order and wraps after the last one. |
| Random | Picks a clip at random. Repeats are possible. |
| Shuffle | Plays each clip once per cycle in random order. |
| First | Plays the first entry in the list. |
| Combine | Starts all clips together. |

For long lines, select **Skip While Playing** to ignore another press during playback. Choose **Reset progress** to start a fresh cycle. Use **Ungroup** to keep the entries on the board. An entry inside a group is deleted with the × of its row in the Groups list, which asks for a confirmation naming the entry and the group, and a confirmation deletes only the entry that was picked. Deleting a group removes its entries from the board and leaves audio files on disk.

## Send clips to voice chat

1. Keep headphones as the main device in **Settings → Audio Devices**. Choose the playback end of an installed virtual audio cable, such as CABLE Input, as the secondary device.
2. Select the matching recording end (CABLE Output) as the microphone in your chat app. Play a clip and watch the input meter.
3. Adjust the two volumes separately. To send your voice as well, mix your microphone with the app output. The cable only carries audio routed into it.

For push-to-talk, set **Settings → PTT keys to press** to the shortcut used by your chat app. Test in a private channel first.

## Keep SoundHotkeys up to date

SoundHotkeys checks [GitHub Releases](https://github.com/ttsbard/SoundHotkeys/releases) for a new version. When one is found, a bubble under the title bar says **Version X.Y.Z is available**: **Details** opens **About**, where the release and its notes are, and **×** hides the bubble for that version — it comes back when a newer one is out.

In **About**, **Check for updates** asks GitHub right away and shows when the last check ran. What came of it is said in one place: **You are running the latest version**, a calm line when the check failed, or the release itself with **On GitHub** and its notes. When the application was installed by its installer, the release card offers **Update**: the installer is downloaded into the system temporary folder, its signature is verified against the key the application was built with, and it starts on its own. The progress dialog shows the stage and the size of the download; **Cancel** works while it is still downloading, and once the signature is verified the application closes and the installer takes over. A build that was not installed keeps the GitHub route: it has no key of its own to verify with.

In **Settings → Updates**, the checks are set: **Check at startup** runs one check when the application starts (on by default), and **Check periodically** looks again every few days — the selector under it, active while the check is on, sets the interval from 1 to 7 days. A failed check is never retried on its own: the next one runs at startup, when you ask for it, or when the interval passes.
