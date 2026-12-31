# Task 31：独立看门狗（IWDG）与系统故障自恢复

> 真实机器人或工业设备部署后没有人守在旁边按复位键。如果某个任务因为逻辑死循环（忘了 `.await`）、外部总线异常卡死或强电磁干扰导致程序跑飞，系统如何自动自救？答案是单片机内置的最后一道硬件防线——**独立看门狗（Independent Watchdog，IWDG）**。本节零外接元件，利用 STM32H723 的 `IWDG1` 亲手演练“正常喂狗保活”与“故意卡死触发硬件自动复位”。

## 学习目标

- 理解独立看门狗（IWDG）的硬件原理：由独立低速 RC 时钟（32 kHz LSI）驱动，主时钟停振或 CPU 死机时仍能可靠复位芯片
- 掌握 `embassy_stm32::wdg::IndependentWatchdog` 的三步用法：`new`、`unleash`、`pet`
- 理解“为什么不能在中断或无关空闲任务里盲目喂狗”，掌握多任务心跳健康检查的喂狗纪律
- 区分看门狗复位与正常上电，在硬件层建立系统故障兜底意识

---

## 硬件原理

### 1. 独立看门狗如何工作？

IWDG 内部是一个由独立 **32 kHz 内部低速振荡器（LSI）** 驱动的 12 位递减计数器。一旦通过 `unleash()` 启动，软件**无法再关闭它**（除非芯片复位）：

![独立看门狗递减计数与超时复位](../assets/iwdg-counter.svg)

- **为何叫“独立”？** IWDG 不依赖主系统时钟（HSI/HSE/PLL），也不依赖 CPU 指令调度；哪怕 CPU 陷入永不 `.await` 的死循环，IWDG 照样倒数归零并强制重启单片机。
- **STM32H723 外设名**：片上实例名为 **`p.IWDG1`**，预分频 4–256、12 位重装载值（`0..=4095`），在 `32 kHz` LSI 下最长可配置约 **32 秒** 超时。

### 2. 喂狗的黄金纪律（反例警示）

- **反例（绝对禁止）**：在定时器中断里或者一个什么活都不干的独立空循环里盲目 `wdt.pet()`。哪怕核心控制任务早就死锁了，空循环还在照常喂狗，看门狗形同虚设！
- **正例**：只在**真正完成一轮关键业务循环**（或汇总确认全部核心任务都上报了近期心跳）之后再调用 `wdt.pet()`。

---

## 硬件连接

**零外接元件**：仅需 Type-C 供电与 DAPLink，使用板载 WS2812B 彩灯（`PA7`）与板载用户按键 `SW1`（`PA15`）。

---

## 动手实践

在 `template/src/bin/` 下新建 `task31.rs`。程序正常运行期间每 500 ms 喂狗一次，板载彩灯闪绿灯；一旦按下板载 `SW1`，故意模拟“协作式任务死循环（忘记 `.await`）”，观察 2 秒后硬件看门狗强制重启整块板子并重新亮起开机蓝灯！

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::{info, warn};
use emb_tasks::ws2812::{COLOR_BLUE, COLOR_GREEN, COLOR_RED, Ws2812};
use embassy_executor::Spawner;
use embassy_stm32::gpio::{Input, Pull};
use embassy_stm32::wdg::IndependentWatchdog;
use embassy_time::{Duration, Ticker, Timer};
use {defmt_rtt as _, panic_probe as _};

// 看门狗超时设为 2 秒（单位：微秒）
const WDT_TIMEOUT_US: u32 = 2_000_000;

