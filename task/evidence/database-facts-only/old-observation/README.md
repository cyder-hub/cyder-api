# 任务 3：旧实现有限观测基线

提交基线 `aee3b4bc79526bf93b5c23541811afffcbd08807`；2026-10-12 本地 debug/test 构建。这里保留旧 epoch-3 统计实现、旧终态 Store、旧服务查询缓存和前端轮询。测量直接调用仓储，绕过服务结果缓存。尚未切换为事实直查。

复用任务 1 的 `operations_statistics/install_21+native4200`：8 个请求、两个 native 成本组件、实际钱包扣款 140 picos。同一夹具包含 1970 年的历史记录和 2026 年的业务记录，因此使用 `[10,11)` 与 `[1790128799990,1790135999991)` 两个符合原有查询跨度限制的范围；两者合计覆盖全部 8 条事实。每个范围分别测 REQUEST 与 COMPONENT，按关闭／开启观测交替运行各三次，共 24 个样本。第一次只表示夹具与 source 准备后的第一次仓储调用，不是 OS 冷缓存；其余为同进程重复调用。

先在这个隔离夹具中重建并摄取旧统计派生数据；不生成 USD、不补写历史、不改变 85 张保留表的任何值。每次结果均与任务 1 的冻结领域 oracle 完全比较，开启／关闭观测后的整个仓储快照完全相同；所有读取前后再次比较 85 张保留表的全部值。

| 实际测量 | SQLite | PostgreSQL 17 |
| --- | --- | --- |
| 业务范围 REQUEST SQL 数／事务开始事件 | 47／11 | 42／9 |
| 业务范围 COMPONENT SQL 数／事务开始事件 | 35／7 | 36／7 |
| 业务范围 REQUEST 关闭／开启观测耗时，中位数 µs | 10680／10927 | 27340／27251 |
| 业务范围 COMPONENT 关闭／开启观测耗时，中位数 µs | 9803／9756 | 37953／45423 |
| native 终态写入 SQL 数／事务开始／提交／回滚 | 28／1／1／0 | 29／1／1／0 |
| native 写入 SQL 经过时间 µs | 20187 | 16018 |
| 全测试进程 RSS，读取前／后 KiB | 46188／47016 | 32844／32844 |

原始逐次计时、排队／取连接／SQL／阶段计数、事务事件和真实写入差分见 [sqlite.json](sqlite.json) 与 [postgres17.json](postgres17.json)。SQL 计数包含事务控制语句；事务事件包含嵌套 savepoint，不能解释成多次独立业务提交。取连接时间包括池验证，池验证 SQL 不计入业务 SQL。SQL 时间是驱动经过时间，包含可能的等待／行解码，不是 DB CPU；阶段可以重叠，不能相加作为总耗时。快照中的阶段顺序是 Admission、Decode、Aggregate、Sort、Serialize、SourceAssembly；count=0 表示未设置该阶段探针，不是测得零成本。

终态差分列出 16 张实际变化的表及其前后行数。钱包余额更新的净增行数为 0，同时标记值变化；新成本、usage、扣款及旧摄取标记均如实记录。差分不是驱动 affected rows，也不是扫描行数。进程 RSS／VmHWM 包含整个夹具、bootstrap 和测试支持，不能当成单次查询堆内存。源码探针采用固定阶段数组和每个在途 DB 操作一个数值快照；这些有限测试 capture 在测试内使用，不是生产的无界结果缓存。

这些有限样本有调度和并行编译噪声，仅用于 C4 相同夹具的可复查对照，不据此承诺生产收益或容量。百万规模、上一阶段容量矩阵与全仓 ignored sweep 为 `SKIPPED_NOT_REQUIRED`。

可复现命令（AI 执行时按仓库约定加外层 rtk）：

```sh
CYDER_FACTS_OBSERVATION_OUTPUT=task/evidence/database-facts-only/old-observation cargo test --locked -p cyder-database --test facts_only_baseline sqlite_ -- --nocapture
CYDER_TEST_POSTGRES_URL='<guarded loopback PostgreSQL 17 cyder_facts_only_baseline_test URL>' CYDER_FACTS_OBSERVATION_OUTPUT=task/evidence/database-facts-only/old-observation cargo test --locked -p cyder-database --test facts_only_baseline postgres17_finite_facts_catalog_and_money_baseline -- --ignored --nocapture
```

这里只设置观测输出变量；不设置任务 1 的 baseline 输出变量，避免覆盖原始结构／事实摘要。PG 用例验证 loopback、PostgreSQL 17、专用数据库名和用户后才重置隔离 public schema。

实际专项验证：DB 观测 SQLite 6 passed（0.77s）、明确选定 PG 1 passed（0.40s）；SQLite／PG 有限基线各 1 passed（3.88s／13.05s）；HTTP／日志／真实 Writer／缓存传播 17 passed、6 ignored（1.46s）。随后追加受控 Runtime 超期及关闭准入案例、实际 JSON 字节序列化阶段和完整受影响回归；其最终结果在任务文档单独记录。

复验发现的活动文件大小双重读取竞态已修正：prune 使用同一次目录扫描的活动文件长度加未落盘差额，避免异步写入在两次 metadata 读取之间完成导致少算总空间。轮转／空间／年龄专项已经重新通过。测试夹具旧投影未重建的问题通过有限派生重建解决，未更改生产业务读取或历史事实。
