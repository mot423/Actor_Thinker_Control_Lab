# Task 24：USB 外设与 `embassy-usb` CDC-ACM 虚拟串口

> 前面几节（Task 21–23.1）使用 `USART1` 需要外接 USB-TTL 模块或复用 DAPLink 串口。实际上 DM-MC-Board02 板载的 Type-C 接口已直连 STM32H723 的内置 USB 控制器（`PA11` / `PA12`）。本节借助 [Embassy Book — USB](https://embassy.dev/book/#_usb) 的 `embassy-usb` 协议栈，让单片机直接枚举为免驱 **CDC-ACM 虚拟串口**，一根 Type-C 线同时完成供电与高速双向通信。

## 学习目标

- 理解 USB 设备枚举、VID/PID、描述符（Descriptor）与 CDC-ACM 虚拟串口的基本概念
- 掌握 STM32H723 的 `USB_OTG_HS`（内置 Full-Speed PHY）时钟配置（`HSI48`）与 `vbus_detection` 硬件事实
- 使用 `embassy-usb` 的 `Builder` 与 `CdcAcmClass` 搭建异步虚拟串口，并复用 `protocol` 解析库控制板载彩灯
- 体会 `join(usb.run(), ...)` 将底层 USB 协议栈与上层收发逻辑并发推进的结构

---

## 硬件原理

### 1. USB 与传统 UART 的核心区别

| 维度 | 传统 UART（Task 21–23） | USB CDC-ACM（本节） |
|:--|:--|:--|
| 物理层 | 单端 3.3 V TTL（TX/RX），需外接 USB-TTL 芯片 | 差分信号 `D+`（`PA12`）/ `D-`（`PA11`），直连电脑 USB 口 |
| 通信机制 | 无握手、固定波特率 | **主从轮询分组传输**（带硬件 CRC 校验与重传，Full-Speed 最高 12 Mbps，电脑串口终端波特率设置被忽略） |
| 识别方式 | 靠转换芯片驱动 | 上电后通过**设备/配置描述符**向电脑声明自己是一台 CDC-ACM 串口设备（Win10+/Linux/macOS 均免驱） |

### 2. DM-MC-Board02 上 STM32H723 USB 的两处硬件事实

1. **外设名为 `USB_OTG_HS`**：STM32H723 的 `PA11`（`USB_DM`）与 `PA12`（`USB_DP`）连接的是 `USB_OTG_HS` 控制器，通过芯片内置的全速 PHY 工作在 **Full-Speed（12 Mbps）** 模式，因此调用 `Driver::new_fs(p.USB_OTG_HS, ...)` 并绑定 `OTG_HS` 中断。
2. **48 MHz 专用时钟与 VBUS 检测**：
   - USB 外设严格要求精确的 **48 MHz** 时钟，STM32H723 内置的 `HSI48` 振荡器可直接供给（只需设置 `config.rcc.mux.usbsel = mux::Usbsel::HSI48`）；
   - DM-MC-Board02 的 `PA9` 已分配给 `USART1_TX`，未接 VBUS 检测电阻，故必须设 **`usb_config.vbus_detection = false`**，否则 USB 栈会误判未插线而不响应主机枚举。

---

## 硬件连接

- **无需任何外接杜邦线或 USB-TTL 模块**：直接用 Type-C 数据线将 DM-MC-Board02 连接到电脑（保持 DAPLink SWD 连接用于烧录与 RTT 日志）。
- 固件运行后，在电脑端查看新出现的虚拟串口（Windows：`COMx`；Linux：`/dev/ttyACM0`；macOS：`/dev/cu.usbmodem*`），用串口终端打开即可。

---

## 动手实践

### 第一步：在 `template/Cargo.toml` 中启用 `embassy-usb`

在 `template/Cargo.toml` 的 `[dependencies]` 下新增一行（与当前 `embassy-stm32 0.6.0` / `embassy-usb-driver 0.2.2` 配套）：

```toml
embassy-usb = { version = "=0.6.0", features = ["defmt"] }
```

### 第二步：实现 USB CDC-ACM 虚拟串口回显与命令控制

在 `template/src/bin/` 下新建 `task24.rs`，补全其中的 `TODO`：

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::{Debug2Format, info, warn};
use emb_tasks::ws2812::{COLOR_GREEN, Ws2812};
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_stm32::rcc::mux;
use embassy_stm32::usb::{self, Driver};
use embassy_stm32::{Config, bind_interrupts, peripherals};
use embassy_usb::Builder;
use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::driver::EndpointError;
use heapless::Vec;
use protocol::{Command, parse};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    OTG_HS => usb::InterruptHandler<peripherals::USB_OTG_HS>;
});

