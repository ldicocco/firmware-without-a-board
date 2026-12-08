// harness: build-only
//! Trial T4, step 1: LVGL's C compiled for the chip, linked, and started. Creates
//! LVGL with no panel behind it and prints what its pool holds.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use esp_backtrace as _;
use esp_hal::clock::CpuClock;
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use oxivgl::driver::LvglDriver;

esp_bootloader_esp_idf::esp_app_desc!();

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    let peripherals =
        esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    esp_alloc::heap_allocator!(size: 96 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0, peripherals.FROM_CPU_INTR0);
    println!("t4_build: on the {}", esp_hal::chip!());

    let _lvgl = LvglDriver::init(480, 480);
    let mut monitor = oxivgl_sys::lv_mem_monitor_t::default();
    // SAFETY: LVGL is initialized and only this task calls it.
    unsafe { oxivgl_sys::lv_mem_monitor(&mut monitor) };
    println!(
        "lvgl: pool {} bytes, {} free",
        monitor.total_size, monitor.free_size
    );
    println!("t4_build: done");
}
