# Chapter 13 · Analog and Sound: ADC and I²S

> [!NOTE]
> **Sketch, 7 December 2026.** Part II, last chapter. Builds on Chapters 5 and 6 (tasks,
> channels), 8 (DMA-capable memory), 10 (host tests and the harness) and 11 (DMA
> descriptors). Chips: S3 per Trial T10; S31 no: esp32sim has no S31 ADC model, and
> esp-hal 1.2.3 has no S31 I²S driver (it is on esp-hal's `main` as "partial"). Boards:
> `atech14` (MAX98357A amplifier on I2S0: BCLK 12, LRCLK 13, DIN 10) and `custom` or
> `atech14` for the ADC (S3 ADC1 pads are GPIO 1–10). Crates: esp-hal 1.2.3
> (`analog::adc`, `i2s::master`, `dma`). Trials: T10 (I²S TX with `--wav`, RX with
> `--i2s-tone`); the ADC path has no trial of its own yet. Plan: Sections 5.2, 5.3, 9,
> 10 and 11.

Everything so far has been digital: a pin is high or low, a bus carries bytes. The
world the Lab Monitor watches is not. A bench supply's voltage, a light level, the hum
of a pump are continuous signals, and the alarm the Lab Monitor sounds is one too. Two
peripherals sit on that border. The ADC turns a voltage into a number, one sample at a
time. I²S moves streams of audio samples to a digital amplifier or from a microphone,
at a rate the hardware keeps steady while your tasks do something else.

Both raise the same questions: how fast to sample, how accurate a sample is, and what
to do with thousands of numbers a second. The answers belong to signal processing more
than to Rust, and the chapter keeps them in a logic crate that you test on the host
with generated signals. The firmware only moves samples in and out.

The emulator is useful here in a way that hardware is not: you choose the signal. A
script sets a pin's voltage or plays a waveform file into the ADC, a flag feeds a sine
into the I²S receiver, and `--wav` saves what the firmware played. The same input gives
the same output on every run, so a sound-level meter has a golden file like any other
program. What the emulator does not give you is the analog truth: noise, nonlinearity
and the exact timing of conversions. The chapter says where that matters.

**In this chapter you will learn:**
- how a SAR ADC samples a pin, what attenuation does, and why calibration matters
- how to read the ADC from an Embassy task and drive it from emulator scripts
- how to filter and decimate a sampled signal in a host-tested logic crate
- how I²S frames audio: bit clock, word select, data, slots and sample rate
- how to stream audio out with DMA and capture it with `--wav`
- how to read a microphone (standard and PDM) and compute a sound level
- why these sections run on the S3 only for now, and what would change that

## The ADC: from volts to counts

The S3's ADCs are successive-approximation converters with 12 bits: a reading is a
count from 0 to 4095. The input range is set by an attenuator in front of the
converter, from about a volt at 0 dB to most of the 3.3 V supply at 12 dB (check the
exact ranges against the S3 datasheet). A count means nothing until you know the
attenuation and the chip's calibration, which is stored in eFuses and converts counts
to millivolts.

Plan:
- esp-hal: `AdcConfig::new`, `enable_pin` with an `Attenuation`, or
  `enable_pin_with_cal` with a calibration scheme (`AdcCalBasic`, `AdcCalCurve`);
  `Adc::new`, `into_async` and `read_oneshot` from a task.
- ADC1 and ADC2: pads GPIO 1–10 and 11–20, and why ADC2 conflicts with Wi-Fi on
  silicon (check for the S3).
- A periodic sampler task on a `Ticker`, results through a channel (Chapter 6).

> [!NOTE]
> **Emulator:** scripts set an ADC pad's voltage with `adc <gpio> <volts>` or play a
> waveform file with `adcwave <gpio> <file> <rate_hz>`; `--adc-raw PIN=COUNT` sets a
> count before the run, and `--adc PIN` prints the last completed conversion at the
> end. Host tests reach the same inputs through the library (`analog_set`, emulated-time
> waveforms). The conversion curve comes from synthetic calibration defaults, not a
> measured chip; conversions complete at once, without noise, and continuous (DMA) ADC
> is not modeled.

## Sampling and filtering in a logic crate

Plan:
- Sample rate and aliasing in one page: what the sampler's period lets you see.
- A moving average, an exponential filter and a min/max window as `no_std` code over
  fixed-size buffers (`heapless`), tested on the host against generated signals.
- The logger: a voltage on a pad from an `adcwave` script, filtered values printed and
  compared with a golden file.

## I²S: audio as a synchronous stream

I²S has three signals: a bit clock (BCLK), a word select (WS, also LRCLK) that says
whether the current word is the left or the right channel, and a data line. A stereo
frame at 16 bits is 32 bit clocks, so 16 kHz audio needs a 512 kHz bit clock that never
stops. The chip derives it from its clock tree through fractional dividers, which is
why some sample rates come out exact and others close.

Plan:
- esp-hal: `I2s::new` with a DMA channel and a config (sample rate, data format,
  channels), then `i2s_tx` with `with_bclk`, `with_ws`, `with_dout` and `build`;
  `write` with a DMA TX buffer. Check the config types (`TdmConfig`, `DataFormat`).
- Generating a tone: a sine table in the logic crate, phase accumulation for any
  frequency, an envelope so the alarm starts and stops without a click.
- Circular DMA: refill the half the DMA has finished while it plays the other.

> [!NOTE]
> **Emulator:** the S3's I²S TX model derives the frame rate from the clock tree (source,
> MCLK divider, BCK divider, slot width and count) and captures 16-bit stereo to PCM.
> `--wav FILE` saves whatever an I²S controller played. On `atech14` that is I2S0, the
> MAX98357A's controller. The WAV shows samples and rate, not the amplifier's sound.

