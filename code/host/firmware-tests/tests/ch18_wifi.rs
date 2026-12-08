//! Chapter 18's network on both chips: a passphrase the access point refuses, and
//! telemetry that survives a router switched off and on and a collector that
//! restarts, against a collector inside the test.

use std::time::Duration;

use sim_harness::{Air, Chip, Collector, Firmware, Network, Sim, SimError};

/// 1 December 2026, 00:00:00 UTC: the network's clock at power-on.
const EPOCH: u64 = 1_796_083_200;

// ANCHOR: wrong_passphrase
#[test]
fn a_refused_passphrase_is_told_apart_from_a_missing_network() -> Result<(), SimError> {
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch18-wifi", "ch18_scan_join")?;
        let air = Air::new().access_point("ssid=lab,psk=not-the-passphrase");
        let mut sim = Sim::builder(&firmware).air(air).boot()?;
        sim.run_until_console(
            "scan_join: lab: the passphrase was refused",
            Duration::from_secs(10),
        )?;

        let firmware = Firmware::build(chip, "ch18-wifi", "ch18_scan_join")?;
        let air = Air::new().access_point("ssid=workshop,psk=lab-pass-2026");
        let mut sim = Sim::builder(&firmware).air(air).boot()?;
        sim.run_until_console(
            "scan_join: lab: the network was not found",
            Duration::from_secs(10),
        )?;
    }
    Ok(())
}
// ANCHOR_END: wrong_passphrase

// ANCHOR: telemetry
#[test]
fn telemetry_survives_a_lost_network_and_a_restarted_collector() -> Result<(), SimError>
{
    for chip in Chip::ALL {
        let firmware = Firmware::build(chip, "ch18-wifi", "ch18_tcp_telemetry")?;
        let collector = Collector::new(7878);
        let air = Air::new()
            .access_point("ssid=lab,psk=lab-pass-2026")
            .network(Network::Collector(collector.clone()))
            .epoch(EPOCH);
        let mut sim = Sim::builder(&firmware).air(air.clone()).boot()?;

        sim.run_until_console("telemetry: connected", Duration::from_secs(5))?;
        // The router loses power at 5.5 s, between two readings, for four seconds.
        sim.run_for(Duration::from_millis(5500) - sim.now())?;
        sim.clear_air()?;
        sim.run_for(Duration::from_secs(4))?;
        sim.set_air(&air)?;
        let back =
            sim.run_until_console("telemetry: connected", Duration::from_secs(15))?;
        // The collector restarts a second later.
        sim.run_for(back + Duration::from_secs(1) - sim.now())?;
        collector.close_all();
        sim.run_until_console(
            "telemetry: the collector closed",
            Duration::from_secs(5),
        )?;
        sim.run_until_console("telemetry: done", Duration::from_secs(15))?;

        // The station never heard the router go: the sender saw nothing get through.
        let console = sim.program_lines();
        assert!(
            console
                .iter()
                .any(|line| line.starts_with("link: nothing gets through")),
            "{chip}: the link was left and joined again"
        );
        // Every reading arrived once, in order, over three connections.
        let lines = collector.lines();
        assert_eq!(lines.len(), 20, "{chip}: every reading arrived");
        let times: Vec<_> = lines
            .iter()
            .filter_map(|line| line.split(' ').next())
            .collect();
        assert!(
            times.is_sorted_by(|a, b| a < b),
            "{chip}: in time order, none twice"
        );
        assert_eq!(
            collector.connections(),
            3,
            "{chip}: before, after, restarted"
        );
    }
    Ok(())
}
// ANCHOR_END: telemetry
