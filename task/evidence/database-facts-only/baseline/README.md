# 任务 1：事实、消费者及迁移基线

基线提交：`aee3b4bc79526bf93b5c23541811afffcbd08807`。日期：2026-10-12。
这里记录替换前实现；不证明目标事实直查版本已完成，也不改变既有历史验收。

`source-inventory.json` 保存两库当前 Diesel Schema、全部 26 步 SQL 的 SHA256，以及
29 张待删表／3 张保留例外的源码引用路径。`sqlite.json`、`postgres17.json` 来自真实
隔离数据库，保存各自 catalog 的字段、索引、PK/FK/CHECK/UNIQUE、触发器／函数，
85 张保留表的全列排序摘要、行数、8 个半开时间区间／视图 oracle 输出和迁移注册。
SQLite 的 CHECK／UNIQUE 定义在原始建表 SQL，自动索引在建表约束中。
PG 的约束和索引分别列出。摘要按引擎本地编码计算，**不跨引擎比较 SHA256**；
后续在同一引擎、同一冻结夹具的升级前后比较。生成的凭据、账本 ID、时间等可能
随夹具重跑改变，因此存档不代替任务 15 在同一次迁移前后的逐表断言。
摘要只导出列名／行数／哈希，不导出凭据、Secret、正文或密文原值。

复现命令（从仓库根目录执行；Rust 测试自动将相对输出目录解释为仓库根目录）：

```sh
python3 scripts/database-facts-baseline.py --output task/evidence/database-facts-only/baseline/source-inventory.json
CYDER_FACTS_BASELINE_OUTPUT=task/evidence/database-facts-only/baseline cargo test --locked -p cyder-database --test facts_only_baseline sqlite_ -- --nocapture
CYDER_TEST_POSTGRES_URL=postgres://postgres:<test-password>@127.0.0.1:<port>/cyder_facts_only_baseline_test CYDER_FACTS_BASELINE_OUTPUT=task/evidence/database-facts-only/baseline cargo test --locked -p cyder-database --test facts_only_baseline postgres17_finite_facts_catalog_and_money_baseline -- --ignored --nocapture
```

测试要求 loopback PostgreSQL 17、数据库名恰为 `cyder_facts_only_baseline_test`、用户
`postgres`；守卫核对后仅重置该测试库。此次使用本机独立容器
`cyder-facts-only-pg17`，无生产数据挂载。其他 PG 测试各用自己规定的数据库名。
未执行百万测试、上一阶段容量矩阵或全仓 ignored sweep：`SKIPPED_NOT_REQUIRED`。

## 消费者到事实及派生依赖

路径中的 `statistics/`、`metrics/` 和 `query_v2` 指 `crates/database/src`；
对应服务位于 `server/src/service`。下表覆盖全部批准删除表。纯摄取和维护状态
随消费者切换退休，不为它们制造事实直查的状态替代品。

| 待删表 | 当前消费者／写入所属 | 后续真实事实来源或退休行为 |
| --- | --- | --- |
| metric_ingested_request_record | metrics reconciliation 幂等及 status/repair | 摄取状态退休；请求事实保持 |
| metric_request_rollup_minute | metrics/query、dashboard、usage、provider_runtime | request_record、execution/channel 冻结快照及终态时序 |
| metric_usage_rollup_minute | metrics/usage、dashboard、provider_runtime | usage_fact、usage_component、usage_quantity 与 token 观测 |
| metric_http_status_rollup_minute | metrics/provider_runtime HTTP status | request_record 和 request_execution_channel_snapshot 的已记录状态 |
| cost_analysis_request_projection | cost analysis 查询／reconciliation | cost_fact、request_record、cost_usd_fact（VALUATION） |
| cost_analysis_component_projection | cost analysis 分组／money 汇总 | cost_component、cost_line、cost_usd_component |
| cost_analysis_projection_state | cost analysis status／worker | 维护状态退休；真实缺失来自 Cost／USD 事实 |
| statistics_request_minute | statistics/read、self_home、self_usage | request_record、execution_component、冻结身份和时序 |
| statistics_request_day | 同上完整日及历史范围 | 同上，精确时间筛选及分桶 |
| statistics_usage_minute | statistics/read、self_home、self_usage | usage_fact、usage_component、usage_quantity |
| statistics_usage_day | 同上完整日及历史范围 | 同上，宽整数精确聚合 |
| statistics_money_minute | statistics/read、个人钱包统计 | Cost、Settlement、实际 credit_transaction、两种 USD |
| statistics_money_day | 同上完整日及历史范围 | 同上，币种／未知／覆盖独立解释 |
| statistics_self_minute | self_usage 趋势／模型分组 | 当前 User 所属 request_record、保留 Key 所有权及金融事实 |
| statistics_self_day | self_usage 历史／模型分组 | 同上，所有权不得绑定当前 Key 状态 |
| statistics_lifetime | statistics/recovery、累计读及概览 | 完整 User 范围请求／Usage／金融事实，不受单次跨度截断 |
| statistics_ingest_state | terminal marker、各 ingest、status／recovery、通知覆盖 | marker／摄取／水位退休；直接验证事实可用性 |
| statistics_rebuild_state | rebuild、status、通知投影观察 | 重建状态／维护 API 退休 |
| statistics_operations_key | operations_read scope／group／排序 | 冻结 Request／Component 身份、请求筛选和关联 |
| statistics_operations_request | operations_read、operations projection writer | request_record、请求参与及失败事实 |
| statistics_operations_usage | operations_read、operations projection writer | usage_fact／component 和请求去重 |
| statistics_operations_quantity | operations_read、operations projection writer | usage_quantity 的已知／未知语义 |
| statistics_operations_quality | operations_read、operations/quality 通知 | request_record 已记录时序及 primary output，纯领域质量算法 |
| statistics_operations_histogram | operations_read、operations/quality 通知 | 相同整数桶／定义版本／分位数，从真实时序构造 |
| statistics_operations_money | operations_read、个人／管理金额 | cost_fact/component、settlement、ledger、USD 两种事实 |
| statistics_operations_money_state | operations_read money mask、USD 重摄取 | 两种不可变 USD 事实及适用性，不造等待摄取状态 |
| statistics_projection_summary_control | projection_status、recovery、启动最终校验 | 摘要／水位退休，最终启动校验只查目标 Schema |
| statistics_projection_summary_shard | projection_status、recovery、终态及各 ingest | 摘要／触发维护退休，不恢复全局聚合副本 |
| cost_usd_backfill_run | query_v2 USD 补齐、cost analysis worker、维护 API／前端 | 历史补齐退休；新适用 USD 改为终态事务内冻结 |

