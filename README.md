# victory-ig

A fork of [VIctory-NVIDIA-RT](https://github.com/Kemerd/VIctory-NVIDIA-RT), which is itself a fork of
[VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA): a layer that runs an Xbox Series title's own
machine code on a PC and stands in for its graphics (D3D12.X → D3D12) and system interfaces.

This fork is tuned and measured on one PC: **Ryzen 9 5900X (12 cores, 2 CCDs), GeForce RTX 3070 8 GB,
Windows 11**. Every figure below comes from run logs on that machine (`%LOCALAPPDATA%\victory\logs`), from the
statistics lines the layer writes about every 5 s. Figures from other PCs are in [docs/findings.md](docs/findings.md).

Nothing from the game is in this repository. You need your own copy of the title. The rules:
[docs/asset-policy.md](docs/asset-policy.md).

## Quick start

1. Build: `cargo build --release -p victory` (details below).
2. Put `victory.exe` and `PLAY.cmd` next to your own `game_scarlett_master.exe`.
3. Run `PLAY.cmd`; `PLAY.cmd last` repeats the last choices without asking.

`PLAY.cmd` does three things that `victory.exe play` alone does not. When starting by hand, pass them yourself,
or you get a black screen (measured below):

- always `--set VICTORY_PIPELINE_SAMPLER_TABLE=1`,
- an explicit `--rt <preset>` (the default `--rt` is not `off`),
- it removes from the F1 menu's file the entries the launcher owns (`RT_PRESET`, `FULLSCREEN`, `MENU_DLSS`, …).

What `PLAY.cmd` runs for the Series S profile, 1080p → 1440p, DLSS Quality, no RT:

```powershell
victory.exe play game_scarlett_master.exe --series-s --res 1080to1440 --dlss quality --fps 1000 --rt off --upscaler auto --no-framegen-ready --set VICTORY_HDR=0 --set VICTORY_REFLEX=on --set VICTORY_FULLSCREEN=0 --set VICTORY_PIPELINE_SAMPLER_TABLE=1 --fast
```

## What this fork has

Features of VIctory-NVIDIA-RT and of the uncommitted work on it, gathered here:

- **Ray tracing presets** `VICTORY_RT_PRESET` = `off`, `ultra_low`, `low`, `medium`, `high`, `ultra` (`--rt`, live in
  the F1 menu). A preset turns on native RT and the BVH builder (`VICTORY_RT_NATIVE`, `VICTORY_BVH_BUILDER`) and
  adjusts the VRAM limit for 8 GB cards.
- **Upscaler** `VICTORY_UPSCALER` = `auto`, `dlss`, `lanczos`, `off`: the title's FidelityFX calls go to DLSS
  (Streamline) or to our own Lanczos-2 compute upscaler; `off` leaves the title's FSR. CAS sharpening
  (`VICTORY_SHARPEN`) and Clarity (`VICTORY_CLARITY`) change live in F1.
- **The F1 menu** in game: RT, upscaler, sharpening, performance switches, fullscreen without the window hanging.
- **PlayStation pads:** DualSense and DualShock 4 (`gameinput/dualsense.rs`, `dualshock.rs`, `sony.rs`).
- **Threads split over the Ryzen's two CCDs** (`VICTORY_CCD_SPLIT`): list translation on one CCD, the submitting
  thread and its helpers on the other.
- A set of CPU switches turned on by `--fast` (`VICTORY_FAST_REFRESH`, `VICTORY_WATCH_COALESCE`,
  `VICTORY_CARD_STEPS_FAST`, `VICTORY_INCREMENTAL_SWEEP`, `VICTORY_CACHE_RAW_VIEWS`, …); each is described in the code
  where it is read.

## What is new in victory-ig

### The update from VIctory-NVIDIA (2026-11-28)

The fork's base is upstream `9341f43` (2026-11-27). Upstream has 345 commits since (+40k lines in 149 files).
Files were chosen by hand, one by one:

| Taken from upstream | Kept from the fork | Not taken |
|---|---|---|
| HLE: audio DSP (mono convolutions: phone calls, TVs, reverb), saves, `xmem`, `kernel`, `xasync`, `xstore`, `xg` | the `victory-gpu` core (`host`, `draw`, `shadow`, `descriptor`, `resource`, `menu`, `cores`, `pool`, `streamline` …): about 270 collisions on the same lines | upstream's PS pads (`playstation.rs`): the fork has its own |
| loader (`prepare`, `write_sites`), texture formats 189–191, config, `victory-game` | all of `victory-shader`: upstream's version combined with the fork broke the translation of about 1,100 shaders (black screen) | upstream's mouse and keyboard (`mnk.rs`, `bindings.ini`): the fork has its own key bindings |
| `sampler.rs`: anisotropic heap samplers keep point mips, as static samplers do | `main.rs` / `build.rs`: the fork's own `agility` mechanism for D3D12 | AMD FSR 3 frame generation, MFG Unlocker, `get-d3d12.ps1`: they need upstream's launcher |
| documentation (RTX 5070 Ti, 5080, 5090 D, Linux/Proton, Windows memory) | `copystat`, `bink`, `runtime`, `warm`: they call upstream's core | the moderation workflows in `.github` |

After the update the workspace builds in every variant (plain, tests, `diagnostics`), `cargo xtask policy` passes
(308 files), and 996 tests pass outside the shader suite, which needs the card. A few `watch` and `shadow` tests can
fail in a parallel run (shared global state) and pass on their own; that was so before the update too.

### New switches (off by default; without them nothing changes)

| Switch | What it does | Measured on 5900X + 3070 |
|---|---|---|
| `VICTORY_SHARDED_STAMPS=1` | The "nothing new" stamps of the title memory copies are kept per 64 KiB block, instead of one epoch for all memory | Answers without a lock: 0 → 264 a frame; fps 17.7 → 18.0 (within noise) |
| `VICTORY_ALLOCATOR=mimalloc` | The process's allocator: mimalloc instead of Windows' heap (chosen before `main`, from the environment) | Submitting thread 66.0 → 63.8 ms; fps unchanged (14.7 / 13.0, another scene) |

New statistics lines with `VICTORY_REFRESH_SPLIT=1` (`--fast` turns it on):

- `'nothing new' checks by the way they were answered`: how the checks of unchanged copies are decided.
- `refreshes of watched memory`: where the refreshes' time goes (asking what was written, walking pages, copying).

## Measurements on a Ryzen 9 5900X + RTX 3070 8 GB

Series S profile, 1080p → 1440p, DLSS Quality, windowed, no RT, `--fast`. Averages of 12 lines of about 5 s each,
the game standing still after loading a save.

| Scene | fps (mean / median) | Frame | Submitting thread | Card busy |
|---|---|---|---|---|
| Inside a house | 17.7 / 17.8 | 56 ms | 52 ms | about 74 % |
| Outside, at night | 14.7 / 15.3 | 69 ms | 66 ms | about 70 % |
| Start screens | 60 (refresh limit) | 16.7 ms | – | – |

**The frame is held by the submitting thread, not by the card.** The card waits behind it 16–26 ms a frame, and
lowering the resolution does not help. Where that thread's time goes inside the house (about 53 ms):

| Part | ms a frame |
|---|---|
| The lists' steps, including the refresh flushes of copies | 30 (refreshes: 18–21) |
| Asking the kernel what was written (write watch) | 7.6–8.3 |
| Copies in the card's memory | 6.2–6.7 |
| Planning steps done on the card | 5.4–6.2 |

The refreshes in detail (all threads together, a frame): about 930 refreshes of watched memory, about 330 of them
ranges of 1 MiB or more; **55–70 ms is the asking itself, what was written**, and 28–33 ms walking the pages and
copying (about 45–60 MB). About 5,600 "nothing new" checks cost 11–14 ms. That is the next target.

What was tried and did not speed things up, with the numbers, so nobody repeats it blind:

| Attempt | Result |
|---|---|
| Long refreshes (1 MiB or more) done after their flush, spread over the threads | flushes 25.0 → 6.1 ms, but +33–41 ms of work left for after; submitting thread 77 → 82 ms. Reverted |
| mimalloc | −2.2 ms of the submitting thread, fps unchanged |
| Per-block stamps | +264 hits a frame, fps unchanged; about 4,100 checks meet a page the range holds only in part, which may not be stamped |

## Known problems (from logs on this hardware)

- **Black screen without `VICTORY_PIPELINE_SAMPLER_TABLE=1`.** About 1,050 pipelines with static samplers bypass the
  pipeline library: the driver makes them from scratch on every run (1.3 s on average, 17.8 s at most), and in the
  world about 20 a minute get made. Until then about 1,300 draws a frame are dropped. `PLAY.cmd` always sets it.
- **The cache behind a junction to another drive.** With `%LOCALAPPDATA%\victory\cache` a junction, Windows refused to
  make new files with `CREATE_NEW` ("the file already exists"), and every new shader failed to translate. Workaround:
  `VICTORY_CACHE_DIR` set straight to the target folder.
- **8 GB of VRAM is little.** With RT and long play the use went over the budget (7,934 MB against 7,001 MB): DLSS
  reported "out of VRAM", and once D3D12 ended in `E_OUTOFMEMORY` and the game quit.
- **The pool of dynamic view slots** can run out (the title asks for about 1.25 million views, the limit is 1 million).
  The layer then waits for the card at every missing slot and the frame grows longer.
- **Faces:** with the default `VICTORY_LEAVE_OUT`, one of the passes left out is the facial mesh relocation
  (upstream's `PLAY_FACES_FIX.cmd` does not leave it out). In screenshots the characters had glowing eyes.
- A rare crash of the title itself while loading (a write to address zero); the next start goes through.

## Building

Needed: Rust (the version in `rust-toolchain.toml`), MSVC, Windows 10/11.

```powershell
cargo build --release -p victory
cargo xtask policy
cargo test --workspace --no-fail-fast
```

The variant with the `diagnostics` feature (frame captures, timeline, allocation counters):
`cargo build --profile diag -p victory --features diagnostics`.

Do not build into `target\release` while the game runs from that file: Windows holds the file and the build ends in
"Access is denied". Use another `CARGO_TARGET_DIR`.

Rules for working on the code: [AGENTS.md](AGENTS.md). Architecture: [docs/architecture.md](docs/architecture.md).
Earlier READMEs: [VIctory-NVIDIA-RT](docs/README-nvidia-rt.md), [foxhound](docs/README-foxhound.md),
[fxceless](docs/README-fxceless.md).

## Credits and licence

Built on the work of [VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA) and its contributors and of
[VIctory-NVIDIA-RT](https://github.com/Kemerd/VIctory-NVIDIA-RT). The full list of thanks is in the earlier README
([docs/README-nvidia-rt.md](docs/README-nvidia-rt.md)).

GPL-3.0-or-later, as the projects it comes from. See [LICENSE](LICENSE). The one file the licence does not cover is
named in [docs/asset-policy.md](docs/asset-policy.md).
