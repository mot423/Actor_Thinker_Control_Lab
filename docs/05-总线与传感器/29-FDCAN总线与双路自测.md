# Task 29：CAN / CAN-FD 总线（STM32H7 FDCAN）——差分信号、帧滤波与双路回环自测

> SPI 与 I2C 属于板内短距离通信；一旦要驱动机器人关节电机、BMS 电池管理系统或跨机身长距离抗干扰通信，工业与机器人领域几乎统一采用 **CAN / CAN-FD 总线**。DM-MC-Board02 板载 **3 路 FDCAN**（自带 120 Ω 终端电阻）。本节先用**内部回环模式**零接线跑通经典 CAN 帧与硬件过滤器，再用两根线把板子自带的 **`CAN1` 与 `CAN2` 对连**，在单板上完成真实物理层的多节点异步收发！

## 学习目标

- 理解 CAN 差分信号（`CAN_H` / `CAN_L`）、120 Ω 终端电阻与“显性 0 覆盖隐性 1”的非破坏性 ID 仲裁机制
- 掌握经典 CAN（11 位标准 ID、最多 8 字节）与 CAN-FD（最高 64 字节、数据段变速 BRS）的核心差异
- 理解 CAN 通信为何必须启用外部高精度晶振（DM-MC-Board02 的 24 MHz **HSE**）而非内部 RC（HSI）
- 使用 `embassy_stm32::can::CanConfigurator` 完成波特率、硬件滤波器、内部回环与双路异步收发实战

---

## 硬件原理

### 1. 差分抗干扰、终端电阻与非破坏性仲裁

```mermaid
flowchart LR
    N1["FDCAN1 (PD0/PD1)"] <--> P1["板载 CAN 收发器 1 (5V 供电 + 120Ω)"]
    P1 <-->|CAN_H / CAN_L 双绞线| P2["板载 CAN 收发器 2 (5V 供电 + 120Ω)"]
    P2 <--> N2["FDCAN2 (PB5/PB6)"]
```

- **差分抗干扰**：外部电磁噪声同时耦合到 `CAN_H` 和 `CAN_L` 上，收发器只关心**压差 `V_H - V_L`**（隐性 `1` 约 `0 V`；显性 `0` 约 `2 V`），天然抵消共模干扰，适合电机强干扰环境。
- **120 Ω 终端电阻**：总线两端各并联一颗 120 Ω 电阻吸收高频反射波（DM-MC-Board02 的 `CAN1`、`CAN2`、`CAN3` 均已板载 120 Ω 电阻）。
- **无主多节点与 ID 仲裁**：CAN 没有“主机/从机”之分，任意节点随时可发帧；两节点同时发送时，逐位比较帧 ID，**ID 数值越小（显性位 `0` 越多）优先级越高**，高优节点无损胜出、低优节点自动退避重发。
- **经典 CAN vs CAN-FD**：经典 CAN 最高 1 Mbps、每帧 0–8 字节；**CAN-FD** 兼容经典帧，同时允许把单帧负载扩展到 **64 字节**并在数据段切换到更高速率（如仲裁 1 Mbps / 数据 5 Mbps，即 BRS）。

### 2. 为何必须开启外部 24 MHz 晶振（HSE）？

CAN 靠位定时同步采样，波特率误差通常须小于 **±0.5%**。STM32 内部 RC 振荡器（64 MHz HSI）温漂可达 ±1% 以上，不适合 CAN。DM-MC-Board02 板载一颗 **24 MHz 无源晶振（HSE）**，在 `embassy_stm32::Config` 中只需 4 行即可为 FDCAN 提供精准时钟（且 24 MHz 可完美整除 `500 kbps`、`1 Mbps` 等常用波特率）。

### 3. DM-MC-Board02 三路 FDCAN 引脚表

| 通道 | RX 引脚 | TX 引脚 | 板载 120 Ω 电阻 | 说明 |
|:--|:--|:--|:--|:--|
| **`FDCAN1`** | `PD0` | `PD1` | 已板载 | 本节主节点（回环 + 双路发送方） |
| **`FDCAN2`** | `PB5` | `PB6` | 已板载 | 本节从节点（双路接收方） |
| **`FDCAN3`** | `PD12` | `PD13` | 已板载 | 预留扩展（引出至接口与 24-pin 口） |

> **供电注意**：DM-MC-Board02 的 CAN 收发器芯片由 **5 V 供电**，务必使用 **USB Type-C 或 12–24 V 主电源供电**（仅靠 SWD 3.3 V 供电时 CAN 物理层收发器不工作）。

---

## 硬件连接

- **实验 1（内部回环）**：**零连线**，仅插 Type-C 与 DAPLink 即可运行（信号在芯片内部由 TX 直接回环至 RX）。
- **实验 2（板载 `CAN1 ↔ CAN2` 双路物理对连）**：用两根导线把开发板 `CAN1` 与 `CAN2` 接口直连：
  - `CAN1_H` ↔ `CAN2_H`
  - `CAN1_L` ↔ `CAN2_L`
  （同一块板子内部已共地，且两路均已板载 120 Ω 终端电阻，天然构成标准 60 Ω 等效终端总线！）

