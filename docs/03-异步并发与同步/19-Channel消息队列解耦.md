# Task 19：`Channel`——基于消息队列的任务解耦

> 前几节（Task 15–18）的多个任务彼此独立，互不通信。但在真实固件中，采集输入的任务（按键任务）需要通知执行输出的任务（灯光或电机任务）。受限于外设独占所有权，两个任务不能同时持有同一引脚——正确解法是**硬件只归单一任务所有，其余任务通过消息队列（`Channel`）向它发命令**（同步原语全景与共享模式见 [Task 20.1](20.1-选读-embassy-sync全景与外设共享.md) 选读）。

## 学习目标

- 理解“单任务独占硬件 + 消息驱动”的嵌入式并发架构
- 掌握 `embassy_sync::channel::Channel` 的定长先进先出队列语义
- 理解 `static` 在任务间通信中的唯一正当用途，以及 `Sender` / `Receiver` 单向端点的类型隔离
- 理解背压（Backpressure）现象：队列满时发送方等待的权衡
- 对比 Embassy `Channel` 与 FreeRTOS `xQueue` 的异同

---

## 核心概念

### 1. 硬件独占 + 消息驱动架构

```mermaid
flowchart LR
    BTN["button_task (独占 PA15)"] -->|Channel: Command| LEDT["led_task (独占 PA0)"]
    LEDT --> LED["外接 LED 1"]
```

### 2. `Channel` 的工作语义

`Channel<MutexType, T, N>` 是一个编译期固定容量为 `N`、存放强类型消息 `T` 的先进先出（FIFO）队列：

```mermaid
flowchart LR
    S["sender.send().await"] --> Q["FIFO 定长队列: [ A | B | 空 | 空 ]"]
    Q --> R["receiver.receive().await"]
```

| 操作 | 队列有空位 / 有消息 | 队列满 / 队列空 |
|:--|:--|:--|
| `sender.send(msg).await` | 入队后立即返回 | **异步挂起等待**，直到接收方腾出空位 |
| `receiver.receive().await` | 取出队首消息并立即返回 | **异步挂起等待**，直到有新消息入队 |

### 3. `static` 与单向端点分离

- 通道需要同时被多个生命周期为 `'static` 的任务访问，因此必须声明为顶层 `static`（本课程严格约定：`static` 仅用于存放线程安全的任务间通信原语或外设静态缓冲区，不用于普通业务全局变量）。
- `COMMANDS.sender()` 返回只能发送的 `Sender`，`COMMANDS.receiver()` 返回只能接收的 `Receiver`。数据流向直接写在任务的函数签名上，反向误操作在编译期即被阻止。

---

## 硬件连接

与 Task 17 一致：外接 LED 1 接 `P11` `PA0`，按键使用板载 `SW1`（`PA15`）。

---

## 动手实践

在 `template/src/bin/` 下新建 `task19.rs`，补全其中的 `TODO`：

```rust
// ── 模板样板 ──────────────────────────────────────────────
#![no_std]
#![no_main]

use defmt::{Format, info};
use embassy_executor::Spawner;
use embassy_stm32::exti::{self, ExtiInput};
use embassy_stm32::gpio::{Level, Output, Pull, Speed};
use embassy_stm32::mode::Async;
use embassy_stm32::{bind_interrupts, interrupt};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_time::{Duration, Timer};
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    EXTI15_10 => exti::InterruptHandler<interrupt::typelevel::EXTI15_10>;
});

// 1. 强类型命令定义
#[derive(Format, Clone, Copy)]
enum Command {
    Toggle,
    Blink { times: u32 },
}

// 2. 静态通道声明与类型别名
const CAPACITY: usize = 4;

// CriticalSectionRawMutex 为框架样板：通过临界区保证通道内部队列修改的原子性
type CommandChannel = Channel<CriticalSectionRawMutex, Command, CAPACITY>;
type CommandSender = Sender<'static, CriticalSectionRawMutex, Command, CAPACITY>;
type CommandReceiver = Receiver<'static, CriticalSectionRawMutex, Command, CAPACITY>;

static COMMANDS: CommandChannel = Channel::new();

const DEBOUNCE: Duration = Duration::from_millis(20);

// 3. 发送方任务：独占按键，仅持有只写发送端
#[embassy_executor::task]
async fn button_task(mut button: ExtiInput<'static, Async>, commands: CommandSender) {
    let mut presses: u32 = 0;
    loop {
        button.wait_for_low().await;
        Timer::after(DEBOUNCE).await;
        if button.is_high() {
            continue;
        }

        presses += 1;
        // 每第 3 次按键发送 Blink，其余发送 Toggle
        let command = if presses.is_multiple_of(3) {
            Command::Blink { times: 3 }
        } else {
            Command::Toggle
        };
        info!("发送 {}", command);
        // TODO: 将 command 异步送入通道（提示: commands.send(...).await）

        button.wait_for_high().await;
        Timer::after(DEBOUNCE).await;
    }
}

// 4. 接收方任务：独占 LED，仅持有只读接收端
#[embassy_executor::task]
async fn led_task(mut led: Output<'static>, commands: CommandReceiver) {
    loop {
        // TODO: 从通道接收一条命令（提示: commands.receive().await）

        // TODO: 打印 info!("收到 {}", command)，并用 match 分发执行：
        //       Command::Toggle          -> 翻转 led
        //       Command::Blink { times } -> 闪烁 times 次（每次亮 150 ms、灭 150 ms）
    }
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let p = embassy_stm32::init(Default::default());

    let button = ExtiInput::new(p.PA15, p.EXTI15, Pull::Up, Irqs);
    let led = Output::new(p.PA0, Level::Low, Speed::Low);

    // 装配阶段：移交各任务所需外设与对应通道端点
    spawner.spawn(button_task(button, COMMANDS.sender()).unwrap());
    spawner.spawn(led_task(led, COMMANDS.receiver()).unwrap());
}
```

