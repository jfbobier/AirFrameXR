# Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org)

*(Applies once the application is accepted; until then the releases are unsigned.)*

## What is signed

Only binaries **built from this repository's source by the public GitHub Actions workflow**
([`.github/workflows/windows-build.yml`](../.github/workflows/windows-build.yml)): the AirFrameXR programs
(`AirFrameXR.exe`, `launcher.exe`, `streamer.exe`, `configure.exe`, `performance.exe`, `calibrate.exe`, `tray.exe`, `fov_profile.exe`,
`mirrordesktop.exe`, `xr_probe.exe`), the streamer `alvr_host.exe`, the OpenXR runtime and shim DLLs
(`virtualdesktop-openxr.dll`, `LibOVRRT64_1.dll`) and the neural network `airframexr_rife.dll`.
The list is `.signpath/artifact-configuration.xml`.
Every one of them carries product name and company `AirFrameXR` and the release version (see "Version information of the binaries" in `docs/DEVELOPMENT.md`); the CI build fails otherwise.

Never signed under this project's certificate: third-party binaries we only redistribute (NVIDIA's runtime DLLs), and the
OpenComposite DLLs, which come from a separate GPL fork built apart (`third_party/opencomposite/`).
The project's own code is MIT-licensed (`LICENSE`); the components and their licences are in `THIRD_PARTY_NOTICES.md`.

## Roles

| Role | Who |
|---|---|
| Committers and reviewers | the owner, [jfbobier](https://github.com/jfbobier), and contributors whose pull requests the owner merges |
| Approver of each signing request | the owner, [jfbobier](https://github.com/jfbobier) |

Every signing request is approved by hand, and only for a build of a tagged release from `main`. Two-factor authentication is
required on the GitHub and SignPath accounts of every team member.

## Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person
installing or operating it. See [PRIVACY.md](../PRIVACY.md): the developer collects no data. The signing service receives only the
binaries above.
