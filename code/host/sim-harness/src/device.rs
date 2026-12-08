//! Device models a test keeps a handle to while the chip runs.

use std::cell::{Ref, RefCell, RefMut};
use std::fmt;
use std::rc::Rc;

use esp32sim_s3::i2c::I2cDevice;

// ANCHOR: shared
/// An I²C device model that the emulated bus and the test share. The firmware reads
/// it over the bus; between runs, the test changes what it measures:
///
/// ```no_run
/// use sim_harness::SharedDevice;
/// use sim_harness::devices::PointerThermometer;
///
/// let tmp102 = SharedDevice::new(PointerThermometer::tmp102());
/// // ... boot with `.i2c_device(0, 0x48, &tmp102)`, run ...
/// tmp102.borrow_mut().set_temperature(30.0);
/// ```
///
/// Do not hold a borrow while the chip runs: the bus borrows the model for every byte,
/// and a `RefCell` borrowed twice panics.
pub struct SharedDevice<D>(Rc<RefCell<D>>);

impl<D> SharedDevice<D> {
    pub fn new(device: D) -> Self {
        Self(Rc::new(RefCell::new(device)))
    }

    /// The model, to look at.
    pub fn borrow(&self) -> Ref<'_, D> {
        self.0.borrow()
    }

    /// The model, to change.
    pub fn borrow_mut(&self) -> RefMut<'_, D> {
        self.0.borrow_mut()
    }
}
// ANCHOR_END: shared

impl<D: I2cDevice + 'static> SharedDevice<D> {
    /// The same model, as the bus holds it.
    pub(crate) fn on_bus(&self) -> OnBus {
        OnBus(Rc::clone(&self.0) as Rc<RefCell<dyn I2cDevice>>)
    }
}

// ANCHOR: shared_on_bus
/// A handle is an I²C device itself: every call goes to the model, so a board
/// model of your own can hand the bus a clone and keep one (Chapter 24).
impl<D: I2cDevice> I2cDevice for SharedDevice<D> {
    fn address(&self, configured: u8) -> u8 {
        self.0.borrow().address(configured)
    }

    fn start_address(&mut self, configured: u8, address: u8, read: bool) -> bool {
        self.0.borrow_mut().start_address(configured, address, read)
    }

    fn pins(&self) -> Option<(u8, u8)> {
        self.0.borrow().pins()
    }

    fn start(&mut self, read: bool) -> bool {
        self.0.borrow_mut().start(read)
    }

    fn write(&mut self, byte: u8) -> bool {
        self.0.borrow_mut().write(byte)
    }

    fn read(&mut self) -> u8 {
        self.0.borrow_mut().read()
    }

    fn stop(&mut self) {
        self.0.borrow_mut().stop();
    }
}
// ANCHOR_END: shared_on_bus

/// A clone is a second handle to the same model.
impl<D> Clone for SharedDevice<D> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<D> fmt::Debug for SharedDevice<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedDevice")
            .field("handles", &Rc::strong_count(&self.0))
            .finish_non_exhaustive()
    }
}

/// The bus's handle to a shared model: every call goes to the model itself, its
/// own versions of the trait's provided methods included.
#[derive(Clone)]
pub(crate) struct OnBus(Rc<RefCell<dyn I2cDevice>>);

impl I2cDevice for OnBus {
    fn address(&self, configured: u8) -> u8 {
        self.0.borrow().address(configured)
    }

    fn start_address(&mut self, configured: u8, address: u8, read: bool) -> bool {
        self.0.borrow_mut().start_address(configured, address, read)
    }

    fn pins(&self) -> Option<(u8, u8)> {
        self.0.borrow().pins()
    }

    fn start(&mut self, read: bool) -> bool {
        self.0.borrow_mut().start(read)
    }

    fn write(&mut self, byte: u8) -> bool {
        self.0.borrow_mut().write(byte)
    }

    fn read(&mut self) -> u8 {
        self.0.borrow_mut().read()
    }

    fn stop(&mut self) {
        self.0.borrow_mut().stop();
    }
}

/// A shared model and where it is connected.
#[derive(Clone)]
pub(crate) struct Connected {
    pub bus: u8,
    pub address: u8,
    pub device: OnBus,
}

impl fmt::Debug for Connected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "I2C{} at {:#04x}", self.bus, self.address)
    }
}
