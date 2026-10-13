# 任务 2：性能日志存储验证

2026-10-12；任务 1 的事实／结构基线保持，未实施新 migration 或业务数据库修改。

实现位于 `server/src/config/performance_log.rs` 和
`server/src/service/performance_log/{event,storage,mod,tests}.rs`。
`ConfigSpec` 是 8 个字段的唯一生成来源，根配置示例已重新生成；部署示例显式展示同一
组默认值。没有新增环境字段覆盖、CLI、在线配置或数据库表。

普通事件只有枚举、UUID、整数及限定明细，无 SQL／绑定值、URL／查询文本、正文、
凭据或任意文字字段。JSON 编码本身受 16 KiB 写入上限保护；最多 24 条明细，超出记录
省略数。条数和 32 MiB 字节同时准入，满队列立即拒绝并计数。独立文件缓冲为 64 KiB，
因此 Writer 内的主要字节边界为队列 32 MiB 加文件缓冲 64 KiB，另有一条有界工作记录；
不声称这些数值覆盖程序其他组件的内存。

文件位于数据目录的 `logs/performance`。日志父目录／目录为 0700，文件为 0600。
一个持久 UUID 标识该目录所属实例，各次启动另有 boot UUID；每个新文件包含版本及
该 boot 的采集设置。大小和 UTC 日边界均可轮转；30 天与 1 GiB 的条件独立应用，
删除最旧已关闭、符合严格文件名规则的文件，保留正在写入文件和其他文件。
目录扫描不积累无界文件列表；统计磁盘占用时也计入活动文件尚未刷出的字节。
空闲 flush 不不断产生重复的损失事件：只有计数变化才追加损失说明。

队列丢失、字节上限、无效事件、关闭后拒绝及 I/O／强制关闭未确认数分别表达。
“flushed”是正常事件交给文件层 flush 的计数，控制记录另计；没有把它解释为 fsync
或断电保证。前一个 boot 的未落盘尾部仍标为未知，不能由当前进程证明零损失。
轮转先独立计入已成功的旧文件 flush；后续新文件打开失败时，把尚未追加的正常记录
计为未确认，避免既有成功与新失败互相掩盖。

服务由 AppState 持有，监督策略为 DEGRADABLE；增加 `performance_log_writer` 后，
本阶段 catalog 为 14 项。通知 owner 的映射显式跳过它，没有新增持久通知规则。
停止接收与状态转换线性化，重入关闭不覆盖 STOPPED。正常关闭处理完队列后 Join；
全局期限内无法完成则 abort，保留 JoinHandle 所属并报告 unfinished／未知损失。
在数据库及既有生产者结束后完成性能日志排空，允许记录已接受工作在退出中的完成。
产品运行时仍沿用 `shutdown_timeout(remaining_budget)`，不因未完成文件 I/O 增加期限。

以下为实际验证，不是生产吞吐或收益证明：

| 命令／范围 | 结果 |
| --- | --- |
| `cargo test --locked -p cyder-api --lib service::performance_log -- --nocapture` | 9 passed：真实 JSONL／限制／权限／无敏感字段、禁用无文件、满队列持久化损失、独立字节上限、目录错误降级、跨 boot 身份、UTC／大小／保留、真实 `/dev/full` ENOSPC、绝对期限 abort／Join 所属；最终计数小修正后的结果见主文档 |
| `cargo test --locked -p cyder-api --test config_cli` | 9 passed，包括默认／禁用／覆盖／零值／溢出／相互约束；目录快照不变，离线 checker 没有建立运行日志或启动服务 |
| `cargo test --locked -p cyder-api --lib` | 1560 passed、51 ignored，396.10s；包括新增配置 2 项、两实例 AppState 的独立 Writer／计数／排空、现有角色／通知／监督／代理／钱包与退出回归 |
| `cargo test --locked -p cyder-api --bin cyder-api` | 2 passed，包括受控阻塞任务不延长运行时退出 |
| `cargo test --locked -p cyder-api --test pre1_operations_runtime` | SQLite 1 passed，97.36s；原 PG case ignored，不作为本项 PG 证据。保持通知故障与实际代理、钱包、Evidence 隔离 |
| `cargo run --locked -p cyder-api --bin log_lint` | passed |
| `cargo fmt --all -- --check`、`git diff --check` | passed |
| `npm --prefix front run build` | passed；仅同步监督任务类型及测试 catalog 数量，已有大 chunk 提示保持 |

宽回归第一次发现 5 处旧字段／13 任务固定数断言，以及新测试误将异步 STARTING 当作
RUNNING。修复为当前 catalog 和正确的生命周期／每实例实际计数后，上述 1560 项通过。
同一轮检查还修正了关闭入口可在另一执行器已完成后覆盖 STOPPED 的竞争，并补了
重入关闭断言。它们没有削弱原金融、角色、通知或敏感内容断言。

当前阶段只交付存储所属；请求／SQL 的实际计时留给任务 3，前端采集／导出留给任务
4—6，物理结构变化留给任务 15，最终工作区／release／Docker 门禁留给 C4。
百万测试及容量矩阵为 `SKIPPED_NOT_REQUIRED`；尚未上线。
