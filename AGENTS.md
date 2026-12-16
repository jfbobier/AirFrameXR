# AirFrameXR: notes for coding agents

The rules, the map of the repository and what never to read are in [`CLAUDE.md`](CLAUDE.md): they apply to every agent, whatever its name.
Read that file first. In short: the engine (`ovrshim/`, `nvenc/`, `tools/host/`, the IPC, anything on the frame path) is not touched without
the owner's go; say what was tested and how, never "works" for something that only builds; Windows + NVIDIA is the build and test target
(`docs/DEVELOPMENT.md`, `harness/README.md`); the current state and what is untested is `docs/progress.md`.

A review or an audit: give each finding with its file and line at a named commit, how it was shown (read, modelled, reproduced on which
machine and build), and what was not run. The audit of 2026-12-16 and what became of each finding: `docs/AUDIT_2026-12-16.md`.
