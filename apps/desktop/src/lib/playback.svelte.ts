// #108: one record for how a clip plays. Settings writes it, the viewer reads it, and the vault
// keeps it, so the three switches hold the same values after a restart.
//
// It is a shared module rather than a prop chain because the viewer and the settings panel are not
// in a parent-child relation, and a person moving a switch while a clip is open should see that
// clip answer it. The alternative is a copy of the values in each component, which is how a setting
// starts disagreeing with itself.
//
// Nothing here says whether the vault has been read yet: a module may not export `$state` it later
// reassigns (`state_invalid_export`), and the only reader that has to wait is the viewer, which
// keeps that flag itself.

import { getPlaybackSettings, setPlaybackSettings, type PlaybackSettings } from "./api";

/** What a vault that was never asked plays like: `loop` and `showControls` are what the viewer's
 *  markup already did, and `muted` is off because nobody asked for a silent clip. */
const DEFAULTS: PlaybackSettings = { loopVideo: true, showControls: true, muted: false };

export const playback = $state<PlaybackSettings>({ ...DEFAULTS });

/** Reads the vault's copy. A locked vault answers an error rather than a value, and so does a vault
 *  from before this setting: both leave the record at the defaults the markup used. */
export async function loadPlayback(): Promise<void> {
  try {
    Object.assign(playback, await getPlaybackSettings());
  } catch {
    Object.assign(playback, DEFAULTS);
  }
}

/** Writes one switch and takes the record the backend answers with, so the shared copy is what the
 *  vault holds rather than what was clicked. */
export async function savePlayback(patch: Partial<PlaybackSettings>): Promise<void> {
  Object.assign(playback, patch);
  try {
    Object.assign(playback, await setPlaybackSettings({ ...playback }));
  } catch {
    // The switch stays as clicked and the next read corrects it. A locked vault is not a reason to
    // move the picture off screen.
  }
}

/** Forgets the player's choices with the session: they came out of one vault, and the next vault's
 *  own copy is read again once it is unlocked (`endVaultSession`). */
export function resetPlayback(): void {
  Object.assign(playback, DEFAULTS);
}
