# In-game settings for VR: what to try

AirFrameXR streams what the game renders. It cannot make a game faster: when a game runs below the rate the headset needs, or stutters in its heavy
parts, the fix is in the game's own settings. This page is the general good practice for PC VR and flat-to-VR mods (UEVR and others). A setting's cost
differs from game to game, so take the lists as things to try, in order, one at a time.

## The setup we recommend

- The game's **Medium** preset as the starting point.
- **DLSS Balanced** (or the game's own upscaler at its middle level).
- **Ray tracing off.**
- A stream resolution **equal to or slightly under** what the headset can show (AirFrameXR's Settings; more pixels than the headset has cost frames
  and show nothing).
- **Frame generation** (the streamer's x2 or x3) when the game goes under about 70 fps or stutters.

It is not the prettiest setup a fast PC can run. It is the one that behaves the same from one game to the next.

## One Windows setting

Turn **Hardware-accelerated GPU scheduling** on: Windows Settings > System > Display > Graphics > default (or advanced) graphics settings, then restart
the PC. Older advice says to turn it off for VR. Our measurements across many games, UEVR titles among them, say the opposite: it was always better
on. If yours is off, try it.

## If the graphics card is the limit

A smaller picture helps here.

- The Medium preset.
- DLSS Balanced, or the game's upscaler at its middle level.
- Ray tracing off. In an Unreal Engine 5 game: global illumination and reflections one level down.
- Shadows one level down.
- Reflections one level down.
- Volumetric fog and clouds, ambient occlusion: one level down.

## If the processor is the limit

A smaller picture does **not** help here: the upscaler and the resolution change nothing. Fewer things to draw and to simulate do.

- Shadows down: their distance first, then their quality.
- Reflections down.
- View distance and level of detail down.
- Crowd, traffic and foliage density down.
- Ray tracing off.
- In AirFrameXR: frame generation. It is the streamer's answer to a processor limit, since the game then has to deliver only half or a third of the frames.

## How to tell which one it is

Lower the resolution or the upscaler by one step and look at the game's frame rate. If it goes up, the graphics card was the limit. If it does not
move, the processor is.

## Where this comes from

The maintainer's own practice (Medium, DLSS Balanced, ray tracing off; shadows and reflections for a game held back by its processor) and what hardware
guides agree on. Only the Windows setting above comes from AirFrameXR's own sessions; the game settings are not measured by us, and no guide specific to
UEVR was found.

- [Gamers Nexus: Starfield graphics optimization guide](https://gamersnexus.net/game-benchmarks-graphics-guides/starfield-graphics-optimization-guide-benchmarks-settings)
- [PC Gamer: PC graphics options explained](https://www.pcgamer.com/au/pc-graphics-options-explained)
- [Intel: how the CPU affects your gaming experience](https://www.intel.com/content/www/us/en/gaming/resources/how-cpus-affect-your-gaming-experience.html)
- [MSI: graphics settings that matter](https://www.msi.com/blog/How-to-Improve-PC-Gaming-Performance-Graphics-Settings-That-Matter)
- [NVIDIA: practical tips for optimizing ray tracing](https://developer.nvidia.com/blog/practical-tips-for-optimizing-ray-tracing)
- [Epic: Lumen performance guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)
