# Task 13：PWM 脉宽调制、呼吸灯与蜂鸣器/舵机驱动

> GPIO 输出只有高、低两种状态。若想平滑调节 LED 亮度、驱动无源蜂鸣器发声、控制舵机转角或调节直流电机转速，就需要硬件定时器高速切换高低电平——即脉宽调制（PWM）。本节使用 STM32H723 的 `TIM2` 实现呼吸灯，并提供板载无源蜂鸣器与舵机两项进阶实操。

## 学习目标

- 理解 PWM 的核心参数：频率（Frequency）与占空比（Duty Cycle）
- 掌握硬件定时器产生 PWM 的三要素：计数器、计数上限（ARR）与比较值（CCR）
- 结合 Task 07 的 `Percent` 类型，使用 `SimplePwm` 实现平滑呼吸灯
- 理解高频 PWM 与占空比分辨率之间的数学权衡，并用逻辑分析仪实测波形
- （选做）驱动 DM-MC-Board02 板载无源蜂鸣器（`PB15` / `TIM12_CH2`）或外接舵机

---

## 硬件原理

### 1. 频率、占空比与硬件定时器产生机制

定时器的核心是一个按固定时钟递增的计数器 `CNT`，从 `0` 数到**计数上限（Period / ARR）**后归零循环，并与**比较值（Compare / CCR）**实时比较——**`CNT < CCR` 时输出高电平，否则输出低电平**：

![PWM 计数器比较与输出波形](../assets/pwm-principle.svg)

- **频率**（每秒完整周期数 Hz）= 定时器计数时钟 / 计数上限 `ARR`；高于 1 kHz 时人眼视觉暂留将脉冲平均化，占空比越高 LED 越亮。
- **占空比**（单周期内高电平占比 `0%–100%`）= 比较值 `CCR` / 计数上限 `ARR`。
- **频率与分辨率权衡**：定时器输入时钟固定，**目标 PWM 频率越高，`ARR` 越小，占空比可划分的精细档位越少**。

### 2. 引脚复用（AF）与“原理图 → 数据手册”查表法

Task 10 中 `PA0` 是普通 GPIO 输出，而在本节它却用来输出 `TIM2_CH1` 的 PWM 波形——这是因为 STM32 的每个物理引脚内部都带有一个多路复用开关，可按需切换为普通 GPIO、模拟输入（ADC）或最多 16 路片上外设**复用功能（Alternate Function，`AF0`–`AF15`）**。

并非任意引脚都能连接到任意外设。离开课程给定的引脚规划表后，自己确定新外设引脚只需三步：

1. **查开发板原理图/说明书**：确认外设器件或排针连到了芯片的哪根引脚（例如 DM-MC-Board02 的 `P11 CH1` 对应 `PA0`）。
2. **查芯片 Datasheet 的 Pinout / Alternate Function 表**：对照该引脚一行，查出其支持的外设通道与 `AF` 编号（例如 `PA0` 在 `AF1` 下对应 `TIM2_CH1`；后续 `PB13` 在 `AF5` 下对应 `SPI2_SCK`）。
3. **写代码并让编译器校验**：在 Embassy 中传入对应的外设与引脚（如 `p.TIM2` 与 `p.PA0`），驱动会自动写入正确的 `AF` 复用号，若误配了不支持该外设通道的引脚，编译阶段就会直接报错拦截。

---

## 硬件连接

- 保留外接 LED 1 接在 `P11` 的 **`PA0`**（对应硬件定时器 **`TIM2_CH1`**）。
- 逻辑分析仪 `CH0` 并联至 `PA0`，`GND` 接 `P11` `GND`。
- 注意：定时器的 PWM 通道与引脚存在固定硬件复用映射，并非任意引脚都能绑定任意定时器；在 Embassy 中这一映射由编译器类型系统静态检查。

---

## 动手实践

### 1. 分档调光与呼吸灯

在 `template/src/bin/` 下新建 `task13.rs`，补全其中的 `TODO`：

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::info;
use embassy_executor::Spawner;
use embassy_stm32::gpio::OutputType;
use embassy_stm32::time::khz;
use embassy_stm32::timer::simple_pwm::{PwmPin, SimplePwm};
use embassy_time::{Duration, Timer};
use {defmt_rtt as _, panic_probe as _};

// ── 强类型占空比（复用 Task 07 的“构造成功即合法”模式） ──
mod duty {
    use defmt::Format;

    #[derive(Format, Clone, Copy)]
    pub struct Percent(u32);

    impl Percent {
        pub fn new(value: u32) -> Option<Self> {
            if value <= 100 { Some(Self(value)) } else { None }
        }

