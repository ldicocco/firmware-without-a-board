# Chapter 13 · Analog and Sound: ADC and I²S

Everything so far has been digital: a pin is high or low, a bus carries bytes. The
world the Lab Monitor watches is not. A bench supply's voltage, a light level, the hum
of a pump are continuous signals, and the alarm the Lab Monitor sounds is one too. Two
peripherals sit on that border. The ADC turns a voltage into a number, one sample at a
time. I²S moves streams of audio samples to a digital amplifier or from a microphone,
at a rate the hardware keeps steady while your tasks do something else.

Both raise the same questions: how often to sample, how accurate a sample is, and what
to do with thousands of numbers a second. The answers belong to signal processing more
than to Rust, so the chapter keeps them in a logic crate that you test on the host with
generated signals. The firmware only moves samples in and out.

Here the emulator is useful in a way hardware is not: you choose the signal. A script
sets a pad's voltage or plays a list of voltages into the ADC, a flag plays a WAV file
into the I²S receiver, and `--wav` saves what the firmware played. The same input gives
the same output on every run, so a sound-level meter has a golden file like any other
program. What the emulator does not give you is the analog truth: noise,
nonlinearity, the time a conversion takes. The chapter says where that matters.

This is the one chapter in Part II that runs on the S3 only. Why, and what would change
that, is the subject of "Why the S31 cannot follow yet", near the end.

**In this chapter you will learn:**

- how a SAR ADC samples a pad, what attenuation does, and why calibration matters
- how to read the ADC from an Embassy task, and drive its input from scripts and tests
- how a median and an exponential average clean up a sampled signal, and what they hide
- how I²S frames audio: bit clock, word select, data, slots and sample rate
- how to stream audio out with DMA without ever running dry, and capture it with
  `--wav`
- how to read a MEMS microphone and compute a sound level in decibels
- why these programs run on the S3 only for now

## What runs where

Trial T10 ran esp-hal's ADC and I²S drivers against esp32sim 0.5.0, on the `atech14`
board for the S3 and the Mosaico for the S31 (`trials/t10-audio-adc`). esp-hal 1.3.0
has an I²S driver for the S31 too, which the trial does not use yet:

| Peripheral | ESP32-S3 | ESP32-S31 |
| --- | --- | --- |
| ADC, one-shot | ADC1 and ADC2, blocking and async; calibration works | esp-hal driver, no esp32sim model: a conversion never completes |
| I²S out | I2S0 and I2S1 with DMA; `--wav` captures it | esp32sim models it; esp-hal driver, not yet tried |
| I²S in, standard | 16 and 32-bit slots; `--i2s-tone`, `--mic-wav` | esp32sim models it; esp-hal driver, not yet tried |
| I²S in, PDM | I2S0, with the hardware PDM-to-PCM converter | esp-hal driver; esp32sim models no PDM converter on the S31 |

So the three programs of this chapter, `ch13_adc_logger`, `ch13_alarm_tone` and
`ch13_sound_level`, are limited to the S3 by `required-features`, as Chapter 12's were
to one chip each. All of them run on the `atech14` board, whose MAX98357A amplifier
sits on I2S0 and whose free pins include ADC1 pads.

## The ADC: from volts to counts

The S3 has two successive-approximation (SAR) ADCs. A SAR converter samples the input
onto a capacitor, then finds the voltage the way you would guess a number with "higher"
or "lower" answers: it compares with half the range, then with a quarter above or below
that, and so on, one bit per step. Twelve steps give a 12-bit result, a count from 0 to
4095.

The converter itself measures only up to about a volt. In front of it sits an
attenuator that scales the input down, in four settings:

