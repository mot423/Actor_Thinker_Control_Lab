# Task 26：SPI 总线与板载 BMI088 六轴 IMU 通信

> 第 04 章的串口只有两根数据线，没有时钟线，速率通常在百 kbps 量级且仅适合点对点通信。而在机器人板上，主控需要以数 MHz 的速率高速读取惯性测量单元（IMU）、液晶屏或 Flash 存储器——这类板内高速互联普遍采用 **SPI（串行外设接口）**。DM-MC-Board02 板载了一颗博世高精度六轴 IMU **BMI088**，本节零外接连线直接打通 `SPI2` 总线，读取芯片 ID 与原始三轴数据。

## 学习目标

- 理解 SPI 四线制信号定义（`SCK`、`MOSI`、`MISO`、`CS`）与全双工同步移位原理
- 理解同一条 SPI 总线如何通过多根独立片选脚（`CS`）挂载多个从设备
- 理解 SPI 时钟模式（`CPOL` / `CPHA`，常用 Mode 0 / Mode 3）与读写命令位约定
- 使用 `embassy_stm32::spi::Spi`（DMA 异步模式）与 `embassy_embedded_hal` 共享总线封装读取板载 BMI088 的陀螺仪（`0x0F`）与加速度计（`0x1E`）
- 学会阅读真实传感器数据手册中的上电初始化与特殊时序要求（BMI088 加速度计的 I2C 切 SPI 哑读与哑字节）

---

## 硬件原理

### 1. SPI 四线制与多从机片选拓扑

SPI 是**主从式同步全双工总线**：主机提供时钟 `SCK`，每产生一个时钟脉冲，主机经 `MOSI`（Master Out Slave In）发出 1 位的同时，经 `MISO`（Master In Slave Out）同步收回 1 位。

一条 SPI 总线可以挂多个从设备，每个从设备独占一根低电平有效的片选线（**`CS`** / **`CSB`**）。主机拉低谁的 `CS`，就只和谁通信（其余从机的 `MISO` 保持高阻态）：

```mermaid
flowchart LR
    MCU["STM32H723 SPI2"] -->|PB13 SCK / PC1 MOSI| IMU["板载 BMI088"]
    IMU -->|PC2 MISO| MCU
    MCU -->|PC0 CSB1 片选| ACC["加速度计 (ID=0x1E)"]
    MCU -->|PC3 CSB2 片选| GYRO["陀螺仪 (ID=0x0F)"]
    IMU --- ACC
    IMU --- GYRO
```

### 2. 硬件通信必备：十六进制、位运算与字节序

从本章起，代码需要直接按位解析传感器寄存器与协议字段，先掌握三项高频基本功：

- **十六进制与二进制对应**：1 位十六进制正好代表 4 位二进制（`0x80 = 0b1000_0000`，最高位 bit 7 为 `1`；`0x7F = 0b0111_1111`，低 7 位全为 `1`）。
- **常用位运算与掩码**：

| 运算符 | 作用 | 嵌入式典型用法 |
|:--|:--|:--|
| `\|`（按位或） | 将指定位**置 `1`**，其余位不变 | `reg \| 0x80`：把最高位置 1，标记为 SPI 读操作 |
| `&`（按位与） | 将指定位**清 `0`** 或提取掩码位 | `reg & 0x7F`：把最高位清 0，标记为 SPI 写操作 |
| `<<` / `>>`（移位） | 按位左移/右移以对齐字段 | 如 Task 28 的 I2C 协议中 `0x68 << 1` 为最低位读写标志腾出位置 |

- **字节序（Endianness）**：超过 1 字节的整数在总线上传输时，需要约定先传低字节（**小端 Little-Endian**）还是先传高字节（**大端 Big-Endian**）。BMI088 的三轴原始数据为 16 位小端有符号整数，因此在 Rust 中用 `i16::from_le_bytes([lo, hi])` 还原。

### 3. SPI 时钟模式与寄存器读写格式

- **时钟极性（CPOL）与相位（CPHA）**：组合出 Mode 0 ~ Mode 3。BMI088 支持 **Mode 0**（空闲时钟低电平，上升沿采样，也是 `spi::Config::default()` 的默认配置）与 Mode 3，最大时钟 10 MHz，本节选用 `1 MHz` 保证稳定。
- **读写约定**：绝大多数 SPI 传感器用首字节最高位（bit 7）区分方向——`reg | 0x80` 表示**读寄存器**，`reg & 0x7F` 表示**写寄存器**。

### 4. BMI088 数据手册中的三处关键细节

真实工程中，“读通芯片”的关键往往藏在数据手册的注脚里。BMI088 有三项必须严格遵守的硬件特性：

