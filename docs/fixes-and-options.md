# Fixes and options for LMB v0.9.1

An unofficial branch of [Larp More Better](https://github.com/larp-more-better/larp-more-better) v0.9.1 (`8e9044a`) with 36 optional fixes and settings. It is not maintained or reviewed by the LMB project.

- **One change per commit.** Each commit message states the cause, the switch, the cache impact, where it was tested and where it comes from.
- **Off by default.** Without its switch, LMB behaves as before. The exceptions are the register fix in the order ring, the heap-ahead fix, which only applies with LMB's own `LARP_HEAP_AHEAD=1`, and the additional rows in `F10`.
- **Title build 1.0.2.1 only.** Every patch of title code compares the original bytes first and leaves them alone if they differ.

| Branch | Contents | Tested |
|---|---|---|
| [`fixes-and-options`](https://github.com/AgentSporange/larp-more-better-fixes/tree/fixes-and-options) | 36 changes | In-game, on one PC |
| [`untested`](https://github.com/AgentSporange/larp-more-better-fixes/tree/untested) | the same, plus 5 experimental changes | The 5 have not been run in-game |

All switches with their values and defaults are listed in [environment-variables.md](environment-variables.md#fixes-and-options).

## Before you use it

- **Tested on one PC only:** Ryzen 5 3600, RTX 2070 SUPER with 8 GB, Windows 11, NVIDIA driver 621.47, 2560x1440 with DLSS Quality. The fixes were on in about 200 benchmark flights and in normal play on 28 and 29 December 2026.
- **Not tested:** AMD and Intel graphics cards, other NVIDIA cards, Linux and Proton, and long-term play. Rare crashes were not reproduced one by one, so for most of the crash fixes it is only known that they do no harm on this PC.
- Back up your saves first.
- Most of this code was written or ported with Claude, an AI model by Anthropic. Review it as you would any other contribution.

## Build and use

Prerequisites are those of LMB, see [CREDITS.md](../CREDITS.md#reproducing-a-release-from-source): Windows 10 or 11, Visual Studio 2022 Build Tools with C++, the Windows SDK, and Rust 1.98.1.

```powershell
git clone --branch fixes-and-options https://github.com/AgentSporange/larp-more-better-fixes.git
cd larp-more-better-fixes
$env:RUSTFLAGS = "-C target-cpu=x86-64-v3"
$env:LARP_SHADERS_DIR = (New-Item -ItemType Directory -Force "$env:TEMP\no-shaders").FullName
cargo build --release --locked --target x86_64-pc-windows-msvc -p larp --lib
```

With `LARP_SHADERS_DIR` set to an empty folder, the build needs no DXC and leaves out LMB's replacement shaders. An installed LMB v0.9.1 already has them.

The result is `target\x86_64-pc-windows-msvc\release\larp_runtime.dll`. Do not overwrite LMB's own file. Name the new one in `lmb.toml` instead, together with the switches you want. This block turns on every fix:

```toml
[overrides]
LARP_RUNTIME_DLL = 'C:\path\to\larp_runtime.dll'
LARP_CONSTANTS_RECOVER = "20"
LARP_PC_RECORD_MIB = "256"
LARP_PROCESS_PRIORITY = "above"
LARP_TARGETS_STAY = "1"
LARP_SMALLPOOL_SCALE = "4"
LARP_DETAIL_POINTS = "1"
LARP_DEAD_ENDS = "1"
LARP_PICTURE_FAULTS = "1"
LARP_FG_CAR = "1"
LARP_FG_WAITS = "1"
LARP_VISIBLE_LIST = "1"
LARP_START_POOL = "1"
LARP_NODE_LOCKS = "1"
LARP_SCRIPT_GUARD = "1"
LARP_MOST_FPS = "180"
LARP_LAMP_LIST = "1"
LARP_FILM_SOUND = "1"
LARP_WRITTEN_VIEWS = "1"
LARP_POOL_TILES = "1"
LARP_POOL_REUSE = "1"
LARP_BURST_GUARD = "1"
LARP_EMITTER_COUNTS = "1"
LARP_LIGHT_EDGES = "1"
LARP_SUN_TILES = "1"
LARP_FAR_TREES = "1"
LARP_RAY_PEOPLE = "1"
LARP_ROAD_NORMALS = "1"
```

- `LARP_MOST_FPS` is an upper limit. Set it to the refresh rate of your display.
- `LARP_PC_RECORD_MIB` is LMB's own switch. It doubles the buffer for material records.
- To go back to LMB's own runtime, remove the block.

## Fixes

### Crashes and hangs

| Switch | What it addresses | Commit |
|---|---|---|
| `LARP_SMALLPOOL_SCALE=4` | A small pool runs out after about an hour and stops the title | [`ca333e3`](https://github.com/AgentSporange/larp-more-better-fixes/commit/ca333e32d08d15e943f76a913472b617e89b799b) |
| `LARP_DEAD_ENDS=1` | Nine sites where the title's own code crashes or hangs | [`ed7456d`](https://github.com/AgentSporange/larp-more-better-fixes/commit/ed7456daf882d747271e47c35ed9724d1114a827) |
| `LARP_VISIBLE_LIST=1` | Buffer overflow in views with very many objects | [`dfc8638`](https://github.com/AgentSporange/larp-more-better-fixes/commit/dfc8638f31ea207f5534db65f4b3f3c6a1f8fbaf) |
| `LARP_START_POOL=1` | Race at start-up that ends in a debug break | [`70642b2`](https://github.com/AgentSporange/larp-more-better-fixes/commit/70642b244a039d7abec39e8c711215bfa0c20646) |
| `LARP_NODE_LOCKS=1` | Deadlock after a cancelled animation step | [`c051237`](https://github.com/AgentSporange/larp-more-better-fixes/commit/c051237c6b1b403d7366ed3f70098590c143fddc) |
| `LARP_SCRIPT_GUARD=1` | Null-object accesses in mission scripts | [`8e03ce3`](https://github.com/AgentSporange/larp-more-better-fixes/commit/8e03ce373ddbe515d0ec404d801bb98e83df7711) |
| `LARP_DETAIL_POINTS=1` | Stack overflow after a long pause | [`cd520e6`](https://github.com/AgentSporange/larp-more-better-fixes/commit/cd520e67fc979ade37284ca34731a53ea9dbd3a6) |
| `LARP_BURST_GUARD=1` | Oversized dispatches of explosion particles that can hang the GPU | [`f1f5d44`](https://github.com/AgentSporange/larp-more-better-fixes/commit/f1f5d4422b0c109d31a3264b3f6caf7a38798859) |
| always on | Register allocation of `cmpxchg16b` in the order ring, which can fail in PGO builds | [`fc03435`](https://github.com/AgentSporange/larp-more-better-fixes/commit/fc0343532804c87f36f8b47d7ed4c917762ee928) |

### Picture

| Switch | What it addresses | Commit |
|---|---|---|
| `LARP_PICTURE_FAULTS=1` | Flickering small objects near the player, black windows from under water | [`15f0d70`](https://github.com/AgentSporange/larp-more-better-fixes/commit/15f0d7036973a8e1b9c03c13dbca3830cf967524) |
| `LARP_LAMP_LIST=1` | Missing lamp light in the lower part of the picture at some render sizes | [`be164a3`](https://github.com/AgentSporange/larp-more-better-fixes/commit/be164a3a876e2260f7bcf23b628b299dc077b60f) |
| `LARP_WRITTEN_VIEWS=1` | Black interiors with the Series S profile | [`a7a8ab2`](https://github.com/AgentSporange/larp-more-better-fixes/commit/a7a8ab272a22286c7ad88e23578bfa74fc357bc1) |
| `LARP_POOL_TILES=1` | Aliased textures that overwrite each other | [`a92e46c`](https://github.com/AgentSporange/larp-more-better-fixes/commit/a92e46c33f225a2e71ab6a2b0d380bafee93fc06) |
| `LARP_FAR_TREES=1`, `LARP_EMITTER_COUNTS=1`, `LARP_LIGHT_EDGES=1`, `LARP_SUN_TILES=1`, `LARP_RAY_PEOPLE=1`, `LARP_ROAD_NORMALS=1` | Six shader faults: blinking distant trees, GPU hangs from invalid particle counts, dark triangles on glass, dark squares in sunlight, incomplete skin in reflections, dark specks on roads | [`cd39574`](https://github.com/AgentSporange/larp-more-better-fixes/commit/cd39574763faa7d72707cb7b96e393a980722a27) |
| `LARP_FG_WAITS=1` | Frame generation reads a frame that the compute queue still writes | [`2261ecb`](https://github.com/AgentSporange/larp-more-better-fixes/commit/2261ecb81e0160918c53e988d3de45fcbce6a7e7) |
| `LARP_FG_CAR=1` | FSR draws moving vehicles and their shadows twice | [`d30274e`](https://github.com/AgentSporange/larp-more-better-fixes/commit/d30274e65b66ee91182e34663bc695379dd839a1) |

### Frame rate and memory

| Switch | What it addresses | Commit |
|---|---|---|
| `LARP_CONSTANTS_RECOVER=20` | Lower frame rate after an explosion until the title is restarted | [`bdd8aff`](https://github.com/AgentSporange/larp-more-better-fixes/commit/bdd8aff1e2b568c64b824ca94a5769d51c80ba7d) |
| `LARP_TARGETS_STAY=1` | Render targets are evicted before streamed textures on cards below 10 GiB | [`a9609b4`](https://github.com/AgentSporange/larp-more-better-fixes/commit/a9609b487a4b9941b218d3c85561d7c016446e65) |
| `LARP_POOL_REUSE=1` | 3 to 5 FPS after a settings change on 8 GB cards | [`35ac77d`](https://github.com/AgentSporange/larp-more-better-fixes/commit/35ac77d09102f69f5bd7d10aecacd5b615b7267a) |
| `LARP_PROCESS_PRIORITY=above` | Background programs preempt the title's threads | [`9f900c4`](https://github.com/AgentSporange/larp-more-better-fixes/commit/9f900c49676c2545a663e0db31b5e9fcb020cfd9) |
| `LARP_MOST_FPS=<n>` | Fades and menus that run at hundreds of FPS | [`299f671`](https://github.com/AgentSporange/larp-more-better-fixes/commit/299f6717fb9adb6ec1828a40b942a1546783aa67) |
| with LMB's `LARP_HEAP_AHEAD=1` | LMB's heap-ahead pass submits one list repeatedly and others never | [`4c481ff`](https://github.com/AgentSporange/larp-more-better-fixes/commit/4c481ff609556d94f9c82ba8492c931b4a64107f) |

### Sound

| Switch | What it addresses | Commit |
|---|---|---|
| `LARP_FILM_SOUND=1` | The sound of in-game movies breaks off below 30 FPS | [`98b339a`](https://github.com/AgentSporange/larp-more-better-fixes/commit/98b339ade65ea21dd3e0052d8610b7730af8fe27) |

## Options

### Interface, streets and shadows

| Switch | What it does | Commit |
|---|---|---|
| `LARP_SPEEDOMETER=digital` or `analog`, `LARP_HUD_SHOWS=vram` or `fps` | Speedometer, and a shorter performance line | [`1ade7fc`](https://github.com/AgentSporange/larp-more-better-fixes/commit/1ade7fcb08fa08bd0f9920e137938bfc8fe0d0b8) |
| `LARP_LOCK_PRESETS=1` | Locks the **Graphics Preset** row in `F10` | [`99032de`](https://github.com/AgentSporange/larp-more-better-fixes/commit/99032def120127ae8147fe25eabdcf6b6747d6df) |
| `LARP_TRAFFIC`, `LARP_PEOPLE` | Density of traffic and pedestrians, 0 to 100% | [`f60c21f`](https://github.com/AgentSporange/larp-more-better-fixes/commit/f60c21fa3fedbb09fc19c30bcf9fbe7893bac10d) |
| `LARP_CSM_*`, `LARP_FIRST_SPEED`, `LARP_LOCAL_*` | Sharper sun and lamp shadows | [`84ef6ff`](https://github.com/AgentSporange/larp-more-better-fixes/commit/84ef6ffd94912d4592d0e2e6e27f17094c05a8ff) |
| in `F10`, **Graphics** | Sliders for density and shadow range | [`3b52a0d`](https://github.com/AgentSporange/larp-more-better-fixes/commit/3b52a0d68296a73c82ac83e1c9f69293ceac74e2) |

### Performance

| Switch | What it does | Commit |
|---|---|---|
| `LARP_ZERO_COPIES=0` | Leaves out the alias pool's zeroing copies | [`97249f0`](https://github.com/AgentSporange/larp-more-better-fixes/commit/97249f0dea121e71f029c7ba92af5e5f6eb16f5a) |
| `LARP_QUEUE_PUT_YIELD=1` | Backs off in the title's queue instead of spinning | [`32eb8ac`](https://github.com/AgentSporange/larp-more-better-fixes/commit/32eb8ace15fcecb4cfe02e0a1b78c22cfcac6f53) |
| `LARP_UPLOAD_THREAD=1` | Submits uploads from a thread of their own | [`2311238`](https://github.com/AgentSporange/larp-more-better-fixes/commit/23112383fb9561b8fcad554657ed4e23f11b410e) |
| `LARP_GEOMETRY_HEAPS=1` | Dedicated geometry heaps. **Not recommended** | [`616cb52`](https://github.com/AgentSporange/larp-more-better-fixes/commit/616cb52a7542906d277912c9375d7edb01a76787) |
| `LARP_CARD_RESERVE=1` | Video memory reservation. **Not recommended** | [`1576a2d`](https://github.com/AgentSporange/larp-more-better-fixes/commit/1576a2d58d0a227766f0305b0379e59848f15833) |
| `LARP_POOL_PAIRS=1` | Pairwise aliasing of conflicting textures. **Not recommended** | [`45d8785`](https://github.com/AgentSporange/larp-more-better-fixes/commit/45d8785fadd2705e46f5d605f78264f3d1cdfefa) |
| `LARP_POOL_ALL=1` | Aliases the inputs of Ray Reconstruction. **Not recommended** | [`5949a23`](https://github.com/AgentSporange/larp-more-better-fixes/commit/5949a23b89f7873bdb87e7930f4e9ee5989b9cf0) |

### Benchmarks

| Switch | What it does | Commit |
|---|---|---|
| `LARP_TEST_*`, `LARP_DRIVE_HUD` | Fixed weather and time, recorded camera paths, unattended flights | [`042266b`](https://github.com/AgentSporange/larp-more-better-fixes/commit/042266be9c967ddeaabaeaf440333bfb889653c4) |

## Measurements

Average FPS on the PC above, whose graphics card is the limit, in scripted flights of about five minutes along the same route with fixed weather and time. "Flights" counts those with the change. They are compared with flights without it. The margin is 2.3 standard errors.

| Switches | Change | Margin | Flights |
|---|---:|---:|---:|
| `LARP_ZERO_COPIES=0` | +2.0% | ±0.5 | 19 |
| `LARP_TRAFFIC=50`, `LARP_PEOPLE=50` | +2.8% | ±1.3 | 2 |
| `LARP_HEAP_AHEAD=1` with the fix above | +0.6% | ±0.8 | 8 |
| `LARP_QUEUE_PUT_YIELD=1` | 0.0% | ±1.1 | 4 |
| `LARP_UPLOAD_THREAD=1` | -0.6% | ±1.2 | 2 |
| `LARP_CSM_LAMBDA=0.78`, `LARP_CSM_FULL_FRUSTUM=1` | +0.7% | ±1.3 | 2 |
| `LARP_CSM_RES=2560` | -0.7% | ±1.3 | 2 |
| `LARP_CSM_NO_HALFRES=1`, `LARP_FIRST_SPEED=1` | -1.7% | ±1.9 | 2 |
| `LARP_LOCAL_TIER_BOOST=2.5`, `LARP_LOCAL_NO_DEMOTE=1`, `LARP_LOCAL_BUBBLE_SCALE=2.5`, at night | +0.3% | ±2.0 | 2 |
| `LARP_GEOMETRY_HEAPS=1`, `LARP_CARD_RESERVE=1`, `LARP_POOL_PAIRS=1`, `LARP_POOL_ALL=1` together | **-19.8%** | ±1.4 | 2 |

A change smaller than its margin cannot be told from chance. The last four switches have only been measured together, so it is not known which one is responsible. They are kept for anyone who wants to find out. The other fixes were on throughout and have not been measured one by one.

## Experimental

These five are only on the branch `untested`. They have not been run in-game with their switch on. Expect crashes or rendering errors.

| Switch | What it does | Commit |
|---|---|---|
| `LARP_SCOPE_WAIT=1` | Shorter waits through rifle scopes and binoculars | [`20dbad1`](https://github.com/AgentSporange/larp-more-better-fixes/commit/20dbad1076460f717575e84a482244a0f8c6b733) |
| `LARP_FG_BESIDE=1` | FSR frame generation on a compute queue of its own | [`dbe6297`](https://github.com/AgentSporange/larp-more-better-fixes/commit/dbe6297edf90918057390a79038ca8ddc9a1528b) |
| `LARP_CARD_TABLE=1` | The complete GPU time table in the log | [`03c5fe9`](https://github.com/AgentSporange/larp-more-better-fixes/commit/03c5fe98fc457cfc50a56be6bf61a27689fcfaa5) |
| `LARP_POOL_OWN=<MB>` | Committed memory for render targets | [`8fa6761`](https://github.com/AgentSporange/larp-more-better-fixes/commit/8fa6761c1f0a84bfb3411575b82c36110dca3607) |
| `LARP_D3D_BG_WORK=1`, `LARP_DRIVER_TUNING=1` | Driver-side measurements and recompilation of shaders | [`34246e5`](https://github.com/AgentSporange/larp-more-better-fixes/commit/34246e5eda8da97445403da55efb4fb10d3cbfeb) |

## Verification

- **Every commit type-checks** for `x86_64-pc-windows-msvc` (`cargo check -p larp --lib`), so the history can be bisected.
- **Release build:** the same code was built on Windows 11 with Rust 1.98.1 on 29 December 2026. Since then only comments, formatting and log texts have changed and unit tests were added, which was verified by comparing the token streams.
- **Unit tests:** of the tests of `larp-shader`, 994 pass on Linux and 39 are skipped by LMB itself. Two fail there because they call Microsoft's DXC, which was not installed. The tests of `larp-gpu`, `larp-hle` and `larp` need Windows. Those of `larp-gpu` compile, but none of them have been run on Windows yet.
- **Reference:** the switches in the code and in [environment-variables.md](environment-variables.md#fixes-and-options) were compared automatically. None is missing on either side.

## Credits and licence

Most of these changes are ports. [CREDITS.md](../CREDITS.md#fixes-and-options) lists the projects and authors, and each source file names the commits it is based on. This branch is licensed under GPL-3.0-or-later, as LMB. The font of the speedometer is a subset of Tektur under the SIL Open Font License 1.1.