| Attenuation | esp-hal | Useful range on the S3 (Espressif's figures) |
| --- | --- | --- |
| 0 dB | `Attenuation::_0dB` | 0 to about 950 mV |
| 2.5 dB | `Attenuation::_2p5dB` | 0 to about 1,250 mV |
| 6 dB | `Attenuation::_6dB` | 0 to about 1,750 mV |
| 12 dB | `Attenuation::_11dB` | 0 to about 3,100 mV |

(esp-hal keeps the older name `_11dB` for what ESP-IDF now calls 12 dB.) The ranges are
where the converter is accurate, not where it stops: above them the count goes on rising
but bends away from a straight line, and it reaches 4095 before the 3.3 V supply. Pick
the smallest attenuation that covers your signal; it gives the most counts per volt.

### Pads and units

ADC1 has ten channels on GPIO 1 to 10, ADC2 ten more on GPIO 11 to 20. A pad used as
an analog input must not be driven by anything else: esp-hal switches its digital
input and output off when you enable it. On the S3, the Wi-Fi driver also uses ADC2,
and Espressif advises ADC1 for anything that must keep working while Wi-Fi runs.
Chapter 18 brings Wi-Fi in; the book's analog inputs stay on ADC1.

### Calibration

A count means little on its own. Each chip's converter has its own offset and slope,
and Espressif measures them at the factory and burns the results into eFuses. esp-hal
has the converter subtract the offset from every conversion, and corrects the rest
with one of three schemes, each building on the last:

- `AdcCalBasic` adds a per-channel offset correction where the chip stores one, and
  still returns counts.
- `AdcCalLine` adds the slope, from a reference point measured at the factory, and
  returns millivolts.
- `AdcCalCurve` adds a polynomial correction for the bend near the ends of the range.

With line or curve fitting, `read_oneshot` returns millivolts instead of counts. Trial
T10 read the same voltages both ways: 0.50 V gave a raw count of 521 and a calibrated
500 mV; 1.50 V gave 1616 and 1500 mV. The difference between raw counts and millivolts
is the calibration's work.

> [!NOTE]
> **Emulator:** esp32sim's S3 ADC uses synthetic calibration data, the same for every
> emulated chip, and converts a voltage to the nearest count on an inverse of
> ESP-IDF's curve. A conversion completes the moment it starts, without noise.
> Scripts set a pad's voltage with `adc <gpio> <volts>`, or play a list of voltages
> with `adcwave <gpio> <file> <rate_hz>`; `--adc PIN` prints the last conversion when
> the run stops, and `--adc-raw PIN=COUNT` sets a raw count instead. Continuous (DMA)
> ADC is not modeled.

### Reading the bench supply

The Lab Monitor watches a 12 V bench supply. A pad cannot take 12 V, so two resistors
divide it: 100 kΩ from the supply to the pad, 20 kΩ from the pad to ground. The pad
sees a sixth of the supply, 2 V for 12 V, and the largest supply that stays within the
12 dB range is about 18 V. The logic crate, `ch13-adc-i2s-logic`, does the arithmetic:

```rust
/// Two resistors from the supply to ground, with the ADC pad between them: the pad
/// sees `bottom / (top + bottom)` of the supply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divider {
    pub top_ohms: u32,
    pub bottom_ohms: u32,
}

/// 100 kΩ over 20 kΩ: the pad sees a sixth of the supply, so 12 V reads as 2 V and
/// the largest supply that stays inside the S3's 12 dB range (esp-hal's `_11dB`,
/// about 3.1 V) is about 18 V.
pub const BENCH_DIVIDER: Divider = Divider {
    top_ohms: 100_000,
    bottom_ohms: 20_000,
};

impl Divider {
    /// The supply voltage that puts `pad` on the ADC pad, rounded to the millivolt.
    pub fn supply(&self, pad: Millivolts) -> Millivolts {
        let total = u64::from(self.top_ohms) + u64::from(self.bottom_ohms);
        let bottom = u64::from(self.bottom_ohms).max(1);
        let supply = (u64::from(pad.0) * total + bottom / 2) / bottom;
        Millivolts(u32::try_from(supply).unwrap_or(u32::MAX))
    }
}
```

The multiplication happens in `u64`, so that a large pad voltage times a large
resistance cannot overflow, and the division rounds to the nearest millivolt.
`Millivolts` prints itself as volts with two decimals:

```rust
/// A voltage in whole millivolts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Millivolts(pub u32);

impl fmt::Display for Millivolts {
    /// Volts with two decimals, rounded: `12.00 V`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let centivolts = (self.0 + 5) / 10;
        write!(f, "{}.{:02} V", centivolts / 100, centivolts % 100)
    }
}
```

Setting up the pad takes three statements:

```rust
let mut config = AdcConfig::new();
let pad = config
    .enable_pin_with_cal::<_, AdcCalCurve<ADC1<'static>>>(
        peripherals.GPIO3,
        Attenuation::_11dB,
    )
    .expect("GPIO 3 is an ADC1 pad");
let adc = Adc::new(peripherals.ADC1, config)
    .expect("ADC1 calibrates")
    .into_async();
```

`AdcConfig` collects the pads of one unit and their attenuations; each
`enable_pin_with_cal` returns an `AdcPin` that owns the GPIO, with the calibration
scheme in its type. `Adc::new` takes the unit and the configuration, and `into_async`
gives a driver whose `read_oneshot` is a future: it starts a conversion and sleeps
until the ADC's done interrupt. `enable_pin_with_cal`, `Adc::new` and `read_oneshot`
return a `Result`, for calibration data that the eFuses do not hold, an attenuation
that has no calibration point, or a read from a pad that is not in the configuration.
The setup's failures are mistakes in the program, so `expect` names them; the sampler
prints a failed read and skips that sample. The types get long, so the program names
them:

```rust
type Adc1 = Adc<'static, ADC1<'static>, Async>;
/// GPIO 3 on ADC1, read through the curve-fitting calibration: in millivolts.
type SupplyPad = AdcPin<GPIO3<'static>, ADC1<'static>, AdcCalCurve<ADC1<'static>>>;

/// A quarter of a second of the supply: the filtered value at its end, and the
/// raw samples' extremes.
#[derive(Clone, Copy, Debug)]
struct Report {
    at_ms: u64,
    filtered: Millivolts,
    raw: Summary,
}

type Reports = Sender<'static, CriticalSectionRawMutex, Report, 4>;
static REPORTS: Channel<CriticalSectionRawMutex, Report, 4> = Channel::new();
```

## Sampling, and what you can see

How often to sample depends on what you want to see. The rule behind it is the
sampling theorem: a signal sampled `f` times a second can only represent frequencies
below `f / 2`. Anything faster does not disappear; it folds back and appears as a
slower signal that is not there, which is called aliasing. A 1 kHz hum sampled at
1,010 Hz looks like a 10 Hz wobble.

A supply voltage changes slowly, and a hundred samples a second are plenty for its
level. But a short event, such as a spike when a relay switches, can fall between two
samples and leave no trace. Trial runs of this chapter's logger showed it: a 5 ms
spike, sampled every 10 ms, was missed entirely. A spike that lasts at least one sample
period is always caught, whatever the timing, and one that lasts exactly one period by
exactly one sample; anything shorter is luck. If short events matter, sample faster, or
let hardware catch them: a comparator on an interrupt pin, or the ADC's own threshold
monitor.

The logger samples every 10 ms on a `Ticker`, as Chapter 6's sampler did. Its script
holds the pad at 2 V (12 V), plays a 10 ms spike to 2.5 V (15 V) at 1 s, lets the
supply sag to 1.85 V (11.1 V) at 2 s and recover at 3 s:

```text
0.0 adc 3 2.000
1.000 adcwave 3 code/firmware/ch13-adc-i2s/scripts/spike.txt 1000
2.000 adc 3 1.850
3.000 adc 3 2.000
```

The spike file holds ten samples at 2.5 V and one at 2.0 V, played at 1,000 samples a
second; after its end the pad holds the last value.

## Filters in a logic crate

Raw samples are rarely what you want to show. Noise makes the last digit jump, and a
single spike would raise a false "high" alarm. Two filters, each a few lines, handle
most of it.

### A median of three

The median of the last three samples ignores any one sample that is far from its
neighbors, and passes a real step, one sample late:

```rust
/// The median of the last three samples. A single spike, one sample far from its
/// neighbors, never gets through; a step does, one sample late.
#[derive(Clone, Copy, Debug, Default)]
pub struct Median3 {
    last: [i32; 3],
    seen: usize,
}

impl Median3 {
    pub const fn new() -> Self {
        Self {
            last: [0; 3],
            seen: 0,
        }
    }

    /// Takes a sample and returns the median of the last three; until three have
    /// arrived, the sample itself.
    pub fn push(&mut self, sample: i32) -> i32 {
        self.last.rotate_left(1);
        self.last[2] = sample;
        self.seen = (self.seen + 1).min(3);
        if self.seen < 3 {
            return sample;
        }
        let [a, b, c] = self.last;
        a.min(b).max(c.min(a.max(b)))
    }
}
```

`rotate_left` shifts the window by one. The median of `a`, `b` and `c` is
`max(min(a, b), min(c, max(a, b)))`, which the last line computes without sorting. A
property test checks, for random sample streams, that the output is always one of the
last three samples and never outside their range.

### An exponential moving average

Chapter 6's `MovingAverage` kept the last four samples and averaged them. An exponential
moving average keeps only its output, and moves it a fixed fraction of the way toward
each new sample. With a fraction of `1 / 2^shift`, the division is a shift:

```rust
/// An exponential moving average: each sample moves the output `1 / 2^shift` of
/// the way towards it. In whole numbers, with `shift` extra bits of precision, so
/// the output settles exactly on a constant input.
#[derive(Clone, Copy, Debug)]
pub struct Ema {
    shift: u32,
    scaled: Option<i64>,
}

impl Ema {
    /// `None` unless `shift` is from 1 to 16.
    pub const fn new(shift: u32) -> Option<Self> {
        match shift {
            1..=16 => Some(Self {
                shift,
                scaled: None,
            }),
            _ => None,
        }
    }

    /// Takes a sample and returns the new average; the first sample starts it.
    pub fn push(&mut self, sample: i32) -> i32 {
        let input = i64::from(sample) << self.shift;
        let scaled = match self.scaled {
            None => input,
            Some(scaled) => {
                let gap = input - scaled;
                // Near the input the step rounds to zero: take the last count
                // anyway, so the average reaches a constant input from either side.
                match gap >> self.shift {
                    0 => scaled + gap.signum(),
                    step => scaled + step,
                }
            }
        };
        self.scaled = Some(scaled);
        let half = 1_i64 << (self.shift - 1);
        i32::try_from((scaled + half) >> self.shift).unwrap_or(sample)
    }
}
```

The state is kept with `shift` extra bits, so that small steps are not lost to integer
division. One detail needed a test to find: near the target, the step rounds down to
zero, and an average rising toward a constant input stopped a count short of it. Taking
the last count by its sign makes it settle exactly, from either side. A shift of 3
moves an eighth of the way per sample: after eight samples, 80 ms here, it has covered
about two thirds of a step, and after 25 samples 96 %.

### What the filters hide

A filter that removes a spike also removes the evidence that there was one. The logger
keeps both views: the filtered value, and the smallest and largest raw sample of each
reporting period, from a `Window`:

```rust
/// The smallest, largest and mean value of a run of samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub min: i32,
    pub max: i32,
    pub mean: i32,
    pub count: u32,
}

/// Collects samples until it is asked for a [`Summary`], then starts again.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    min: i32,
    max: i32,
    sum: i64,
    count: u32,
}

impl Window {
    pub const fn new() -> Self {
        Self {
            min: i32::MAX,
            max: i32::MIN,
            sum: 0,
            count: 0,
        }
    }

    pub fn push(&mut self, sample: i32) {
        self.min = self.min.min(sample);
        self.max = self.max.max(sample);
        self.sum += i64::from(sample);
        self.count += 1;
    }

    /// The window's summary, `None` if it is empty, and an empty window.
    pub fn take(&mut self) -> Option<Summary> {
        let window = core::mem::take(self);
        let mean = window.sum.checked_div(i64::from(window.count))?;
        Some(Summary {
            min: window.min,
            max: window.max,
            mean: i32::try_from(mean).ok()?,
            count: window.count,
        })
    }
}

/// An empty window: its extremes start at the far ends of the range, so the first
/// sample replaces both.
impl Default for Window {
    fn default() -> Self {
        Self::new()
    }
}
```

`take` uses `core::mem::take`, which leaves the `Default` value behind, to hand back
the old window and start a new one in one step. That is why `Default` is written out
rather than derived: a derived one would start both extremes at zero. And
`checked_div` returns `None` for an empty window instead of dividing by zero, which the
`?` passes on.

### The logger

A sampler task reads, filters and collects; every 25 samples it sends a report through
a channel:

```rust
#[embassy_executor::task]
async fn sampler(mut adc: Adc1, mut pad: SupplyPad, reports: Reports) {
    let mut median = Median3::new();
    let mut average = Ema::new(EMA_SHIFT).expect("a shift from 1 to 16");
    let mut raw = Window::new();
    let mut ticker = Ticker::every(PERIOD);
    let mut count = 0_u32;
    loop {
        ticker.next().await;
        let pad_mv = match adc.read_oneshot(&mut pad).await {
            Ok(mv) => mv,
            Err(error) => {
                println!("adc: no sample: {error:?}");
                continue;
            }
        };
        let supply = BENCH_DIVIDER.supply(Millivolts(u32::from(pad_mv)));
        let sample = i32::try_from(supply.0).unwrap_or(i32::MAX);
        raw.push(sample);
        let filtered = average.push(median.push(sample));
        count += 1;
        if count.is_multiple_of(SAMPLES_PER_REPORT)
            && let Some(summary) = raw.take()
        {
            let report = Report {
                at_ms: Instant::now().as_millis(),
                filtered: Millivolts(u32::try_from(filtered).unwrap_or(0)),
                raw: summary,
            };
            reports.send(report).await;
        }
    }
}
```

The main task prints each report and says when the supply leaves or re-enters its
tolerance, 5 % either side of 12 V:

```rust
/// Where a supply voltage stands against its nominal value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupplyState {
    Low,
    Good,
    High,
}

impl fmt::Display for SupplyState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SupplyState::Low => "low",
            SupplyState::Good => "good",
            SupplyState::High => "high",
        })
    }
}

/// A nominal voltage and the tolerance around it, in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Supply {
    pub nominal: Millivolts,
    pub tolerance_percent: u32,
}

/// The bench's 12 V rail, within 5 %: from 11.40 V to 12.60 V.
pub const BENCH_SUPPLY: Supply = Supply {
    nominal: Millivolts(12_000),
    tolerance_percent: 5,
};

impl Supply {
    pub fn state(&self, value: Millivolts) -> SupplyState {
        let margin = self.nominal.0 * self.tolerance_percent / 100;
        match value.0 {
            v if v < self.nominal.0 - margin => SupplyState::Low,
            v if v > self.nominal.0 + margin => SupplyState::High,
            _ => SupplyState::Good,
        }
    }
}
```

```rust
let deadline = Instant::now() + RUN_TIME;
let mut state = SupplyState::Good;
while let Ok(report) = with_deadline(deadline, REPORTS.receive()).await {
    let Report {
        at_ms,
        filtered,
        raw,
    } = report;
    println!(
        "{at_ms:>5} ms: supply {filtered} (raw {} to {})",
        volts(raw.min),
        volts(raw.max)
    );
    let now = BENCH_SUPPLY.state(filtered);
    if now != state {
        state = now;
        println!("{at_ms:>5} ms: supply {state}");
    }
}
```

```sh
tools/fw.py s3 run -p ch13-adc-i2s --bin ch13_adc_logger -- --board atech14 \
    --script code/firmware/ch13-adc-i2s/scripts/supply.txt --adc 3 --max-seconds 8
```

```text
ch13_adc_logger: on the esp32s3
  256 ms: supply 12.00 V (raw 12.00 V to 12.00 V)
  506 ms: supply 12.00 V (raw 12.00 V to 12.00 V)
  756 ms: supply 12.00 V (raw 12.00 V to 12.00 V)
 1006 ms: supply 12.00 V (raw 12.00 V to 15.00 V)
 1256 ms: supply 12.00 V (raw 12.00 V to 12.00 V)
 1506 ms: supply 12.00 V (raw 12.00 V to 12.00 V)
 1756 ms: supply 12.00 V (raw 12.00 V to 12.00 V)
 2006 ms: supply 12.00 V (raw 11.10 V to 12.00 V)
 2256 ms: supply 11.13 V (raw 11.10 V to 11.10 V)
 2256 ms: supply low
 2506 ms: supply 11.10 V (raw 11.10 V to 11.10 V)
 2756 ms: supply 11.10 V (raw 11.10 V to 11.10 V)
 3006 ms: supply 11.10 V (raw 11.10 V to 12.00 V)
 3256 ms: supply 11.97 V (raw 12.00 V to 12.00 V)
 3256 ms: supply good
 3506 ms: supply 12.00 V (raw 12.00 V to 12.00 V)
 3756 ms: supply 12.00 V (raw 12.00 V to 12.00 V)
ch13_adc_logger: done
```

(Emulated on `atech14`, esp32sim 0.5.0, as every run in this chapter.) Read it from the
top. The supply shows 12.00 V: the calibrated reading of the pin's 2 V is 2000 mV, and
the divider multiplies it by six. At 1006 ms the raw maximum shows the 15 V spike, and
the filtered value does not move. At 2006 ms the raw minimum shows the sag, but the
filtered value has not followed yet: the median let it through one sample late, and
the average has taken only its first step. A quarter of a second later the average has
nearly arrived, 11.13 V, which is already below 11.40 V, so the supply is reported low.
At 3256 ms it is good again, 11.97 V on its way back.

## I²S: audio as a synchronous stream

I²S, Inter-IC Sound, carries audio samples between chips on three lines:

- **BCLK**, the bit clock: one pulse per data bit.
- **WS** (word select, also LRCLK): low for the left channel's sample, high for the
  right's. One full WS period is one frame, so its frequency is the sample rate.
- **Data**: the samples, most significant bit first, starting one bit clock after WS
  changes (the Philips standard).

Each channel's sample sits in a slot of a fixed width. At 16 kHz with two 16-bit slots,
a frame is 32 bits, and the bit clock runs at 16,000 × 32 = 512 kHz, without ever
stopping. Many codecs also want a master clock, MCLK, at 256 times the sample rate; the
MAX98357A does not need one.

The chip derives these clocks from its own through dividers, an integer and a fractional
part for MCLK and an integer one for BCLK. Rates that divide evenly come out exact;
others come out within a fraction of a percent. Nobody hears 0.1 %, but a recording
made at a rate a little off drifts against another clock over a long session.

### esp-hal's I²S

esp-hal 1.3.0's driver is `esp_hal::i2s::master`, and it always uses DMA. A
configuration names the standard, the rate, the data format and the slots:

```rust
let config = TdmConfig::new_tdm_philips()
    .with_sample_rate(Rate::from_hz(RATE_HZ))
    .with_data_format(DataFormat::Data16Channel16)
    .with_channels(Channels::STEREO);
let i2s = I2s::new(peripherals.I2S0, peripherals.DMA_CH0, config)
    .expect("16 kHz, 16-bit stereo")
    .into_async();
let speaker = i2s
    .i2s_tx
    .with_bclk(peripherals.GPIO12)
    .with_ws(peripherals.GPIO13)
    .with_dout(peripherals.GPIO10)
    .build();
// 8,000 bytes in eight descriptors: 2,000 frames, 125 ms of sound queued.
let mut buffer = dma_tx_stream_buffer!(8000, 1000);
```

`TdmConfig::new_tdm_philips()` is the I²S standard as most chips speak it; the TDM in
the name is because the same configuration also describes more than two slots.
`Data16Channel16` means 16-bit samples in 16-bit slots; `Data32Channel32` and
`Data32Channel24` are there for wider ones. `Channels::STEREO` sends both slots.
`I2s::new` takes the controller, a DMA channel and the configuration, and returns both
halves of the controller, `i2s_tx` and `i2s_rx`; each is a builder that takes its pins
and `build`s a transmitter or receiver.

The buffer is a `DmaTxStreamBuf`, which `dma_tx_stream_buffer!` creates in static
memory: 8,000 bytes spread over eight descriptors, linked in a ring. Chapter 11's
transfers sent one buffer and ended. A stream does not end: the DMA engine walks the
descriptors, sending each one's bytes and handing it back, and your code refills the
ones it has given back, while the engine sends the others.

## Making a tone

The alarm needs a sine wave at a chosen frequency, from a chip without a floating-point
`sin` in `core`. The classic answer is a table and a phase.

A table of one quarter of a sine, 65 values from 0 to 32767, is enough for the whole
wave: the second quarter is the first read backwards, the second half is the first
negated.

```rust
/// A quarter of a full-scale sine, 64 steps and the peak: `32767 * sin(π/2 * i/64)`.
/// The other three quarters are the same values mirrored and negated.
const QUARTER: [i16; 65] = [
    0, 804, 1608, 2410, 3212, 4011, 4808, 5602, 6393, 7179, 7962, 8739, 9512, 10278,
    11039, 11793, 12539, 13279, 14010, 14732, 15446, 16151, 16846, 17530, 18204, 18868,
    19519, 20159, 20787, 21403, 22005, 22594, 23170, 23731, 24279, 24811, 25329, 25832,
    26319, 26790, 27245, 27683, 28105, 28510, 28898, 29268, 29621, 29956, 30273, 30571,
    30852, 31113, 31356, 31580, 31785, 31971, 32137, 32285, 32412, 32521, 32609, 32678,
    32728, 32757, 32767,
];

/// A full-scale sine at `phase`, where the whole `u32` range is one turn. The top
/// two bits pick the quarter, the next six the step within it.
pub fn sine(phase: u32) -> i16 {
    let [top, ..] = phase.to_be_bytes();
    let step = usize::from(top & 0x3f);
    match top >> 6 {
        0 => QUARTER[step],
        1 => QUARTER[64 - step],
        2 => -QUARTER[step],
        _ => -QUARTER[64 - step],
    }
}
```

The phase is a `u32` whose whole range is one turn of the circle. Its top byte says
where we are: the top two bits pick the quarter, the next six the step within it.
`to_be_bytes` gets the top byte without a cast, and `usize::from` turns six bits into
an index without one. A property test checks the symmetry the code relies on: for every
phase in the first half turn, the value half a turn later is its negative.

An oscillator adds a fixed step to the phase for every sample. For 880 Hz at 16 kHz
the step is 880 / 16,000 of a turn, in 32-bit fixed point, and the phase wraps around
by itself when it passes a full turn:

```rust
/// A sine at a fixed frequency: the phase advances by `hz / rate` of a turn per
/// sample, in 32-bit fixed point, and wraps around by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Oscillator {
    phase: u32,
    step: u32,
}

impl Oscillator {
    /// `None` unless `hz` is below half of `rate_hz`, the highest frequency a
    /// sample rate can carry.
    pub fn new(hz: u32, rate_hz: u32) -> Option<Self> {
        if hz.checked_mul(2)? >= rate_hz {
            return None;
        }
        let step = (u64::from(hz) << 32) / u64::from(rate_hz);
        Some(Self {
            phase: 0,
            step: u32::try_from(step).ok()?,
        })
    }
}

impl Iterator for Oscillator {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        let sample = sine(self.phase);
        self.phase = self.phase.wrapping_add(self.step);
        Some(sample)
    }
}
```

`new` refuses a frequency at or above half the rate, the same sampling limit as for the
ADC: a tone above it would come out as a lower one. The oscillator is an `Iterator`
that never ends; `take(n)` gives `n` samples.

### Notes with soft edges

A chime is a list of notes and rests:

```rust
/// A tone at `hz` for `ms`, or a rest when `hz` is zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    pub hz: u32,
    pub ms: u32,
}

const fn tone(hz: u32, ms: u32) -> Note {
    Note { hz, ms }
}

const fn rest(ms: u32) -> Note {
    Note { hz: 0, ms }
}

/// Falling pairs, three times: urgent without being shrill.
const RAISED: &[Note] = &[
    tone(880, 150),
    rest(50),
    tone(660, 150),
    rest(150),
    tone(880, 150),
    rest(50),
    tone(660, 150),
    rest(150),
    tone(880, 150),
    rest(50),
    tone(660, 150),
    rest(150),
];
/// One rising pair: all clear.
const CLEARED: &[Note] = &[tone(660, 100), rest(50), tone(880, 200)];

/// What the speaker says when the alarm changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    AlarmRaised,
    AlarmCleared,
}

impl Chime {
    pub const fn notes(self) -> &'static [Note] {
        match self {
            Chime::AlarmRaised => RAISED,
            Chime::AlarmCleared => CLEARED,
        }
    }

    pub fn duration_ms(self) -> u32 {
        self.notes().iter().map(|note| note.ms).sum()
    }
}

impl From<Transition> for Chime {
    fn from(transition: Transition) -> Self {
        match transition {
            Transition::Raised => Chime::AlarmRaised,
            Transition::Cleared => Chime::AlarmCleared,
        }
    }
}
```

The alarm is three falling pairs, 880 Hz then 660 Hz; the all-clear one rising pair.
They are `const` slices, as Chapter 12's haptic patterns were, and `From<Transition>`
turns Chapter 6's alarm transitions into chimes.

A tone that starts at full height clicks: the speaker cone jumps. The fix is an
envelope, a gain that rises from zero over a few milliseconds and falls back at the end.
`Sound` plays a list of notes as samples, with a 5 ms linear ramp at both ends of each
tone:

```rust
/// How long a tone takes to rise from silence and fall back. A tone that starts or
/// stops at full height clicks.
const RAMP_MS: u32 = 5;

/// The samples of a list of notes at one rate and volume, each tone shaped by a
/// short linear ramp at both ends.
#[derive(Clone, Debug)]
pub struct Sound {
    notes: core::slice::Iter<'static, Note>,
    rate_hz: u32,
    volume: i16,
    /// The note being played: its oscillator (none for a rest), its length and how
    /// far into it we are, in samples.
    oscillator: Option<Oscillator>,
    length: u32,
    played: u32,
}

impl Sound {
    /// `volume` is the peak sample value, at most `i16::MAX`.
    pub fn new(notes: &'static [Note], rate_hz: u32, volume: i16) -> Self {
        Self {
            notes: notes.iter(),
            rate_hz,
            volume,
            oscillator: None,
            length: 0,
            played: 0,
        }
    }

    pub fn chime(chime: Chime, rate_hz: u32, volume: i16) -> Self {
        Self::new(chime.notes(), rate_hz, volume)
    }

    /// The samples `ms` milliseconds take at the sound's rate.
    fn samples(&self, ms: u32) -> u32 {
        let samples = u64::from(self.rate_hz) * u64::from(ms) / 1000;
        u32::try_from(samples).unwrap_or(u32::MAX)
    }
}

impl Iterator for Sound {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        while self.played == self.length {
            let note = self.notes.next()?;
            self.oscillator =
                Oscillator::new(note.hz, self.rate_hz).filter(|_| note.hz > 0);
            self.length = self.samples(note.ms);
            self.played = 0;
        }
        let ramp = self.samples(RAMP_MS).max(1);
        let edge = self.played.min(self.length - self.played - 1).min(ramp);
        self.played += 1;
        let Some(oscillator) = self.oscillator.as_mut() else {
            return Some(0);
        };
        let sample = i32::from(oscillator.next()?);
        let shaped = sample * i32::from(self.volume) / i32::from(i16::MAX)
            * i32::try_from(edge).unwrap_or(0)
            / i32::try_from(ramp).unwrap_or(1);
        Some(i16::try_from(shaped).unwrap_or(0))
    }
}
```

`next` moves to the next note when the current one is done, which a `while` loop does
for notes of zero length too, and returns `None` after the last one, so a `Sound` is a
finite iterator. The gain is the distance to the nearer end of the note, capped at the
ramp length. The host tests check that a chime lasts as long as its notes say, that
each tone starts and ends at zero and peaks at the volume, that a rest is silent, and,
with a property test, that no sample ever exceeds the volume.

Samples become bytes for I²S in one more function:

```rust
/// Writes `samples` into `out` as 16-bit stereo frames, the same sample in both
/// slots, little-endian, as I²S with `Data16Channel16` sends them. Stops at whichever
/// runs out first and returns the bytes written, always whole frames.
pub fn write_stereo16(
    samples: &mut impl Iterator<Item = i16>,
    out: &mut [u8],
) -> usize {
    let (frames, _) = out.as_chunks_mut::<4>();
    let written = frames
        .iter_mut()
        .zip(samples)
        .map(|(frame, sample)| {
            let [low, high] = sample.to_le_bytes();
            *frame = [low, high, low, high];
        })
        .count();
    written * 4
}

/// The samples of a microphone that sends 32-bit words, little-endian, with its
/// sample left-aligned in each: the top 16 bits are a 16-bit sample.
pub fn mic_samples32(bytes: &[u8]) -> impl Iterator<Item = i16> + '_ {
    let (words, _) = bytes.as_chunks::<4>();
    words
        .iter()
        .map(|&[_, _, low, high]| i16::from_le_bytes([low, high]))
}
```

`write_stereo16` takes the iterator by mutable reference, so that it can stop when the
buffer is full and leave the rest of the sound for the next call. `zip` asks the frames
first, so a full buffer never consumes a sample it cannot store; a host test checks
that.

## Streaming without running dry

The amplifier needs a sample every 62.5 µs, whether the alarm is sounding or not. If
the DMA engine reaches a descriptor nobody has refilled, the stream stops: on a real
amplifier that is a click, and the stream must be restarted. So the speaker task
always fills what the engine gives back, with the chime while it lasts and with silence
otherwise:

```rust
/// Fills `out` with whole frames: the chime's samples while it lasts, silence
/// after. The stream never runs dry, so the amplifier never hears a gap.
/// Returns the bytes written and whether the chime ended.
fn fill(out: &mut [u8], sound: &mut Option<Sound>) -> (usize, bool) {
    let whole = out.len() - out.len() % FRAME_BYTES;
    let out = &mut out[..whole];
    let played = sound.as_mut().map_or(0, |sound| write_stereo16(sound, out));
    out[played..].fill(0);
    let ended = sound.is_some() && played < whole;
    if ended {
        *sound = None;
    }
    (whole, ended)
}
```

The main loop prefills the buffer, starts the stream, and then waits for room, fills
it, and waits again:

```rust
let mut sound: Option<Sound> = None;
let mut queued = buffer.push_with(|out| fill(out, &mut sound).0);
let mut stream = match speaker.write(buffer) {
    Ok(stream) => stream,
    Err((error, ..)) => panic!("the stream did not start: {error:?}"),
};
let deadline = Instant::now() + RUN_TIME;
while Instant::now() < deadline {
    if let Err(error) = stream.wait_for_available_async().await {
        println!("speaker: {error:?}");
        break;
    }
    if sound.is_none()
        && let Ok(chime) = CHIMES.try_receive()
    {
        println!("speaker: {chime:?}, {} ms", chime.duration_ms());
        sound = Some(Sound::chime(chime, RATE_HZ, VOLUME));
    }
    let mut ended = false;
    queued += stream.push_with(|out| {
        let (written, done) = fill(out, &mut sound);
        ended = done;
        written
    });
    if ended {
        println!("speaker: chime queued");
    }
}
let _ = stream.stop();
```

`write` consumes the transmitter and the buffer and returns a transfer, as Chapter 11's
DMA did, and the transfer dereferences to the buffer's view, so `push_with` is called on
it directly. `wait_for_available_async` sleeps until the DMA engine has handed back a
descriptor. `push_with` passes a slice of the free space to a closure and advances by
what the closure says it wrote; `fill` always writes whole frames, since the chunks are
multiples of four bytes. A new chime is only taken from the channel when the last one is
done, so two alarms in quick succession play one after the other.

The buffer's size is a trade-off. Eight thousand bytes are 2,000 frames, 125 ms: the
task may be late by up to that long without the stream running dry. But everything
queued plays before anything new, so a chime starts up to 125 ms after it was asked
for. A larger buffer is safer and slower to respond; a smaller one responds faster and
needs the task to keep up. For an alarm, 125 ms is fine; for a key click it would feel
sluggish.

```sh
tools/fw.py s3 run -p ch13-adc-i2s --bin ch13_alarm_tone -- --board atech14 \
    --wav alarm.wav --max-seconds 10
```

```text
ch13_alarm_tone: on the esp32s3
sampler: alarm raised at 28.11 °C (sampled at 3400 ms)
speaker: AlarmRaised, 1500 ms
speaker: chime queued
sampler: alarm cleared at 26.83 °C (sampled at 6300 ms)
speaker: AlarmCleared, 350 ms
speaker: chime queued
speaker: 122000 frames queued
ch13_alarm_tone: done
```

The stream runs for 7.5 s of emulated time; 122,000 frames were queued, of which the
emulator's report counts 120,001 as sent (`[emu] i2s frames out: 120001 (i2s0 @
16000 Hz) …`). The other 1,999, still queued when the program stopped, are the
buffer's 125 ms. In `alarm.wav`, a 16-bit mono WAV at 16 kHz, the first chime starts
at 3.516 s, 116 ms after the heater raised the alarm: the queue's latency, seen in the
samples.

> [!NOTE]
> **Emulator:** the S3's I²S model derives the frame rate from the clock registers
> (source, MCLK and BCLK dividers, slot width and count) and captures 16-bit stereo.
> `--wav FILE` saves whatever an I²S controller sent, one channel, the left slot. On
> `atech14` that is I2S0, the MAX98357A's controller. The WAV holds the samples and the
> rate, not the amplifier's sound or the speaker's.

## Listening: a microphone and a sound-level meter

Digital MEMS microphones come in two kinds. An I²S microphone such as the INMP441 is a
complete I²S transmitter: it takes BCLK and WS from the chip and answers with 24-bit
samples in 32-bit slots, in the left or the right slot depending on its L/R pin. A PDM
microphone sends a single bit stream at a few megahertz, whose density of ones follows
the sound, and needs a filter to become samples. The S3's I2S0 has that filter in
hardware: esp-hal's `I2s::new_pdm` with `PdmRxConfig::new_pcm_default` gives 16-bit
samples, which Trial T10 checked. The book's meter uses the I²S kind, on I2S1, so that
I2S0 stays free for the amplifier.

```rust
// The microphone's L/R pin is tied low: it answers in the left slot, and the
// controller keeps only that one.
let config = TdmConfig::new_tdm_philips()
    .with_sample_rate(Rate::from_hz(RATE_HZ))
    .with_data_format(DataFormat::Data32Channel32)
    .with_channels(Channels::MONO);
