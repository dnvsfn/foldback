# foldback

A sheet of paper that remembers every fold.

It folds itself under a desk lamp, holds the form, unfolds, and every fold it
made stays on the flat sheet as a crease, drawn in origami notation. Over an
evening the sheet becomes a crease pattern written by its own history. It
runs on Linux, from a desktop to a small handheld, and on a Mac, with a
keyboard or a gamepad.

![a creased sheet mid-fold under the lamp: dashed ink on the sheet inside, pressed creases on the turning flap](docs/screenshot.jpg)

## Concept

- **Premise.** A crease pattern is usually a plan: the diagram you fold from.
  Here it is a record: the diagram the folding leaves behind.
- **Sources.** Paper folding and plotter drawing: flat crease pattern becoming
  form, with the diagram in view.
- **The turn.** A physical folded piece can show only one state. In motion the
  history adds up: each cycle folds, unfolds, and inks what it did.
- **Composition.** The diagram is the object. Each cycle opens on the sheet
  seen straight down as a drawing, then the camera leans back and the drawing
  becomes paper on a desk, folds, unfolds, and settles back into the drawing
  with the new creases in it.
- **The name.** Paper folding back on itself; in audio, foldback is what the
  room plays back to you.

## Rules

- **Every fold is an origami move.** Fold lines come from the Huzita-Hatori
  axioms applied to the paper's current landmarks (outline corners, midpoints,
  earlier layer corners): fold through two landmarks, bring one landmark onto
  another, or lay one edge onto another. Each fold turns over between 15% and
  half of the current outline. So the pattern grows the way a real one does,
  in quarter grids, diagonals and 22.5° families.
- **Notation.** Valley folds are dashed, mountain folds dash-dot, as seen from
  the front of the sheet. The back shows the ink faintly through the paper.
- **Relief is history, ink is recent.** Every crease is pressed into the paper
  the moment it's made: ridges and grooves with a lit and a shadowed edge,
  reversed on the back. The newest creases are sharp and inked darkest. Over
  about 10 cycles the ink goes and the relief eases to a faint level, where it
  stays, so the folded form still shows what the sheet has done. Folds that
  keep coming back (midlines, diagonals) wear in darker, up to a ceiling, so a
  very old sheet stays paper. After an evening (about 250 cycles):

![a sheet after an evening](docs/evening.jpg)

- **Light from the subject.** White paper on a grey self-healing cutting mat,
  its printed grid at 1 cm (for a 15 cm sheet) with heavier lines every 5. One
  lamp, a little warmer than daylight, whose pool drifts slowly over the
  evening; near-neutral fill in the shadows. No palette beyond what that scene
  is. The grid is drawn per pixel in perspective, so it stays sharp as the
  camera leans back, and fine lines fade before they would crowd.

## Choosing folds

It folds on its own. Press a direction (arrows, or the D-pad) and for the next
30 seconds it offers you the fold: at the end of the pause before each fold,
three candidate folds are drawn across the paper, the highlighted one in red
pencil with its flap lifting and settling to show what would turn. Left/right
choose, A confirms. Folds you choose are inked in red pencil instead of
graphite, so the drawing records who folded what. Left alone for 8 seconds,
it takes the highlighted fold itself, in graphite.

## Keys

| Gamepad | Keyboard | |
|---|---|---|
| A | space | get on with it (skip to the end of the current move) |
| X | d | stay in the diagram view |
| Start | p | pause |
| hold Y 2 s | hold n 2 s | new sheet; the old drawing is kept as `sheets/sheet-NNN.png` |
| D-pad or left stick | arrows | choose the next fold (see above) |
| left shoulder or Back / right shoulder | s / f | save the crease drawing / the frame |
| B or Guide | Esc or q | quit (the sheet is saved) |

Button names are SDL's, so A is the bottom face button on most pads. A
handheld's power key saves and quits; `--idle MINUTES` does the same after that
long with nothing pressed, so a battery isn't drained.

### Other pads and keys

