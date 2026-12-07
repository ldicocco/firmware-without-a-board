//! Chapter 10's program, `ch10_alarm`, on both chips: the test holds the TMP102's
//! model, heats it, cools it, unplugs it and gives it a loose contact while the
//! firmware runs, and checks what the firmware prints.

use std::time::Duration;

use firmware_tests::{SOON, TMP102_ADDRESS, TMP102_BUS, golden_file, tmp102};
use sim_harness::devices::PointerThermometer;
use sim_harness::{Chip, Firmware, I2cDevice, SharedDevice, Sim, SimError, golden};

/// Long enough for boot and the first report, at 2 s.
const FIRST_REPORT: Duration = Duration::from_secs(5);

// ANCHOR: heat
#[test]
fn heating_raises_the_alarm_and_cooling_clears_it() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch10-testing", "ch10_alarm")?;
        let tmp102 = tmp102();
        let mut sim = Sim::builder(&firmware)
            .i2c_device(TMP102_BUS, TMP102_ADDRESS, &tmp102)
            .boot()?;
        sim.run_until_console("reading: 25.00 °C (sampled at 2000 ms)", FIRST_REPORT)?;

        tmp102.borrow_mut().set_temperature(30.0);
        let heated = sim.now();
        let raised = sim.run_until_console("alarm raised", SOON)?;
        // Three reads at 30 °C fill the filter's window past 28 °C: 750 ms.
        let delay = raised - heated;
        assert!(
            (Duration::from_millis(700)..Duration::from_millis(800)).contains(&delay),
            "{chip}: raised {delay:?} after heating"
        );

        tmp102.borrow_mut().set_temperature(25.0);
        sim.run_until_console("alarm cleared", SOON)?;
        sim.run_until_console("reading:", SOON)?;

        golden::check(
            &golden_file("ch10_alarm_heated", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: heat

// ANCHOR: unplug
#[test]
fn an_unplugged_sensor_is_lost_once_and_found_again() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch10-testing", "ch10_alarm")?;
        let tmp102 = tmp102();
        let mut sim = Sim::builder(&firmware)
            .i2c_device(TMP102_BUS, TMP102_ADDRESS, &tmp102)
            .boot()?;
        sim.run_until_console("(sampled at 2000 ms)", FIRST_REPORT)?;

        sim.disconnect_i2c(TMP102_BUS, TMP102_ADDRESS)?;
        let unplugged = sim.now();
        let lost = sim.run_until_console("sensor lost at", SOON)?;
        let delay = lost - unplugged;
        assert!(
            (Duration::from_millis(700)..Duration::from_millis(800)).contains(&delay),
            "{chip}: lost {delay:?} after unplugging"
        );
        // Another second without the sensor: still lost, and said only once.
        sim.run_for(Duration::from_secs(1))?;

        sim.connect_i2c(TMP102_BUS, TMP102_ADDRESS, &tmp102)?;
        sim.run_until_console("sensor back: 25.00 °C", SOON)?;
        assert_eq!(sim.console().matches("sensor lost").count(), 1, "{chip}");

        golden::check(
            &golden_file("ch10_alarm_unplugged", chip),
            &sim.program_lines(),
        )?;
    }
    Ok(())
}
// ANCHOR_END: unplug

// ANCHOR: loose
/// A TMP102 with a loose contact: it misses its address on every third write
/// the firmware starts, and the read that write begins fails.
struct LooseContact {
    tmp102: PointerThermometer,
    writes: u32,
}

impl I2cDevice for LooseContact {
    fn start(&mut self, read: bool) -> bool {
        if !read {
            self.writes += 1;
            if self.writes.is_multiple_of(3) {
                // No ACK: the controller sees a NACK, as if nobody were there.
                return false;
            }
        }
        self.tmp102.start(read)
    }

    fn write(&mut self, byte: u8) -> bool {
        self.tmp102.write(byte)
    }

    fn read(&mut self) -> u8 {
        self.tmp102.read()
    }

    fn stop(&mut self) {
        self.tmp102.stop();
    }
}

#[test]
fn a_loose_contact_never_loses_the_sensor() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch10-testing", "ch10_alarm")?;
        let loose = SharedDevice::new(LooseContact {
            tmp102: PointerThermometer::tmp102(),
            writes: 0,
        });
        let mut sim = Sim::builder(&firmware)
            .i2c_device(TMP102_BUS, TMP102_ADDRESS, &loose)
            .boot()?;
        sim.run_for(Duration::from_secs(10))?;

        // Every third read failed, never three in a row: nothing to report.
        let writes = loose.borrow().writes;
        assert!(writes >= 36, "{chip}: only {writes} reads in 10 s");
        let console = sim.console();
        assert!(!console.contains("sensor lost"), "{chip}: {console}");
        assert!(console.contains("reading: 25.00 °C (sampled at 8000 ms)"));
    }
    Ok(())
}
// ANCHOR_END: loose
