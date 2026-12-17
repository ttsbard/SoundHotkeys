# Profiles, imports and troubleshooting

[User guide](guide.md) · [На русском](../ru/profile.md)

## Moving from Mega Soundboard

1. Quit both apps, including their tray icons. Avoid running them at the same time against one profile.
2. Press Win + R, enter `%APPDATA%\MegaSoundboard` and copy the entire folder somewhere safe. If it does not exist, the app will create a fresh profile as needed.
3. Back up audio files stored elsewhere too. The library stores their paths.
4. Start SoundHotkeys. Check your boards, playback and both outputs. You may need to select a device again after a hardware change.

Before migration, existing profile files are backed up with the suffix `.pre-migration.bak`. The app stores preferences in `Settings.json`, boards in `Soundboards.json` and group progress in `PlaybackState.json`. To roll back, quit both apps, rename the current profile folder and restore your saved copy under the original name. Check that the audio files still exist at their old paths.

## Add or move files

Adding a sound normally leaves the file where it is. Renaming it in Explorer breaks the link. To move it during import, set **Settings → Sound location** and enable **Move sound** when adding it. The default destination is the Sounds folder inside the profile.

After a crash, restart the app to recover pending imports. Keep the `ImportOperations.json` journal intact. If a message says some originals were kept, verify the new paths and play the new copies before cleaning up. There is no need to reimport successful entries.

## Common problems

| Symptom | What to check |
| --- | --- |
| Clicking works but the shortcut does nothing | Enable **Quick settings → Keybinds**. If processing on release is enabled, release all keys. Try a combination your game does not use. |
| Only you hear the clip | Check the secondary output, its volume and the chat app’s input device. |
| Saving is disabled after a backup warning | Quit, copy your profile, check write permissions and inspect the reported path. Rename any conflicting item and restart. |

When [reporting an issue](https://github.com/ttsbard/SoundHotkeys/issues/new), include Windows and app versions, steps and expected results. The log is at `%APPDATA%\MegaSoundboard\Logs\app.log`. Redact private paths before sharing an excerpt.