运行 `cargo run --bin task19` 验证基础交互。

### 队列缓冲与背压（满队阻塞）实验

1. **缓冲不丢消息**：按第 3 次触发 `Blink` 后，趁 LED 正在闪烁的约 1 秒内快速再按 2 次 `SW1`。观察日志：两条 `发送` 立即打出，待闪烁完毕后两条 `收到` 按原顺序依次执行，**一条未丢**。
2. **满队背压现象**：将 `CAPACITY` 临时改为 `1`，并将 `Blink` 次数改为 `10`（延长处理耗时）。触发闪烁后快速连按 3 次，观察第 1 条入队后，第 2 条打印 `发送` 却卡在 `send().await`——在此期间按键任务被阻塞，后续按键失去响应，直至 `led_task` 消费腾出槽位。实验完毕后还原。
3. **端点权限验证**：在 `button_task` 中尝试调用 `commands.receive().await;`，运行 `cargo build --bin task19` 确认编译器拒绝，看完删除。

---

## 工程原理与对照

### 通用并发设计原则

- `Channel` 的契约是**保序且不丢消息**，代价是消费者跟不上时会通过背压拖慢生产者。
- 队列满时系统只有两种设计选择：阻塞生产者（`Channel::send`），或明确丢弃旧/新数据（下一节的 `Signal`）。必须有意选择其一，绝不能靠巧合决定。

### ST HAL / FreeRTOS (C) 对照

裸机下通常只有单一全局标志变量（无法排队计数）；在 FreeRTOS 中则使用消息队列 `QueueHandle_t`：

```c
typedef enum { CMD_TOGGLE, CMD_BLINK } CommandKind;
typedef struct { CommandKind kind; uint32_t times; } Command;

QueueHandle_t commands = xQueueCreate(4, sizeof(Command)); // 运行时堆分配，可能返回 NULL

// 发送方
Command cmd = { CMD_TOGGLE, 0 };
xQueueSend(commands, &cmd, portMAX_DELAY);

// 接收方
Command received;
xQueueReceive(commands, &received, portMAX_DELAY);
switch (received.kind) { case CMD_TOGGLE: ...; case CMD_BLINK: ...; }
```

| FreeRTOS (C) | 本课程（Embassy） | 说明 |
|:--|:--|:--|
| `xQueueCreate(4, sizeof(Command))` | `static COMMANDS: Channel<..., Command, 4>` | 编译期静态确定容量与类型，无运行时分配失败 |
| `xQueueSend(..., portMAX_DELAY)` | `commands.send(cmd).await` | 若需超时可组合 `select` / `with_timeout` |
| 全局句柄读写权限不分离 | `Sender` / `Receiver` 编译期分离 | 架构数据流向清晰可读 |
| 队列按裸字节大小拷贝，传错指针类型不报错 | 泛型参数静态绑定消息类型 `Command` | 收发双方类型由编译器强校验 |
| 结构体中 `CMD_TOGGLE` 仍被迫携带无意义的 `times` | 带数据的 `enum` | 仅对应变体携带所需负载，无冗余无效字段 |

---

## 验收清单

- [ ] 第 1、2 次按键翻转 LED，第 3 次快闪 3 下，日志顺序正确
- [ ] 完成缓冲排队实验、`CAPACITY = 1` 满队背压实验与 `button_task` 误调 `receive` 编译拦截实验
- [ ] 扩展练习：将 Task 18 的 `next_press` 整合进来，为 `Command` 新增 `Off` 变体并在长按时发送，观察编译器提示需要补全的分支
- [ ] 思考题：为什么不把 `led` 直接做成全局可变变量供多个任务共享操作？
- [ ] `cargo clippy --bin task19` 零警告，`cargo fmt` 已执行

---

## 参考提示

- `u32::is_multiple_of(3)` 用于判断整除（Rust 1.87 起稳定）；等价于 `presses % 3 == 0`。
- `type Alias = LongType;` 仅创建类型别名，不产生新类型；由于容量是通道类型的一部分，`CAPACITY` 会出现在三个别名中。
- **Embassy 工程成品范式**：任务函数通过参数显式接收 `Sender` / `Receiver`（而非在任务体里直接读写全局 `COMMANDS`），既让数据流向一目了然，也方便把同一个任务模板实例化多份接入不同通道；若发送方不能容忍背压阻塞，可改用非阻塞的 `commands.try_send(cmd)` 并显式处理 `Err(TrySendError::Full(_))`。
