//! The Lab Monitor as a BLE peripheral: its GATT server, and the loop that
//! advertises, accepts a central, serves it until it leaves, and advertises
//! again. Nothing here names a chip. `serve` takes any HCI controller: on the
//! S3 esp-radio's, in the host tests a virtual one.

use core::convert::Infallible;
use core::fmt;

use ch21_storage_logic::{Centi, Settings};
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::watch::Watch;
use embassy_time::{Duration, with_timeout};
use trouble_host::prelude::*;

use crate::advert::{self, Advertising};
use crate::ess::{Reading, Values};
use crate::limits;

// ANCHOR: server
/// The attributes the Lab Monitor serves, after GAP's own (its name and
/// appearance), which the macro adds.
#[gatt_server]
pub struct LabServer {
    pub environment: EnvironmentalSensing,
    pub lab: LabService,
}

/// The SIG's Environmental Sensing service (0x181A).
#[gatt_service(uuid = service::ENVIRONMENTAL_SENSING)]
pub struct EnvironmentalSensing {
    /// Temperature (0x2A6E): sint16, 0.01 degrees Celsius.
    #[characteristic(uuid = characteristic::TEMPERATURE, read, notify)]
    pub temperature: i16,
    /// Humidity (0x2A6F): uint16, 0.01 percent.
    #[characteristic(uuid = characteristic::HUMIDITY, read, notify)]
    pub humidity: u16,
}

/// The book's own service, with 128-bit UUIDs of its own.
#[gatt_service(uuid = "1ab50000-c0de-4e20-8b1e-2026b0a0d000")]
pub struct LabService {
    /// The alarm limits: low, then high, each a sint16 in 0.01 degrees.
    #[descriptor(
        uuid = descriptors::CHARACTERISTIC_USER_DESCRIPTION,
        read,
        value = "Alarm limits, 0.01 C"
    )]
    #[characteristic(uuid = "1ab50001-c0de-4e20-8b1e-2026b0a0d000", read, write)]
    pub alarm_limits: [u8; limits::LEN],
}
// ANCHOR_END: server

// ANCHOR: shared
/// What the BLE task shares with the rest of the firmware: the latest reading,
/// which it serves and notifies, and the settings, whose alarm limits a client
/// may change. Both are `Watch`es with room for `N` receivers.
pub struct Shared<'a, const N: usize> {
    pub readings: &'a Watch<CriticalSectionRawMutex, Reading, N>,
    pub settings: &'a Watch<CriticalSectionRawMutex, Settings, N>,
}

/// What happened, for the firmware's console and the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Advertising,
    Connected,
    LimitsChanged {
        low: i16,
        high: i16,
    },
    LimitsRefused(limits::Refused),
    /// The connection ended; the HCI reason, such as 0x13 when the central
    /// left.
    Disconnected {
        reason: u8,
    },
}
// ANCHOR_END: shared

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Advertising => f.write_str("advertising"),
            Self::Connected => f.write_str("a central connected"),
            Self::LimitsChanged { low, high } => write!(
                f,
                "alarm limits set to {} to {} C",
                Centi::from(low),
                Centi::from(high)
            ),
            Self::LimitsRefused(refused) => {
                write!(f, "alarm limits refused: {refused}")
            }
            Self::Disconnected { reason } => {
                write!(f, "disconnected, reason {reason:#04x}")
            }
        }
    }
}

/// Why the peripheral stopped.
#[derive(Debug)]
pub enum ServeError<E> {
    /// The host stack or the controller failed.
    Host(BleHostError<E>),
    /// The attribute table did not fit (a bug in the server's sizes).
    Table(&'static str),
}

impl<E> From<BleHostError<E>> for ServeError<E> {
    fn from(error: BleHostError<E>) -> Self {
        Self::Host(error)
    }
}

impl<E> From<Error> for ServeError<E> {
    fn from(error: Error) -> Self {
        Self::Host(BleHostError::BleHost(error))
    }
}

impl<E: fmt::Debug> fmt::Display for ServeError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host(error) => write!(f, "BLE host: {error:?}"),
            Self::Table(error) => write!(f, "attribute table: {error}"),
        }
    }
}

impl<E: fmt::Debug> core::error::Error for ServeError<E> {}

// ANCHOR: serve
/// Runs the peripheral on `controller` until the stack fails; `report` hears
/// each [`Event`]. Call it once in a program: the server's values live in
/// statics, which the `#[gatt_server]` macro fills only once.
pub async fn serve<C: Controller, const N: usize>(
    controller: C,
    advertising: Advertising,
    shared: Shared<'_, N>,
    mut report: impl FnMut(Event),
) -> Result<(), ServeError<C::Error>> {
    // One connection, one L2CAP channel (ATT's).
    let mut resources: HostResources<C, DefaultPacketPool, 1, 1> = HostResources::new();
    let stack = trouble_host::new(controller, &mut resources)
        .set_random_address(Address::random(advertising.address))
        .build();
    let mut runner = stack.runner();
    let mut peripheral = stack.peripheral();

    let name = advert::name(advertising.address);
    let server = LabServer::new_with_config(GapConfig::Peripheral(PeripheralConfig {
        name: &name,
        appearance: &appearance::sensor::GENERIC_SENSOR,
    }))
    .map_err(ServeError::Table)?;

    // The runner moves HCI packets between the controller and the host; the
    // other future is the application.
    let application = connections(
        &mut peripheral,
        &server,
        &name,
        advertising.round,
        &shared,
        &mut report,
    );
    match select(runner.run(), application).await {
        Either::First(result) => Ok(result?),
        Either::Second(Err(error)) => Err(error),
        Either::Second(Ok(never)) => match never {},
    }
}
// ANCHOR_END: serve