// ── 业务处理：从 USB 批量包攒行，复用 protocol::parse 控制板载彩灯 ──
async fn handle_session<'d>(
    class: &mut CdcAcmClass<'d, Driver<'d, peripherals::USB_OTG_HS>>,
    led: &mut Ws2812<'static>,
) -> Result<(), EndpointError> {
    let mut packet = [0u8; 64]; // USB Full-Speed Bulk 单包最大 64 字节
    let mut line: Vec<u8, 32> = Vec::new();

    loop {
        let n = class.read_packet(&mut packet).await?;
        let data = &packet[..n];
        // 回显收到的原始字节
        class.write_packet(data).await?;

        for &b in data {
            match b {
                b'\r' | b'\n' if !line.is_empty() => {
                    class.write_packet(b"\r\n").await?;
                    match parse(&line) {
                        Ok(cmd) => {
                            info!("USB 收到命令: {}", Debug2Format(&cmd));
                            // TODO: 用 match cmd 控制板载彩灯 led：
                            //       Command::On     -> led.set_color(COLOR_GREEN)
                            //       Command::Off    -> led.off()
                            //       Command::Toggle -> led.toggle()
                            //       其余变体         -> 打印日志并回复提示即可
                            class.write_packet(b"ok\r\n").await?;
                        }
                        Err(err) => {
                            warn!("USB 命令无效: {}", Debug2Format(&err));
                            class.write_packet(b"error\r\n").await?;
                        }
                    }
                    line.clear();
                }
                b'\r' | b'\n' => {}
                _ => {
                    if line.push(b).is_err() {
                        line.clear();
                        class.write_packet(b"\r\nerror: too long\r\n").await?;
                    }
                }
            }
        }
    }
}

// ── 入口装配 ──────────────────────────────────────────────
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    // 1. 时钟配置：为 USB_OTG_HS 选择片上 48 MHz HSI48 时钟
    let mut rcc_cfg = Config::default();
    rcc_cfg.rcc.mux.usbsel = mux::Usbsel::HSI48;
    let p = embassy_stm32::init(rcc_cfg);

    let mut led = Ws2812::new(p.SPI6, p.PA7);

    // 2. 构造底层 USB Full-Speed 驱动（PA12=D+, PA11=D-）
    let mut ep_out_buffer = [0u8; 256];
    let mut usb_hw_cfg = usb::Config::default();
    usb_hw_cfg.vbus_detection = false; // 板载 PA9 未接 VBUS 检测
    let driver = Driver::new_fs(
        p.USB_OTG_HS,
        Irqs,
        p.PA12,
        p.PA11,
        &mut ep_out_buffer,
        usb_hw_cfg,
    );

    // 3. 构造 embassy-usb 设备描述信息（测试用 VID/PID，勿用于量产）
    let mut usb_cfg = embassy_usb::Config::new(0xc0de, 0xcafe);
    usb_cfg.manufacturer = Some("Actor&Thinker");
    usb_cfg.product = Some("DM-MC-Board02 CDC");
    usb_cfg.serial_number = Some("H723-001");
    usb_cfg.max_power = 100; // 单位 2 mA -> 200 mA

    // 协议栈所需的静态/局部描述符缓冲
    let mut config_desc = [0u8; 256];
    let mut bos_desc = [0u8; 256];
    let mut control_buf = [0u8; 64];
    let mut state = State::new();

    let mut builder = Builder::new(
        driver,
        usb_cfg,
        &mut config_desc,
        &mut bos_desc,
        &mut [],
        &mut control_buf,
    );

    // 挂载 CDC-ACM 虚拟串口类（Full-Speed 最大包长 64 字节）
    let mut class = CdcAcmClass::new(&mut builder, &mut state, 64);
    let mut usb = builder.build();

    // 4. 并发运行：usb.run() 持续响应主机枚举与底层事务，session_fut 处理业务收发
    let usb_fut = usb.run();
    let session_fut = async {
        loop {
            class.wait_connection().await;
            info!("USB 虚拟串口已连接");
            let _ = handle_session(&mut class, &mut led).await;
            info!("USB 虚拟串口已断开");
        }
    };

    // TODO: 用 join 并发运行 usb_fut 与 session_fut 并 .await
}
```

执行 `cargo run --bin task24`：
1. 在电脑设备管理器或 `ls /dev/ttyACM*` 中确认识别出新串口设备 `"DM-MC-Board02 CDC"`；
2. 打开该虚拟串口（波特率任意），输入 `on`、`off`、`toggle` 验证板载 WS2812 彩灯响应；
3. 拔插 Type-C 线或关闭再重开串口终端，观察 RTT 日志打印“已断开 / 已连接”并自动恢复工作。

---

## 外设全貌：借 CubeMX HAL 代码看透 STM32 `USB_OTG_HS`

CubeMX 启用 `USB_OTG_HS (Device_Only)` + `USB_DEVICE (CDC)` 的核心硬件初始化如下：

```c
PeriphClkInitStruct.UsbClockSelection = RCC_USBCLKSOURCE_HSI48; // 48 MHz 精确时钟