| 传感器核 | 关键特性与处理方法 |
|:--|:--|
| **陀螺仪（`CSB2 = PC3`）** | 上电即处于 SPI 正常模式。读单字节：`写 [reg \| 0x80]` + `读 [val]`（**无哑字节**）。`GYRO_CHIP_ID (0x00)` 固定返回 **`0x0F`**；三轴数据位于 `0x02..=0x07`（6 字节小端 `i16`）。 |
| **加速度计上电切 SPI（`CSB1 = PC0`）** | 加速度计复位后默认处于 **I2C 模式**，必须先对 `CSB1` 产生一次下降沿（执行一次哑读 `0x00`）并等待 `>= 1 ms` 才会切入 SPI 模式。 |
| **加速度计哑字节与唤醒** | (1) 每次 SPI 读操作紧跟在地址字节后的**第 1 个返回字节是无效哑字节（dummy byte）**，真正数据从第 2 个返回字节开始（`ACC_CHIP_ID (0x00)` 固定返回 **`0x1E`**）；(2) 上电默认处于挂起模式（Suspend），必须向 `ACC_PWR_CONF (0x7C)` 写 `0x00`（等 `>= 5 ms`），再向 `ACC_PWR_CTRL (0x7D)` 写 `0x04`（等 `>= 50 ms`）才能产出加速度数据（`0x12..=0x17`，6 字节小端 `i16`）。 |

---

## 硬件连接

**无需任何外接杜邦线或面包板。** BMI088 已直接焊接在 DM-MC-Board02 主板上：

| 信号 | STM32H723 引脚 | 复用 / 模式 |
|:--|:--|:--|
| `SPI2_SCK` | `PB13` | AF5 |
| `SPI2_MOSI` | `PC1` | AF5 |
| `SPI2_MISO` | `PC2` | AF5 |
| `CSB1`（加速度计片选） | `PC0` | 推挽输出，默认拉高（未选中） |
| `CSB2`（陀螺仪片选） | `PC3` | 推挽输出，默认拉高（未选中） |

只需通过 Type-C 供电并连接 DAPLink 即可运行。

---

## 动手实践

在 `template/src/bin/` 下新建 `task26.rs`。本节引入 `embassy_embedded_hal::shared_bus::asynch::spi::SpiDevice`，它结合 Task 20 的 `Mutex` 与片选引脚 `Output`，每次通信时自动“加锁 -> 拉低对应 CS -> 收发 -> 拉高 CS -> 解锁”，彻底防止两颗传感器同时被选中造成总线冲突：

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::{error, info};
use embassy_embedded_hal::shared_bus::asynch::spi::SpiDevice as SharedSpiDevice;
use embassy_executor::Spawner;
use embassy_stm32::gpio::{Level, Output, Speed};
use embassy_stm32::mode::Async;
use embassy_stm32::spi::{self, Spi};
use embassy_stm32::time::Hertz;
use embassy_stm32::{bind_interrupts, dma, peripherals};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::{Duration, Ticker, Timer};
use embedded_hal_async::spi::{Operation, SpiDevice};
use static_cell::StaticCell;
use {defmt_rtt as _, panic_probe as _};

// 框架样板：为 SPI2 的收发 DMA1 通道绑定中断处理程序
bind_interrupts!(struct Irqs {
    DMA1_STREAM0 => dma::InterruptHandler<peripherals::DMA1_CH0>;
    DMA1_STREAM1 => dma::InterruptHandler<peripherals::DMA1_CH1>;
});

type Spi2Bus = Mutex<CriticalSectionRawMutex, Spi<'static, Async, spi::mode::Master>>;
static SPI2_BUS: StaticCell<Spi2Bus> = StaticCell::new();

const READ_FLAG: u8 = 0x80;
const GYRO_CHIP_ID_REG: u8 = 0x00;
const GYRO_DATA_REG: u8 = 0x02;
const ACC_CHIP_ID_REG: u8 = 0x00;
const ACC_DATA_REG: u8 = 0x12;
const ACC_PWR_CONF_REG: u8 = 0x7C;
const ACC_PWR_CTRL_REG: u8 = 0x7D;

// 读取陀螺仪单个寄存器（无哑字节）
async fn gyro_read_reg<D: SpiDevice>(gyro: &mut D, reg: u8) -> Result<u8, D::Error> {
    let tx = [reg | READ_FLAG];
    let mut rx = [0u8; 1];
    // transaction 保证在同一次 CS 拉低周期内连续完成 Write 和 Read
    gyro.transaction(&mut [Operation::Write(&tx), Operation::Read(&mut rx)])
        .await?;
    Ok(rx[0])
}