// ANCHOR: connections
/// Advertise, accept, serve until the central leaves; forever.
async fn connections<C: Controller, const N: usize>(
    peripheral: &mut Peripheral<'_, C, DefaultPacketPool>,
    server: &LabServer<'_>,
    name: &str,
    round: Duration,
    shared: &Shared<'_, N>,
    report: &mut impl FnMut(Event),
) -> Result<Infallible, ServeError<C::Error>> {
    let adv_data = advert::advertising_data();
    let scan_data = advert::scan_response(name);
    loop {
        // What a client reads first: the latest values and limits.
        let values = shared
            .readings
            .try_get()
            .map_or(Values::UNKNOWN, Values::from);
        server.set(&server.environment.temperature, &values.temperature)?;
        server.set(&server.environment.humidity, &values.humidity)?;
        let settings = shared.settings.try_get().unwrap_or_default();
        server.set(&server.lab.alarm_limits, &limits::encode(&settings))?;

        report(Event::Advertising);
        let connection = loop {
            let advertisement = Advertisement::ConnectableScannableUndirected {
                adv_data: &adv_data,
                scan_data: &scan_data,
            };
            let advertiser = peripheral
                .advertise(&AdvertisementParameters::default(), advertisement)
                .await?;
            // In rounds: trouble-host 0.7's accept() waits forever if the
            // connection ends before it sees it, and then nothing advertises.
            // Dropping the advertiser stops a round; the loop starts the next.
            if let Ok(accepted) = with_timeout(round, advertiser.accept()).await {
                break accepted?;
            }
        };
        let connection = connection.with_attribute_server(server)?;
        report(Event::Connected);

        let reason = match select(
            requests(server, &connection, shared.settings, report),
            notifications(server, &connection, shared.readings),
        )
        .await
        {
            Either::First(reason) => reason?,
            Either::Second(never) => match never {},
        };
        report(Event::Disconnected { reason });
    }
}
// ANCHOR_END: connections

// ANCHOR: requests
/// The central's requests, until it leaves: the alarm limits' writes are
/// checked here; everything else the server answers from its table.
async fn requests<P: PacketPool, const N: usize>(
    server: &LabServer<'_>,
    connection: &GattConnection<'_, '_, P>,
    settings: &Watch<CriticalSectionRawMutex, Settings, N>,
    report: &mut impl FnMut(Event),
) -> Result<u8, Error> {
    let limits_handle = server.lab.alarm_limits.handle;
    loop {
        match connection.next().await {
            GattConnectionEvent::Disconnected { reason } => return Ok(reason.into()),
            GattConnectionEvent::Gatt {
                event: GattEvent::Write(write),
            } if write.handle() == limits_handle => {
                let current = settings.try_get().unwrap_or_default();
                let reply =
                    match write.with_data(|_, data| limits::apply(&current, data)) {
                        Ok(new) => {
                            report(Event::LimitsChanged {
                                low: new.alarm_low,
                                high: new.alarm_high,
                            });
                            settings.sender().send(new);
                            write.accept()?
                        }
                        Err(refused) => {
                            report(Event::LimitsRefused(refused));
                            write.reject(refused.into())?
                        }
                    };
                reply.send().await;
            }
            GattConnectionEvent::Gatt { event } => event.accept()?.send().await,
            _ => {}
        }
    }
}
// ANCHOR_END: requests

// ANCHOR: notifications
/// Each new reading, as notifications of the values that changed. trouble-host
/// sends one only if the central subscribed, and stores the value either way,
/// so a read returns it too.
async fn notifications<P: PacketPool, const N: usize>(
    server: &LabServer<'_>,
    connection: &GattConnection<'_, '_, P>,
    readings: &Watch<CriticalSectionRawMutex, Reading, N>,
) -> Infallible {
    // Every receiver of the Watch is taken: nothing to follow.
    let Some(mut receiver) = readings.receiver() else {
        match core::future::pending::<Infallible>().await {}
    };
    let environment = &server.environment;
    let mut sent = None;
    loop {
        let values = Values::from(receiver.changed().await);
        let changes = values.changes_since(sent);
        // Temperature first; the first error ends the round.
        let notified: Result<(), Error> = async {
            if let Some(temperature) = changes.temperature {
                environment
                    .temperature
                    .notify(connection, &temperature, true)
                    .await?;
            }
            if let Some(humidity) = changes.humidity {
                environment
                    .humidity
                    .notify(connection, &humidity, true)
                    .await?;
            }
            Ok(())
        }
        .await;
        if notified.is_err() {
            // The link is going away; `requests` will hear why and end it.
            match core::future::pending::<Infallible>().await {}
        }
        sent = Some(values);
    }
}
// ANCHOR_END: notifications