hpcd_USB_OTG_HS.Instance                 = USB_OTG_HS;
hpcd_USB_OTG_HS.Init.dev_endpoints       = 9;                    // H723 支持 9 对双向端点
hpcd_USB_OTG_HS.Init.speed               = PCD_SPEED_FULL;       // 内置 FS PHY (12M) / 外接 ULPI HS (480M)
hpcd_USB_OTG_HS.Init.phy_itface          = USB_OTG_EMBEDDED_PHY;
hpcd_USB_OTG_HS.Init.Sof_enable          = DISABLE;              // 1 ms 帧脉冲输出
hpcd_USB_OTG_HS.Init.vbus_sensing_enable = DISABLE;              // PA9 给了 USART1_TX，须关闭 VBUS 检测
HAL_PCD_Init(&hpcd_USB_OTG_HS);
```

### ① Embassy 直接对应

| HAL 模式 / 配置 | 硬件用途 | Embassy 写法 |
|:--|:--|:--|
| 内置 FS PHY / 外接 ULPI HS | 全速 12 Mbps / 高速 480 Mbps | `Driver::new_fs(...)` / `Driver::new_fs_ulpi(...)` |
| 48 MHz 时钟与 VBUS | 供 USB 时钟、关闭 PA9 检测 | `mux.usbsel = Usbsel::HSI48`、`vbus_detection = false` |
| USB 设备类（CDC / HID / MSC） | 虚拟串口、键鼠或复合设备 | `Builder` 挂载 `CdcAcmClass`、`HidReaderWriter` 等 |

### ② 类型系统自动接管

- **引脚、中断与描述符组装**：自动配 `PA11`/`PA12` `AF10` 与 `OTG_HS` 中断；`Builder` 声明式生成描述符，取代十余个难改的 `usbd_*.c` 字节数组。

### ③ 被异步与执行器吸收

- **中断回调与 `USBD_BUSY` 轮询**：`usb.run()` 并发推进协议栈，业务层用 `wait_connection().await`、`read_packet().await`、`write_packet().await` 顺序读写，并可用 `class.split()` 拆分独立收发端。

---

## 验收清单

- [ ] `template/Cargo.toml` 已加入 `embassy-usb`，`cargo run --bin task24` 后电脑免驱识别出虚拟串口
- [ ] 在虚拟串口终端发送 `on` / `off` / `toggle` 控制板载彩灯，非法输入回复 `error`
- [ ] 将终端波特率分别改为 `9600` 与 `921600`，验证通信照常无乱码并能解释原因
- [ ] 思考题：为什么必须用 `join(usb_fut, session_fut).await` 并发运行，如果只 `await` `session_fut` 会发生什么？
- [ ] 思考题：在 DM-MC-Board02 上为何必须将 `usb_hw_cfg.vbus_detection` 设为 `false`？
- [ ] `cargo clippy --bin task24` 零警告，`cargo fmt` 已执行

---

## 参考提示

- **USB 枚举失败四步排查（Embassy Book 经典清单）**：① 确认使用**支持数据传输的 Type-C 线**（非纯充电线）；② 检查 `mux.usbsel = Usbsel::HSI48` 与 `vbus_detection = false` 是否配齐；③ 确认 `usb.run()` 正在被并发 `poll` 且无死循环饿死执行器；④ USB 枚举对时序敏感，零优化（`opt-level = 0`）下容易超时——模板已在 `[profile.dev]` 开启 `opt-level = "s"` 避开了这个坑。
- Linux 下若串口终端提示 `Permission denied`，将当前用户加入 `dialout`（或 `uucp`）用户组后重新登录即可。
- 如需把 `usb.run()` 放进独立 `#[embassy_executor::task]`（而非 `main` 内 `join`），用 `StaticCell` 托管 `ep_out_buffer` 与各描述符缓冲即可得到 `'static` 类型。
- **Embassy 工程成品技巧（收发解耦）**：调用 `let (mut sender, mut receiver) = class.split();` 可将 `CdcAcmClass` 拆成独立的发送端与接收端，方便一个任务高速上报传感器遥测、另一个任务并行接收上位机指令。