## Listening: a microphone and a sound-level meter

Plan:
- Standard I²S RX at 16, 24 or 32 bits, and PDM microphones (one clock, one data line;
  the S3's I2S0 converts PDM to PCM in hardware; esp-hal's `new_pdm`).
- RMS over a window, decibels relative to full scale, and a peak hold, in the logic
  crate.
- Emulator inputs: `--i2s-tone 0:1000:0.5` (a 1 kHz sine at half scale on controller
  0), `--mic-wav 0:FILE` (a recording, once), or silence. The input attaches at the
  PCM/DMA boundary: pin wiring, serial timing and the PDM filter are not modeled.

## Why the S31 cannot follow yet

The S31 has ADCs and two I²S controllers, and esp-hal 1.2.3 has an ADC driver for it,
but esp32sim has no S31 ADC model, and it reports an access to a register it does not
model as a fault, with the guest's program counter. For I²S it is the other way round: esp32sim models the S31's I2S0 and
I2S1, with the Mosaico's ES8311 codec on I2S0 and `--wav` capturing its output, but
esp-hal 1.2.3 has no S31 I²S driver. Its `main` branch has one, marked "partial". When a
release includes it, `ch13_alarm_tone` and `ch13_sound_level` move to both chips; the
logic crates already run anywhere.

## Putting it together

Plan:
- `ch13_adc_logger` (S3): samples a pad on a `Ticker`, filters it, prints readings; a
  script plays a waveform with a step and a spike, and the golden output shows the
  filter's response.
- `ch13_alarm_tone` (S3, `atech14`): an alarm pattern (two tones, a pause) played
  through I2S0 to the MAX98357A, captured with `--wav`; a host test checks the WAV's
  rate, length and dominant frequency.
- `ch13_sound_level` (S3): a microphone task reading I²S RX, a level every 100 ms,
  driven by `--i2s-tone` at two amplitudes; the golden output shows the two levels.

## The Lab Monitor

The bench supply's voltage as an ADC channel next to Chapter 9's INA226, and the alarm
tone that Chapter 17's alarm list and Chapter 25's capstone sound on the S3.

## Common pitfalls

Plan: reading counts as volts without calibration, the wrong attenuation for the
signal, sampling slower than the signal changes, I²S DMA buffers that run dry (a
click), mono versus stereo slot confusion, 24-bit samples in 32-bit words.

## On a board

Plan: ADC noise and nonlinearity near the ends of the range, averaging several reads,
ADC2 while Wi-Fi runs, the MAX98357A's gain pin and speaker, a PDM microphone's clock
range, and listening to the result. The emulator shows none of the analog problems.

> [!IMPORTANT]
> **Open questions.** T10: esp-hal 1.2.3's I²S TX on `atech14` with `--wav`, and RX with
> `--i2s-tone` (standard and PDM). Add a small ADC trial: esp-hal's one-shot read against
> esp32sim's S3 ADC1 and ADC2 (the model keeps an earlier ADC1 register behavior, #165,
> so check that esp-hal's register sequence completes a conversion). Choose the board
> and pad for `ch13_adc_logger`. Check the attenuation ranges in the S3 datasheet. Watch
> esp-hal releases for S31 I²S (esp-rs/esp-hal#6762), and decide whether the S31 then
> uses the Mosaico's ES8311 (which needs its I²C setup) for `ch13_alarm_tone`.
