# Authoring guide — *Firmware Without a Board*

The conventions this book is written with, adapted from *Bevy Beyond Games*
(<https://github.com/ldicocco/bevy-beyond-games>, `tools/AUTHORING.md`). Follow them
when you write, sketch, fix or update a chapter. The plan (`planning/book-plan.md`)
defines the scope of every chapter (topics, boards, examples, chip status) and holds the
decisions; when a chapter and the plan disagree, the plan wins until it is changed.

## 1. The reader and the tone

- The reader knows Rust at an intermediate level (ownership, traits, generics,
  `Result`, closures, iterators; has seen `async` with tokio) and has done a little
  embedded work: a blinky, a button, a serial print, maybe one sensor. They have not
  met interrupts, DMA, linker scripts, executors or datasheet register maps. Plan,
  Section 3.
- Teach from first principles. Answer **why** before **how**: what problem the
  feature solves, the mental model, and what happens underneath at the level that
  helps (for example "the executor sleeps until an interrupt wakes a task").
- Connect new ideas to what the reader knows: threads and tokio, an OS process and its
  heap, actors and message queues, a desktop program's `main`.
- Introduce a concept with a minimal snippet, then build up. Explain every non-obvious
  line you include.
- **No game examples.** The running example is the Lab Monitor (plan, Section 10);
  other examples come from instruments, sensors and workshop equipment.
- Voice: clear, friendly, precise, second person, American spelling. No hype, no
  filler, no emojis, no HTML.

## 2. Accuracy

The crates move fast, and much of what is online describes older esp-hal releases.

1. **Check every API name and signature against the pinned source** in
   `~/.cargo/registry/src/*/` (esp-hal 1.3.0, esp-rtos 0.5.0, the Embassy crates and
   the others of the plan's Section 6), and every emulator flag against the esp32sim
   release the book pins, 0.5.0 (`docs/cli.md`, `esp32sim --help`).
2. **Every Rust snippet that claims to compile comes from a file that compiles**, by
   `{{#include ../../code/firmware/<crate>/src/<file>:anchor}}`. Anything else
   (a shape, a "don't do this", a partial signature) is fenced ```` ```rust,ignore ````.
3. **Every output shown comes from a real run.** Say which: an emulated run names the
   chip, board and esp32sim version once per chapter; a board run names the board.
4. If something does not work in the emulator or on a chip, say so plainly, explain
   the limit, and point to the plan's trial or to the upstream issue.

## 3. The two chips

Every chapter states what runs where (plan, Section 5.3). The ESP32-S3 is the main
target; the ESP32-S31 follows wherever esp-hal and esp32sim allow. Programs are written
once for both, with the chip as a Cargo feature (`s3`, `s31`), and differences are
kept in board-support code, not scattered `cfg`s.

## 4. Where things go

```
book/src/SUMMARY.md                 parts and chapters, in order (planned ones too)
book/src/NN-slug.md                 chapters (a sketch until written)
book/src/A-*.md … I-*.md            appendices
book/diagrams/chNN-*.dot            Graphviz sources
book/images/chNN-*.svg|png          rendered diagrams; display captures from --tft-png
code/firmware/                      firmware workspace, both chips (tools/fw.py)
code/host/                          host workspace: harness, board models, tests
tools/fw.py                         build, image and run a firmware in esp32sim
tools/run_examples.py               every program on its chips in esp32sim, goldens, screens
tools/board_run.py                  every program on a board and in esp32sim, consoles compared
tools/check.py                      sources, fmt, Clippy, host tests; what CI runs (--chips: firmware)
.github/workflows/ci.yml            CI: tools/check.py on every push to main and every pull request
tools/build_book.py                 check the sources; chapters, README contents, the PDF
```

- Every firmware program has a harness line on one of its first lines, which
  `tools/run_examples.py` reads (and the book's includes leave out): `// harness:
  emulate [chips=s3,s31] [exit-on="TEXT"] [max-seconds=N] [args="..."] [args-s3="..."]
  [args-s31="..."] [screen=NAME]`, or `// harness: build-only`; a program emulated on
  one chip and only built for the other has one line of each, with its `chips=`. `args`
  go to esp32sim on both chips, `args-s3`/`args-s31` on one (its board, say); paths in
  them start at the repository's root. A program that panics on purpose has no
  `exit-on`: the panic text appears before the backtrace is printed, so it ends on
  `max-seconds`. A golden file `code/firmware/<crate>/golden/<bin>-<chip>.txt` lists
  console lines the run must print in order; `--bless` writes it from a run.
  `screen=NAME` with `--screens` saves the display at the end of a run to
  `book/images/screens/NAME-<chip>.png`. A screen from the middle of a run (a tab before
  the script leaves it) comes from the emulated test that makes the run, which writes it
  to the same folder with `SIM_BLESS=1` (`firmware-tests/tests/ch17_lvgl.rs`). Those are
  the only sources of display images in the book.
- `python3 tools/check.py` before every commit (CI runs it too; `--chips` adds Clippy
  on the firmware for each chip), and `tools/run_examples.py --tests` when code
  changed. `python3 tools/build_book.py check` alone checks the sources; `all`
  regenerates `book/chapters/`, the README's contents and
  `book/Firmware-Without-a-Board.pdf`.

- Firmware crates are `code/firmware/chNN-<slug>/` with programs in
  `src/bin/chNN_<name>.rs`, and their chip-independent logic in
  `code/firmware/chNN-<slug>-logic/`, tested on the host.
- Run a program: `tools/fw.py s3|s31 run -p chNN-<slug> --bin chNN_<name> -- <esp32sim
  flags>`. The S3 builds with `cargo +esp-1.100`, the S31 with `cargo +stable` (plan,
  decision 12, Appendix B of the plan).
- Code is formatted with `max_width = 88` so lines fit a printed page, and passes
  Clippy with `-D warnings`.
- Idiomatic Rust throughout: standard traits (`From` for `?`, `Display` and
  `core::error::Error` on driver errors), iterators over index loops, lossless
  conversions (`u16::from`, `try_from`) over `as`, parameter structs instead of long
  argument lists, pattern matching over `unwrap` on states just checked.

## 5. Markdown format

GitHub-flavored Markdown only.

### Chapter skeleton

```markdown
# Pins, Peripherals and Ownership          <- H1 = title only; no chapter number

Opening: 1–3 paragraphs of motivation.

**In this chapter you will learn:**        <- bold line + 4–7 bullets
- ...

## First major section                     <- H2 sections, H3 subsections, no H5+
...
## Putting it together: <example name>
## Common pitfalls
## Summary
## Exercises                               <- 3–5 numbered, each with "*Hint:* ..."
```

The build adds "Chapter N". Refer to other chapters as "Chapter 7" and to appendices
as "Appendix B". Length: about 4,000–7,000 words of prose per chapter, plus code; a
chapter may run longer when its material needs it.

### Callouts

`> [!NOTE]` boxes, each starting with one of these bold labels:

- **On a board:** what differs on real hardware, and what to check there.
- **Run on a board:** what the chapter's programs did on a real board, at the end of
  its "On a board" section: the board by name, what matched the emulator, what did
  not and why, and what the board could not check. Appendix I keeps the full record,
  board by board; a new board's results go there first.
  A board is never a prerequisite: every explanation, program and exercise must work
  in esp32sim alone, and board material only adds to it.
- **S31:** the second chip's status or a difference on it.
- **Emulator:** what esp32sim models here and what it does not.
- **Changed in esp-hal 1.x:** API older tutorials show differently.

`> [!IMPORTANT]` only for things that can damage hardware or lose data, and in
sketches for the open questions.

### Sketches

Until a chapter is written, its file in `book/src/` is a sketch, and says so on its
first lines. A sketch has:

1. **A chapter card**, a NOTE callout: "**Sketch, <date>.**", the part and position,
   the chapters it builds on, chips (S3/S31 status), boards, crates, the trials it
   waits for, and the plan sections it follows.
2. **An opening** of two to four paragraphs of draft prose, in the book's voice.
3. **"In this chapter you will learn:"** with 4–7 bullets.
4. **Sections** (`##`) in the order the chapter will have them, each either draft
   prose (meant to survive) or "Plan:" with a bullet list. Draft only what can already
   be defined.
5. **The example**: the programs (`chNN_name`), the chips and boards, and what each
   shows.
6. **The Lab Monitor**: the piece of the running example the chapter builds, if any.
7. **On a board**: what a reader with hardware should try or watch for.
8. **Open questions**, an IMPORTANT callout: what to verify before writing, and the
   risks. Planning, not book text.

No code in a sketch claims to compile; rare short fragments use `rust,ignore` and say
they are illustrative. API names only when the plan names them or they were checked;
otherwise in words or marked "(check)". Pipe tables with at most five columns. About
120–200 lines of Markdown.
