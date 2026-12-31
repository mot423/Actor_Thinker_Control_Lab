//! DM-MC-Board02 板载 WS2812B-3528 彩灯驱动（连接至 PA7 / SPI6_MOSI）。
//!
//! 原理说明：在默认 64 MHz 系统时钟下，SPI6 配置为 4 MHz（每位 250 ns），
//! 用 4 个 SPI 位编码 1 个 WS2812 位：
//! - 逻辑 0：`0b1000`（高 250 ns，低 750 ns）
//! - 逻辑 1：`0b1110`（高 750 ns，低 250 ns）
//!
//! 发送 24 位 GRB 颜色数据后追加 64 字节全 0（128 us 低电平）触发锁存复位。

use embassy_stm32::Peri;
use embassy_stm32::mode::Blocking;
use embassy_stm32::peripherals::{PA7, SPI6};
use embassy_stm32::spi::{self, Spi};
use embassy_stm32::time::Hertz;

/// 预设颜色（默认使用较低亮度，避免直视刺眼）
pub const COLOR_GREEN: (u8, u8, u8) = (0, 24, 0);
pub const COLOR_RED: (u8, u8, u8) = (24, 0, 0);
pub const COLOR_BLUE: (u8, u8, u8) = (0, 0, 24);
pub const COLOR_WHITE: (u8, u8, u8) = (16, 16, 16);

const RESET_BYTES: usize = 64;
const FRAME_LEN: usize = 1 + 12 + RESET_BYTES;

/// 板载单颗 WS2812B RGB 指示灯。
pub struct Ws2812<'d> {
    spi: Spi<'d, Blocking, spi::mode::Master>,
    lit: bool,
    color: (u8, u8, u8),
}

impl<'d> Ws2812<'d> {
    /// 初始化板载 WS2812B 指示灯，初始状态为熄灭。
    pub fn new(spi6: Peri<'d, SPI6>, mosi: Peri<'d, PA7>) -> Self {
        let mut config = spi::Config::default();
        config.frequency = Hertz::mhz(4);
        let spi = Spi::new_blocking_txonly_nosck(spi6, mosi, config);

        let mut led = Self {
            spi,
            lit: false,
            color: COLOR_GREEN,
        };
        led.off();
        led
    }

    /// 设置颜色并立即点亮（r, g, b 范围 0..=255）。
    pub fn set_rgb(&mut self, r: u8, g: u8, b: u8) {
        self.color = (r, g, b);
        self.lit = r != 0 || g != 0 || b != 0;
        self.write_rgb(r, g, b);
    }

    /// 使用 `(r, g, b)` 预设元组设置颜色并立即点亮（如 `COLOR_GREEN`）。
    pub fn set_color(&mut self, (r, g, b): (u8, u8, u8)) {
        self.set_rgb(r, g, b);
    }

    /// 按当前设定的颜色点亮（默认绿色）。
    pub fn on(&mut self) {
        let (r, g, b) = self.color;
        self.lit = true;
        self.write_rgb(r, g, b);
    }

    /// 熄灭指示灯。
    pub fn off(&mut self) {
        self.lit = false;
        self.write_rgb(0, 0, 0);
    }

    /// 翻转亮灭状态。
    pub fn toggle(&mut self) {
        if self.lit {
            self.off();
        } else {
            self.on();
        }
    }

    /// 查询当前是否处于点亮状态。
    pub fn is_on(&self) -> bool {
        self.lit
    }

    fn write_rgb(&mut self, r: u8, g: u8, b: u8) {
        let mut buf = [0u8; FRAME_LEN];
        // WS2812B 数据顺序为 G -> R -> B，高位在前
        encode_byte(g, &mut buf[1..5]);
        encode_byte(r, &mut buf[5..9]);
        encode_byte(b, &mut buf[9..13]);
        let _ = self.spi.blocking_write(&buf);
    }
}

fn encode_byte(byte: u8, out: &mut [u8]) {
    for (i, slot) in out.iter_mut().enumerate() {
        let high_bit = (byte >> (7 - i * 2)) & 1;
        let low_bit = (byte >> (6 - i * 2)) & 1;
        let hi = if high_bit == 1 { 0b1110 } else { 0b1000 };
        let lo = if low_bit == 1 { 0b1110 } else { 0b1000 };
        *slot = (hi << 4) | lo;
    }
}