`source-inventory.json.references` 是以上映射的逐表可复查源码路径，包含 Schema
定义和测试支持引用；后续生产依赖审计须区分当前运行路径、冻结历史 Schema 和历史
SQL，不能以关键字零匹配为借口删除历史证据。

保留例外：`credit_balance_projection` 是钱包当前状态，属于 Settlement／Ledger
事务及准入／钱包运行治理。`request_transform_segment_projection`、
`request_transform_issue_projection` 属于 Transform 诊断查询、历史关联和现有 UI；
本阶段保留现有机制，当前没有找到其生产插入路径，不能宣称已补齐 Transform 持久化。
记录／钱包／账本分页当前正确的直查保持；模型目录、Key、定价配置缓存仍归代理治理。

管理查询必须沿固定 admin/manager 矩阵授权；个人首页／统计／钱包／记录只绑定当前
会话 User。Group 成员 selector 不能拓宽为一般 User 数据读取。保存 Artifact 的读取
继续执行既有敏感读取屏障，性能元数据不新增 operation_audit 类型。

## 有限 oracle 与解释边界

冻结夹具使用既有 `operations_statistics/install_21`，再通过真实 V20 Store 写入请求
4200。已有 V17/V18/V19 历史、两组件、混合币种、缺少源值、冻结名称和拥有者均保留。
本次共 8 个请求；4200 的实际 `COST_DEBIT` 为 -140 picos，REQUEST 钱包 oracle 为
140 picos；COMPONENT 钱包不适用。请求参与去重、重叠组件分组、宽整数和未知状态
由现有 `families/filters/wide/late_usd/ownership` 有限合同测试独立断言。
8 个存档输出是 REQUEST／COMPONENT × 全范围／排除末端／仅末端／空范围，使用
`[start,end)`。oracle 读取冻结事实并调用纯领域贡献计算，未读取持久投影结果；
当前 source builder 的所有权命名仍是 `OperationsProjectionSource`，任务 10 迁移。
个人零额／工具覆盖和实际钱包账本、UTC 日边界／稳定分页的合同在对应测试目标验证。
旧 V2 USD 字节不变由 `usd_amount_kind_migration` 验证。

注册链连续 26 步。当前 `classify_versions` 识别全部连续长度，但生产
`require_supported_origin` 实际允许空库及 **16—26 步**；1—15 步属于旧分类中间态，
不宣称已支持从这些阶段直接启动。任务 15 对受支持前缀继续验证，并将第 27 步纳入
最终边界；历史 1—26 的金额／身份转换仍按原合同，不能误算为第 27 步的额外数据改写。

## 验证记录

- 静态 inventory：双库 114 表，批准删除 29 表，保留 85 表／最大 28 列，26 对 SQL；通过。
- `facts_only_baseline`：SQLite／PostgreSQL 17 各 1 项通过，真实 catalog／85 表摘要已保存。
- 四个既有目标的默认运行：52 项通过、36 项 ignored；ignored 项不作为 PG 通过证据。
- 明确选定 PG 管理 builder（17 子场景）、个人零额／工具覆盖、实际账本／UTC 日边界、旧 V2 USD 字节保留：各 1 项通过。结果见主任务文档；未运行其他 ignored 用例。
- `cargo fmt --all -- --check`：通过。
- 尚未采集生产耗时，也未切换事实直查；有限 SQL／事务和写入时间对照由任务 3 完成。
