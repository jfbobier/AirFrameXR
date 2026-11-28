# Microphone test (`micdemo.exe`)

A diagnostic OpenXR application (an ordinary client, the engine knows nothing about it) that shows the headset's microphone arriving on the PC. Built for App Review's request to demonstrate voice chat. Not part of the release bundle.

**What it does.** It reads the Windows default recording device (with "Headset microphone for games" on, the streamer makes VB-CABLE's *CABLE Output* the default while it runs, see `docs/INSTALL.md`) and shows in the headset: the device name, a live level meter, the last 3 s as a waveform, a "VOICE RECEIVED" light. It records what arrives and plays it back on the PC's default output (the streamer carries that to the headset). Each recording is saved as `logs\micdemo\micdemo_<time>.wav`. Windows speech recognition (SAPI dictation, the same input) shows a live transcription as a subtitle bar on the panel (yellow while you speak, white when the phrase ends) and takes voice commands found in it: "start recording", "stop recording", "play back", "turn red / green / blue" (the panel and the background change colour).

**Run.** `build micdemo` (`harness/run.py`) -> `out\micdemo\micdemo.exe` on the builder. Start the streamer with the microphone option on, connect the headset, then start `micdemo.exe`.
`micdemo.exe [--device <part of a recording device's name>] [--auto N] [--seconds N]`. Buttons: A / X (or key R) record / stop, B / Y (or P) play back, Esc quits. `--auto N`: record N s, play back, repeat (hands free).

**Status.** Compiles on the 5090 (MSVC). **Not tested:** nothing has run, not with a headset, not with a real voice, not the speech grammar (needs a Windows speech language installed).