        pub fn value(self) -> u32 {
            self.0
        }
    }
}

use duty::Percent;

// TODO: 将 0..=100 的占空比换算为硬件比较值（max 为计数上限）
fn compare_value(duty: Percent, max: u32) -> u32 {
}

const STEP: Duration = Duration::from_millis(20);

// ── 核心逻辑 ──────────────────────────────────────────────
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());

    // 1. 构造 TIM2 PWM：PA0 映射为 TIM2 通道 1，频率 1 kHz
    let pin = PwmPin::new(p.PA0, OutputType::PushPull);
    let mut pwm = SimplePwm::new(
        p.TIM2,
        Some(pin),
        None,
        None,
        None,
        khz(1),
        Default::default(), // 边沿对齐向上计数（CountingMode::EdgeAlignedUp）
    );
    let mut led = pwm.ch1();
    led.enable();

    let max = led.max_duty_cycle();
    info!("PWM 频率 {} Hz，计数上限 {}", led.get_frequency().0, max);

    // 2. 四档固定亮度展示，每档保持 2 秒
    for value in [0, 25, 50, 100] {
        if let Some(duty) = Percent::new(value) {
            // TODO: 调用 led.set_duty_cycle(...) 设置占空比，并打印占空比与比较值
            Timer::after_secs(2).await;
        }
    }

    // 3. 呼吸灯：0% -> 100% -> 0% 平滑往复
    loop {
        // TODO: 占空比从 0..=100 递增，每步等待 STEP；再从 (0..100).rev() 递减
    }
}
```

运行 `cargo run --bin task13`，并用逻辑分析仪（采样率 `>= 4 MHz`）测量：
- 25% 档位时，验证完整周期约为 `1 ms`，高电平脉宽约为 `0.25 ms`。
- 观察 0%、100% 及呼吸灯运行期间的脉宽动态变化。

### 2. 实测频率与分辨率权衡

在模板默认 64 MHz 定时器时钟下，依次将 `khz(1)` 修改为 `khz(20)`、`khz(200)`、`khz(2000)`，记录日志打印的 `max_duty_cycle()` 并填写下表（测完改回 `khz(1)`）：

| 目标频率 | 计数上限（`max_duty_cycle`） | 最小可调占空比步进（`1 / 上限`） |
|:--|:--|:--|
| 1 kHz | （填写实测值） | （计算） |
| 20 kHz | （填写实测值） | （计算） |
| 200 kHz | （填写实测值） | （计算） |
| 2 MHz | （填写实测值） | （计算） |

思考：在 2 MHz 下，1% 的占空比还能准确表达出来吗？

### 3. 板载无源蜂鸣器发声（选做）

DM-MC-Board02 板载一颗无源蜂鸣器 `BUZZER1`（型号 MLT-5020，典型谐振频率 **4000 Hz**），连接在 **`PB15`（`TIM12_CH2`）**，**无需任何外接连线**即可实验：

```rust
let buzzer_pin = PwmPin::new(p.PB15, OutputType::PushPull);
let mut buzzer_pwm = SimplePwm::new(
    p.TIM12,
    None,
    Some(buzzer_pin),
    None,
    None,
    khz(4),
    Default::default(),
);
let mut buzzer = buzzer_pwm.ch2();
buzzer.set_duty_cycle_percent(10); // 10% 占空比即可发出清晰提示音，避免过响
buzzer.enable();
Timer::after_millis(150).await;
buzzer.disable();
```

如需演奏多音阶提示音，需引入 `use embassy_stm32::time::hz;` 并调用 `buzzer_pwm.set_frequency(hz(...))`。注意：`buzzer_pwm.ch2()` 会可变借用 `buzzer_pwm`，因此每次修改频率后重新通过 `buzzer_pwm.ch2()` 获取通道并重新设置占空比即可避免借用冲突。

### 4. 外接舵机定位（选做）

常见舵机（如 SG90）工作频率为 `50 Hz`（周期 `20 ms`），以高电平绝对脉宽编码角度：`500 μs`（一端）、`1500 μs`（中位）、`2500 μs`（另一端）。

> **供电注意**：DM-MC-Board02 的 `P11` 排针 `5V` 轨（`VCC_5V`，最大 2 A）来自 `12–24 V` 外部主电源，并由 **`PC15`（`Power_5V_EN`）高电平使能**。若开发板仅使用 USB Type-C 供电，`P11` 的 `5V` 排针无输出，此时请为舵机接入独立 5 V 电源并与开发板共地；若已接入 12–24 V XT30 电源，则先将 `PC15` 置高即可直接由 `P11` 供电。

引入 `use embassy_stm32::time::hz;`，将 `TIM2` 频率改为 `hz(50)`，通过 `let mut servo = pwm.ch1();` 获取通道后使用 `servo.set_duty_cycle_fraction(1500, 20_000)` 设定脉宽，并尝试封装一个仅允许 `500..=2500` 的新类型 `PulseMicros`。

---

## 外设全貌：借 CubeMX HAL 代码看透 STM32 定时器（TIM）

STM32H723 拥有 32 位通用定时器（`TIM2`/`TIM5`）与 16 位通用/高级定时器（`TIM1`/`TIM3`/`TIM12` 等；`TIM4` 专供 `embassy-time`）。CubeMX 生成的 `MX_TIM2_Init()` 骨架如下：

```c
htim2.Instance               = TIM2;
htim2.Init.Prescaler         = 63;                          // PSC：64 MHz / 64 = 1 MHz
htim2.Init.CounterMode       = TIM_COUNTERMODE_UP;          // 向上 / 向下 / 中心对齐（FOC）
htim2.Init.Period            = 999;                         // ARR：1 MHz / 1000 = 1 kHz
htim2.Init.AutoReloadPreload = TIM_AUTORELOAD_PRELOAD_ENABLE;
HAL_TIM_PWM_Init(&htim2);