---

## 动手实践

### 实验 1：零接线内部回环与硬件 ID 过滤器

在 `template/src/bin/` 下新建 `task29.rs`，补全其中的 `TODO`：

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::{error, info};
use embassy_executor::Spawner;
use embassy_stm32::can::config::GlobalFilter;
use embassy_stm32::can::filter::{Action, FilterType, StandardFilter, StandardFilterSlot};
use embassy_stm32::can::{CanConfigurator, Frame, IT0InterruptHandler, IT1InterruptHandler};
use embassy_stm32::rcc::{Hse, HseMode, mux};
use embassy_stm32::time::mhz;
use embassy_stm32::{Config, bind_interrupts, peripherals};
use embassy_time::{Duration, Timer};
use {defmt_rtt as _, panic_probe as _};

// 框架样板：FDCAN1 使用 IT0 与 IT1 两条中断线
bind_interrupts!(struct Irqs {
    FDCAN1_IT0 => IT0InterruptHandler<peripherals::FDCAN1>;
    FDCAN1_IT1 => IT1InterruptHandler<peripherals::FDCAN1>;
});

// ── 核心逻辑 ──────────────────────────────────────────────
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    // 1. 开启板载 24 MHz 外部晶振 (HSE)，并将其选为 FDCAN 内核时钟
    let mut rcc_cfg = Config::default();
    rcc_cfg.rcc.hse = Some(Hse {
        freq: mhz(24),
        mode: HseMode::Oscillator,
    });
    rcc_cfg.rcc.mux.fdcansel = mux::Fdcansel::HSE;
    let p = embassy_stm32::init(rcc_cfg);

    // 2. 配置 FDCAN1：1 Mbps 经典 CAN，并拒绝所有未命中过滤器的帧
    let mut can_cfg = CanConfigurator::new(p.FDCAN1, p.PD0, p.PD1, Irqs);
    can_cfg.set_bitrate(1_000_000);

    let mut fd_cfg = can_cfg.config();
    fd_cfg.global_filter = GlobalFilter::reject_all();
    can_cfg.set_config(fd_cfg);

    // 配置硬件标准 ID 过滤器（槽位 0）：只放行 0x100..=0x10F，其余 ID 由硬件直接丢弃
    can_cfg.properties().set_standard_filter(
        StandardFilterSlot::_0,
        StandardFilter {
            filter: FilterType::BitMask {
                filter: 0x100,
                mask: 0x7F0, // 高 7 位须精确匹配 0x10x，低 4 位任意
            },
            action: Action::StoreInFifo0,
        },
    );

    // 进入内部回环模式（无需外接 CAN 线或对端节点）
    let mut can = can_cfg.into_internal_loopback_mode();
    info!("FDCAN1 内部回环已启动（1 Mbps，仅放行 0x100..=0x10F）");

    let mut seq: u8 = 0;
    loop {
        seq = seq.wrapping_add(1);

        // 发送一帧被过滤器拦截的帧 (0x200) 和一帧被放行的帧 (0x105)
        if let Ok(blocked) = Frame::new_standard(0x200, &[0xDE, 0xAD]) {
            can.write(&blocked).await;
        }

        // TODO: 构造标准帧 id = 0x105，负载为 [seq, 0x01, 0x02, 0x03]，并调用 can.write(&frame).await

        // 异步读取收到的帧（只应收到 0x105，0x200 已被硬件过滤器静默滤除）
        match can.read().await {
            Ok(envelope) => {
                let frame = envelope.frame;
                // TODO: 打印收到的帧头 frame.header() 与负载字节 frame.data()
                //       提示：frame.header() 与 frame.data() 均支持 defmt::Format
            }
            Err(err) => error!("CAN 接收错误: {}", err),
        }

        Timer::after(Duration::from_millis(500)).await;
    }
}
```

运行 `cargo run --bin task29`，确认每 500 ms 仅收到 `ID=105` 的帧，`0x200` 被硬件精准拦截。

### 实验 2：板载 `CAN1 ↔ CAN2` 双路物理对连（多任务实战）

用两根线连接 `CAN1_H ↔ CAN2_H`、`CAN1_L ↔ CAN2_L` 后，将代码升级为真实双节点通信：
1. 在 `bind_interrupts!` 中追加 `FDCAN2_IT0` 与 `FDCAN2_IT1`；
2. 用 `CanConfigurator::new(p.FDCAN1, p.PD0, p.PD1, Irqs)` 与 `CanConfigurator::new(p.FDCAN2, p.PB5, p.PB6, Irqs)` 分别配置为 `1_000_000` bps，并调用 **`.into_normal_mode()`**（不再回环，`CAN2` 过滤器可设为 `StandardFilter::accept_all_into_fifo0()`）；
3. 派生两个独立任务：`can1_tx_task` 每 500 ms 通过 `CAN1` 发送一帧携带 16 位大端温度/转速的 4 字节数据，`can2_rx_task` 在 `CAN2` 上异步 `read().await` 解包并打印。

> **扩展预告（CAN-FD 与达妙电机）**：如需发送 64 字节高速 CAN-FD 帧，只需在 `into_normal_mode()` 前额外调用 `can_cfg.set_fd_data_bitrate(5_000_000, true)`，并改用 `FdFrame::new_standard(...)`、`write_fd()` / `read_fd()`；达妙关节电机的 MIT 协议打包与多电机闭环控制将在二期专题展开。

---

## 外设全貌：借 CubeMX HAL 代码看透 STM32 FDCAN

CubeMX `MX_FDCAN1_Init()` 骨架如下：

```c
PeriphClkInitStruct.FdcanClockSelection = RCC_FDCANCLKSOURCE_HSE; // 必须选 24 MHz 高精度 HSE

