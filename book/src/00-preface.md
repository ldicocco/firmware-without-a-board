# Preface

> [!NOTE]
> **Sketch, 7 December 2026.** Front matter. Written last, once the chapters exist;
> this sketch fixes what it must say. Plan: Sections 1–4, 10 and 13.

Embedded programming has always had a hardware tax. Before you could learn anything,
you bought a board, found the right cable, installed a vendor's tools, and then
discovered that half of what went wrong was a loose wire or a wrong pin. Rust has made
the software side of microcontrollers far better: memory safety without a garbage
collector, peripherals that the type system will not let you use twice, and `async`
code that runs on a chip with a few hundred kilobytes of RAM. The hardware tax stayed.

This book removes most of it. Every program in it runs in **esp32sim**, an emulator of
Espressif's ESP32 family written in Rust. It does not imitate a chip at the level of
function calls. It runs the chip's own mask ROM, the real second-stage bootloader and
your unmodified firmware image, instruction by instruction, with models of displays,
touch panels, sensors, LEDs, audio and Wi-Fi around it. The image you run in the
emulator is the image you would flash. A board is welcome, and every chapter says what
to try on one, but you can finish the book without one.

**Plan:**
- **Who the book is for** (plan, Section 3): Rust at an intermediate level, a little
  embedded experience (a blinky and a bit more), the wish to understand why firmware
  is built as it is.
- **What you will build:** the Lab Monitor (plan, Section 10), a wall panel for a
  small lab or workshop, grown chapter by chapter, assembled in Chapter 25 for two
  boards on two chips.
- **Why two chips:** the ESP32-S3 (Xtensa, mature in esp-hal and in the emulator) and
  the ESP32-S31 (RISC-V, Espressif's newest, young in both). Seeing them side by side
  shows what a HAL abstracts and what it cannot. Every chapter states what runs where.
- **Why Embassy, and why so early:** Chapter 5, after two chapters that make the
  problems of blocking code and shared state felt.
- **What the emulator does and does not prove:** structure, drivers, logic and
  protocols, yes; timing, analog behavior, radio physics and power, no. Each chapter's
  **Emulator:** notes say which.
- **How the book is organized:** the five parts and the appendices, one paragraph each.
- **Conventions:** the callouts (**On a board:**, **S31:**, **Emulator:**, **Changed in
  esp-hal 1.x:**), program names `chNN_name`, outputs copied from real runs and
  labeled emulated or board.
- **Running the code:** Appendix A, `tools/fw.py`, and running an image in esp32sim's
  browser page with nothing installed.
- **Versions:** esp-hal 1.2.3, esp-rtos 0.4.0, Embassy (executor 0.10), esp32sim at a
  pinned revision; Appendix C for older code met online.
- **Acknowledgments:** esp32sim's maintainers and contributors, the esp-rs and Embassy
  projects.

> [!IMPORTANT]
> **Open questions.** The title (plan, open decision 1). Whether browser links to each
> chapter's firmware are published (open decision 8). The repository's name and URL,
> which Appendix A and the preface need.