sConfigOC.OCMode     = TIM_OCMODE_PWM1;                     // PWM1 / PWM2 / 单脉冲 / 比较翻转
sConfigOC.Pulse      = 250;                                 // CCR：250 / 1000 = 25%
sConfigOC.OCPolarity = TIM_OCPOLARITY_HIGH;
HAL_TIM_PWM_ConfigChannel(&htim2, &sConfigOC, TIM_CHANNEL_1);
HAL_TIM_PWM_Start(&htim2, TIM_CHANNEL_1);                   // 另配 PA0 为 GPIO_AF1_TIM2
```

### ① Embassy 直接对应

| HAL 模式 / 功能 | 硬件用途 | Embassy 类型与写法 |
|:--|:--|:--|
| 普通 PWM（`PWM1`） | 调光、舵机、蜂鸣器（`PB15` `TIM12_CH2`） | `SimplePwm::new(..., khz(1), CountingMode::EdgeAlignedUp)` |
| 互补带死区 PWM | 高级定时器 `TIM1`/`TIM8` 三相桥驱动 | `ComplementaryPwm`（内置死区与刹车） |
| 输入捕获 / 编码器 | 测脉宽、测电机转速 | `InputCapture` / `PwmInput` / `Qei`（Task 14） |
| 单脉冲 / 主从 `TRGO` | 精确定宽脉冲 / 硬件触发 ADC | `OnePulse` / `timer::low_level::Timer` |

> `SimplePwmChannel` 常用方法：`enable()`、`disable()`、`max_duty_cycle()`、`set_duty_cycle` / `set_duty_cycle_percent` / `set_duty_cycle_fraction`。

### ② 类型系统自动接管

- **自动算 `PSC`/`ARR`**：直接传目标频率 `khz(1)` / `hz(50)`，免手算分频；用 `max_duty_cycle()` 查真实上限。
- **自动写 `AF` 与 `MOE`**：`PwmPin::new` 自动配复用号（传错引脚编译报错），高级定时器 `TIM1` 主输出使能自动处理。

### ③ 被异步与执行器吸收

- **基本定时中断（`HAL_TIM_Base_Start_IT`）**：普通软件周期任务改用 `Ticker::every(...).next().await`，不必为每个任务独占一颗硬件定时器。

---

## 验收清单

- [ ] 四档固定亮度（0 / 25 / 50 / 100）肉眼清晰可辨，随后平滑进入呼吸灯循环
- [ ] 逻辑分析仪实测 25% 档位周期约 1 ms、高电平约 0.25 ms
- [ ] 完成 1 kHz ~ 2 MHz 频率与计数上限实测表，并能解释二者反比关系
- [ ] 尝试将 `p.PA0` 替换为不属于 `TIM2_CH1` 的引脚（如 `p.PE13`），确认编译器在编译期拦截并读懂报错，看完还原
- [ ] 计算题：若 C HAL 配置 `Prescaler = 639`、`Period = 1999`、比较值 `500`，定时器时钟 64 MHz，求输出 PWM 频率与占空比
- [ ] `cargo clippy --bin task13` 零警告，`cargo fmt` 已执行

---

## 参考提示

- 呼吸灯肉眼感觉“低亮度变化快、高亮度变化慢”属于正常现象，源于人眼对光强的非线性（近似对数）感知特性。
- `Default::default()` 在 `SimplePwm::new` 最后一个参数中表示使用默认计数模式（边沿对齐向上计数）。