hfdcan1.Instance                  = FDCAN1;
hfdcan1.Init.FrameFormat          = FDCAN_FRAME_CLASSIC;          // 经典 8B / FD / FD+BRS (64B)
hfdcan1.Init.Mode                 = FDCAN_MODE_INTERNAL_LOOPBACK; // Normal / 内外回环 / 监听 / 受限
hfdcan1.Init.AutoRetransmission   = ENABLE;                       // 仲裁失败自动重发
hfdcan1.Init.NominalPrescaler     = 3;                            // 与 SJW/Seg1/Seg2 决定位定时
hfdcan1.Init.NominalSyncJumpWidth = 1;  hfdcan1.Init.NominalTimeSeg1 = 5;  hfdcan1.Init.NominalTimeSeg2 = 2;
hfdcan1.Init.StdFiltersNbr        = 1;                            // Message RAM 过滤槽数
HAL_FDCAN_Init(&hfdcan1);
HAL_FDCAN_ConfigFilter(&hfdcan1, &sFilterConfig);                 // 白名单：Range / Dual / BitMask
HAL_FDCAN_ConfigGlobalFilter(&hfdcan1, FDCAN_REJECT, FDCAN_REJECT, ENABLE, ENABLE);
HAL_FDCAN_Start(&hfdcan1);
```

### ① Embassy 直接对应

| HAL 模式 / 配置 | 硬件用途 | Embassy 写法 |
|:--|:--|:--|
| 5 种运行模式 | 正常通信、内外回环、总线监听 | `into_normal_mode()` / `into_internal_loopback_mode()` / `start(...)` |
| 经典 CAN vs CAN-FD | 8 B 经典帧 vs 64 B 变速帧 | `Frame`（`write`/`read`）vs `set_fd_data_bitrate` + `FdFrame` |
| 白名单过滤与容错 | 硬件按 ID 筛帧、离线自动恢复 | `GlobalFilter::reject_all()` + `set_standard_filter`（支持 `BitMask`/`Range`/`Single`/`Dual`） |

> `FdCanConfig` 默认同时开启 `automatic_retransmit` 与 `automatic_bus_off_recovery`。

### ② 类型系统自动接管

- **自动位定时与复用**：`set_bitrate(1_000_000)` 自动算出合法 `Prescaler`/`Seg1`/`Seg2` 与采样点，自动配 `AF9` 与 Message RAM。
- **防漏启动（Typestate）**：`CanConfigurator` 必须消费转为 `Can` 后才暴露 `read`/`write`，杜绝漏调 `HAL_FDCAN_Start`。

### ③ 被异步与执行器吸收

- **接收中断回调与发包轮询**：化为异步 `can.read().await` / `can.write(&frame).await`；`can.split()` 可拆出独立 `(CanTx, CanRx, Properties)` 给并发收发任务（也可用 `BufferedCan` 接软件环队列）。

---

## 验收清单

- [ ] 实验 1：零接线跑通 `FDCAN1` 内部回环，终端每 500 ms 仅收到 `ID=105` 的递增负载，`0x200` 被硬件滤除
- [ ] 实验 2：用两根线直连板载 `CAN1` 与 `CAN2`，双任务在 `NormalOperationMode` 下稳定收发数据
- [ ] 拔掉 `CAN1 ↔ CAN2` 其中一根线，观察发包或收包现象，重新接回后观察 `automatic_bus_off_recovery` 自动恢复
- [ ] 思考题：为什么实验 1 必须把 `rcc_cfg.rcc.hse` 设为 24 MHz，直接用 `Config::default()` 会发生什么？
- [ ] 思考题：若 `filter = 0x100`、`mask = 0x7F0`，ID `0x10F` 和 `0x110` 哪一个能通过过滤器？
- [ ] `cargo clippy --bin task29` 零警告，`cargo fmt` 已执行

---

## 参考提示

- `can.split()` 可将一个 `Can<'static>` 拆分为 `(CanTx<'static>, CanRx<'static>, Properties)`，方便单路 CAN 在两个独立任务中全双工收发。
- 若使用 `CAN1 ↔ CAN2` 对连但收不到帧，优先检查：是否插了 Type-C/24V 给 5 V CAN PHY 供电、`H` 与 `H` / `L` 与 `L` 是否接反（CAN 是**直连**，不是像 UART 那样交叉！）、两路波特率是否一致。
