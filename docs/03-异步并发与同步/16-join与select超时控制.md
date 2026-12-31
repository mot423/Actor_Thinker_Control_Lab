# Task 16：`join` 与 `select`——组合等待与超时控制

> 上一节的多个 task 彼此长期独立运行。但在**同一个任务内部**，我们经常需要同时推进两个异步操作：要么等两者**全部完成**再继续（`join`），要么谁先发生就以谁为准并取消另一个（`select`）。本节通过一个反应时间测试器掌握这两种异步组合原语。

## 学习目标

- 掌握 `join(a, b)` 的并发等待语义
- 掌握 `select(a, b)` 的竞速等待、自动取消与 `Either` 枚举匹配
- 掌握用 `select` + `Timer::after` 实现任意异步操作的超时控制
- 用 `enum` 精确区分“正常完成”、“抢跑”与“超时”，避免使用魔法返回值

---

## 核心概念

### `join` 与 `select` 对比

![join 与 select 并发语义对比](../assets/join-select.svg)

| 原语 | 完成条件 | 返回值 | 典型用途 |
|:--|:--|:--|:--|
| `join(a, b).await` | `a` 和 `b` 都完成 | 元组 `(a 的结果, b 的结果)` | 并行初始化两路外设、同步播放双路开场动画 |
| `select(a, b).await` | `a` 或 `b` 任意一个先完成 | `Either::First(a 结果)` 或 `Either::Second(b 结果)` | **超时控制**、同时监听按键与串口事件 |

### 自动取消与强类型结果

当 `select` 的胜出分支返回时，落败的另一个 Future 会被立即丢弃（drop）并停止轮询。在超时场景下，这意味着：
- 若在限时内按下按键，2 秒定时器立即作废，不会在之后错误触发；
- 若 2 秒超时先到，按键等待循环立即终止，不再继续后台轮询。

同时，返回结果采用 `enum Outcome { Early, Reacted(Duration), TooSlow }` 而非约定“0 ms 表示超时”——只有 `Reacted` 携带反应耗时，抢跑和超时状态根本无法取出时长。

---

## 硬件连接

- 外接 LED 1：`P11` `PA0`
- 外接 LED 2：`P11` `PA2`
- 按键：板载用户按键 `SW1`（`PA15`，低电平有效）

---

## 动手实践

在 `template/src/bin/` 下新建 `task16.rs`，实现一个带开场双灯动画的**反应时间测试器**（LED 1 亮起后尽快按下 `SW1`，终端报告耗时；超过 2 秒未按判定超时；亮灯前提前按住判定抢跑）：

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::{Format, info};
use embassy_executor::Spawner;
use embassy_futures::join::join;
use embassy_futures::select::{Either, select};
use embassy_stm32::gpio::{Input, Level, Output, Pull, Speed};
use embassy_time::{Duration, Instant, Timer};
use {defmt_rtt as _, panic_probe as _};

// ── 异步辅助函数 ──────────────────────────────────────────
const POLL: Duration = Duration::from_millis(5);
const LIMIT: Duration = Duration::from_secs(2);

async fn blink(led: &mut Output<'static>, times: u32, half_period: Duration) {
    for _ in 0..times * 2 {
        led.toggle();
        Timer::after(half_period).await;
    }
}

// 封装异步等待：函数返回即代表按键已按下
async fn wait_for_press(button: &Input<'static>) {
    while button.is_high() {
        Timer::after(POLL).await;
    }
}

// TODO: 编写 wait_for_release，等到按键松开（恢复高电平）后返回
async fn wait_for_release(button: &Input<'static>) {
}

#[derive(Format)]
enum Outcome {
    Early,
    Reacted(Duration),
    TooSlow,
}

