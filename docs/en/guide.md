# Your first SoundHotkeys shortcut

[README](../../README.md) · [На русском](../ru/guide.md) · [Profiles and troubleshooting](profile.md)

## Play a clip from another window

1. Run the installer from [Releases](https://github.com/ttsbard/SoundHotkeys/releases) or [build from source](build.md). If you used Mega Soundboard, [back up your profile](profile.md) first.
2. Open **Audio Devices**. Choose headphones as the main device and leave the secondary device at **None** for this test.
3. Select a board on the left or choose **Add Soundboard**. Use **Add sounds** to select one short MP3, WAV or OGG clip. Leave **Move sound** off and click **Add**.
4. Left-click the clip to listen. Right-click it to edit, click **Record keybind**, press and release a combination such as Ctrl + Alt + 1, then click **Save**.
5. Switch to another window and try your shortcut. To clear it later, right-click the hotkey field and save.

In **Settings → Hotkeys**, give **Stop all sounds** a separate shortcut. Enable **Minimize to tray** and minimize the window to keep shortcuts available. Click the tray icon to return.

## Play a group with one key

Click **+** under Groups. Drag three clips into the group or add files with its own **+** button. Choose **Edit** from the group menu, record a shortcut for the whole group, pick a mode and save.

| Mode | What each press does |
| --- | --- |
| Sequence | Plays the next clip in order and wraps after the last one. |
| Random | Picks a clip at random. Repeats are possible. |
| Shuffle | Plays each clip once per cycle in random order. |
| First | Plays the first entry in the list. |
| Combine | Starts all clips together. |

For long lines, select **Skip While Playing** to ignore another press during playback. Choose **Reset progress** to start a fresh cycle. Use **Ungroup** to keep the entries on the board. Deleting a group removes its entries from the board and leaves audio files on disk.

## Send clips to voice chat

1. Keep headphones as the main device in **Audio Devices**. Choose the playback end of an installed virtual audio cable, such as CABLE Input, as the secondary device.
2. Select the matching recording end (CABLE Output) as the microphone in your chat app. Play a clip and watch the input meter.
3. Adjust the two volumes separately. To send your voice as well, mix your microphone with the app output. The cable only carries audio routed into it.

For push-to-talk, set **Settings → PTT keys to press** to the shortcut used by your chat app. Test in a private channel first.
