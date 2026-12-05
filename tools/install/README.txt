AirFrameXR 2.0 - wireless PC VR streaming for NVIDIA: OpenXR games to the Apple Vision Pro or a Meta Quest 3
TEST AT YOUR OWN RISK. Tested on real headsets by a small group. Games may crash or show a broken image, the stream may
stutter. It registers this folder as your OpenXR runtime and adds a firewall rule (Advanced, OpenXR and OpenVR, switches
the runtime back). Take the headset off if the image freezes or judders. Provided "as is", without warranty (LICENSE.txt).

Made for: Windows 10/11 + an NVIDIA GPU with a current driver (RTX 40 series or newer recommended) + the AirFrameXR app
(or the ALVR app 20.14.x) on the headset, on the same network as the PC.

1. Unzip this folder anywhere you like (it stays self-contained: config\ and logs\ are created inside it).
2. Double-click AirFrameXR.exe. Answer Yes when it offers to make AirFrameXR the Windows OpenXR runtime (one administrator
   prompt). Moved the folder? Do it again from the new place (Advanced, OpenXR and OpenVR).
3. The first time, the setup wizard opens: open the app on the headset, pair it, let the tests propose the settings.
4. Keep the window open while you play: the Streamer page connects to the headset by itself; start any OpenXR game.
   Close SteamVR and ALVR's own launcher first: they use the same network ports.
The window's pages: Streamer (live numbers, frame generation, the desktop mirror, picture and position), Game statistics (how
each game went), Settings (the stream's settings; Run the setup wizard and Check my setup) and Advanced (the field of view the
games are told, the game fps lock, the compatibility mode, the OpenXR runtime and OpenComposite for OpenVR games).
Field of view: bench\fovgrid.bat shows a head-locked grid in true angles (a line every 5 degrees, a white border at the edge
the headset declares), so you can see how much of the picture your headset really shows (docs\FOV_GRID.md in the project).

Logs: logs\AirFrameXR.log (always), logs\debug\<date-time>\ (when debug logging is on). Send both when reporting a problem.

Credits: the benchmark scene bench\littlest_tokyo.vab is "Littlest Tokyo" by Glen Fox (glenatron,
https://sketchfab.com/glenatron), licensed CC-BY-4.0 (https://creativecommons.org/licenses/by/4.0/), from the three.js
examples. Changed: converted to AirFrameXR's own format (meshes decompressed, simplified shading) and shown inside a room
tiled with the scene's own texture. Its music bench\sakura_breeze.mp3 is "Sakura Breeze" by Roa Music
(https://soundcloud.com/roa_music1031), Royalty Free Music by https://www.free-stock-music.com, Creative Commons / Attribution 3.0
Unported License (CC BY 3.0, https://creativecommons.org/licenses/by/3.0/deed.en_US); changed: the first 75 seconds, re-encoded. stb_image (public domain / MIT) decodes its textures.
Third-party licences: docs\THIRD_PARTY_NOTICES.md and docs\licenses\.
