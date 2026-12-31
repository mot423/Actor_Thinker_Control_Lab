# Task 30：STM32H723 16 位 ADC、电位器调光与板载电源电压采集

> 第 02 章的数字输入只能分辨高低两种离散状态。但在机器人控制中，电池电压监测、温度传感与模拟旋钮都是连续变化的模拟量。本节使用 STM32H723 的 16 位高精度模数转换器（ADC1），先通过外接电位器实现无级调光，再直接读取 DM-MC-Board02 板载的 `100 kΩ / 10 kΩ` 分压电路监测真实主电源电压。

## 学习目标

- 理解 ADC 的核心概念：分辨率（位宽）、满量程与参考电压（`VREF+`）
- 掌握 STM32H723 `ADC1`（16 位）在 `embassy-stm32 0.6` 中的构造与采样方法
- 用独立新类型隔离“引脚采样电压（`Millivolts`）”与“分压还原后的电源总线电压（`BusMillivolts`）”
- 掌握软件多次采样均值滤波（及了解 STM32H7 硬件过采样）
- 理解 ADC 无法区分“真实 0 V”与“引脚悬空/断线”的物理局限
- 了解 STM32H723 `ADC1/2`（16 位）与 `ADC3`（12 位，内接 `VREFINT`）的架构差异

---

## 硬件原理

### 1. ADC 量化与换算公式

STM32H723 `ADC1` 默认 16 位分辨率，将 `0 ~ VREF+`（标称 3.3 V）均匀划分为 **65536 格**（`0..=65535`，每格步进约 **0.050 mV**）。读数本身无物理单位，仅代表占参考电压满刻度的比例：

$$V_{\text{pin}}(\text{mV}) = \frac{\text{raw} \times V_{\text{REF+}}(\text{mV})}{65535}$$

### 2. DM-MC-Board02 板载电源电压分压电路（`PC4`）

DM-MC-Board02 支持 `12–24 V`（6S 电池）经 XT30 接口供电。单片机引脚耐压上限为 `3.3 V`，因此板载设计了精密电阻分压网络将主电源 `VCC_IN` 缩小后接入 **`PC4`（`ADC1_INP4`）**：

```mermaid
flowchart LR
    VIN["VCC_IN (12–24 V)"] --> R86["R86: 100 kΩ (1%)"]
    R86 --> NODE["PC4 (ADC1_INP4)"]
    NODE --> R87["R87: 10 kΩ (1%)"] --> GND["GND"]
    NODE --> C53["C53: 100 nF 滤波电容"] --> GND
```

分压比换算（最高可安全测量约 $3.3\text{ V} \times 11 = 36.3\text{ V}$）：

$$V_{\text{PC4}} = V_{\text{IN}} \times \frac{R_{87}}{R_{86} + R_{87}} = \frac{V_{\text{IN}}}{11} \quad\Longrightarrow\quad V_{\text{IN}} = 11 \times V_{\text{PC4}}$$

### 3. 采样时间与信号源阻抗

ADC 内部通过一颗微小采样电容对输入引脚充电。外部信号源阻抗越高（例如电位器或 `100 kΩ` 级分压电阻），电容充满所需时间越长，因此需要配置较长的 `SampleTime`（如 `CYCLES64_5` 或 `CYCLES387_5`），否则采样值会偏低或串扰。

---

## 硬件连接

1. **外接 PWM LED 1**：保留接在 `P11` `PA0`（`TIM2_CH1`）。
2. **外接 10 kΩ 电位器**（拔掉此前接在 `PA2` 上的 LED 2）：

| 电位器引脚 | 连接位置 | 说明 |
|:--|:--|:--|
| 两端脚之一 | `3.3V`（来自 `24-pin` 扩展口 Pin 8 或调试器 3.3 V） | **严禁接 `P11` 的 `5V`**，防止损坏 ADC 引脚 |
| 另一端脚 | `P11` `GND` | 与开发板共地 |
| 中间滑动抽头 | `P11` **`PA2`**（`ADC1_INP14`） | 随旋转输出 0 ~ 3.3 V 连续电压 |

3. **板载电源电压监测（无需外接线）**：`PC4`（`ADC1_INP4`）已在 PCB 内部连好分压电路。仅插 Type-C 供电时 `VCC_IN` 无输入，读数约为 `0 mV`；若通过 XT30 接入 12–24 V 直流稳压电源或电池，即可实时测出供电电压。