let i2s = I2s::new(peripherals.I2S1, peripherals.DMA_CH1, config)
    .expect("16 kHz, 32-bit mono")
    .into_async();
let microphone = i2s
    .i2s_rx
    .with_bclk(peripherals.GPIO15)
    .with_ws(peripherals.GPIO18)
    .with_din(peripherals.GPIO21)
    .build();
// 8,000 bytes: 2,000 words, 125 ms of sound the task may fall behind by.
let buffer = dma_rx_stream_buffer!(8000, 1000);
```

`Data32Channel32` gives 32-bit words; `Channels::MONO` keeps one slot. The sample is
left-aligned in the word: its top 24 bits are the microphone's sample, the rest zero.
Taking the top 16 bits is a cheap and common conversion, and the logic crate's
`mic_samples32` does it with byte arrays instead of shifts and casts.

### Loudness in decibels

The loudness of a block of samples is its root mean square: the square root of the
mean of the squares. For a sine, it is the peak divided by √2. People hear loudness
roughly on a logarithmic scale, so levels are given in decibels: `20 log10(rms /
full scale)`. Doubling the amplitude adds 6.02 dB.

```rust
/// The loudness of a block of samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    /// The root mean square: the level of a steady signal that carries the same
    /// power.
    pub rms: u16,
    /// The largest sample, either side of zero.
    pub peak: u16,
}

