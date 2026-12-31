# Task 10：GPIO 输出、限流电路与硬件抽象

> 第 01 章我们用模板封装好的 `Ws2812` 点亮了板载彩灯（底层依赖 SPI 时序）。本章起正式进入底层硬件外设，从最基础的通用输入输出引脚（GPIO）起步——先借 STM32CubeMX 生成的 HAL 初始化代码一次看清 GPIO 外设的**全部硬件模式与 Embassy 归宿**，再搭建限流 LED 电路并写出“配置即构造、极性解耦”的成品代码（参考 [Embassy Book — HAL](https://embassy.dev/book/#_the_hardware_abstraction_layer_hal)）。

## 学习目标

- 建立单片机内部最小模型（CPU、Flash/RAM、RCC 时钟门控、MMIO 寄存器）
- 通过 ST HAL `GPIO_InitTypeDef` 全面掌握 STM32 GPIO 的全部配置模式，分清哪些由 Embassy 直接对应、哪些被类型系统接管、哪些被异步机制吸收
- 掌握 LED 限流电阻计算与高电平有效/低电平有效两种接法
- 用 `Output::new` 与 `struct Led` 实现“配置即构造”及硬件电平与业务亮灭的解耦

---

## 硬件与电路基础

### 1. 单片机内部全景

```mermaid
flowchart LR
    XTAL["24 MHz 晶振"] --> RCC["时钟树 RCC (默认 64 MHz)"]
    RCC -->|门控开关| PERI["片上外设 (GPIO / TIM / UART / SPI)"]
    CPU["Cortex-M7 CPU"] <--> MEM["Flash 1 MB / RAM 564 KB"]
    CPU -->|读写 MMIO 寄存器| PERI
```

- **Flash** 存程序与常量（断电保留）；**RAM** 存变量与栈（复位清空）。
- **RCC** 默认关闭外设时钟以省电，用前须开启；CPU 通过读写固定地址的 **MMIO 寄存器**控外设。
- **STM32H723 引脚**：按端口分 `PA`–`PE`（每组 0–15 号），高电平 **3.3 V** / 低电平 **0 V**，复位默认**模拟高阻态**。

### 2. LED 限流电路与极性

LED 单向导电（长脚阳极、短脚阴极），导通后几乎不限流，必须串联 **330 Ω–1 kΩ** 限流电阻：

- **电流估算**：`I ≈ (3.3 V - 2.0 V) / 330 Ω ≈ 4 mA`（1–4 mA 安全明亮）
- **高电平有效**：`引脚 ─ 电阻 ─ LED(+) ─ LED(-) ─ GND`（输出高 → 亮）
- **低电平有效**：`3.3V ─ 电阻 ─ LED(+) ─ LED(-) ─ 引脚`（输出低 → 亮）

---

## 外设全貌：借 CubeMX HAL 代码看透 STM32 GPIO

CubeMX 配置任意一颗 GPIO 最终都会生成 `MX_GPIO_Init()` 中的 `GPIO_InitTypeDef`：

```c
__HAL_RCC_GPIOA_CLK_ENABLE();
HAL_GPIO_WritePin(GPIOA, GPIO_PIN_0, GPIO_PIN_RESET);

GPIO_InitTypeDef cfg = {0};
cfg.Pin       = GPIO_PIN_0;
cfg.Mode      = GPIO_MODE_OUTPUT_PP;   // 输出 / 输入 / 复用 / 模拟 / 中断 / 事件
cfg.Pull      = GPIO_NOPULL;           // NOPULL / PULLUP / PULLDOWN
cfg.Speed     = GPIO_SPEED_FREQ_LOW;   // LOW / MEDIUM / HIGH / VERY_HIGH
cfg.Alternate = GPIO_AF1_TIM2;         // 仅复用模式 AF_* 生效
HAL_GPIO_Init(GPIOA, &cfg);
```

### ① Embassy 直接对应

| HAL 模式 / 字段 | 硬件作用 | Embassy 写法 |
|:--|:--|:--|
| `OUTPUT_PP` | 推挽：主动输出 3.3 V / 0 V（LED、SPI） | `Output::new(pin, Level::Low, Speed::Low)` |
| `OUTPUT_OD` | 开漏：高阻松手 + 拉低（I2C 共享总线） | `OutputOpenDrain::new(...)`（内上拉用 `new_pull`） |
| `INPUT` | 数字输入（施密特触发采样） | `Input::new(pin, Pull::Up)`（Task 11.0） |
| 双向切向 | 运行期动态切输入/输出 | `Flex::new(pin)` |
| `Pull` / `Speed` | 约 40 kΩ 弱上下拉 / 压摆率 | `Pull::{None, Up, Down}`、`Speed::{Low..VeryHigh}` |

> `Output` 常用方法：`set_high()`、`set_low()`、`set_level()`、`toggle()`、`get_output_level()`（对应 HAL `WritePin` / `TogglePin`）。

### ② 类型系统自动接管（不再手写）

- **RCC 时钟 + 预设电平**：`Output::new` 构造一步完成，消除上电毛刺与未初始化态。
- **`AF_PP` / `AF_OD` + `AF0–AF15`**：引脚传给 `SimplePwm` / `Uart` / `Spi` / `I2c` 时自动配好，传错编译报错。
- **`ANALOG` 模拟高阻**：复位默认即此态，引脚传给 `Adc` 自动切换。

### ③ 被异步与执行器吸收（不再需要旧模式）

- **`IT_RISING / FALLING / BOTH`**（外部中断）→ `ExtiInput` 动态 `.await`（Task 17.0），免写 ISR 回调。
- **`EVT_*`**（硬件事件唤醒）→ 执行器空闲自动 `WFE` 休眠，无需裸配 EVT。

---

## 硬件连接

DM-MC-Board02 边缘提供标准 2.54 mm 4 路 PWM/IO 排针 **`P11`**（`PA0`、`PA2`、`PE9`、`PE13`，配 `5V` 与 `GND`）。**断电后**按高电平有效接法连接两颗 LED：

| 开发板 `P11` 引脚 | 面包板连接 |
|:--|:--|
| `PA0`（CH1） | 限流电阻 1（330 Ω–1 kΩ） → LED 1 长脚 → 短脚 → `GND` |
| `PA2`（CH2） | 限流电阻 2（330 Ω–1 kΩ） → LED 2 长脚 → 短脚 → `GND` |
| `GND` | 面包板公共地轨 |

> **安全提示**：
> - **驱动上限**：IO 逻辑电平 **3.3 V**，单脚安全电流约 **8–20 mA**；严禁 GPIO 直驱电机、继电器等大功率或感性负载（必须经 MOS 管或驱动芯片隔离）。
> - **电源隔离**：`P11` 中间排的 `5V` 仅供外接舵机使用，普通 LED 直接接引脚与 `GND`，切勿将 `5V` 碰触 3.3 V 信号脚；改线后上电前先确认电源轨与 `GND` 无短路。
> - **板载延伸**：DM-MC-Board02 的三路可控电源（`PC15` 控 `P11` 5V 轨、`PC13`/`PC14` 控两路 XT30 电源，高电平有效，12–24 V 主供电时生效）本质同样是 `Output` 推挽输出控制 MOS 管开关；板载指示灯 `PA7` 是 WS2812B 彩灯而非普通 GPIO 灯。

---

## 动手实践

在 `template/src/bin/` 下新建 `task10.rs`，补全其中的 `TODO`。下面代码直接采用工程成品结构：用 `struct Led` 把“高低电平”与“亮/灭意图”解耦，极性映射全程序只出现一次（日后硬件改为低电平有效只需改 `Led::new` 参数一处）：

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::info;
use embassy_executor::Spawner;
use embassy_stm32::gpio::{Level, Output, Speed};
use embassy_time::Timer;
use {defmt_rtt as _, panic_probe as _};

// ── 硬件抽象：将“高低电平”翻译为“亮/灭”，极性映射全程序只出现一次 ──
struct Led {
    pin: Output<'static>,
    lit: Level, // 哪种电平代表“点亮”
}

impl Led {
    // 构造完成时即处于确定的熄灭状态
    fn new(pin: Output<'static>, lit: Level) -> Self {
        let mut led = Self { pin, lit };
        led.off();
        led
    }

    // TODO: 输出“亮”对应的电平（提示: self.pin.set_level(...)）
    fn on(&mut self) {
    }

    // TODO: 输出与 self.lit 相反的电平（提示: 使用 match self.lit）
    fn off(&mut self) {
    }
}

// ── 核心逻辑 ──────────────────────────────────────────────
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());

    // 1. 直接操作电平：依次传入 引脚所有权、初始电平、翻转压摆率档位
    let mut raw = Output::new(p.PA0, Level::Low, Speed::Low);

    for _ in 0..3 {
        // TODO: 输出高电平，打印当前输出电平日志，等待 300 ms；
        //       输出低电平，打印当前输出电平日志，等待 300 ms
        // 提示: raw.get_output_level() 返回 Level，可直接传入 info!
    }

    // 2. 用 Led 抽象管理两颗外接灯（raw 移交后不可再直接操作，均采用高电平亮接法）
    let mut led1 = Led::new(raw, Level::High);
    // TODO: 用 p.PA2 构造第二颗灯 led2（初始低电平、高电平亮）

    loop {
        // TODO: 让 led1 与 led2 交替点亮，各持续 500 ms。
        //       要求：loop 中只允许调用 on() / off()，禁止出现 High / Low
    }
}
```

执行 `cargo run --bin task10` 观察启动闪烁与双灯交替效果。

---

## 验收清单

- [ ] 第 1 部分：`PA0` 上的 LED 1 闪烁 3 次，日志交替输出 `High` / `Low` 且与亮灭一致
- [ ] 第 2 部分：LED 1（`PA0`）与 LED 2（`PA2`）以 500 ms 间隔交替亮灭，且 `loop` 中无 `High` / `Low`
- [ ] 按限流公式计算：串联 1 kΩ 电阻且 LED 压降为 2.0 V 时，回路电流约为多少毫安？
- [ ] 思考题：如果将 LED 1 改接为低电平有效（`3.3V` → 电阻 → LED → `PA0`，注意 3.3 V 需从 `24-pin` 扩展口 Pin 8 或调试器引出，严禁接 5 V），代码只需改动哪一行？
- [ ] 阅读题：给出 C 代码 `HAL_GPIO_WritePin(GPIOB, GPIO_PIN_5, GPIO_PIN_SET);`，说明它操作的引脚、输出电平及 Embassy 等效写法；并说明为什么在 Embassy 中不需要手动写 `GPIO_MODE_AF_PP` 或 `GPIO_MODE_EVT_RISING`
- [ ] `cargo clippy --bin task10` 零警告，`cargo fmt` 已执行

---

## 参考提示

- LED 不亮时优先排查正负极方向（长脚朝高电位，短脚朝 GND）与面包板共地连接。
- `raw` 移交给 `Led::new` 后原变量立即失效（Task 06.0），确保此后所有代码只能经由 `Led` 的 `on()` / `off()` 操作该引脚。