---

## 动手实践

在 `template/src/bin/` 下新建 `task30.rs`，补全其中的 `TODO`：

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::{Format, info};
use embassy_executor::Spawner;
use embassy_stm32::adc::{Adc, SampleTime};
use embassy_stm32::gpio::OutputType;
use embassy_stm32::time::khz;
use embassy_stm32::timer::simple_pwm::{PwmPin, SimplePwm};
use embassy_time::{Duration, Ticker};
use {defmt_rtt as _, panic_probe as _};

// STM32H723 ADC1 默认 16 位分辨率
const FULL_SCALE: u32 = 65_535;
// DM-MC-Board02 板载 3.3V 参考电压标称值
const VREF_MV: Millivolts = Millivolts(3300);
// 板载电源分压比：(R86 100k + R87 10k) / R87 10k = 11
const VBAT_DIVIDER: u32 = 11;
const SAMPLES: u32 = 8;

// 区分引脚电压与外部总线电压，防止换算时漏乘或重复乘分压比
#[derive(Format, Clone, Copy)]
struct Millivolts(u32);

#[derive(Format, Clone, Copy)]
struct BusMillivolts(u32);

// TODO: 将 16 位原始读数换算为引脚毫伏值（注意先乘后除）
fn to_millivolts(raw: u16, vref: Millivolts) -> Millivolts {
}

// TODO: 将 PC4 引脚电压按 11 倍分压比还原为 XT30 总线电压
fn to_bus_voltage(pin_voltage: Millivolts) -> BusMillivolts {
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());

    // STM32H723 ADC1 初始化时会自动执行片上线性校准
    let mut adc = Adc::new(p.ADC1);
    let mut knob = p.PA2;  // 外接 10kΩ 电位器 (ADC1_INP14)
    let mut vbat = p.PC4;  // 板载电源分压采样 (ADC1_INP4)

    let pin = PwmPin::new(p.PA0, OutputType::PushPull);
    let mut pwm = SimplePwm::new(
        p.TIM2,
        Some(pin),
        None,
        None,
        None,
        khz(1),
        Default::default(),
    );
    let mut lamp = pwm.ch1();
    lamp.enable();

    let mut ticker = Ticker::every(Duration::from_millis(100));
    loop {
        ticker.next().await;

        // 1. 电位器多次采样取平均，平滑随机噪声
        let mut sum: u32 = 0;
        for _ in 0..SAMPLES {
            // TODO: 调用 adc.blocking_read(&mut knob, SampleTime::CYCLES64_5) 采样并累加到 sum
            // 提示: u32::from(...)
        }
        let Ok(knob_raw) = u16::try_from(sum / SAMPLES) else {
            continue;
        };
        let knob_mv = to_millivolts(knob_raw, VREF_MV);

        // 2. 读取板载 XT30 输入电压分压脚（100k 高阻分压网络建议使用更长采样时间）
        let vbat_raw = adc.blocking_read(&mut vbat, SampleTime::CYCLES387_5);
        let bus_mv = to_bus_voltage(to_millivolts(vbat_raw, VREF_MV));

        // TODO: 打印一行日志，包含 knob_raw、knob_mv 以及 bus_mv

        // 3. 按电位器比例无级调节 LED 1 亮度
        lamp.set_duty_cycle_fraction(u32::from(knob_raw), FULL_SCALE);
    }
}
```

运行 `cargo run --bin task30`，验证旋转电位器时读数覆盖 `0` ~ `65535` 附近、LED 1 亮度平滑变化，并观察 `bus_mv` 的读数（仅 Type-C 供电时约 0 mV；接入 XT30 电源时接近万用表实测电压）。

### 噪声滤波与断线悬空观察

1. **均值滤波对比**：保持电位器静止，记录 `SAMPLES = 8` 时的读数跳动幅度；将 `SAMPLES` 临时改为 `1` 再次观察跳动幅度，随后还原。
2. **悬空陷阱验证**：拔掉接入 `PA2` 的杜邦线让引脚悬空，观察日志读数；再将 `PA2` 接至 `GND` 观察读数。注意：**ADC 只能测电压，悬空时同样会吐出看似正常的数值，无法靠读数本身判断传感器是否断线**。

---

## 外设全貌：借 CubeMX HAL 代码看透 STM32H7 ADC

STM32H723 拥有 **`ADC1`/`ADC2`（16 位）** 与 **`ADC3`（12 位，内置约 1.216 V `VREFINT` 基准通道用于反推真实 `VDDA`）**。CubeMX `MX_ADC1_Init()` 骨架如下：

```c
hadc1.Instance                = ADC1;
hadc1.Init.Resolution         = ADC_RESOLUTION_16B;     // 16 / 14 / 12 / 10 / 8 位
hadc1.Init.ScanConvMode       = ADC_SCAN_DISABLE;       // 单通道 vs 多通道扫描（配 DMA）
hadc1.Init.ContinuousConvMode = DISABLE;                // 单次 / 连续 / 外部定时器 TRGO 触发
hadc1.Init.OversamplingMode   = DISABLE;                // 硬件过采样自动均值（Ratio=2..1024）
HAL_ADC_Init(&hadc1);
HAL_ADCEx_Calibration_Start(&hadc1, ADC_CALIB_OFFSET_LINEARITY, ADC_SINGLE_ENDED);