impl Level {
    /// `None` for an empty block.
    pub fn of(samples: &[i16]) -> Option<Self> {
        let count = u64::try_from(samples.len()).ok().filter(|&n| n > 0)?;
        let squares: u64 = samples
            .iter()
            .map(|&s| u64::from(s.unsigned_abs()).pow(2))
            .sum();
        let peak = samples.iter().map(|s| s.unsigned_abs()).max()?;
        Some(Self {
            rms: u16::try_from((squares / count).isqrt()).ok()?,
            peak,
        })
    }

    /// The RMS relative to full scale, `None` for silence.
    pub fn dbfs(&self) -> Option<Decibels> {
        Decibels::of_ratio(f32::from(self.rms) / FULL_SCALE)
    }
}

/// The largest magnitude a 16-bit sample can have.
const FULL_SCALE: f32 = 32768.0;
```

The squares are summed in `u64`, so that even 1,600 samples at full scale cannot
overflow, and `u64::isqrt` takes the integer square root. `unsigned_abs` makes
`i16::MIN` a valid magnitude, 32768, where `abs` would overflow; a host test feeds it
the loudest square wave possible.

```rust
/// A level in tenths of a decibel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Decibels {
    pub tenths: i16,
}

impl Decibels {
    /// `20 log10(ratio)`, rounded to a tenth; `None` for a ratio of zero or less.
    pub fn of_ratio(ratio: f32) -> Option<Self> {
        if ratio <= 0.0 {
            return None;
        }
        let tenths = libm::roundf(200.0 * libm::log10f(ratio));
        // Float to integer has no `TryFrom`; `as` saturates, and the value is in
        // range anyway: one count in 32768 is -90.3 dB.
        Some(Self {
            tenths: tenths as i16,
        })
    }
}