SDL knows most gamepads. For one it doesn't (a handheld's built-in buttons,
say), foldback prints the pad's name when it starts; describe it in
`controls.txt` in the data folder:

```
# an SDL controller mapping, without the GUID and name at its front
pad a:b1,b:b2,x:b0,y:b3,back:b8,start:b9,dpleft:-a0,dpright:+a0,dpup:-a1,dpdown:+a1
# extra keys: advance diagram pause new drawing frame quit left right up down
key j advance
```

`b1` is the pad's button 1, `a0` its axis 0 and `h0.1` its hat 0, up (right is
2, down 4, left 8). The mapping applies to every pad connected. Until a pad is
mapped, its buttons do nothing but keep `--idle` from running out.

The sheet persists between runs in `sheet.txt`, written after every cycle.
Starting a new sheet never deletes the old one: it is archived first.

## Run

```
cargo run --release              # needs SDL2 installed
foldback --help
```

| | Install SDL2 | Opens | Data folder |
|---|---|---|---|
| Linux | `libsdl2-2.0-0` (Debian), `sdl2` (Arch) | fullscreen, at the screen's size | `~/.local/share/foldback` |
| macOS | `brew install sdl2` | a 1024×768 window | `./foldback-data` |

`--window`, `--size` and `--data` (or `FOLDBACK_DATA`) change that. SDL2 is
loaded at runtime (`src/sdl.rs`), not linked, so one build works with whatever
libSDL2 the machine has.

To add it to a Linux desktop, copy the binary to `~/.local/bin` and install the
icon with its path filled in:

```
sed "s|@BINDIR@|$HOME/.local/bin|" packaging/foldback.desktop > ~/.local/share/applications/foldback.desktop
```

To build for an ARM Linux handheld or board from another machine, with
`cargo-zigbuild` and against an old glibc so it runs on old firmware:

```
cargo zigbuild --release --target aarch64-unknown-linux-gnu.2.17
```

## Checks

```
cargo test
foldback --fresh --seed 7 --frames /tmp/fb --at 0,15,20,30     # PNG frames, no window
foldback --fresh --cycles 250 --diagram /tmp/evening.png       # an evening, headless
foldback --bench 150                                           # ms per frame mid-fold
```

The tests check that paper area is conserved through every fold, that creases
stay on the sheet, that the first fold of a fresh sheet runs edge to edge, that
the paper stays on screen through whole cycles, and that inking fold by fold
gives the same pixels as inking everything at once.

## Performance

The render is software, so the work is arranged so that only what moves is
drawn:

- The camera holds still while paper turns, and reframes only in the pauses.
- The mat, and the paper that isn't moving, are drawn once per segment and
  reused; a frame of a turning flap copies that and paints the flap.
- Nothing is redrawn while the picture is still (the diagram hold, the folded
  hold, the pauses): `Scene::redraw_key` says when a frame would change.
- The mat and big pieces of paper are split across up to four cores by rows
  (`FOLDBACK_THREADS` sets fewer).
- Ink is drawn on its own thread, so a landing fold doesn't stall a frame, and
  the lamp is relit only in the still diagram hold.

On a Cortex-A72 handheld at 1280×720: about 8 ms for a frame of a turning
flap, 40 ms for a full redraw while the camera moves; in a minute's run, 2 or 3
frames over 60 ms, one of them in the still diagram hold. Inking a landed fold
takes about 200 ms, off the drawing thread. An evening-old sheet shows its ink
about 3 s after opening.
Motion is time-based, so a slower device drops frames rather than slowing the
folds. Frames are capped at 30 fps. `foldback --bench 60` prints the
breakdown. While running, the log gets a line a minute with frame times; `FOLDBACK_DEBUG=1` also logs inputs, segments and
frames over 60 ms. To test the live loop without a window (and without taking
a screen's keyboard focus): `SDL_VIDEODRIVER=offscreen foldback`. Headless
frames can press keys: `--frames DIR --at 6,8 --press 1:right,7:a`.

## License

MIT. See [LICENSE](LICENSE).