sConfig.Channel      = ADC_CHANNEL_14;                  // PA2=INP14, PC4=INP4；另支持模拟看门狗 AWD
sConfig.SamplingTime = ADC_SAMPLETIME_64CYCLES_5;       // 1.5 ~ 810.5 周期（高阻须拉长）
sConfig.SingleDiff   = ADC_SINGLE_ENDED;                // 单端对地 vs 差分输入对
HAL_ADC_ConfigChannel(&hadc1, &sConfig);
```

### ① Embassy 直接对应

| HAL 模式 / 配置 | 硬件用途 | Embassy 写法 |
|:--|:--|:--|
| 分辨率与硬件过采样 | 16 位高精度 / 硬件均值降噪 | `Adc::new` 或 `Adc::new_with_config(..., AdcConfig { resolution, averaging })` |
| 采样时间与通道 | 适配外接源阻抗、单端/差分 | `adc.blocking_read(&mut pin, SampleTime::CYCLES64_5)` |
| 单次轮询 vs 多通道 DMA | 低频单次 vs 高频连续扫描 | `blocking_read`（微秒级）vs 异步 DMA `adc.read(...)`（二期） |

### ② 类型系统自动接管

- **自动模拟态、线性自校准与通道切换**：`Adc::new` 自动完成 H7 线性校准；传引脚进 `blocking_read` 自动切模拟态并封装 `Start → Poll → GetValue → Stop` 四步。
- **物理量隔离**：用 `Millivolts` 与 `BusMillivolts` 新类型杜绝漏乘或重复乘 11 倍分压比。

### ③ 被异步与执行器吸收

- **定时采样与 DMA 回调**：定频采样直接由 `Ticker::every(...).next().await` 驱动，多通道高速采集由异步 `adc.read(...).await` 接管。

---

## 验收清单

- [ ] 旋转电位器时 `knob_raw` 覆盖 `0` 附近至 `65535` 附近，`knob_mv` 对应 `0 ~ 3300 mV`，LED 1 亮度平滑变化
- [ ] 完成 `SAMPLES = 8` 与 `SAMPLES = 1` 读数抖动幅度对比
- [ ] 完成 `PA2` 悬空与接地对比实验，能说明为何不能仅凭读数判断传感器是否脱落
- [ ] （若有 12–24 V 电源）接入 XT30 电源后，`bus_mv` 读数与电源设定值基本一致
- [ ] 计算题：参考电压 3.3 V 下，16 位 ADC 读数变化 1 对应多少毫伏？12 位 ADC 呢？
- [ ] 思考题：为什么本节要分别定义 `Millivolts` 和 `BusMillivolts` 两种类型，而不是都用 `Millivolts`？
- [ ] `cargo clippy --bin task30` 零警告，`cargo fmt` 已执行

---

## 参考提示

- 累加 8 次 16 位读数最大为 `65535 × 8 = 524_280`，必须累加到 `u32` 中避免 `u16` 溢出。
- 换算 `u32::from(raw) * vref.0 / FULL_SCALE` 中最大中间值 `65535 × 3300 = 216_265_500`，远小于 `u32::MAX`，安全无溢出。
- 选做尝试：查阅 `embassy_stm32::adc::{AdcConfig, Averaging}`，用 `Adc::new_with_config(p.ADC1, ...)` 开启硬件 8 倍过采样，与软件循环均值对比代码简洁度与抖动效果。