impl fmt::Display for Decibels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.tenths < 0 { "-" } else { "" };
        let tenths = self.tenths.unsigned_abs();
        write!(f, "{sign}{}.{} dBFS", tenths / 10, tenths % 10)
    }
}
```

This is the one place in Part II where floating point is the right tool: a logarithm.
`core` has no `log10` for `f32` (it lives in `std`, which calls the platform's math
library), so the crate takes `libm`, a pure-Rust port of the C math library that builds
for any target. The S3 has a floating-point unit for `f32`, so the call is cheap. The
result is rounded to tenths and kept as an integer, which compares and prints exactly.

Full scale here is a constant 32768, so a full-scale sine reads -3.0 dBFS. Audio
engineers often define dBFS so that a full-scale sine is 0; either works, as long as a
program says which.

The meter collects 1,600 samples, 100 ms, and prints a level:

```rust
let mut stream = match microphone.read(buffer) {
    Ok(stream) => stream,
    Err((error, ..)) => panic!("the stream did not start: {error:?}"),
};
let mut block = [0_i16; BLOCK];
let mut filled = 0;
let mut bytes = [0_u8; 1000];
let mut printed = 0;
while printed < BLOCKS {
    if let Err(error) = stream.wait_for_available_async().await {
        println!("meter: {error:?}");
        break;
    }
    let available = stream.available_bytes().min(bytes.len());
    let words = available - available % WORD_BYTES;
    let got = stream.pop(&mut bytes[..words]);
    for sample in mic_samples32(&bytes[..got]) {
        block[filled] = sample;
        filled += 1;
        if filled < BLOCK {
            continue;
        }
        filled = 0;
        printed += 1;
        let ms = printed * 100;
        let Some(level) = Level::of(&block) else {
            continue;
        };
        match level.dbfs() {
            Some(db) => println!("{ms:>5} ms: {db} (peak {})", level.peak),
            None => println!("{ms:>5} ms: silence"),
        }
    }
}
let _ = stream.stop();
```

Its input is a WAV file of a 1 kHz tone at three peaks, 1036, 8192 and 16384, for
0.3 s each, made by `scripts/make_levels_wav.py`:

```sh
tools/fw.py s3 run -p ch13-adc-i2s --bin ch13_sound_level -- --board atech14 \
    --mic-wav 1:code/firmware/ch13-adc-i2s/scripts/levels.wav --max-seconds 6