// ── 核心逻辑 ──────────────────────────────────────────────
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());

    let mut led = Ws2812::new(p.SPI6, p.PA7);
    let button = Input::new(p.PA15, Pull::Up);

    // 启动指示：亮蓝灯 400 ms，直观分辨每一次“单片机刚重启”
    info!("=== 系统启动（若此前模拟卡死，说明 IWDG 复位生效） ===");
    led.set_color(COLOR_BLUE);
    Timer::after_millis(400).await;
    led.off();

    // 1. 构造并启动独立看门狗（注意外设名为 p.IWDG1，单位微秒）
    let mut wdt = IndependentWatchdog::new(p.IWDG1, WDT_TIMEOUT_US);
    wdt.unleash(); // 一旦释放，无法在软件层停止
    info!("IWDG1 已启动，超时 {} ms", WDT_TIMEOUT_US / 1000);

    let mut ticker = Ticker::every(Duration::from_millis(500));
    let mut round: u32 = 0;

    loop {
        ticker.next().await;
        round += 1;

        // 模拟故障：按住 SW1 进入永不 .await 的死循环，触发看门狗超时
        if button.is_low() {
            warn!("检测到 SW1 按下：模拟业务死循环卡死，停止喂狗...");
            led.set_color(COLOR_RED);
            #[allow(clippy::empty_loop)]
            loop {} // 故意卡死：协作式执行器与整个 CPU 均无法推进
        }

        // 正常业务周期完成：闪烁绿灯并喂狗
        led.set_color(COLOR_GREEN);
        Timer::after_millis(80).await;
        led.off();

        // TODO: 调用 wdt.pet() 刷新看门狗计数器，并打印当前第 round 轮喂狗日志
    }
}
```

运行 `cargo run --bin task31`：
1. 正常状态：板子启动先闪一次蓝灯，随后每 500 ms 闪一次绿灯并稳定打印喂狗日志，持续运行不重启。
2. 触发故障：按下板载 `SW1`，彩灯立刻变红、日志停在“模拟业务死循环卡死”；等待约 **2 秒**后，观察板子**自动重启**，彩灯重新亮起蓝灯并恢复正常绿灯运行！

> **调试提示**：由于 `probe-rs` 监控 RTT 时若发生芯片硬件复位，RTT 会话可能短暂重连或断开；即使终端日志暂停，肉眼观察板载 WS2812 从**红灯（卡死）→ 2 秒后蓝灯（重启）→ 绿灯（恢复）**即可 100% 确认 IWDG 复位生效。

---

## 外设全貌：借 CubeMX HAL 代码看透 STM32 看门狗（IWDG / WWDG）

STM32H723 内置两套看门狗：独立 `32 kHz` LSI 驱动的 **`IWDG1`**（防死机/主时钟停振），与 `PCLK1` 驱动的窗口看门狗 **`WWDG1`**（严控喂狗上下限时间窗，带提前唤醒中断 EWI 保存现场）。CubeMX `MX_IWDG1_Init()` 骨架如下：

```c
hiwdg1.Instance       = IWDG1;
hiwdg1.Init.Prescaler = IWDG_PRESCALER_64;     // 4..256 分频：32 kHz / 64 = 500 Hz
hiwdg1.Init.Reload    = 999;                   // 12 位（0..=4095）：(999+1)/500 Hz = 2.0 s
hiwdg1.Init.Window    = IWDG_WINDOW_DISABLE;   // 可选窗口上限（喂太早也会复位）
HAL_IWDG_Init(&hiwdg1);                        // 写 0xCCCC 立即启动；喂狗 HAL_IWDG_Refresh() 写 0xAAAA
```

### ① Embassy 直接对应

| HAL 外设 / 调用 | 硬件作用 | Embassy 写法 |
|:--|:--|:--|
| `IWDG1` 独立看门狗 | 32 kHz LSI 独立兜底（喂狗留 2–3 倍余量） | `IndependentWatchdog::new(p.IWDG1, timeout_us)` |
| 启动 / 刷新键值 | `0xCCCC` 不可逆启动 / `0xAAAA` 喂狗 | `wdt.unleash()` / `wdt.pet()` |
| `WWDG1` 窗口看门狗 | 同时限制喂太早与喂太晚 | `embassy_stm32::wdg::WindowWatchdog` |

### ② 类型系统与构造自动接管

- **自动算分频与重装载**：传入微秒 `timeout_us`，驱动自动算最小合法 `PR`/`RLR`（超过约 32.7 s 启动即 panic）；并将 `new` 与不可逆的 `unleash` 分离。

### ③ 被多任务协作思想升级

- **健康汇总喂狗**：取代单循环顺手喂狗，多任务固件中各核心任务经 `Channel`/`Signal` 报到，仅在全部关键任务均存活时才调用 `wdt.pet()`。

---

## 验收清单

- [ ] 不按按键时，板载彩灯先蓝灯启动，随后每 500 ms 绿灯稳定闪烁且不重启
- [ ] 按下 `SW1` 后彩灯变红卡死，约 2 秒后硬件看门狗自动重启单片机，蓝灯重新亮起并恢复绿灯闪烁
- [ ] 将 `WDT_TIMEOUT_US` 临时改为 `400_000`（400 ms，小于 500 ms 周期），烧录观察板子反复“蓝灯重启”的现象并解释原因，随后还原为 `2_000_000`
- [ ] 思考题：如果把 `wdt.pet()` 放进一个独立的 `watchdog_task`（里面只写 `loop { wdt.pet(); Timer::after_millis(500).await; }`），当 `sensor_task` 因为等待某个坏掉的外设永久卡在 `.await` 上时，看门狗能发现并复位吗？应该怎么设计多任务喂狗？
- [ ] `cargo clippy --bin task31` 零警告，`cargo fmt` 已执行

---

## 参考提示

- **多任务喂狗标准做法**：每个核心任务完成一轮工作后向看门狗监控任务发送一次心跳（如置位各自标志或经 `Channel` 报告）；监控任务仅在**全部核心任务都在周期内报到**时才调用 `wdt.pet()`，任一任务挂死即停止喂狗触发整机自恢复。
- `IndependentWatchdog::new` 传入的超时若超过 12 位计数器最大上限（约 32.7 s），内部会直接触发 panic 暴露配置错误。