async fn one_round(button: &Input<'static>, led: &mut Output<'static>) -> Outcome {
    if button.is_low() {
        return Outcome::Early;
    }

    led.set_high();
    let start = Instant::now();

    // 竞速等待：按键按下 vs 限时到达
    let outcome = match select(wait_for_press(button), Timer::after(LIMIT)).await {
        // TODO: Either::First(())  -> Outcome::Reacted(start.elapsed())
        // TODO: Either::Second(()) -> Outcome::TooSlow
    };

    led.set_low();
    outcome
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());

    let mut led1 = Output::new(p.PA0, Level::Low, Speed::Low);
    let mut led2 = Output::new(p.PA2, Level::Low, Speed::Low);
    let button = Input::new(p.PA15, Pull::Up);

    // 1. join：两颗灯并发播放开场动画，全部结束后继续
    let start = Instant::now();
    join(
        blink(&mut led1, 3, Duration::from_millis(300)),
        blink(&mut led2, 5, Duration::from_millis(100)),
    )
    .await;
    info!("开场动画完成，总用时 {} ms", start.elapsed().as_millis());

    // 2. select：反应时间测试主循环
    loop {
        wait_for_release(&button).await;
        Timer::after_secs(2).await;

        // TODO: 调用 one_round(&button, &mut led1).await 并用 match 处理三种结果：
        //       Early          -> info!("抢跑")
        //       Reacted(dur)   -> info!("反应时间 {} ms", dur.as_millis())
        //       TooSlow        -> info!("超时")
    }
}
```

运行前先口算开场动画的总耗时应为多少毫秒（1800 ms 还是 1000 ms？），再执行 `cargo run --bin task16` 验证。

---

## 工程原理与对照

### 通用异步工程原则

- “等待外部事件，但绝不无限期挂起（带超时保护）”是嵌入式防死锁的基本准则：串口等待、传感器应答、电机到位检测均需超时兜底。
- 超时取消后必须确保原等待操作真正停止，且返回类型必须显式区分“拿到有效值”与“超时”。

### ST HAL (C) 对照

ST HAL 的阻塞式外设接口普遍通过最后一个参数传入毫秒超时值，并依靠返回值区分状态：

```c
// 最多阻塞等待 2000 ms 接收 1 字节
HAL_StatusTypeDef status = HAL_UART_Receive(&huart1, &byte, 1, 2000);
if (status == HAL_OK)           { /* 正常收到 */ }
else if (status == HAL_TIMEOUT) { /* 超时 */ }
```

对于库未提供超时参数的自定义等待（如等待按键），C 代码通常手写带时间戳检查的忙等循环：

```c
uint32_t start = HAL_GetTick();
uint8_t timed_out = 0;
while (HAL_GPIO_ReadPin(GPIOA, GPIO_PIN_15) == GPIO_PIN_SET)
{
  if (HAL_GetTick() - start >= 2000) { timed_out = 1; break; }
}
uint32_t reaction_ms = HAL_GetTick() - start;
// 下游必须时刻记得先检查 timed_out，否则会误用无效的 reaction_ms
```

| ST HAL (C) | 本课程（Embassy） | 说明 |
|:--|:--|:--|
| 函数末尾的 `Timeout` 参数（或 `HAL_MAX_DELAY`） | `select(fut, Timer::after(...))` 或 `embassy_time::with_timeout` | 任意异步操作均可统一组合超时 |
| 返回 `HAL_OK`/`HAL_TIMEOUT` + 外部输出指针 | `Either::First(val)` / `Either::Second(())` | 结果值与成败状态绑定在同一枚举中 |
| 循环忙等期间 CPU 无法执行其他业务 | 等待期间自动让出 CPU 或进入睡眠 | 兼顾超时保护与低功耗/多任务并发 |

---

## 验收清单

- [ ] 开场双灯动画同时闪烁，日志报告总耗时约 1800 ms，与运行前预测一致
- [ ] 灯亮后按 `SW1` 准确打印反应毫秒数；超过 2 秒不按打印“超时”；提前按住打印“抢跑”
- [ ] 临时将开场动画的 `join` 改为 `select`，观察总耗时与灯的现象变化（应约为 1000 ms 且 LED 1 提前终止），验证后改回 `join`
- [ ] 临时删掉 `match select(...)` 中的一个分支，确认编译器穷尽检查拦截
- [ ] 思考题：开场双灯动画本节用了 `join`（单任务并发），Task 15.0 用了两个 `#[task]`（多任务并发）——什么场景该拆独立任务，什么场景更适合在单任务内用 `join`/`select`？（可对照 [Task 15.1](15.1-选读-Embassy架构与执行器.md) 第 5 节）
- [ ] 阅读题：在 C HAL 代码 `HAL_I2C_Master_Transmit(&hi2c2, addr, data, 2, 100)` 中，最后一个参数 `100` 代表什么含义？
- [ ] `cargo clippy --bin task16` 零警告，`cargo fmt` 已执行

---

## 参考提示

- 若需同时组合 3 个操作，可使用 `embassy_futures::join::join3` 与 `select::select3`（返回 `Either3`）。
- **Embassy 标准超时范式**：对于最常见的“给任意异步操作加超时”模式，`embassy_time::with_timeout(duration, fut).await` 提供了现成封装，直接返回 `Result<T, TimeoutError>`（配合 `?` 传播极其简洁）。
- **取消安全直觉**：`select` 会直接 `drop` 落败分支的 Future。纯等待类操作（如 `wait_for_press`、`Timer::after`）可安全取消；若某个异步函数内部维护了“读到一半的缓冲”（如串口攒半行），不要把它整个放进 `select`，而应把缓冲留在循环外只 `select` 单字节读取（第 07 章综合项目会实战）。