```

```text
ch13_sound_level: on the esp32s3
  100 ms: -33.0 dBFS (peak 1036)
  200 ms: -33.0 dBFS (peak 1036)
  300 ms: -33.0 dBFS (peak 1036)
  400 ms: -15.1 dBFS (peak 8192)
  500 ms: -15.1 dBFS (peak 8192)
  600 ms: -15.1 dBFS (peak 8192)
  700 ms: -9.0 dBFS (peak 16384)
  800 ms: -9.0 dBFS (peak 16384)
  900 ms: -9.0 dBFS (peak 16384)
 1000 ms: silence
 1100 ms: silence
 1200 ms: silence
ch13_sound_level: done
```

The three levels are 30, 12 and 6 dB below full scale at their peaks, 3 dB lower as
RMS, and the blocks line up with the file exactly, since the emulator starts playing it
at the first frame the receiver takes. After the file ends, the microphone is silent.

> [!NOTE]
> **Emulator:** `--i2s-tone PORT:HZ:AMPLITUDE` plays a continuous sine into an I²S
> receiver, and `--mic-wav PORT:FILE` a 16-bit WAV once, then silence. The input
> attaches where the controller hands samples to DMA: pin wiring, serial timing and the
> PDM filter's response are not modeled. Each 16-bit input sample becomes the top 16
> bits of the firmware's word, which is why `peak 16384` comes back exactly.

## Testing analog inputs and sound

The harness gained three methods for this chapter:

```rust
/// Puts `volts` on the ADC pad on GPIO `pin` from now on, until a script or the
/// next call changes it. On the S3, GPIO 1 to 10 are ADC1's pads, 11 to 20 ADC2's.
pub fn set_voltage(&mut self, pin: u8, volts: f32) -> Result<(), SimError> {
    if self.machine.set_voltage(pin, volts) {
        Ok(())
    } else {
        Err(SimError::Setup(format!(
            "GPIO {pin} is no ADC pad the {}'s model has",
            self.chip
        )))
    }
}

