#![no_std]
#![no_main]

use defmt::info;
use emb_tasks::ws2812::Ws2812;
use embassy_executor::Spawner;
use embassy_time::Timer;
use {defmt_rtt as _, panic_probe as _};

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());
    info!("Hello, DM-MC-Board02 (STM32H723)!");

    // 板载 WS2812B 彩灯连接在 PA7 (SPI6_MOSI)，需通过 Type-C 或 12-24V 供电点亮
    let mut led = Ws2812::new(p.SPI6, p.PA7);

    loop {
        led.on();
        info!("LED on");
        Timer::after_millis(500).await;

        led.off();
        info!("LED off");
        Timer::after_millis(500).await;
    }
}