// 读取加速度计单个寄存器（跳过第 1 个哑字节，取 rx[1]）
// TODO: 参考 gyro_read_reg 实现 acc_read_reg：读入 2 字节到 rx，返回 rx[1]
async fn acc_read_reg<D: SpiDevice>(acc: &mut D, reg: u8) -> Result<u8, D::Error> {
}

// 向传感器写入单个寄存器（写命令最高位为 0）
async fn write_reg<D: SpiDevice>(dev: &mut D, reg: u8, val: u8) -> Result<(), D::Error> {
    dev.write(&[reg & 0x7F, val]).await
}

// 把 6 字节小端序原始数据解包为 (x, y, z) 三个 i16
fn parse_xyz(bytes: &[u8; 6]) -> (i16, i16, i16) {
    let x = i16::from_le_bytes([bytes[0], bytes[1]]);
    let y = i16::from_le_bytes([bytes[2], bytes[3]]);
    let z = i16::from_le_bytes([bytes[4], bytes[5]]);
    (x, y, z)
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());

    let mut config = spi::Config::default(); // 默认 Mode 0、高位在前
    config.frequency = Hertz::mhz(1);

    let spi = Spi::new(
        p.SPI2,
        p.PB13,
        p.PC1,
        p.PC2,
        p.DMA1_CH0,
        p.DMA1_CH1,
        Irqs,
        config,
    );
    let spi_bus = SPI2_BUS.init(Mutex::new(spi));

    // 两根片选初始必须拉高（未选中），再分别封装为独立 SpiDevice
    let cs_acc = Output::new(p.PC0, Level::High, Speed::VeryHigh);
    let cs_gyro = Output::new(p.PC3, Level::High, Speed::VeryHigh);
    let mut acc = SharedSpiDevice::new(spi_bus, cs_acc);
    let mut gyro = SharedSpiDevice::new(spi_bus, cs_gyro);

    // 1. 读取陀螺仪 CHIP_ID（期望 0x0F）
    match gyro_read_reg(&mut gyro, GYRO_CHIP_ID_REG).await {
        Ok(id) => info!("BMI088 Gyro CHIP_ID = {:#x} (期望 0xf)", id),
        Err(err) => {
            error!("读取 Gyro ID 失败: {}", err);
            return;
        }
    }

    // 2. 加速度计切换至 SPI 模式并唤醒
    // 先执行一次哑读产生 CSB1 下降沿，等待 2 ms 后再读取真实 CHIP_ID（期望 0x1E）
    let _ = acc_read_reg(&mut acc, ACC_CHIP_ID_REG).await;
    Timer::after_millis(2).await;

    // TODO: 读取并打印 ACC_CHIP_ID_REG（期望 0x1e）

    // 退出挂起模式并使能加速度计
    if write_reg(&mut acc, ACC_PWR_CONF_REG, 0x00).await.is_err() {
        error!("唤醒加速度计失败");
        return;
    }
    Timer::after_millis(5).await;
    if write_reg(&mut acc, ACC_PWR_CTRL_REG, 0x04).await.is_err() {
        error!("使能加速度计失败");
        return;
    }
    Timer::after_millis(50).await;

    // 3. 每 200 ms 读取一次三轴加速度和三轴角速度原始值
    let mut ticker = Ticker::every(Duration::from_millis(200));
    loop {
        ticker.next().await;

        let mut gyro_buf = [0u8; 6];
        let gyro_ok = gyro
            .transaction(&mut [
                Operation::Write(&[GYRO_DATA_REG | READ_FLAG]),
                Operation::Read(&mut gyro_buf),
            ])
            .await
            .is_ok();

        // TODO: 读取加速度计 6 字节三轴数据（注意需读 7 字节，跳过 rx[0] 哑字节，取 rx[1..7]）
        //       将 gyro 和 acc 的 (x, y, z) 原始值打印出来
        if gyro_ok {
            let (gx, gy, gz) = parse_xyz(&gyro_buf);
            info!("gyro raw = ({}, {}, {})", gx, gy, gz);
        }
    }
}
```

运行 `cargo run --bin task26`：
1. 确认启动日志准确打印 `Gyro CHIP_ID = 0xf` 与 `Acc CHIP_ID = 0x1e`。
2. 将开发板平放在桌面静止，观察加速度计 Z 轴原始值应接近 `5460`（默认 `±6 g` 量程下，`1 g ≈ 32768 / 6 ≈ 5461`），将板子翻面朝下时 Z 轴应变为约 `-5460`；旋转开发板时陀螺仪对应轴读数应明显跳变。

---

## 外设全貌：借 CubeMX HAL 代码看透 STM32 SPI

DM-MC-Board02 上 `SPI2` 连板载 BMI088（`SPI6` 连 WS2812、`SPI1` 连 LCD、`SPI3` 在 24-pin 扩展口）。CubeMX `MX_SPI2_Init()` 骨架如下：

```c
hspi2.Instance               = SPI2;
hspi2.Init.Mode              = SPI_MODE_MASTER;                // 主机 / 从机
hspi2.Init.Direction         = SPI_DIRECTION_2LINES;           // 全双工 / 只发 / 只收 / 半双工
hspi2.Init.DataSize          = SPI_DATASIZE_8BIT;              // H7 支持 4–32 位帧宽
hspi2.Init.CLKPolarity       = SPI_POLARITY_LOW;               // CPOL + CPHA -> Mode 0 ~ 3
hspi2.Init.CLKPhase          = SPI_PHASE_1EDGE;
hspi2.Init.NSS               = SPI_NSS_SOFT;                   // 软件 CS（多从机）vs 硬件 NSS
hspi2.Init.BaudRatePrescaler = SPI_BAUDRATEPRESCALER_64;       // 64 MHz / 64 = 1 MHz SCK
hspi2.Init.FirstBit          = SPI_FIRSTBIT_MSB;               // MSB / LSB 先发
hspi2.Init.MasterKeepIOState = SPI_MASTER_KEEP_IO_STATE_ENABLE;// H7 特有：空闲保持引脚电平
HAL_SPI_Init(&hspi2);
```

### ① Embassy 直接对应

| HAL 模式 / 配置 | 硬件用途 | Embassy 写法 |
|:--|:--|:--|
| 全双工 / 只发 / 只收 | 常规传感器、WS2812/LCD 刷屏 | `Spi::new` / `new_txonly` / `new_rxonly`（阻塞用 `new_blocking*`） |
| Mode / 速率 / 位序 | 匹配从机时序（1 MHz, Mode 0） | `spi::Config`（`mode`、`frequency`、`bit_order`、`miso_pull`、`gpio_speed`） |
| `SPI_NSS_SOFT` 多从机 | 软件 CS + 总线互斥防冲突 | `StaticCell<Mutex<..., Spi>>` + `SharedSpiDevice::new(bus, cs)` |

> `SharedSpiDevice::transaction(...)` 自动完成“加锁 → 拉低 CS → 传输 → 拉高 CS → 解锁”，提前报错也绝不漏拉高 CS。

### ② 类型系统自动接管

- **复用、分频与 H7 帧长**：自动配 `PB13`/`PC1`/`PC2` 为 `AF5`、算分频，并由 H7 `spi_v4` 硬件管理 `TSIZE` 与 `MasterKeepIOState`。
- **一期 DMA 内存安全**：模板默认 RAM 在 `AXISRAM` 且未开 D-Cache，`DMA1` 可直接访问栈/静态缓冲（二期开 D-Cache 与 DTCM 再专项排雷）。

### ③ 被异步与执行器吸收

- **阻塞读写与 DMA 回调**：`HAL_SPI_TransmitReceive` 与 `TxRxCpltCallback` 统一化为 `Spi::new(..., p.DMA1_CH0, p.DMA1_CH1, Irqs, config)` + `transaction(...).await`。

---

## 验收清单

- [ ] 启动日志准确读出 `Gyro CHIP_ID = 0xf` 与 `Acc CHIP_ID = 0x1e`
- [ ] 开发板正面平放与反面平放时，加速度计 Z 轴原始值符号相反且幅值均约 `5460`
- [ ] 绕三轴转动开发板时，陀螺仪对应轴原始值实时变化，静止时接近 `0`
- [ ] 思考题：为什么本节对加速度计必须先执行一次“哑读”并等待 2 ms？如果把这两行注释掉，冷上电后读出的 `ACC_CHIP_ID` 会是什么？（可断电重上电实测验证）
- [ ] 思考题：`gyro_read_reg` 为什么要用 `transaction(&mut [Write, Read])`，而不是先调一次 `gyro.write(...)` 再调一次 `gyro.read(...)`？
- [ ] `cargo clippy --bin task26` 零警告，`cargo fmt` 已执行

---

## 参考提示

- 连续调用 `write` 和 `read` 会在两次调用之间把 `CS` 拉高再拉低，传感器会认为前一次命令已中断；`transaction` 能保证整个片选周期内 `CS` 持续保持低电平。
- `i16::from_le_bytes([lo, hi])` 按小端字节序（低字节在前、高字节在后）将两字节组合为带符号 16 位整数。