/// Queues stereo frames, at the rate the firmware set, for I2S controller `port`
/// to receive, as a microphone would send them. Each sample becomes the top 16
/// bits of the firmware's word. Returns how many the queue took (it holds 65,536).
pub fn push_microphone(
    &mut self,
    port: usize,
    frames: &[[i16; 2]],
) -> Result<usize, SimError> {
    self.machine.push_microphone(port, frames).ok_or_else(|| {
        SimError::Setup(format!("the {} has no I2S{port}", self.chip))
    })
}

/// Everything an I2S transmitter sent since power-on, as `--wav` saves it.
pub fn audio(&self) -> Audio {
    self.machine.audio()
}
```

`set_voltage` reaches the same input as a script's `adc` line, through esp32sim's
library, at the current emulated time. `push_microphone` queues frames for a receiver,
and the queue waits while the receiver is stopped, so a test can push before the
firmware has started it. `audio` returns everything a transmitter sent since power-on;
`Audio::between` cuts out a stretch by time.

A test can now drive the logger with voltages it chooses:

```rust
#[test]
fn the_logger_follows_the_voltage_a_test_sets() -> Result<(), SimError> {
    let firmware = Firmware::build(Chip::S3, "ch13-adc-i2s", "ch13_adc_logger")?;
    let mut sim = Sim::boot(&firmware, Board::Atech14)?;
    // 2 V on the pad is 12 V at the divider's top.
    sim.set_voltage(3, 2.0)?;
    sim.run_until_console("ch13_adc_logger: on the esp32s3", SOON)?;
    sim.run_until_console("ms: supply 12.0", SOON)?;

    // The supply sags to 10.8 V: the average follows within a report or two.
    sim.set_voltage(3, 1.8)?;
    sim.run_until_console("ms: supply low", SOON)?;
    sim.run_until_console("ms: supply 10.8", SOON)?;
    Ok(())
}
```

check the alarm in the samples the amplifier received:

```rust
#[test]
fn the_alarm_sounds_a_falling_pair_and_silence_comes_before_it() -> Result<(), SimError>
{
    let firmware = Firmware::build(Chip::S3, "ch13-adc-i2s", "ch13_alarm_tone")?;
    let mut sim = Sim::boot(&firmware, Board::Atech14)?;
    sim.run_until_console("ch13_alarm_tone: done", Duration::from_secs(10))?;
    let audio = sim.audio();
    assert_eq!(audio.rate_hz, 16_000);

    // Silence until the alarm, which the heater raises at 3.4 s.
    let before = audio.between(Duration::ZERO, Duration::from_millis(3_400));
    assert!(before.iter().all(|&sample| sample == 0), "silence first");

    // The first tone starts once the stream's queue has drained into the amplifier.
    let start = audio.samples.iter().position(|&s| s != 0).expect("a chime");
    let start = Duration::from_micros(
        u64::try_from(start).expect("a short run") * 1_000_000 / 16_000,
    );
    let high = audio.between(start, Duration::from_millis(150));
    let low = audio.between(
        start + Duration::from_millis(200),
        Duration::from_millis(150),
    );
    assert!(frequency(high, 16_000).abs_diff(880) <= 2, "the high note");
    assert!(frequency(low, 16_000).abs_diff(660) <= 2, "the low note");
    let peak = Level::of(high).map(|level| level.peak);
    assert!(peak.is_some_and(|p| (8100..=8192).contains(&p)), "{peak:?}");
    Ok(())
}
```

and play into the microphone, using the logic crate's own oscillator as the source:

```rust
#[test]
fn the_meter_reports_six_decibels_more_for_twice_the_amplitude() -> Result<(), SimError>
{
    let firmware = Firmware::build(Chip::S3, "ch13-adc-i2s", "ch13_sound_level")?;
    let mut sim = Sim::boot(&firmware, Board::Atech14)?;
    // 600 ms of a 1 kHz tone at a quarter of full scale, then 600 ms at half. The
    // microphone queue waits for the receiver to start.
    let tone = |amplitude: i32| {
        Oscillator::new(1000, 16_000)
            .expect("a valid tone")
            .take(9_600)
            .map(move |s| {
                let s =
                    i16::try_from(i32::from(s) * amplitude / 32767).expect("in range");
                [s, s]
            })
    };
    let frames: Vec<[i16; 2]> = tone(8192).chain(tone(16384)).collect();
    assert_eq!(sim.push_microphone(1, &frames)?, frames.len());

    sim.run_until_console("ch13_sound_level: done", Duration::from_secs(3))?;
    let lines = sim.program_lines();
    let levels: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.split_once("ms: "))
        .map(|(_, level)| level)
        .collect();
    assert_eq!(levels.len(), 12);
    assert!(
        levels[..6].iter().all(|l| l.starts_with("-15.1 dBFS")),
        "{levels:?}"
    );
    assert!(
        levels[6..].iter().all(|l| l.starts_with("-9.0 dBFS")),
        "{levels:?}"
    );
    Ok(())
}
```

The tone test measures frequency the way the logic crate's tests do: whole periods
between the first and last rising zero crossing. Counting crossings in a fixed window
miscounts by one at the edges, which a first version of the logic crate's test showed
at 879 Hz.

## Why the S31 cannot follow yet

The S31 has ADCs and two I²S controllers, and the two halves of the stack each cover a
different part. esp-hal 1.3.0 has an ADC driver for the S31, but esp32sim has no S31
ADC model: its registers keep what is written, and a conversion never completes. Trial
T10's `t10_adc_s31` shows it with an async read and a timeout (`no conversion after
500 ms`); a blocking read spins forever. For I²S both halves are there: esp32sim
models the S31's I2S0 and I2S1, with the Mosaico's ES8311 codec on I2S0 and `--wav`
capturing its output, and esp-hal 1.3.0 has an I²S driver for the S31. What is missing
is a trial of the two together. Moving `ch13_alarm_tone` and `ch13_sound_level` to both
chips takes that trial, and the codec's I²C setup, which Chapter 25 writes for the S3
board's ES8311; the logic crate already runs anywhere.

The S31's ADC also differs in a way the logic crate would have to know: esp-hal
documents it as differential, with a single attenuation setting and readings from 0 to
4393, where a grounded input reads about 2198. A divider and calibration for it would
be new code, tested on the host first.

## The Lab Monitor

The Lab Monitor now has the supply's voltage next to Chapter 9's sensors, with the
same split as before: the conversion, the filters and the tolerance in the logic crate,
the sampling in a task. It also has a voice: `Chime` and `Sound` turn the alarm's
transitions into samples, and Chapter 25's capstone plays the same chimes on the S3,
through its board's ES8311 codec. The sound-level meter is the first program in the
book that measures its environment with a microphone.

## On a board

- **ADC noise.** A real ADC's last bits move from sample to sample. Average several
  conversions, keep the analog wiring short, add 100 nF from the pad to ground, and do
  not expect better than about ±1 % without care.
- **The ends of the range.** Accuracy falls off near 0 V and near the top of each
  attenuation range. Choose a divider that puts the normal value near the middle.
- **The divider's impedance.** A 100 kΩ divider is gentle on the supply but slow to
  charge the ADC's sampling capacitor; the 100 nF capacitor also gives it a reservoir.
- **Protect the pad.** A supply that spikes above 3.3 V at the pad can damage it. A
  series resistor and a clamp diode, or a larger divider, keep it safe.
- **ADC2 and Wi-Fi.** Keep inputs that must work during Wi-Fi on ADC1.
- **The MAX98357A.** Its gain pin sets 9 dB by default; its SD pin selects left, right
  or their average; it drives a 4 or 8 Ω speaker directly from 5 V. Start quiet: the
  book's chimes peak at a quarter of full scale.
- **Microphones.** An INMP441 needs its L/R pin tied to choose the slot, and a bit
  clock within the range its datasheet gives. 16 kHz with two 32-bit slots is a
  1.024 MHz bit clock, which some microphones find too slow: check yours, and raise the
  sample rate if needed. A PDM microphone has a clock range of its own, typically a few
  megahertz.
- **Listen.** The emulator gives you samples; only a speaker tells you whether the
  envelope removed the click.

> [!NOTE]
> **Run on a board:** On the Freenove ESP32-S3 camera board (Appendix I), with none of
> `atech14`'s parts, the three programs ran to their end. `ch13_adc_logger` read its pad
> with nothing on it but the breakout board's status LED, and reported a supply of 1.0
> to 1.3 V (six times the pad's voltage), its raw samples from 0.2 to 3.2 V, so it
> raised "supply low" at once. That is what an unwired ADC pin gives, not a fault.
> `ch13_alarm_tone` raised and cleared its alarm at the same readings and queued 122,250
> audio frames, against 122,000 in esp32sim. `ch13_sound_level` heard silence, with no
> microphone. Noise, accuracy and sound wait for the parts.

## Common pitfalls

- **Counts as volts.** A raw count is not millivolts. Use line or curve fitting, which
  convert with the chip's own calibration.
- **The wrong attenuation.** A 2 V signal at 0 dB reads 4095 forever. Pick the range
  that covers the signal.
- **Sampling slower than the signal changes.** Spikes shorter than the sample period
  disappear, and fast signals alias into slow ones.
- **A filter's lag mistaken for the signal.** The average takes time to follow a real
  step. Know your filter's time constant, and keep raw extremes where they matter.
- **A stream that runs dry.** If the task does not refill the I²S buffer in time, the
  stream stops and clicks. Fill silence when there is nothing to play.
- **A buffer that is too large.** Everything queued plays before anything new.
- **Mono versus stereo.** `Data16Channel16` with `STEREO` is four bytes a frame, two
  samples. How many bytes a frame takes depends on the slots the DMA carries; a sound
  at the wrong pitch usually means the frames were counted wrong. Check with a known
  tone.
- **24-bit samples in 32-bit words.** The sample is left-aligned: take the top bits,
  not the bottom.
- **`abs` on `i16::MIN`.** It overflows; use `unsigned_abs`.

## Summary

- The S3's SAR ADCs give 12-bit counts; attenuation sets the range, and esp-hal's
  calibration schemes correct the counts, `AdcCalLine` and `AdcCalCurve` into
  millivolts.
- `Adc::into_async` gives a `read_oneshot` that sleeps until the conversion's interrupt;
  a sampler task on a `Ticker` reads it and sends results through a channel.
- A sample rate only sees frequencies below its half, and events shorter than its period
  can vanish.
- A median of three removes single spikes, an exponential moving average removes noise
  with a time constant set by a shift, and a window keeps the raw extremes both hide.
- I²S carries frames of slots on a bit clock and a word-select line; esp-hal's driver
  streams them by DMA through a ring of descriptors.
- A quarter-wave table and a 32-bit phase make a sine at any frequency below half the
  rate, and a short envelope removes clicks.
- An audio stream must never run dry; the buffer's size is the latency of everything
  that plays through it.
- Loudness is RMS in decibels of full scale; `libm` provides the logarithm `core` lacks.
- `Sim::set_voltage`, `Sim::push_microphone` and `Sim::audio` let tests set analog
  inputs, play into a microphone, and analyze what the firmware played.

## Exercises

1. **Undervoltage, fast.** Report a supply below 10 V within 20 ms, without waiting for
   the average. Use the median's output for the fast check and the average for display.
   *Hint:* compare inside the sampler task and send a separate message; test it with
   `Sim::set_voltage` and `run_until_console`.

2. **Hysteresis for the supply.** `Supply::state` flips back and forth if the voltage
   sits right at 11.40 V. Give it a band, as Chapter 6's `Threshold` has, and add a host
   test with a noisy signal around the limit.
   *Hint:* keep the current state and require 11.50 V to return to good.

3. **A softer chime.** Replace the linear ramp with a raised-cosine one, using the sine
   table, and compare the two in a WAV editor's spectrum view. Keep the logic crate's
   tests passing.
   *Hint:* the gain at position `i` of an `n`-sample ramp is `(1 - cos(π i / n)) / 2`;
   `cos(x)` is `sine(x + quarter turn)`.

4. **Peak hold.** Add a peak meter to the sound level that holds its highest level for
   one second and then falls 20 dB per second, as audio meters do. Write it as a type in
   the logic crate first.
   *Hint:* keep the held level and the time it was set; update it once per block.

5. **PDM.** Rewrite `ch13_sound_level` for a PDM microphone on I2S0 with `I2s::new_pdm`
   and `PdmRxConfig::new_pcm_default`, as Trial T10's `t10_pdm` does, and run it with
   `--mic-wav 0:...`. What changes in the sample format?
   *Hint:* the converter delivers 16-bit samples, two bytes each; `mic_samples32` no
   longer applies.
