# 数据库事实直查与性能观测执行任务文档

## 0. 执行控制台

| 字段 | 值 |
| --- | --- |
| 生成时间／最后更新／证据基线 | 2026-10-12／2026-10-13／2026-10-12 |
| 提交基线 | aee3b4bc79526bf93b5c23541811afffcbd08807 |
| 文档模式 | redesign-plan；以事实直查替换统计派生层，保留事实结构及明确例外 |
| 核心证据范围 | 双库 Schema／26 步迁移、统计读写、终态与 USD、数据库 Runtime、通知生命周期、前端查询与轮询、日志及部署入口 |
| 计划过期触发 | Schema 或迁移链变化；终态／USD／钱包合同变化；统计过滤或金额口径变化；通知状态机变化；登录权限／配置路径／监督与退出流程变化；用户更改本文决定 |
| 执行权限 | 可执行 |
| 待确认事项 | 无 |
| 当前状态 | 已完成 |
| 状态说明 | 任务1—18已顺序独立验证并完成，C1—C4完成；最终审计无未解决范围偏差，27步／85业务表／32 Feature，尚未上线 |
| 总体进度 | 100% |
| 当前检查点 | 无 |
| 下一检查点 | 无 |
| 任务量汇总 | S 0 / M 5 / L 13；共 18 项，总权重 49 |
| 上下文风险 | 高 |
| 下一步任务 | 无；生产部署及日志分析由用户后续进行 |

### 0.1 状态与维护口径

- 状态仅使用：未开始、进行中、部分完成、阻塞、已完成、不再执行。
- 任务量：S 为局部改动，M 为相邻模块，L 为跨模块或核心路径；进度权重 S=1、M=2、L=3。总体进度为各任务进度的加权平均并四舍五入；有原因记录的“不再执行”任务从分母排除。
- 当前检查点指正在执行或部分完成的检查点；没有正在执行的检查点时写“无”。下一检查点为第一个尚未完成且位于当前检查点之后的检查点。
- 每项完成后更新该项状态、进度、实际完成、验证、备注，以及控制台、检查点、更新记录。未执行的检查必须写“未运行”及原因。
- 任务编号稳定，新增任务追加，取消任务保留编号及原因。不得将批准前的额外数据库修改写成已经获准。

### 0.2 执行授权与范围控制

本文是独立执行依据，后续执行不依赖前序对话或生成文档的技能。本文优先于 task/database_opt.md 中与之冲突的候选及第 0 节早期范围；该文档和 task/pre1_03_opt_tasks.md 的历史验收证据保持原样。

| 用户执行指令 | 执行范围 |
| --- | --- |
| 完成任务 X | 检查前置条件后，仅执行 X |
| 完成 Cn | 顺序执行该检查点内未完成任务；更早依赖必须已满足 |
| 完成到 Cn | 从当前状态顺序完成至 Cn |
| 全部完成／一次性完成 | 顺序完成全部任务、规定验证、文档更新和最终审计 |

- 常规实现选择、测试修复、内部函数拆分、文档同步及已定义的最终审计直接推进，不为这些工作新增审批节点。
- **数据库变更仅限第 4.1 节的明确清单。** 额外增删表、字段、索引、约束、触发器、函数，改写既有事实或新增历史修复／清理，均须先给出具体 SQL／对象、数据影响和理由，取得用户审核许可后执行；不得先实施再补记。
- 发现基线漂移或清单外依赖，先核对实际差异。阻塞受影响任务，继续不依赖该决定的已授权工作；不得扩大 DROP CASCADE、重建事实表或删约束来绕过。
- 发布过程沿用旧 Docker 容器下线、新容器启动自动 migration；不新增专门的停机升级命令、人工 SQL 步骤或重复审批。
- 本文交付可上线版本及升级说明。生产发布状态单独如实记录，不以本地测试或文档完成冒充已上线。
- 不使用 just。文档列原生 Cargo／npm／Docker 命令；AI 执行时按仓库要求在外层使用 rtk，不将 rtk 写入产品脚本。
- 不自行启动并行子代理；本计划不依赖多代理执行。

### 0.3 全局构建与验证规则

- 所有任务结束时必须保持相关构建和核心测试通过；**不允许跨任务保留临时红态**。迁移、删除代码、DTO 和测试必须在所属任务内形成一致状态。
- C3 前允许尚未完成清理的旧表及旧写入暂时存在，仅用于连续迁移和对照；已切换的读取不得回退到旧投影，也不得增加产品双读开关。C3 后生产运行路径只保留目标实现。
- 修改 Rust 运行逻辑增加相应测试；金额／汇率／幂等必须有领域和数据库断言，不能只验证 HTTP JSON。
- 使用当前 TestDatabase、现有 AppState 和隔离实例夹具。SQLite 使用独立临时数据库；PG 使用现有命名保护的 loopback PostgreSQL 17 专用库，不访问或重置生产库。
- 先运行所属模块的针对性测试，再在 C4 运行工作区与前端完整门禁。门禁通过后，无新改动或疑点不重复跑相同测试。
- **百万数据测试及上一阶段容量矩阵：SKIPPED_NOT_REQUIRED。** 不执行全仓 --ignored，不通过扩大数据集追求容量认证；保留既有性能结果作为历史证据。
- 无 PG 环境时记录阻塞和缺失条件，不将忽略、零选中或未运行记为通过；配置日志验证和其他独立工作继续。
- 状态报告使用“任务／检查点／文档状态／实际证据／阻塞项／下一步”。最终审计发现的已授权范围内问题应修复；清单外数据库变更须审核。

### 0.4 全局禁止项

不引入查询缓存、共享查询结果、持久化统计汇总、物化视图、性能数据库表或导出任务表；不扩大到代理配置缓存重构；不恢复已退役的路由、重试、请求 bundle 等领域。不得假造完整覆盖、把未知金额填 0、把钱包估值当实际扣款、在读取时生成 USD、静默截断结果、记录 Secret／正文／完整 SQL 参数，或通过增加 64-column-tables 解决编译问题。

## 1. 背景、目标与范围

前序优化已完成，但投影、汇总及缓存的长期维护成本尚缺生产收益证据。本阶段建立事实直查版本，减少表及重复写入，提供持续持久化、可由管理员导出的性能日志。上线后由用户定期导出，后续再依据访问频率、耗时和资源消耗制定优化；不在本阶段预先恢复加速结构。

实施顺序为：轻量观测和有限旧实现基线 → 事实直查与口径验证 → 派生机制及表清理 → 正确性、资源边界和部署验证。

成功标准：

1. 已确认的统计、历史查询及通知评估从事实读取，金额、权限、冻结身份和质量口径正确。
2. 双库删除 29 张表、新增 3 个非唯一索引；保留表的结构不变。按当前基线剩余 85 张业务表，最大 28 列；移除 Diesel 64-column-tables，当前表最多 32 列。
3. 新请求适用的 USD 事实与终态、成本、结算同事务落库；无 USD 历史补齐机制。
4. 前端无业务数据自动轮询；显式刷新有 loading、禁用及防重入。
5. 前后端性能日志默认开启、持续落盘、有界轮转、故障可见，管理员设置可导出。
6. 支持正常 Docker 自动 migration；必跑验证有真实记录，具备上线及导出说明。

非目标：本阶段不合并事实表、不将事实装入 JSON 以压行、不优化所有事实层冗余、不恢复缺失的 Transform 持久化功能、不引入新的业务数据保留期限、不建立日志平台、不做百万容量认证、不提前承诺生产性能收益。

## 2. 决策摘要

| 项目 | 已确认裁定 |
| --- | --- |
| 事实与派生层 | 清理查询加速层；事实表非必要不变，结构变更仅按白名单 |
| 例外 | credit_balance_projection 属于钱包当前状态，保留；两张 Transform 投影保留现有读写机制与 UI |
| 缓存 | 删除统计及历史查询结果缓存，包括前端钱包历史页结果缓存；代理 Key、模型目录、定价配置缓存及其一致性保护保留 |
| 超时 | 交互式事实查询总预算内置 300 秒，YAML 显式值优先；后续降低程序默认值不覆盖显式配置 |
| 查询并发 | 保留全实例 2 个统计读取执行槽及有界等待；独立于被删除的缓存实现 |
| USD | 当次终态事务内生成适用的两类 USD；缺汇率或源金额时记录缺失，不拒绝本来允许的请求，不在以后重算 |
| 历史 USD | 用户确认已完成历史补齐；本阶段不新增历史扫描补写，也不覆盖既有 USD |
| 前端刷新 | 全前端业务轮询删除；首次加载、筛选／分页和保存后的必要更新保留，手动刷新防重复 |
| 性能存储 | JSONL 文件，不写业务数据库；UTC 事件时间、单调耗时、有限缓冲和可见丢失 |
| 导出入口 | 仅 admin 的设置页及服务端接口；不新增原先候选的 CLI 导出命令 |
| 告警收尾 | 退休任务及投影积压对应活跃事件关闭，未发送通知取消；历史可读 |
| 升级 | 保留原 26 步历史，追加成对迁移；不 rebase，不全量重建数据库 |
| 后续优化 | 生产日志分析后另行确定；任何清单外数据库变更先获用户审核许可 |
| 待确认事项 | 无 |

“无缓存”不包括数据库页缓存、连接池、预备语句、页面当前显示状态、分页游标、日志缓冲、临时导出文件或业务执行必需的实时状态。不得利用这些例外保存可重复复用的统计／历史查询结果。

## 3. 证据摘要

以下为 2026-10-12 的源码事实，非生产数据测量。

| 编号 | 证据入口 | 核对结论 |
| --- | --- | --- |
| E1 | crates/database/src/schema/sqlite.rs、postgres.rs；crates/database/Cargo.toml | 两套当前 Schema 各 114 表；已启用 64-column-tables。按批准清单静态排除 29 表后各 85 表、最大 28 列 |
| E2 | crates/database/src/bootstrap/mod.rs、bootstrap/statistics_summary.rs；migrations/sqlite_r102、postgres_r102 | 26 步连续迁移注册；启动外层事务处理迁移；当前最终校验依赖固定分片统计摘要 |
| E3 | crates/database/src/statistics/operations_read、self_home.rs、self_usage.rs、recovery.rs；server/src/service/metrics | 当前统计依赖投影、边缘事实与摄取状态；服务查询使用结果缓存 |
| E4 | server/src/service/metrics/query_cache.rs；crates/database/src/runtime/execution.rs、backend.rs、admission.rs；crates/database/src/config.rs | 统计层 3 秒为常量，执行槽 2；DB 默认排队 1 秒、操作期限 30 秒；PG statement_timeout 随操作期限设置。当前 Runtime 超期后继续持有并排空实际操作 |
| E5 | crates/database/src/terminal_v19.rs、terminal_v20.rs；server/src/service/request_evidence/writer/sink.rs；server/src/service/cost_analysis/mod.rs；crates/database/src/query_v2.rs | USD 当前由提交后通知生成，VALUATION／WALLET_DEBIT 分别提交；终态原事务尚不包含它们，不能只删除补齐代码 |
| E6 | crates/database/src/query_v2.rs 的 USD 与补齐方法；双库 r102_image_capability/up.sql | USD 缺失原因及金额类型已有表示；cost_usd_backfill_run 仅保存任务游标／进度 |
| E7 | server/src/service/operations/evaluation/coordinator.rs、owners.rs、events.rs；crates/database/src/operations/repository.rs、quality.rs；crates/domain/src/operations/rules.rs | 通知依赖质量投影；旧 owner 和 PendingProjection 被规则引用；现有关闭事件机制取消 PENDING／RETRY_PENDING 并维护 gate |
| E8 | server/src/logging.rs；crates/database/src/runtime/measurement.rs | 普通日志为 stdout；DB 精细观测仅测试支持，不能直接声称已有生产 JSONL |
| E9 | front/src/services/http.ts、authCoordination.ts、accountScope.ts；front/src/composables/statisticsQueryState.ts | 统一 HTTP 尚无生产计时上报；管理统计 5 秒轮询；身份校验与业务刷新须解耦 |
| E10 | front/src/pages/account-home、account-statistics、account-credit、account-model/SelfConnectionGuide.vue；pages/dashboard/components/DashboardFxRates.vue；pages/operations/operationsEventsState.ts | 个人端 60 秒、通知 15 秒等轮询；个人端会取消上轮长查询；钱包在前端缓存最多 20 页 |
| E11 | front/src/pages/settings/SettingsPage.vue；server/src/controller/management_permissions.rs；docs/operation-audit.md | 设置页可复用固定 SystemGovernance 权限；普通脱敏元数据读取不属于持久化敏感访问审计 |
| E12 | server/src/config/spec.rs、persistence.rs、report.rs；deploy/minimal/compose.yaml、deploy/full/compose.yaml；Dockerfile | 启动期 ConfigSpec／YAML；Docker 挂载整个 /data/cyder；新日志目录可直接持久化 |
| E13 | server/src/service/request_evidence/finalizer.rs；crates/database/src/query_v2.rs 及 Transform 读路径；docs/backend-architecture.md | 当前未找到两张 Transform 表的生产插入路径，不能认定完整诊断事实已持久化；本阶段不修复、不删例外 |
| E14 | crates/database/tests/pre1_operations_statistics.rs、pre1_operations_notifications.rs、usd_amount_kind_migration.rs；server/tests/pre1_operations_statistics_http.rs；front/tests/statistics-state.test.mjs | 可复用领域 oracle、双库隔离及前端状态测试；历史投影实现断言要与业务口径测试分开处理 |

索引依据：先前对当前迁移结果及有限 SQLite EXPLAIN 的核对发现，钱包时间查询及两类 FX 查找缺少合适索引；其结果不是生产收益证明。原候选 idx_cost_fact_created_request 服务于已取消的 USD 补齐扫描，已明确撤出，相关游标 SQL 优化不执行。

分析与实现之间的区别：表数、依赖及超时为源码事实；热点分布尚无生产证据；本文的直查、日志和清理范围为用户确认的设计决定。

## 4. 目标方案与实施边界

### 4.1 数据库变更白名单

#### 4.1.1 删除 29 张表

SQLite／PostgreSQL 使用相同逻辑清单。表内派生内容及补齐任务进度直接删除，不迁入其他表，不保留空壳。

| 类别 | 表名 |
| --- | --- |
| 旧 Metric，4 张 | metric_ingested_request_record；metric_request_rollup_minute；metric_usage_rollup_minute；metric_http_status_rollup_minute |
| 成本分析投影，3 张 | cost_analysis_request_projection；cost_analysis_component_projection；cost_analysis_projection_state |
| 常规统计，6 张 | statistics_request_minute；statistics_request_day；statistics_usage_minute；statistics_usage_day；statistics_money_minute；statistics_money_day |
| 个人统计，2 张 | statistics_self_minute；statistics_self_day |
| 累计统计，1 张 | statistics_lifetime |
| 摄取／重建，2 张 | statistics_ingest_state；statistics_rebuild_state |
| 运营统计，8 张 | statistics_operations_key；statistics_operations_request；statistics_operations_usage；statistics_operations_quantity；statistics_operations_quality；statistics_operations_histogram；statistics_operations_money；statistics_operations_money_state |
| 固定分片摘要，2 张 | statistics_projection_summary_control；statistics_projection_summary_shard |
| USD 补齐进度，1 张 | cost_usd_backfill_run |

附属 PK、FK、CHECK、UNIQUE 和索引随其所属删除表消失。不得连带删除保留表上的对象。

#### 4.1.2 删除已批准的摘要维护对象

两库各删除以下 9 个触发器；PG 同时删除对应的 9 个零参数函数。PG 函数名为完整触发器名再加 _fn，例如 trg_statistics_summary_marker_insert_fn()。

| 所属删除表 | 触发器 |
| --- | --- |
| statistics_ingest_state | trg_statistics_summary_marker_insert；trg_statistics_summary_marker_update；trg_statistics_summary_marker_delete |
| statistics_operations_money_state | trg_statistics_summary_money_insert；trg_statistics_summary_money_update；trg_statistics_summary_money_delete |
| statistics_rebuild_state | trg_statistics_summary_rebuild_insert；trg_statistics_summary_rebuild_update；trg_statistics_summary_rebuild_delete |

按实际依赖先删除触发器、对应函数及子表，再删除父表；使用明确对象名，不使用宽泛 CASCADE。

#### 4.1.3 新增且仅新增 3 个普通非唯一索引

~~~sql
CREATE INDEX idx_credit_transaction_account_time
    ON credit_transaction(credit_account_id, created_at, id);

CREATE INDEX idx_fx_fact_pair_time
    ON fx_rate_fact(base_currency, quote_currency, effective_at DESC, id DESC);

CREATE INDEX idx_fx_fact_effective_time
    ON fx_rate_fact(effective_at DESC, id DESC);
~~~

不删除保留表已有索引，不新增唯一约束，不追加模型／Provider 反向索引、Artifact 状态索引或相似请求时间索引。发现目标数据库存在同名异定义对象时停止该迁移并报告，不能用 IF NOT EXISTS 掩盖差异。

#### 4.1.4 明确保留与允许的数据写入变化

| 对象 | 边界 |
| --- | --- |
| 所有未列入删除清单的表 | 结构、字段、现有约束、触发器、函数及索引保持 |
| request_transform_segment_projection、request_transform_issue_projection | 保留，消费者／页面保持；功能找回属于下一阶段 |
| 请求、执行、Usage、Cost、Settlement、Ledger、诊断、敏感摘要、Artifact 元数据 | 历史内容与摘要不改写；Artifact 正文仍在 Local／S3 |
| credit_balance_projection、扣款幂等、准入及钱包运行状态 | 保留现有业务职责 |
| cost_usd_fact、cost_usd_component | 结构与历史内容保留；新请求适用的事实改为终态同事务生成，见 4.3 |
| operations_notification_settings | 不为退役规则直接重写用户配置；旧键可解码、读出，并在运行时判为已退休 |
| 退休告警收尾 | 仅按 4.7，通过现有事务更新 operations_event、追加 operations_event_stage、取消对应 operations_notification_outbox 未发项并同步 operations_notification_gate |
| operation_audit | 历史保留、旧操作枚举可读；停止产生已删除维护接口的新操作 |
| 其他保留数据 | 不增加清理、回填、重新定价、重新换汇或压缩合并 |

普通业务继续按原有领域规则产生新事实、推进钱包／会话／通知等状态，不因本清单禁止正常运行。清单授权的是本任务导致的结构及存量处理变化。

### 4.2 事实读取合同与资源边界

- 统一在数据库仓储层拥有事实读取、快照和聚合；服务层负责授权、输入规划、截止时间和响应。复用已有纯领域定义、桶规划、宽整数和质量直方图，不保留旧持久投影 writer。
- 全部相关消费者纳入：管理首页／运营统计／历史筛选／Provider runtime、个人首页／统计／钱包与记录、后台通知评估。已经直查的读取保持口径，删除无用的投影依赖和结果复用。
- User 所有权在筛选前绑定；管理固定权限先于查询。REQUEST／COMPONENT 归属、父请求去重、冻结模型／User／Key 名称、原币隔离、成本／估值／实际钱包扣款保持原定义。
- 当前周期、前周期、趋势、分组与覆盖使用一致读取快照；单次查询不混用多次提交后的不同事实。跨 HTTP 页面仍按原游标与时间锚点合同处理，不声称跨请求事务快照。
- 1,827 天是现有单次查询跨度上限，不是事实保留期限；最多 1,000 个展示点及既有分页／时区／DST 规则保持。累计、终身统计不得偷换为该查询跨度。
- 数据库完成筛选、关联、聚合和排序分页；领域需要逐事实解释时采用有界批次与精确归并。禁止直接将原“分钟边缘读取”放大成无界对象图扫描，禁止 N+1、全量明细驻留和无界分组 Map。
- 保持跨 SQLite／PG 的精确整数语义。未经溢出证明不能用 SQLite 整数 SUM 或浮点替代宽整数；金额、Token、计数和排序以可验证的精确值为准。
- 已知 0、未知、不适用、部分覆盖、缺少 USD 均明确表达。删除纯摄取／重建／投影水位状态，不伪造 BUILDING、LAGGING、READY 来模拟已退役机制。
- 结果缓存、TTL、失效、相同请求共享计算结果全部删除；仅保留独立并发准入及同一页面防重复点击。每次实际查询重新读取事实。
- 新增启动配置 query_read.timeout_seconds，默认 300 秒。缺省自动生效，显式 YAML 覆盖；接受正整数且对 Duration／截止时刻进行溢出校验，不能把原 DB 的 300 秒上限误用为该新字段不可调大的上限。
- 交互式统计及事实分析查询从准入开始共用绝对截止时间，包含执行槽等待、DB 排队／连接、SQL、聚合及响应构建。执行槽保持 2，等待沿用现有有界准入约束；容量耗尽明确返回忙。
- 相关读取按剩余预算贯通 Runtime 和 PG 事务内 statement／idle-in-transaction 期限，不能被默认 1 秒／30 秒再次截断；连接归还前恢复作用域，禁止全局抬高写入、代理、通知评估或退出期限。
- 保留 SQLite 锁等待、运行取消、数据库所有权和全局退出保护。取消 HTTP 不等于后台 SQL 已停止；实际后端结束前不得提前释放执行槽或丢弃连接所有者。超时／资源不足返回明确错误，不返回伪完整结果。
- 后台通知保留其独立短预算与有界推进机制，不借用交互查询 300 秒。慢请求阈值和执行截止时间彼此独立。

### 4.3 USD 改为当次原子事实

1. 对适用请求，在同一终态事务中写入 Cost、Settlement、实际 Ledger 及 USD fact/component；VALUATION 和 WALLET_DEBIT 保持各自归属，不能互相替代。
2. WALLET_DEBIT 只针对现有领域认可的实际扣款或已结算零额生成；不存在扣款资格的请求不得伪造钱包 USD。
3. 沿用 pricing_at、原币金额、换汇比例、舍入、缺失原因、覆盖及指纹语义；从已持久化 FX 事实解析，不在终态事务内调用外部汇率网络服务。
4. 在现有连接／事务中复用和抽取 USD 计算、FX 查找、写入函数；不得在事务内再次调用会申请新连接的 DatabaseRuntime 仓储入口。
5. 缺少适用汇率／源金额属于业务“未知”，写明确缺失状态，不伪造 0，也不改变实际钱包扣款规则。真正的持久化错误按现有终态事务失败／幂等重试处理，不允许提交半套新事实。
6. 幂等命中已提交终态时不重新换汇。保留旧 Evidence／Cost／USD 摘要解释，不修改历史版本约束或旧摘要内容。
7. 删除提交后 USD 生成、自动发现缺失、历史补齐、启动恢复、游标与进度、维护按钮及 API。以后新增汇率不重算已冻结记录。
8. 用户确认历史已处理；升级不自动扫描补写。读取遇到历史缺失仍报告真实状态，不能因为取消补齐就宣称历史全覆盖。

### 4.4 服务端性能日志

新增 server/src/service/performance_log/ 作为进程实例所属的日志写入与导出服务；该路径为计划新增。配置归 ConfigSpec，生命周期归现有 supervision／shutdown，不引入新的全局运行时。

| 参数／行为 | 程序默认值或固定边界 |
| --- | --- |
| performance_log.enabled | true |
| 保存目录 | 已解析数据目录下 logs/performance；release 默认 /data/cyder/logs/performance |
| performance_log.slow_request_ms | 1000 |
| performance_log.slow_database_ms | 200 |
| performance_log.rotate_size_mib | 64 |
| 时间轮转 | UTC 日边界 |
| performance_log.retention_days | 30 |
| performance_log.max_total_size_mib | 1024 |
| performance_log.queue_capacity | 4096 条 |
| performance_log.flush_interval_ms | 1000 |
| 普通调用 | 纳入观测的查询／后台评估每次一条紧凑摘要，不采样 |
| 慢调用、失败、超时 | 增加有限阶段明细和慢数据库操作标识 |
| 默认关闭时 | 不采集新性能事件；既有文件继续按授权导出 |

- 对单条事件、单次明细列表和内存缓冲设置字节／条目上限；超限以计数和截断标识表达，不生成无界 JSON。数值配置必须有溢出、相互约束及非法零值校验。
- 数据包括：格式／构建版本、实例与 boot 标识、UTC、关联 ID、路由模板或固定操作名、查询跨度和筛选种类、页大小、结果状态／行数、总耗时、排队／取连接／SQL 次数与耗时、聚合／解码／排序／序列化等阶段。
- 所有耗时使用单调时钟；说明包含关系及并行重叠，不能将各阶段直接相加冒充总耗时。返回行数不是扫描行数，驱动观察到的 SQL 耗时不是数据库纯 CPU。
- 请求摘要只计一次；调用者结束后仍继续的数据库操作使用关联的完成事件表达，不重复计为新请求。记录真实取消、超时、忙、失败类型。
- 数据库观测使用固定操作标识及事件计时，不输出 DebugQuery 的完整文本、绑定值、SQL 结果正文或原始错误文本。现有测试 measurement 不直接搬成生产日志格式化器。
- 普通运行日志继续使用 cyder_tools::log／现有事件封装；慢请求、写入失败和丢失输出精简、限频诊断，性能文件独立于全局 DEBUG。
- 按时间和总空间先触及的条件删除最旧已关闭文件，报告实际可用时间范围；不承诺必有 30 天完整记录。避免删除正在写入文件或与导出读取发生竞态。
- 有界异步写入，不能在业务请求里同步刷盘；队列满／磁盘错误不阻塞业务，计数丢失并报告。崩溃及尚未落盘数据的损失标为未知，不伪造零丢失。
- Writer 注册为 DEGRADABLE 所有者，进入既有停止接收、排空及全局退出期限；禁用、故障、关闭状态可观测。本阶段不新增该所有者的主动通知规则。
- 日志目录及临时文件使用服务账号的受限权限；只操作本服务日志文件。目录错误不能被误记成采集正常。
- config.example.yaml 从 ConfigSpec 生成；沿用启动期 YAML、5 个现有环境字段覆盖和数据路径规则。check config 不创建文件、不连数据库或启动 Worker。

### 4.5 前端采集与全站手动刷新

**移除所有前端业务轮询，包括 setInterval 和递归 setTimeout 形式。** 该用户要求优先于旧前端规范“不提供刷新按钮”的条款。

| 场景 | 目标行为 |
| --- | --- |
| 进入页面／打开详情 | 首次加载一次 |
| 显式刷新 | 立即 loading、禁用按钮，状态方法同时防重入；完成或失败后恢复 |
| 条件、分页及保存 | 保留用户操作触发的必要读取；新条件取消旧条件，旧响应不得覆盖新状态 |
| 标签页恢复可见／focus | 不自动重取业务数据；身份复核保持，复核同一账号不触发页面刷新 |
| 账号变化／退出／离开 | 取消在途请求，清理旧账号数据，保持权限边界 |
| 失败 | 展示错误并允许手动重试，不开启业务定时重试 |
| 本地计时 | 保留 TOTP／登录倒计时、提示消失、分析耗时显示和有界执行调度 |
| 性能上报 | 保留已确认的批量发送计时器，它不是业务查询轮询 |

清理入口包括 statisticsQueryState/useStatisticsQuery、SelfHomePage、SelfStatisticsPage/statisticsState、SelfCreditPage/creditState、SelfConnectionGuide/connectionGuideState、DashboardFxRates、OperationsEventsPage/operationsEventsState；FxUsdBackfillPanel 随功能删除。全仓复查同类入口，不局限于此列表。

- 每个原轮询数据区域有可达的刷新入口，优先复用页面动作区和现有 Button；详情在自身上下文内刷新。中文／英文 i18n、键盘与移动端保持。
- loading 必须覆盖已有数据时的刷新，不能只在首次空页面加载时生效。并发子请求全部结束后再结束该区域 loading；详情和列表不相互冒充完成。
- 钱包历史页只保留当前页和必要游标／cutoff，删除历史结果 Map；返回某页重新查询，保持 User 边界、分页锚点与金额语义。
- 统一 HTTP 层采集实际调用耗时、状态和关联 ID；认证恢复后的重发为不同 HTTP 调用，共享本次用户操作关联。关键页面另计数据处理及 DOM 更新完成耗时，不能冒充真实绘制或浏览器纯 CPU。
- 服务端对纳入观测的响应提供关联 ID；客户端无有效响应 ID 时仍记录本地失败，不能伪造服务端测量。
- 新增登录态保护的 POST /api/me/performance-events，允许三种身份上报自身测量。采用固定字段与操作／页面标识白名单、批次数／字节／频率限制及有界队列。
- 默认每 5 秒或累计 20 条发送；缓冲有界、失败不反复重试。账号变化清空，旧账号数据不附着新身份。上报端点及上报请求不纳入自身采集。
- 默认随服务端性能采集启用，前端仅接收必要的启用状态及阈值，不暴露全量 YAML；关闭后停止上报。
- 上传数据标为 CLIENT；后端采集标为 SERVER。正常样本与已知丢失计数一并保存；前端上报不能作为服务器真实执行证明。
- 不记录正文、凭据、原始 URL 参数、筛选文本或全量浏览器指纹；慢调用及失败在浏览器输出有限诊断。

### 4.6 管理员设置导出

新增接口：

| 接口 | 权限与合同 |
| --- | --- |
| GET /api/admin/performance-logs/status | SystemGovernance，仅 admin；采集状态、可用时间范围、磁盘占用、已知丢失及降级状态 |
| POST /api/admin/performance-logs/export | SystemGovernance，仅 admin；固定起止时间输入，返回 gzip 下载内容 |
| POST /api/me/performance-events | 已登录当前 User 的有限上报；不授予日志读取权限 |

新增 front/src/pages/settings/components/SettingsPerformanceLogsSection.vue 与相应服务／状态模块，路径均为计划新增；复用 SettingsPage 独立设置布局。

- 默认最近 7 天；支持 24 小时、7 天、30 天及自定义。时间区间使用明确时区输入并转换为 UTC 半开区间。
- 页面状态手动刷新；导出按钮显示准备／下载 loading 并防重复。manager／user 不显示入口，直接调用由服务端拒绝。
- 全实例同时 1 个导出；压缩文件硬上限 128 MiB。超限明确要求缩小范围，不能返回截断后冒充完整的压缩包。
- 使用单次请求所属的流式筛选与压缩，先写受限临时文件，生成成功后发送；不将全部日志或全部解压数据载入服务器内存。前端下载采用受限大小的文件传输并复用现有认证、账号失效及错误处理。
- 输出 .jsonl.gz，包含版本化导出说明、所选前后端原始事件及完成统计；注明请求范围、截取时刻、实际覆盖、各 boot 的采集设置、已知丢失与未知缺口。不得打包完整配置／Secret。
- 读取已经完整写出的记录，固定本次源文件／长度边界；忽略并报告未完成尾行，明确处理轮转／删除竞态。不中止正常采集。
- 响应按 gzip 文件下载，不借 Content-Encoding 让浏览器自动解压后却仍保存 .gz 名称；正确设置文件名、类型、长度与 no-store。
- 取消、错误、下载结束均清理临时文件；重启仅清理本模块自身遗留临时文件。临时文件和生成状态不进入业务数据库，不复用导出结果作为缓存。
- 鉴权沿用现有机制；导出内容只从日志文件读取，不查询业务统计。脱敏性能元数据属于普通运行读取，记录普通导出操作日志，不新增持久化审计类型／表。
- 设置页不编辑启动配置；不新增 CLI 导出命令或日志管理平台。

### 4.7 后台任务与退休告警

移除 MetricsReconciliation、CostAnalysisReconciliation 的运行任务及专用重建／摄取／状态代码；保留具有真实职责的 Evidence post-commit、钱包同步、FX 更新、通知评估／投递等任务。Prometheus 仍只反映当前进程，不从日志或数据库回放。

停止评估以下精确事件键：

- OwnerFailure／PersistentBacklog × MetricsReconciliation。
- OwnerFailure／PersistentBacklog × CostAnalysisReconciliation。
- CostCompleteness × PendingProjection。

对这些键的 ACTIVE 事件调用现有 close_by_configuration，转为 CLOSED_BY_CONFIGURATION 并追加阶段；现有事务将 PENDING／RETRY_PENDING 通知置 CANCELLED 并同步 gate。已进入 DISPATCHING 的任务保持实际结果／未知结果及租约恢复语义，不能倒填成未发送。

历史枚举及历史审计继续解码、展示；运行选择器不允许新增或重新启用这些范围。既有配置保留可读，在有效规则计算中判为退休；编辑其他规则不得因此清空旧配置或令整个配置校验失败。新版本的投递准入必须识别退休范围，避免收尾尚未遍历完成时发送旧积压。

通知质量、成本完整性及其他统计需求改为从事实计算，保持原规则阈值、整数直方图、分位数和业务窗口。原投影 BUILDING／待摄取状态不再制造告警；真实数据不可用、缺价格／Usage／FX 等仍表达。保留有界读取与调度，不增加持久化观察结果缓存。

### 4.8 接口、配置及兼容边界

删除以下接口、专属 DTO、权限映射、OpenAPI 和前端调用；不保留固定成功的空壳：

| 方法 | 路径 |
| --- | --- |
| GET | /api/admin/metrics/ingest/status |
| POST | /api/admin/metrics/reconciliation/preview |
| POST | /api/admin/metrics/reconciliation/run |
| POST | /api/admin/metrics/reconciliation/repair |
| GET | /api/admin/cost-analysis/status |
| POST | /api/admin/cost-analysis/reconciliation/run |
| GET、POST | /api/admin/cost-analysis/usd-backfill |

成本维护组件、设置中的投影状态、汇率页 USD 补齐区和失去用途的菜单／路由一并清理；保留真实成本／钱包展示，不把已删除接口替换成新的通用维护控制台。

派生写入专用的 run_projection_db、SQLite NORMAL projection_pool 及其初始化／排空分支随消费者退休；保留事实、金融和审计写入的原持久性等级，不将它们转入 NORMAL 路径。历史迁移和独立验证夹具不依赖已退休的生产池来恢复旧运行机制。

移除 metrics 下 enabled、rollup_bucket_seconds、ingest_batch_size、reconciliation_batch_size、request_record_query_fallback_enabled 以及全部 reconciliation_worker_* 专属配置；保留仍有业务用途的 provider_runtime_default_window_seconds。cost_analysis 下三项 reconciliation 配置及空配置对象退休，仍使用的时区工具保留。ConfigSpec、校验、报告、示例和部署样例同步，不留下无效开关。旧键按现有已退休字段规则报告，升级说明列出具体 YAML 删除项；不新增环境覆盖层或热更新控制面。

其他统计／记录／钱包接口维持功能，DTO 仅清理纯投影维护元数据并同步前后端。实际故障、覆盖、关联关系、历史审计与两张 Transform 例外消费者不能随名称匹配一并删除。

### 4.9 迁移、保留与升级

- 新增一对有序 migration，接在当前第 26 步之后；历史 SQL、注册版本及旧数据解释保持。目标共 27 步；升级前核对实际连续链。
- 新建空库与原链任一受支持连续前缀均能到达目标。调整 bootstrap 分类及最终校验：第 26 步的历史逻辑在历史阶段完成，最终第 27 步不再查已删除摘要表。
- 26→27 的事实保持必须逐表验证；从更早前缀升级时，历史 1—26 步依各自既有合同验证，不将旧迁移原有的版本转换误认为新迁移应再次执行的修复。
- 全部迁移仍位于启动外层事务，失败不留半删结构或错误注册；正常监听在成功迁移后开始。
- 当前 Schema／模型／测试依赖和 32 列 Feature 同步；历史迁移中的超宽表是历史中间态，不因保存迁移就重新启用 64 Feature。测试使用的 source_sqlite/source_postgres 依其冻结历史职责维护，不能误当当前 Schema 重写。
- 所有事实历史保留，不新增保留期限。通知原有终态投递／尝试 30 天、终态事件 90 天及活动／未完成保护继续；操作审计不套用日志 30 天清理。
- 日志的 30 天／1 GiB 仅属于性能文件；1,827 天仅属于单次统计查询跨度。
- 不在 migration 自动补齐 USD、不重建派生汇总、不为了初始化统计重放历史事实。
- 删除后的旧镜像不能直接读取新 Schema；回退说明使用升级前数据库副本与匹配旧镜像，不能提供伪造数据的 down migration。本文不授权操作生产备份或恢复。
- 交付 Docker 正常升级步骤、配置差异、日志持久化及导出说明。没有生产部署证据时，发布状态明确为“尚未上线”。

## 5. 风险与验证

主要风险是金额／归属偏差、USD 原子性与幂等、历史查询内存膨胀、取消后后台读失去所有权、遗留消费者访问被删表、轮询经可见性回调复活，以及日志自身造成阻塞或丢失不透明。通过同一事实夹具、独立领域 oracle、双库 migration 和资源故障测试覆盖；真实热点与容量结论留待生产日志。

### 5.1 验证矩阵

| 编号 | 范围 | 必跑方法／命令 | 当前结果 |
| --- | --- | --- | --- |
| V1 | 结构与迁移 | 双库空库／前缀／26→27／重启／失败回滚；保留事实逐表摘要、PK/FK/索引比较；目标 85 表、≤32 列、3 索引、无清单外结构差异 | 通过：任务15双库空库／全部16—26前缀／26→27／27重启／三索引冲突回滚；85保留表全行及约束／对象精确对照；任务17真实旧容器升级及备份恢复；最终两库实际catalog27／85／max28，白名单及历史52SQL哈希审计通过。 |
| V2 | 查询正确性 | 管理／个人／通知共用有限事实夹具，覆盖权限、REQUEST/COMPONENT 去重、混合币种、宽整数、未知覆盖、前周期、DST、冻结名称、筛选分页、并发提交快照 | 通过：任务10—13双库有限领域／raw oracle、两视图、User范围、冻结标签、精确rank／DST／比较期／分页／并发snapshot；任务16最终Schema wide Native和同数据8 oracle新旧逐字段对照；原子USD覆盖与pending退休差异明确记录。 |
| V3 | USD／钱包 | 原子失败注入、重复提交、实际扣款与零额、不适用、未知金额／FX、多组件、汇率后变不重算、历史 V2/V3 字节保持 | 通过：任务9双库Native同TX故障点全图回滚／幂等、实际与零额／未知FX、多组件／后加FX冻结、历史USD字节；领域12＋6及数据库／Writer证据；当前workspace及任务15金融事实全行保存验证有效。 |
| V4 | 读取资源 | 2 槽、有界等待、300 秒默认／覆盖、底层不提前 1 秒／30 秒失败、超期／取消／连接复用／关机；用受控时钟和阻塞夹具，不实际等待 300 秒 | 通过：任务8—13实际SQL绝对预算／PG连接设置恢复／取消排空／2槽128等待；任务16管理记录、个人与统计同实例共享2槽，真实HTTP／默认线程栈和生命周期信号完整回归；正显式YAML覆盖不被缺省覆盖。 |
| V5 | 日志 | 真文件落盘／轮转／期限与空间／禁用／重启／退出／队列满／磁盘错误／敏感字段检查；生产观测开销作有限记录 | 通过：任务2—5真实Writer故障／队列满／I/O／ENOSPC／权限／轮转／退出／日志闭合；任务16两库24有限新读观测，与原24旧样本分别保留；任务17实际容器轮转／跨boot来源保留、丢失元数据及gzip。 |
| V6 | 前端与导出 | 无空闲轮询、可见性不刷新业务、按钮防重入、身份切换、上传限流与隔离、admin 权限、gzip 完整性、128 MiB 限制、单导出、取消／临时文件清理 | 通过：任务4—7服务／HTTP三身份、限流与递归排除、前端状态／实际Chrome下载和六页65秒无轮询；当前front703通过（审查新增回归闭合），128MiB／单导出／取消EOF及私有临时清理专项；任务17真实下载两gzip完成且1167来源跨容器原样。 |
| V7 | 通知 | 原事实规则正确、退休键关闭、未发送取消、DISPATCHING 恢复、旧枚举／旧配置可读、gate 计数及历史保留 | 通过：任务13双库退休五键原事务关闭／未发取消／DISPATCHING实际UNKNOWN恢复／旧配置枚举和gate历史；完整workspace通知服务、HTTP与真实runtime通过；最终目录12任务与旧owner引用隔离审计。 |
| V8 | 后端总门禁 | cargo fmt --all -- --check；cargo test --locked --workspace；cargo run --locked -p cyder-api --bin log_lint；cargo build --locked -p cyder-api --release | 通过：当前workspace72条结果3369 passed／0 failed／186 ignored（未解禁规模）；fmt、生产log_lint、最新cargo build --locked -p cyder-api --release --bin cyder-api退出0（2m31s），实际HTTP及默认线程栈均通过。 |
| V9 | 前端总门禁 | npm --prefix front test；npm --prefix front run i18n:check；npm --prefix front run security:check；npm --prefix front run build | 通过：当前front703／i18n5320零warning／security／build；任务17监控改动4项专项与Prometheus12规则／15场景通过；审查后的记录刷新／FX隐藏挂载修复均有实际组件回归。 |
| V10 | 配置／发布 | cargo test --locked -p cyder-api --test config_cli；cargo run --locked -p cyder-api -- config example 与样例一致；check config 的合法／非法输入和无副作用；Docker 构建及隔离数据目录正常升级演练 | 通过：config_cli10含于workspace；debug／release config example与跟踪根样例字节相同，root/minimal/full离线check valid／0warning且无目录写，两Compose解析；原Docker镜像3afa39ed1532的26→27自动升级／更换容器／admin下载／旧镜像拒绝与完整备份恢复保留；审查修复后新镜像f164c44c623e重建通过，未重复无影响的后端演练；尚未生产部署。 |
| V11 | Feature | cargo tree -e features -i diesel；确认有效依赖不含 64-column-tables，再执行生产与 test-support 构建 | 通过：最终cargo tree仅32-column-tables、不含64；当前production release、test-support完整workspace及七个新CI PG目标编译／精确选择通过，typed schema两库85／max28。 |
| V12 | 规模测试 | 百万测试、上一阶段容量矩阵、全仓 ignored sweep | SKIPPED_NOT_REQUIRED，不执行 |
| V13 | 生产部署／热点 | 用户部署并定期导出日志后另行分析 | 尚未上线；本地隔离演练不是生产部署。用户上线后提供原始性能gzip及元数据再分析热点；未承诺生产性能收益。 |

针对性命令采用实际存在的目标，例如：

~~~sh
cargo test --locked -p cyder-domain
cargo test --locked -p cyder-database --test pre1_operations_statistics
cargo test --locked -p cyder-database --test pre1_self_statistics
cargo test --locked -p cyder-database --test pre1_self_credit
cargo test --locked -p cyder-database --test usd_amount_kind_migration
cargo test --locked -p cyder-database --test pre1_operations_notifications
cargo test --locked -p cyder-api --test pre1_operations_statistics_http
cargo test --locked -p cyder-api --test pre1_user_console_http
cargo test --locked -p cyder-api --test pre1_operations_notifications_http
cargo test --locked -p cyder-api --test pre1_operations_runtime
~~~

- 每项对其新实现增加对应验证，不以旧投影计数／缓存命中断言替代目标行为。
- PG cases 使用每个测试目标自己的数据库名守卫；仅明确选择所需 postgres17_ 正确性案例。新增迁移测试目标标为新增并沿用这一保护；不得将某个库 URL 套到所有测试。
- C1 旧实现基线与 C4 直查结果采用同一有限夹具、范围和冷／热说明，记录 SQL／事务、写入行与时间、内存边界；不用生产收益百分比替代证据。仅测有限代表场景，不扩成新容量项目。
- 审计普通读取不引入新的数据库审计事件；已有金融／管理业务审计及敏感读取屏障继续验证。
- V8—V11 为最终门禁，任务内只跑受影响检查；未改变 transform 不新增该领域实现，工作区测试仍覆盖既有回归。

## 6. 最终结论

目标是完成精简、正确、可观测、可上线的事实直查版本。按第 4.1 节控制数据库变更，按第 5 节记录实际验证。任务1—18已顺序独立验证并完成，C1—C4完成；V1—V11均有有效证据，白名单无未解决偏差。V12按授权SKIPPED_NOT_REQUIRED，V13尚未上线。真实基线、新旧有限差异、Docker和最终自检见各详情；PG有限读耗时及现有警告列为后续观测／清理项，不新增本阶段优化或结构。生产热点分析及下一阶段事实结构优化不属于本次完成范围。

## 7. 维护记录

### 7.1 文档更新记录

| 日期 | 类型 | 说明 | 验证 |
| --- | --- | --- | --- |
| 2026-10-12 | 基线 | 用户已确认全部业务边界、数据库变更及独立文件路径；生成 4 个检查点、18 项任务定义 | 文档静态检查通过：任务字段与顺序、路径、29 表／3 索引、双库各 9 触发器及 PG 函数、85 表／28 列推算；业务验证未运行 |
| 2026-10-12 | 任务 1 进行中 | 新增独立静态清单脚本、受保护双库有限基线测试及配套记录；114→85 表推算由实际 catalog 复核，保留摘要不输出 Secret | 双库 baseline 各 1 项通过；四目标默认运行 52 passed、36 ignored；选定 PG 个人／账本／旧 USD 各 1 passed；PG 管理 builder 仍在运行 |
| 2026-10-12 | 任务 1 完成 | 完成逐表消费者／事实映射，保存双库真实结构和保留数据摘要、8 个有限 oracle 输出；核对支持启动前缀为 0、16—26 | 双库 baseline 各 1 passed；默认有限目标 52 passed、36 ignored；4 个明确选定 PG 用例各 1 passed（管理 builder 含 17 子场景）；cargo fmt --all -- --check 通过；进入任务 2 |
| 2026-10-12 | 任务 2 完成 | 完成默认开启的有界 JSONL Writer／配置／轮转／保留／监督／退出；闭合状态和轮转失败计数已修正；无业务数据库改动 | 专项最终 9 passed；cyder-api --lib 1560 passed、51 ignored；入口 2 passed；config_cli 9 passed；运行集成 SQLite 1 passed、PG 1 ignored；fmt／log_lint／前端 build 通过；进入任务 3 |
| 2026-10-12 | 任务 3 完成 | 接入不格式化 SQL 的实例及调用所属计时、真实 HTTP／JSON 序列化、缓存等待与任务传播、终态及评估；双库有限观测基线落盘；修正活动文件大小竞态及负载相关旧测试假设 | DB 专项 7 passed／1 ignored，明确选定 PG 1 passed；双库有限基线各 1 passed、各 24 样本；统计／个人／USD 52 passed／36 ignored；统计 HTTP 2 passed；相关专项 17 passed／6 ignored；宽回归及旧调度测试修复详见任务详情；fmt／diff／最终 log_lint 通过；进入任务 4 |
| 2026-10-12 | 任务 4 完成 | 登录态封闭 CLIENT 上报／会话窗口、统一 HTTP 独立重发／共同操作关联、页面处理及 Vue DOM patch、账号切换清理、有界上传及 loss 不确定性已接入；只返回两个必要设置字段 | 最终 performance 21 passed／6 ignored；三身份 HTTP 已包含；鉴权 2 passed／1 ignored、个人 OpenAPI 2 passed；前端 685 passed、追加 targeted 18 passed、build／i18n／security／fmt／diff／最终生产 log_lint 通过；进入任务 5 |
| 2026-10-12 | 任务 5 完成 | admin 状态／gzip、固定句柄及长度、私有有界压缩、下载与取消所属、尾行／缺口、严格重启清理及 OpenAPI 已接入 | 新服务 7 项／真实 HTTP 1 项包含于最终 performance 29 passed／6 ignored（8.99s）；权限及管理 OpenAPI 2 passed；最终生产 check 3.41s、当前源码 log_lint／fmt／diff 通过；进入任务 6 |
| 2026-10-12 | 任务 6 完成 | admin 设置手动状态／UTC 范围／有界 gzip 下载、状态／账号取消和移动端已接入 | 最终前端 692 passed；build／i18n／security／diff 通过；真实 Chrome 三身份、手动刷新、UTC 校验、gunzip 完成记录及双尺寸无溢出通过；进入任务 7 |
| 2026-10-12 | 任务 7 完成 | 全站定时业务查询／同身份恢复联动退休，区域手动 loading／状态防重入，钱包只保留当前页与游标 | 针对性 95／完整 697 passed；build／i18n／security／diff 通过；真实 Chrome 六页面及原生连接指南跨 65 秒／focus 无业务读取、双击一次，FX／移动钱包通过；C1 完成，进入任务 8 |
| 2026-10-13 | 任务 8 完成 | 删除统计结果缓存；实例独立 2 槽／128 准入、绝对读取预算、Runtime／PG 设置恢复和实际 SQL 所有权及关闭排空完成 | DB Scope 4、Runtime 32、服务配置 5、个人规划 3、个人 HTTP 2、运营 1、传播 2、生命周期 49、CLI 10 passed；选定 PG 1 passed；真实 SQLite 运行集成 1 passed（91.12s）；生产 check／fmt／log_lint／diff 通过；进入任务 9 |
| 2026-10-13 | 任务 9 完成 | 终态同连接同事务生成适用两类 USD；停止提交后生成、补齐启动及恢复；未知／实际扣款／历史指纹语义保持 | Native 双库各 1 passed（18.50／59.67s）；数据库 22、最终 helper 5、领域 12＋6、真实 Writer 1、退休审计 1 passed；V2 PG 1 passed、SQLite 含于回归；生产 check／fmt／log_lint／diff 通过；进入任务 10 |
| 2026-10-13 | 任务 10 完成 | 事实解析／纯聚合迁入独立 owner；单事务、有过滤的 32 请求批次、owner／显式 lifetime、页间预算和精确比较完成 | 仓储双库各 1 passed（1.73／4.46s）；facts 单元 7 passed；旧批次／单个最大合法请求各 1 passed，运营目标编译及生产 check／fmt／log_lint／diff 通过；进入任务 11 |

| 2026-10-13 | 任务 11 完成 | 管理事实 snapshot／精确 rank／冻结 options、Dashboard 同事务、legacy 预算与宽用量及 UI／DTO 退休元数据完成 | 双库各 1 passed（2.55／8.45s）、HTTP 2（34.59s）、服务 2、PG 预算 1；前端 697、build／i18n／security、生产 check／fmt／log_lint／diff 通过；进入任务 12 |

| 2026-10-13 | 任务 12 完成 | 个人 fact snapshot／lifetime／history、记录精确数量及钱包预算、页面／DTO 退休状态完成 | facts 双库各 1 passed、HTTP 最终 1、服务 33、controller 2、console 1、钱包 5／指定 PG 1、旧统计 14＋单项复验 1；前端 697、build／i18n／security、生产 check／fmt／lint／diff 通过；进入 13 |
| 2026-10-13 | 任务 13 完成 | 通知事实 scope／完整窗口直方图及独立短预算、五键退休有效计算／配置保留／claim fence、原事务关闭／未发取消及实际 UNKNOWN 保留；双库／服务／HTTP／runtime／前端独立通过 | 顺序进入任务 14 |
| 2026-10-13 | 任务14完成 | 生产派生机制、维护API／配置／死UI及NORMAL池退休；完整API1546、DB164+43、指定PG4、真实角色／审计／runtime／前端和配置门禁独立通过，历史52SQL不变 | 顺序进入任务15 |
| 2026-10-13 | 任务15完成 | 双库27步严格白名单、85表／28列、去64 Feature；全DB315／PG2／真实HTTP3／runtime／release闭合，保留全部事实和既有无关对象，历史SQL不变 | C3完成，进入任务16 |

| 2026-10-13 | 任务16完成 | 最终27步／85表、Native宽数量和同实例记录读取预算闭合；双库各24读的有限新旧对照保留原基线 | workspace3369 passed／0 failed／186 ignored；front699、build、i18n5320、log lint、Transform quick通过；百万／旧容量矩阵SKIPPED_NOT_REQUIRED |

| 2026-10-13 | 任务17完成 | 配置／运行文档／监控资产与当前合同一致，真实镜像、26→27自动启动、换容器导出及完整备份回退验证完成 | release／Docker退出0；85表摘要不变、1167旧事件跨boot原样保留；监控／配置／security通过；未部署生产 |

| 2026-10-13 | 任务18完成 | 全范围自检、原事实／DDL／历史／Feature／轮询／角色／观测边界通过；CI遗留入口修正、有限PG选择与清单防覆盖闭合 | actionlint／7选择器／OpenAPI／fmt／diff通过，V1—V11真实门禁有效；18项100%，C1—C4完成，未上线 |

| 2026-10-13 | 审查修复 | 补齐此前漏检的CI退役目标／记录分页刷新／FX隐藏挂载，修复并新增4项常驻回归 | 原代码失败复现、修复后703前端／build／i18n／security、actionlint／24 Cargo目标及新镜像构建通过；未上线 |

### 7.2 完成情况检查记录

| 日期 | 关键证据 | 结论 | 确认／授权 | 追加任务 |
| --- | --- | --- | --- | --- |
| 2026-10-12 | 仅计划分析 | 实施完成检查未进行 | 本文定义的实施与最终审计待执行 | 无 |
| 2026-10-12 | 任务 1 的 source-inventory、双库 catalog／85 表摘要及针对性测试 | 基线任务已完成，目标业务尚未实现 | 原授权范围；未实施 DDL 或生产数据修改 | 无 |
| 2026-10-12 | 任务 2 的真实文件及边界测试、AppState 多实例及广泛回归 | 存储任务已完成；查询计时／上报／导出及事实直查仍未完成 | 原授权范围；新增的是文件服务及运行任务，没有增加 DB 对象或通知规则 | 无 |
| 2026-10-12 | 任务 3 的实例／调用隔离、取消及超期关联、双库 SQL／事务／写入差分、领域 oracle、HTTP 与宽回归 | 实际观测及有限旧实现基线已完成；尚未切换事实读取或移除轮询 | 原授权范围；85 表事实值和旧 Schema 保持，隔离夹具只重建旧派生统计；未部署生产 | 无 |
| 2026-10-12 | 任务 4 的三身份当前会话／报文及频率拒绝、JSONL CLIENT 归属／loss、关闭无文件、前端所有权和宽回归 | 客户端采集已完成；管理员尚不能导出，任务 5 接续 | 原授权范围；未加 DB 对象、一般 User 数据读取权限或在线 YAML 设置 | 无 |
| 2026-10-12 | 任务 5 的 gzip 完整性、文件快照／资源边界、错误／取消／EOF 清理和 HTTP 权限 | 日志状态与受控导出已完成；设置入口由任务 6 接续 | 原授权范围；内容仅来自性能文件，不增加持久化任务或审计结构，未修改业务事实 | 无 |
| 2026-10-12 | 任务 6 的纯状态、完整前端门禁和真实浏览器三身份／下载／双尺寸截图 | 管理员观测入口已完成；仍待全站轮询退休 | 原授权范围；未改 YAML 在线编辑、业务 Schema 或生产部署 | 无 |
| 2026-10-12 | 任务 7 的 timer 全仓扫描、状态／代次／游标验证及真实浏览器虚拟时间／身份复核请求 | 全站业务手动刷新已完成，C1 通过；实际查询仍待 C2 预算及事实来源切换 | 原授权范围；保留身份验证及性能上报，旧补齐仅先停止轮询，未改变业务 Schema | 无 |
| 2026-10-13 | 任务 8 的同请求独立计算、128／2 边界、实际 SQL 取消所有权、PG 原设置恢复、HTTP／生命周期和运行集成 | 独立预算及结果缓存退休完成；事实来源仍待 10—13，USD 原子性进入任务 9 | 原授权范围；不改变全局代理／写入／后台预算，无 Schema／历史事实修改，未部署 | 无 |
| 2026-10-13 | 任务 9 的双库全图故障回滚／重试／后加 FX 冻结、领域零额与未知、Writer 通知前读取 USD、旧 V2 字节 | 新适用 USD 原子完成；补齐不再执行；事实直查消费者尚未切换 | 原授权范围；176 币种中无适用 FX 的合法成本调用保留允许并记录缺失；无 Schema／历史改写，旧不可达维护代码由 14 删除 | 无 |
| 2026-10-13 | 任务 10 的双库无派生数据读、SQL 随页固定增长、User／冻结标签、真实跨页写入、精确溢出及旧 writer 适配 | 共享仓储基础完成；各消费者和管理排名仍需顺序切换 | 原授权范围；产品无 DDL／历史改写，隔离 fixture 清理派生数据并验证名字；不存在统计结果复用或全请求图驻留 | 无 |

| 2026-10-13 | 任务 11 的无派生数据双库／领域及 raw oracle、真实并发全阶段 snapshot、HTTP 三身份／匿名与 schema、服务准入和前端 | 管理消费者切换完成；个人／通知仍待 12—13；无临时红态 | 原授权范围；兼容数量字符串与文档同步、测试专用监督状态保持生产合同，无 DDL／历史改写／部署 | 无 |

| 2026-10-13 | 任务 12 的 User 8／1、posted ledger oracle、跨 2000 天 lifetime、真实提交 snapshot、当前 HTTP／仓储／钱包及前端 | 个人消费者切换完成；通知仍待 13；已解释并修正旧 marker 期望 | 原授权范围；兼容个人记录数量字符串已同步，不改扣款／事实历史／Schema／生产部署 | 无 |

| 2026-10-13 | 任务 13 双库退休／Native 质量与通知服务／HTTP／runtime、前端和编译门禁 | C2 完成；任务 14—18 未完成，最终 Schema／发布仍待执行 | 原授权边界保持 | 顺序进入生产清理 |


| 2026-10-13 | 最终audit／完整workspace／前端／双库事实与migration／实际Docker升级下载／配置及監控证据 | 18项完成、C1—C4完成，范围内遗漏修复，无未解决白名单偏差 | 原授权范围；未新增数据库对象、事实改写、生产部署或新容量要求 | 无；后续优化另立需求 |

## 8. 任务清单

以下任务共用：开始前检查前序任务和证据基线；全局执行／禁止／验证／更新规则全部继承。任务中只列特有边界。所有条目初始状态为未开始，进度为 0%，实际完成为未开始，验证为未运行。

### 8.1 检查点规划

| 检查点 | 阶段 | 覆盖任务 | 前置要求 | 完成条件 | 必跑验证 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| C1 | 观测基线与前端入口 | 1—7 | 无（可独立执行） | 原实现有限基线可复查；日志落盘、前端上报、管理员导出可用；业务轮询全部移除 | V5、V6；原实现有限正确性／观测记录；相关配置与前端门禁 | 已完成（1—7 独立验证完成） |
| C2 | 事实直查与原子 USD | 8—13 | C1 完成 | 有界读取独立于缓存；USD 同事务；管理／个人／通知所有消费者从事实读取；退休告警可收尾 | V2、V3、V4、V7 的双库及服务针对性验证 | 已完成（8—13 独立验证完成） |
| C3 | 派生机制清理与迁移 | 14—15 | C2 完成 | 旧运行路径、维护 API 与配置删除；29 表及附属对象删除、3 索引新增；移除 64 Feature | V1、V11；原生空库与升级启动；Rust／前端构建及受影响测试 | 已完成 |
| C4 | 整体验证与上线交付 | 16—18 | C3 完成 | 全部门禁、有限新旧比较、Docker 升级演练及文档审计有真实记录 | V1—V11；V12 明确跳过；V13 如实记录 | 已完成 |

### 8.2 任务概览

| 任务 | 检查点 | 标题 | 优先级 | 任务量 | 风险 | 阶段 | 主要验证 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | C1 | 固定事实口径、消费者和迁移基线 | P0 | M | 高 | 基线 | Schema 清单、有限 oracle、保留数据摘要 |
| 2 | C1 | 实例所属的性能日志存储与配置 | P0 | L | 高 | 观测基础 | V5，ConfigSpec／退出 |
| 3 | C1 | 服务端与 DB 计时及旧实现有限基线 | P0 | L | 高 | 观测基础 | V5，SQL 计数与旧实现样本 |
| 4 | C1 | 前端计时与受限上报 | P1 | L | 中 | 观测入口 | V6，身份／上报限制 |
| 5 | C1 | 日志状态与受控导出接口 | P1 | M | 中 | 运维入口 | V6，权限／gzip／取消 |
| 6 | C1 | 管理员设置性能日志区 | P1 | M | 中 | 前端入口 | V6，下载和移动端 |
| 7 | C1 | 全站手动刷新与历史页缓存清理 | P0 | L | 高 | 用户行为 | 无轮询／防重入／账号隔离 |
| 8 | C2 | 独立事实读取预算与缓存退休 | P0 | L | 高 | 查询基础 | V4，默认 300 秒与所有权 |
| 9 | C2 | 终态事务原子生成 USD | P0 | L | 高 | 金融事实 | V3，回滚／幂等／旧事实 |
| 10 | C2 | 共享事实读取与精确聚合基础 | P0 | L | 高 | 查询基础 | V2，精度／快照／内存 |
| 11 | C2 | 管理统计及历史消费者切换 | P0 | L | 高 | 核心读取 | V2，管理端 HTTP 与对照 |
| 12 | C2 | 个人首页、统计及历史消费者切换 | P0 | L | 高 | 核心读取 | V2，User 边界／钱包 |
| 13 | C2 | 通知事实评估及退休告警收尾 | P0 | L | 高 | 后台读取 | V7，关闭／取消／历史 |
| 14 | C3 | 删除派生写入、维护 API 和配置 | P0 | L | 高 | 运行清理 | 遗留依赖扫描、监督与路由 |
| 15 | C3 | 双库增量迁移与 32 列收敛 | P0 | L | 高 | 数据迁移 | V1、V11 |
| 16 | C4 | 双库整体验证及有限新旧比较 | P0 | L | 高 | 整体验证 | V1—V9，资源与故障矩阵 |
| 17 | C4 | 配置、部署及操作文档交付 | P1 | M | 中 | 发布准备 | V10，Docker 升级及导出 |
| 18 | C4 | 最终范围审计与完成记录 | P0 | M | 高 | 最终审计 | 全部结果、白名单差分和文档一致 |

### 8.3 任务详情

#### 1. 固定事实口径、消费者和迁移基线

- 状态：已完成；进度：100%；检查点：C1。
- 优先级：P0；难度：高；任务量：M；上下文风险：高。
- 目标：为后续替换建立可复核的事实、权限、金额及 Schema 基准。
- 任务边界裁定：纳入当前所有受影响消费者、测试 oracle 和结构差分；不开展新的优化选型、生产全表扫描或百万测试；作为其他任务的前置。
- 实施入口：crates/database/tests/fixtures/operations_statistics/oracle.rs、fixtures/operations_statistics/mod.rs；pre1_operations_statistics.rs、pre1_self_statistics.rs、pre1_self_credit.rs；crates/database/src/schema/sqlite.rs、postgres.rs；bootstrap/mod.rs。
- 涉及范围：管理／个人／后台查询、终态写入、两类 USD、保留事实及受支持 migration 前缀。
- 证据引用：E1—E7、E14。
- 预期结果：记录消费者到事实来源／现有派生依赖映射；保存同一有限夹具的业务输出和保留表摘要、当前索引／约束清单。观测结果写入本文验证记录或本任务新增的配套验证记录，不扩写旧任务验收结论。
- 阻塞条件／解除条件：清单与当前代码发生结构性漂移时，核实差异；清单外数据库修改取得审核后解除。
- 任务特有要求：独立验证 REQUEST／COMPONENT、实际钱包扣款及未知状态；旧接口固定 READY 不能充当正确性 oracle。
- 验收标准：29 张删除表与保留例外逐一有消费者映射；保留数据摘要不含 Secret 原文；fixture 覆盖多组件、多币种、缺失、冻结身份和边界时间；当前源码静态计数可重现。
- 构建与验证检查点：V1 的基线部分及 V2／V3 相关现有有限测试；修改夹具后 cargo test --locked -p cyder-database 对应目标通过，临时红态不允许。
- 实际完成：新增 scripts/database-facts-baseline.py 和 crates/database/tests/facts_only_baseline.rs；[配套基线记录](evidence/database-facts-only/baseline/README.md)逐一映射 29 表与 3 例外的消费者／事实。source-inventory.json 冻结两套 Schema、26 对 SQL 哈希及源码引用；sqlite.json／postgres17.json 保存真实 catalog、85 个保留表的全列排序摘要与 8 个 REQUEST／COMPONENT 半开范围 oracle。8 请求夹具中 native4200 为两组件，实际钱包扣款 140 picos。没有业务 DDL／生产数据变化。
- 验证记录：静态脚本通过（114 表、29 删除、85 保留、最大 28 列、26 对）；双库 baseline 各 1 passed；cargo test --locked -p cyder-database --test pre1_operations_statistics --test pre1_self_statistics --test pre1_self_credit --test usd_amount_kind_migration：52 passed、36 ignored（287.16s）。4 个明确选定 PG 用例各 1 passed：postgres17_builder_contracts_and_source_preservation（17 个有限子场景，113.15s）、postgres17_tools_and_zero_wallet_preserve_whole_request_coverage、postgres17_actual_ledger_types_signed_delta_zero_and_day_boundary、postgres17_usd_kind_migration_keeps_v2_bytes。cargo fmt --all -- --check 通过。ignored 不作为 PG 通过证据；百万测试／容量矩阵 SKIPPED_NOT_REQUIRED。其余门禁未运行：留给后续对应任务及 C4。
- 后续备注：本项只固定基准，不提前执行删除迁移。当前启动支持空库与 16—26 连续前缀，分类识别 1—15 不等于允许从这些阶段启动。摘要按引擎本地编码，不跨库比较；第 15 项必须在同一次实际升级前后逐表比较。耗时／SQL 基线留给任务 3。

#### 2. 实例所属的性能日志存储与配置

- 状态：已完成；进度：100%；检查点：C1。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：实现生产可持久化、有限占用、失败可见的性能日志所有者。
- 任务边界裁定：配置、异步 Writer、轮转／保留及生命周期属于同一存储所有权，必须一并可验证；HTTP 采集和导出分别由任务 3、5 完成，不在本项增加数据库存储。
- 实施入口：新增 server/src/service/performance_log/、server/src/config/performance_log.rs；接入 server/src/config/mod.rs、spec.rs、report.rs、persistence.rs、service/app_state.rs、service/lifecycle/supervision.rs、shutdown.rs。
- 涉及范围：程序默认值、生成配置样例、日志目录、监督状态、正常／强制退出和故障报告。
- 证据引用：E8、E12；4.4。
- 预期结果：默认开启的实例所属服务；固定事件格式、boot 信息与丢失计数；普通日志保持现有日志入口。
- 阻塞条件／解除条件：现有启动／退出合同与新所有者不一致时先修复对应集成，不允许独立 spawn 后丢弃 JoinHandle。
- 任务特有要求：队列按条数及字节有界，已选参数自动缺省；日志故障为可见降级，不能借日志失败阻断业务或延长全局退出期限；禁用时无采集文件写入。
- 验收标准：落盘、UTC／大小轮转、先到的保留条件、重启、满队列、目录／磁盘失败、有限排空和无 Secret 验证通过；offline check config 无副作用；ConfigSpec 与样例一致。
- 构建与验证检查点：V5、相关 config_cli 测试、Rust 格式和 cyder-api 测试；临时红态不允许。
- 实际完成：已新增 server/src/config/performance_log.rs、service/performance_log/{event,storage,mod,tests}.rs。8 个启动配置进入 ConfigSpec、检查报告与三份样例；固定事件枚举／UUID／数值，单条 16 KiB、24 明细、32 MiB 队列字节、64 KiB 文件缓冲；mpsc 非阻塞双重准入。真实 JSONL 按 UTC 日／大小轮转，年龄／空间删除最旧已关闭的本模块文件，持有文件边界锁；目录 0700、文件 0600。实例标识持久化、boot 独立，尾部未知损失明确表达。新增 DEGRADABLE performance_log_writer，当前阶段任务数 14；通知 owner 观察明确跳过它。AppState、测试隔离、停收及全局截止时间排空／abort／Join 所属已接入。
- 验证记录：Writer 最终专项 9 passed（0.76s）：落盘／权限／无敏感字段、满队列与持久化丢失、字节上限、禁用无文件、跨 boot、UTC／大小／保留、目录故障、真实 ENOSPC、截止时间 abort／Join 所属。cargo test --locked -p cyder-api --lib：1560 passed、0 failed、51 ignored（396.10s），含配置 2 项和独立 AppState Writer／计数／排空；cargo test --locked -p cyder-api --bin cyder-api：2 passed；config_cli：9 passed（含新增离线无副作用检查）；pre1_operations_runtime：SQLite 1 passed（97.36s）、PG 1 ignored，ignored 不作通过证据。fmt／git diff --check／log_lint／npm build 通过。生成配置已实际重生成。第一次宽回归的旧数量断言与异步启动假设已修复；最后一处轮转计数小修正只影响日志计数，专项已重新通过，其他未受影响门禁复用。详见[存储验证记录](evidence/database-facts-only/performance-storage.md)。工作区／release／完整前端及 Docker 未运行，留给相应后续任务与 C4；百万测试／容量矩阵 SKIPPED_NOT_REQUIRED。
- 后续备注：单条记录、明细和缓冲字节上限已落成命名常量；HTTP／DB 计时及性能导出仍按任务 3、5 顺序实施，未冒充已可导出。普通测试默认显式禁用采集；专项 AppState 测试按默认生产配置启用独立临时目录。

#### 3. 服务端与 DB 计时及旧实现有限基线

- 状态：已完成；进度：100%；检查点：C1。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：实际运行路径产生可解释的请求／SQL 性能事件，并留下直查替换前的有限对照。
- 任务边界裁定：纳入查询及后台评估关联计时、数据库等待／执行／聚合阶段；终态写入使用同一数据库观测能力记录其持久化成本；不将 AI 上游网络耗时归入 DB 时间。
- 实施入口：server/src/logging.rs、controller/mod.rs、service/metrics/operations.rs、service/self_account/statistics.rs；crates/database/src/runtime/execution.rs、admission.rs、backend.rs、measurement.rs；request_evidence/writer/persistence.rs。
- 涉及范围：请求上下文、跨异步任务的观测所有权、连接归还清理、操作名称及事件口径。
- 证据引用：E4、E8；4.4。
- 预期结果：每个纳入查询有紧凑摘要，慢／失败有有限阶段信息；可关联超时后的实际后台结束；原实现代表查询和写入基线可复查。
- 阻塞条件／解除条件：驱动不能提供某指标时在事件中明确不可用，使用可测量的阶段值，不虚构扫描行数或 DB CPU。
- 任务特有要求：生产不格式化完整 SQL／绑定参数；不污染池中下一次调用的计数；观测开关关闭后不保留昂贵明细；拒绝、失败和取消计数不重算为成功。
- 验收标准：受控夹具验证 SQL 次数和阶段边界；同实例并发／多实例隔离／超时后完成均可关联；基线使用任务 1 的有限数据并记录版本和观测开销。
- 构建与验证检查点：V5、相关 Runtime／服务测试、log_lint；原统计正确性检查保持通过。临时红态不允许。
- 实际完成：已新增 crates/database/src/runtime/observation.rs 及独立测试，接入 Runtime 的真实准入、取连接、SQL 及实际结束；关闭观测无 SQL 明细分配。固定数值快照和计时不读取／格式化 DebugQuery 或原始错误；计数按运行实例及调用所属隔离，池归还前清除，已有 test measurement 可并存。服务端 TraceSpan 与 HTTP middleware、响应关联 ID、缓存任务上下文及 admission 等待传递、真实终态 Persister 和通知评估已接入。管理／个人／记录查询描述、纯 source assembly／decode／aggregate、HttpResult 的实际 JSON 字节序列化阶段已接入；未设置探针的阶段明确 unavailable，慢／失败普通诊断每 60 秒至多一条。日志能表达未完成 DB 操作，之后关联完成事件不重复生成 Request 摘要。旧实现双库各 24 个关闭／开启交替样本、native 写入 SQL／事务／16 表差分和全进程内存记录已落盘，全部读取逐项验证领域 oracle 与 85 表事实保持；见[有限基线](evidence/database-facts-only/old-observation/README.md)。复验修正了活动文件两次 metadata 读取可能少算空间的竞态，未更改业务 Schema／事实。
- 验证记录：DB observation 最终 SQLite 7 passed、1 ignored（1.05s，/tmp/cyder-database-observation-tests-final.log），包括受控 Runtime 超期及关闭准入；明确选定 PG 1 passed（0.40s），并发／多实例／连接隔离、真实失败、关闭采集、取消后实际完成均验证；原 Runtime 25 passed、2 ignored（4.49s）。真实 HTTP／缓存／Writer／关联完成／存储／配置专项 17 passed、0 failed、6 ignored（1.46s）；后续实际 JSON 序列化与记录元数据在最终宽回归中通过。双库同一有限夹具各 1 passed（3.88s／13.05s），各 24 样本逐项 oracle 通过；早期范围及重建设置、追加测试的 busy/deadline 配置约束均已修正，不以失败结果冒充通过。四个旧统计／个人／USD 目标 52 passed、36 ignored（分项 31／5／15／1 passed；216.61s／2.42s／78.75s／0.81s，/tmp/cyder-facts-observation-statistics-regression.log）。统计 HTTP 2 passed（47.70s）。最终 cyder-api --lib 首轮 1564 passed、1 failed、51 ignored（400.66s）；唯一失败为旧 dispatch 测试要求三个 1 秒 tick 必须排完积压的负载假设，单独复查原用例 1 passed（2.28s），改为使用已有 30 秒有界排空助手后该模块 5 passed、2 ignored（2.72s，/tmp/cyder-facts-dispatch-module.log），未改生产调度。未再执行整套 lib；已通过的 1564 项没有受该测试辅助修正影响，不能把模块复验冒充新一次全套通过。生产 lib／最终 log_lint 实际编译和 lint 通过；fmt／git diff --check 通过。完整 workspace／release 等最终门禁留 C4；规模 ignored sweep SKIPPED_NOT_REQUIRED。
- 后续备注：此时事实查询和前端轮询仍是旧实现；基线明确记录该限制。任务 3 独立验证已闭合，顺序进入任务 4。没有仍在运行的本项命令或未解释失败；Task 1 原始结构／事实摘要未被观测输出覆盖。前端上传及导出还不能使用，不以本项完成冒充整体验收。

#### 4. 前端计时与受限上报

- 状态：已完成；进度：100%；检查点：C1。
- 优先级：P1；难度：高；任务量：L；上下文风险：中。
- 目标：前端 HTTP 和关键页面阶段耗时能随服务端日志导出。
- 任务边界裁定：统一采集与鉴权上报需要共同验证，归为一项；不引入埋点平台、浏览器行为追踪或业务正文采集。
- 实施入口：front/src/services/http.ts、accountScope.ts、httpAuthRefresh.ts；useStatisticsQuery.ts、各已映射页面加载状态；server/src/controller/me.rs；新增前端性能采集服务和服务端性能事件处理模块。
- 涉及范围：固定事件 DTO、关联 ID、重发区分、5 秒／20 条批量、有界缓冲、服务端校验与限频。
- 证据引用：E9、E10；4.5、4.6。
- 预期结果：CLIENT／SERVER 可区分、请求与页面操作可关联；后台日志关闭时前端停止采集／发送。
- 阻塞条件／解除条件：新增上报路由与现有登录／报文限制发生冲突时在本项修复；不得放宽其他 /api/me 路由的报文上限。
- 任务特有要求：账号切换清空队列；不复用上报失败形成认证重试循环；本接口与自身请求排除采集；页面 DOM 更新耗时按其实际测量定义命名。
- 验收标准：三个身份仅以自身会话上报；无任意字符串／正文日志注入；超大／过频拒绝可测；丢失可见；上报失败不影响查询；普通和慢样本都可落盘。
- 构建与验证检查点：V6 针对性 HTTP／前端状态测试、npm 前端构建和 i18n 检查；临时红态不允许。
- 实际完成：新增 performance_log/client.rs、controller/me/performance_events.rs、front/services/performanceState.ts／performance.ts；客户端操作／结果／阶段／UUID 全部封闭，服务器派生实际 User／会话归属。32 KiB／20 条／每会话 24 批每分钟／1024 会话窗口；原 me 路由 4 KiB 不变。统一 Axios 在 gate 后开始计时，每次重发新调用、共同操作 ID；真实返回 UUID 可关联、缺失不制造 SERVER 值。管理首页／统计、个人首页／统计、Provider Runtime、管理／个人记录及个人信用读取已加入数据返回后的处理与 Vue nextTick DOM patch，明确不是纯 CPU 或 paint。缓冲 100 条／64 KiB、单条 4 KiB，每 5 秒或 20 条上传；一个在途所有者、账号代次清理／取消、失败不重发／不进入 auth 恢复；客户端丢弃／未确认／饱和与 loss 入队回执明确区分。禁用无文件／窗口；登录／Access／TOTP／me 只返回 enabled、slow_request_ms，OpenAPI 已同步。见[客户端采集记录](evidence/database-facts-only/client-performance.md)。
- 验证记录：最终相关 performance 21 passed、0 failed、6 ignored（8.71s，/tmp/cyder-performance-client-module-final.log），包含真实三身份 HTTP、限频、32 KiB 与普通路由 4 KiB 隔离、source／归属／普通 PAGE／loss 落盘、无自身递归、禁用无文件／会话窗口；早期测试接线与普通报文错误状态假设已修正，合法 JSON 空白证明路由范围而不是依赖未知字段。web_auth 2 passed、1 ignored（7.60s），个人 OpenAPI 2 passed（0.02s）。前端完整 685 passed（1.18s），追加 transport-timeout／页面发布顺序等 targeted 18 passed（81ms），其他未受追加细节影响的宽回归复用；最终 vue-tsc／Vite build 通过（1.18s），既有大 chunk warning 未扩大处理范围；i18n:check 0 warnings、security:check、fmt／diff check 通过。最终生产 lib 与 log_lint 实际编译／lint 通过（57.50s）。未重复运行全 backend lib／workspace／release 或 million sweep，留 C4；未将 ignored 记为通过。
- 后续备注：保留上传批处理计时器，任务 7 不得误删。事实读取、旧缓存与业务轮询仍按后续任务顺序处理；没有新增业务 Schema、持久化导出队列或一般 User 读取权限。管理员日志读取／导出还不能使用，顺序进入任务 5。

#### 5. 日志状态与受控导出接口

- 状态：已完成；进度：100%；检查点：C1。
- 优先级：P1；难度：中；任务量：M；上下文风险：中。
- 目标：管理员通过 HTTP 获取日志状态及完整压缩导出。
- 任务边界裁定：纳入两个 admin 接口、文件筛选压缩、并发／大小／清理控制；不增加导出队列、持久化任务或 CLI。
- 实施入口：新增 server/src/controller/performance_logs.rs；任务 2 的 performance_log 服务；controller/mod.rs、management_permissions.rs；参考 request_record/artifact.rs 的响应头与取消行为，不复用其敏感 Artifact 领域。
- 涉及范围：时间范围校验、日志快照边界、128 MiB 压缩限额、单导出准入和临时文件。
- 证据引用：E11、E12；4.6。
- 预期结果：无业务数据查询的状态／导出内容读取；管理员得到可独立解析的 gzip JSONL。
- 阻塞条件／解除条件：源文件在导出期间缺失或损坏时给出明确失败／缺口记录，不以成功伪装完整；输出必须满足完整性合同。
- 任务特有要求：只读取固定日志目录中的本模块文件，不接受客户端路径；生成完成才发布下载；临时文件生命周期由请求所有者持有；禁用采集仍允许读既有文件。
- 验收标准：admin 成功、manager／user 拒绝；跨 boot／跨文件、空区间、尾行、轮转竞争、超限、并发、取消及重启遗留清理通过；数据／说明／完成统计一致。
- 构建与验证检查点：V5、V6 的后端集成测试、权限矩阵和 OpenAPI 检查；临时红态不允许。
- 实际完成：新增 performance_log/export.rs、controller/performance_logs.rs 与独立管理 OpenAPI；两路明确 SystemGovernance、仅 admin。输入只有 UTC 半开区间；固定句柄／长度快照、最多 256 源句柄、64 KiB 单读取缓冲及原 16 KiB 完整行上限；超源句柄边界明确失败，不丢清单。保留原始选中事件，版本化 begin/source/boot/gap/complete 报告实际覆盖／计数／配置和未知缺口；状态标明文件创建时间基准，不伪装为事件覆盖。压缩文件含 trailer 最大 128 MiB，先生成再响应；NamedTempFile 0600／exports 0700，单许可持有到实际后台完成及下载／取消，未轮询响应体丢弃也清理。跨 retention unlink 已开句柄保持可读，源短读／损坏失败；未完成尾行报告。禁用可导出旧文件；重启只清理本模块 UUID 临时名，拒绝 symlink 根及源，忽略无关非 UTF-8 文件；只记录普通数值导出日志。见[导出验证记录](evidence/database-facts-only/performance-export.md)。
- 验证记录：最终 performance 29 passed、0 failed、6 ignored（8.99s，/tmp/cyder-performance-export-module-final.log），含新增服务 7 项和真实 HTTP 1 项：跨 boot／固定长度／unlink 后读取／尾行／空范围／禁用／完整 gzip／超限／坏行／取消后的后台所属／源句柄限制／私有权限／严格临时清理／symlink 和非 UTF-8；真实三身份验证 admin 成功、manager／user 403、单导出 409、响应头／长度／无编码、EOF 及不轮询取消清理。权限及全部管理 OpenAPI 2 passed（0.08s）。最终生产 cargo check 通过（3.41s）；cargo run log_lint 首轮通过（1m30s），最后 root 边界小修正后执行已构建同一 lint 的当前源码扫描再次通过；fmt／git diff --check 通过。初始流式响应的错误类型推断已修正，未改变业务接口或记录错误为通过。前端未改，不重复其宽门禁；workspace／release／Docker 留 C4，规模 sweep SKIPPED_NOT_REQUIRED。
- 后续备注：性能日志导出是脱敏运行读取，未扩展数据库审计结构。源句柄 256 是明确有界快照限制，不是容量认证；超限报错，不能冒充缩小时间就必定消除该独立限制。管理员设置入口仍待任务 6；旧缓存／轮询尚未退休。无本项未解释失败。

#### 6. 管理员设置性能日志区

- 状态：已完成；进度：100%；检查点：C1。
- 优先级：P1；难度：中；任务量：M；上下文风险：中。
- 目标：管理员在设置中查看采集状态、选择范围并下载日志。
- 任务边界裁定：实现 4.6 的单一区块、手动状态刷新和导出状态；不提供在线编辑 YAML 或新日志分析页面。
- 实施入口：front/src/pages/settings/SettingsPage.vue；新增 SettingsPerformanceLogsSection.vue、前端日志服务与纯状态模块；front/src/services/http.ts、router/management-permissions.ts、i18n/locales。
- 涉及范围：默认 7 天、快捷／自定义范围、当前实际覆盖与丢失信息、文件下载和账号切换。
- 证据引用：E9、E11；4.6。
- 预期结果：仅 admin 可达、响应式且键盘可用的导出入口。
- 阻塞条件／解除条件：接口错误或下载中断保留清楚状态并允许重新发起，不能保存错误 JSON 为 gzip 文件。
- 任务特有要求：复用既有 UI primitives；刷新／导出均 loading、防重入；撤销 object URL，账号变更取消在途下载；页面不定时查询导出进度。
- 验收标准：角色可见性与直达接口一致；快捷和自定义时区正确；已有日志但关闭采集仍可导出；忙／超限／无数据／失败均有明确反馈；移动端无横向溢出。
- 构建与验证检查点：V6 前端状态及有限浏览器交互、npm test／i18n:check／build；临时红态不允许。
- 实际完成：admin 条件设置区复用既有 primitives，默认 7 天及 UTC 自定义半开范围；首次状态加手动刷新，明确文件创建时间／两类 loss／无文件反馈。同步防重入、准备／下载／错误／成功状态，账号切换／卸载取消且晚响应不能保存；关闭采集仍导出。128 MiB 下载边界、gzip magic／类型／长度／无编码／固定文件名校验，错误 JSON 不落地；浏览器 URL 所有权清理；不轮询。见[设置区验证记录](evidence/database-facts-only/performance-settings.md)。
- 验证记录：最终前端 692 passed、0 failed（1.165s），含专项 7 项；build 通过（Vite 1.25s），i18n 5318 对／零 warning，security:check／diff 通过。真实 Chrome 147 验证 admin 手动状态、无效 UTC 范围、实际下载并 gunzip EXPORT_COMPLETE、manager 无入口及性能 API、ordinary User 管理拒绝、1365／390 双尺寸无溢出、零异常；证据 /tmp/cyder-pre1-joint-console-YJZGy6/artifacts。浏览器脚本原路径／拒绝页预期已修正；最后仅无文件提示和选择反馈清理经过完整前端门禁，不冒充重复浏览器。无 Rust 业务改动，不重复 workspace；C4 统一门禁待执行，百万验证 SKIPPED_NOT_REQUIRED。
- 后续备注：没有在线 YAML、持久化导出状态或命令行候选；没有上线。全站业务轮询仍待任务 7，无本项未解释失败。

#### 7. 全站手动刷新与历史页缓存清理

- 状态：已完成；进度：100%；检查点：C1。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：停止所有前端业务自动轮询，提供统一可靠的显式刷新。
- 任务边界裁定：所有定时业务读取及可见性恢复后的隐式业务刷新纳入；本地计时、身份验证、日志上报和用户主动操作保留。删除钱包历史结果复用，保留分页游标。
- 实施入口：statisticsQueryState.ts、useStatisticsQuery.ts；SelfHomePage.vue、SelfStatisticsPage.vue、statisticsState.ts、SelfCreditPage.vue、creditState.ts、SelfConnectionGuide.vue、connectionGuideState.ts、DashboardFxRates.vue、OperationsEventsPage.vue、operationsEventsState.ts。
- 涉及范围：原轮询区域的刷新按钮、异步状态、错误重试、筛选和账号生命周期；全仓定时器扫描。
- 证据引用：E9、E10；4.5。
- 预期结果：用户不操作时无业务读取；刷新每次实际直查，同一操作在途不重复发起。
- 阻塞条件／解除条件：发现新的业务轮询入口直接按同一已授权规则纳入；涉及安全会话行为时保持原身份验证合同并修正业务联动。
- 任务特有要求：状态函数同步防重入，不能只靠按钮 disabled；首次和已有数据刷新都显示 loading；用户换条件保留取消／代次保护；Auth 恢复同一身份不得偷偷触发刷新。
- 验收标准：虚拟时钟跨过原 5／15／60 秒无网络业务请求；前后台切换不刷新业务；双击仅一轮请求；首次／筛选／翻页／保存成功行为正确；历史页回访发生事实查询。
- 构建与验证检查点：front/tests/statistics-state.test.mjs、pre1-self-statistics.test.mjs、pre1-self-credit.test.mjs、pre1-connection-guide.test.mjs、pre1-operations-events.test.mjs 及对应浏览器验证；前端完整门禁通过。临时红态不允许。
- 实际完成：管理统计、个人首页／统计／钱包／连接指南、Dashboard FX、通知列表／详情、旧 USD 补齐的定时查询全部退休；原区域刷新按钮、已有数据 loading、同步防重入、通知子请求合并完成、新筛选取消及错误重试已落实。一次性首次读取等待必要复核，同一身份 focus／恢复不触发业务；全仓清理个人其他页及 Security 的认证恢复联动，保留身份校验／秘密清除。钱包移除历史结果 Map，仅当前页／cutoff／游标，回访再次查询；不丢 User／金额合同。见[手动刷新验证记录](evidence/database-facts-only/manual-refresh.md)。
- 验证记录：针对性 95 passed（0.109s）；最终全前端 697 passed／0 failed（1.163s）；build 通过（Vite 1.20s），i18n 5318 对零 warning，security／diff 通过。真实 Chrome 六页面各跨 65 秒，无原 5／15／60 秒查询；focus／visibility 实际身份校验后无业务读取，双击区域只一轮；原生 Provider／Model／Group 的连接指南无定时读取且一次手动刷新，FX 一次读及 390 手机钱包无溢出／零异常。证据 /tmp/cyder-pre1-joint-console-yJ0rdR/artifacts；全 timer 扫描剩余本地／安全／用户防抖／性能上报已核对。旧轮询 source 断言已更新，没有未解释失败；无后端／Schema 修改，不重复 Rust 宽回归，C4 仍待执行，百万规模 SKIPPED_NOT_REQUIRED。
- 审查补充验证：审查补正：记录显式刷新重建首分页序列、防旧页跳过81；FX隐藏挂载初始不假loading，恢复可见后可手动读取且不轮询。执行实际Vue组件的3项回归均旧代码失败、修复后通过，完整front703及build／i18n／security通过。[修复证据](evidence/database-facts-only/review-fixes.md)。
- 后续备注：旧 USD 补齐组件整体删除在任务 14 完成；当前存续期间已经不轮询。C1 已闭合，顺序进入任务 8，无生产部署。

#### 8. 独立事实读取预算与缓存退休

- 状态：已完成；进度：100%；检查点：C2。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：删除服务端统计结果缓存，同时让 300 秒默认预算在实际 DB 路径生效。
- 任务边界裁定：准入、截止时间、取消和后端所有权属于同一读取执行边界；不改变代理／写入／通知评估的全局期限，不改数据库结构。
- 实施入口：server/src/service/metrics/query_cache.rs、operations.rs、service/self_account/statistics.rs；新增 service/query_read/ 和 config/query_read.rs；crates/database/src/runtime/execution.rs、admission.rs、backend.rs、operations/budget.rs。
- 涉及范围：ConfigSpec、2 槽及有限等待、查询作用域、PG 设置恢复、SQLite 取消／错误返回、相关服务错误与测试。
- 证据引用：E3、E4；4.2。
- 预期结果：缓存模块的结果存储、TTL、失效与合并消失；每次调用独立读取，执行控制仍有唯一所有者。
- 阻塞条件／解除条件：发现底层固定期限早于作用域预算时在本项贯通；不能以全局改 operation_deadline_seconds 代替。
- 任务特有要求：300 是程序默认值且可显式覆盖；容量、锁争用和真正取消仍如实返回；统计超时不是 SQL 已停止的证明；归还连接不遗留放宽设置。
- 验收标准：缺省／显式值、两槽、等待超期、取消前后、晚完成、关机、PG 连接复用均通过；连续相同请求确实再次访问 DB；无查询结果复用。
- 构建与验证检查点：V4；更新 query_cache_owned_reads_tests 所验证的所有权行为并移入新 owner 测试；相关 Rust／配置门禁通过。临时红态不允许。
- 实际完成：删除缓存结果、键、TTL、失效和同请求合并；统计消费者迁入实例所属 QueryReadExecutor，固定 2 槽／128 有界准入，绝对预算从准入贯通数据库排队／连接／SQL。query_read.timeout_seconds 默认 300、允许显式 3600、拒绝零／溢出；ConfigSpec／CLI／生成及部署示例同步。Scope 限同实例 Foreground，PG 保存并恢复 statement／idle 期限，失败连接丢弃；SQLite 原取消与后端所有权保留。实际 DB 任务持有执行槽直至连接释放；服务关闭与排空加入 DB 之前。见[独立读取验证记录](evidence/database-facts-only/query-read.md)。
- 验证记录：DB Scope 4 passed；Runtime 32 passed／4 ignored；query_read 服务／配置 5 passed；个人规划 3、个人 HTTP 2／1 ignored、运营独立读 1、传播 2、生命周期 49、最终 config_cli 10 passed。明确选定隔离 PG17 1 passed（1.53s），3 秒预算跨原 1 秒事务成功、50ms 超时及同步／异步异常均恢复连接设置。最新 SQLite 真实运行集成 1 passed（91.12s）；相关集成编译通过、生产 check 零错误、fmt／当前源码 log_lint／diff 通过。原共享结果断言已更新，初始失败未计通过；宽回归前后修正范围详见证据，C4 workspace 未运行；本项未改前端不重复前端门禁，百万规模 SKIPPED_NOT_REQUIRED。
- 后续备注：旧投影读仍可在本项受控执行；事实来源在任务 10—13 切换，并将相应直接事实分析消费者纳入同一交互预算。SQLite 不声称即时 SQL 中断。无 Schema／历史事实修改，无生产部署。

#### 9. 终态事务原子生成 USD

- 状态：已完成；进度：100%；检查点：C2。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：新请求不再存在终态已提交而适用 USD 尚未提交的中间态。
- 任务边界裁定：两类 USD 的计算／解析／原子写入／幂等必须一并完成；不更改事实 Schema、金融口径、历史数据或 Evidence 版本约束。
- 实施入口：crates/database/src/terminal_v20.rs、terminal_v19.rs 的 insert_terminal_graph；query_v2.rs 的 ensure_valuation_usd_projection、ensure_wallet_usd_projection、persist_usd_projection_kind；server/src/service/request_evidence/writer/persistence.rs、service/cost_analysis/mod.rs。
- 涉及范围：FX 事务内查找、成本与账本依据、缺失状态、写入错误、终态重试与 post-commit 触发。
- 证据引用：E5、E6；4.3。
- 预期结果：现有 USD 事实表由终态事务拥有；生产提交后处理停止生成 USD。
- 阻塞条件／解除条件：需要改变金额／快照／指纹业务语义或事实约束时先停止并取得审核；不得默认提升 Evidence 版本或修改 CHECK。
- 任务特有要求：共享同一连接，不调用嵌套 Runtime；不进行外部 FX 请求；DB 故障不能降级为 USD_FX_UNAVAILABLE；真实未知不能当 DB 故障拒绝原来允许的请求。
- 验收标准：两类适用条件、原币／USD／零额／未知、多组件精确汇总、失败全回滚、重试不重复扣款与 USD、旧 V2/V3 不改写、后加 FX 不变历史，全部有断言。
- 构建与验证检查点：V3 双库、领域测试、真实终态 Writer 集成；保留的统计中间阶段仍可运行。临时红态不允许。
- 实际完成：原 V3 算法移入连接所属函数，V19／V20 在 Cost／Settlement／实际 Ledger 后、原终态事务内生成适用 USD，无嵌套 Runtime／外部 FX／Schema 或 Evidence 变更。FX 截止、比例／日期／封闭元数据及原指纹顺序保持；缺失记录未知，真实错误回滚。合法但超出五币种 FX 范围的成本货币保持允许并记录缺失。重复 receipt 不换汇／扣款，后加 FX 不改变冻结事实；提交后处理不再生成，启动不恢复，维护启动 NoWork。见[原子 USD 验证记录](evidence/database-facts-only/atomic-usd.md)。
- 验证记录：新 Native V20 同一有限矩阵 SQLite 1 passed（18.50s）、受保护 loopback PG17 1 passed（59.67s）；两类 header／component 四故障点及 FX 完整性错误均比较全表行图回滚，重试不变；已知／未知／原币／USD／多组件／后加 FX／旧 USD 字节保留通过。相关五目标 22 passed／7 ignored，最终 USD helper 5 passed／1 ignored；纯领域计价 12、结算 6 passed；真实 Writer 1 passed（通知前实际读取已提交 USD）、退休命令审计 1 passed；旧 V2 migration SQLite 含于回归、明确 PG 1 passed（0.53s）。最新生产 check 零错误、fmt／当前源码 log_lint／diff 通过。早期 fixture／零额／部分小计错误预期已修正，不记为通过；C4 workspace 未运行，前端未改不重复门禁，百万规模 SKIPPED_NOT_REQUIRED。
- 后续备注：原领域的新非计费零额无钱包资格，仅估值 USD；历史 SETTLED 零额专门用例保留。任务 14 物理移除旧维护 API／不可达代码；中间阶段生产补齐已停止，旧统计通知依赖直到消费者切换后清除。未部署生产。

#### 10. 共享事实读取与精确聚合基础

- 状态：已完成；进度：100%；检查点：C2。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：建立管理、个人和后台可复用的事实选择、快照、精度及有界读取基础。
- 任务边界裁定：本项只提供有测试覆盖的仓储基础，具体消费者分别在 11—13 切换；不创建共享查询结果或临时持久化中间表。
- 实施入口：crates/database/src/statistics/operations_projection/source/query.rs、source/batch.rs 的事实读取；statistics/operations_read/edges.rs、scope.rs、source_scope.rs；statistics/self_usage/edge_sql.rs、aggregate.rs、statistics/wide.rs；新增 database/src/statistics/facts/。
- 涉及范围：固定查询计划、授权筛选下推、读取快照、批次、精确聚合与整数质量桶。
- 证据引用：E3、E14；4.2。
- 预期结果：事实读取逻辑有独立所属模块；纯领域计算复用，旧投影模块停止扩展。
- 阻塞条件／解除条件：发现只能通过新增索引／列改变支持范围才能通过时先展示查询计划和必要性，不能自行增加 DB 对象或缩水查询合同。
- 任务特有要求：不直接将边缘片段回退扫描扩为全范围 N+1；宽整数、负向账本符号和混币必须正确；当前／前周期使用一致快照。
- 验收标准：在没有任何统计投影数据的夹具中返回完整业务结果；有限批次、SQL 次数增长和内存结构可解释；极值／溢出与分组排序有针对性验证。
- 构建与验证检查点：V2、V4 的仓储／领域测试，双库 SQL 行为一致；旧消费者尚未切换时仍保持构建和原行为测试通过。
- 实际完成：事实 header／组件／数量／两类 USD／钱包及纯计价质量解释迁入 statistics/facts，FactSnapshot／Cell／Contribution／Totals 不依赖旧派生仓储；旧 writer 保留暂时适配和自己的刷新／预算。新增单连接／事务 fact fold、PG repeatable read readonly、有身份／冻结维度／时间过滤的 keyset，32 请求／256 组件／8192 数量上界，单 ID＋九项 child 查询。个人 owner 防 plan 篡改、显式 lifetime 与普通 1827 天、页间 Scope 检查、宽整数失败原子合并及未知／零／稳定排序完成。见[事实仓储基础验证记录](evidence/database-facts-only/fact-foundation.md)。
- 验证记录：新增仓储 SQLite 1 passed（1.73s）、明确隔离 PG17 1 passed（4.46s），旧派生输出／marker／rebuild 清空时 REQUEST 7、COMPONENT 6 parent／7 component、User 6／1、双范围和冻结名称正确；一页／2 请求页完全相同，实际 SQL 差 30、一个事务 owner；真实 Native Writer 首／后页间提交，同 snapshot 6／下一明确查询 7。facts 单元 7 passed，宽整数／原子失败／未知／零／钱包及 owner 范围覆盖；旧批次对照 1 passed／1 ignored（1.93s）、单个最大合法请求 1 passed／1 ignored（8.46s）。运营目标编译、最新生产 check 零错误、fmt／当前源码 log_lint／diff 通过。初始 fixture 列名错误已修正，不改 Schema、不计失败为通过；C4 workspace 待执行，前端未改不重复，百万规模 SKIPPED_NOT_REQUIRED。
- 后续备注：本项提供仓储基础及精确比较，不宣称已切换管理排名／全站响应。11—13 使用它接续；旧持久投影别名及 writer 由 14 删除。普通查询无持久状态／结果复用，通知短预算由其消费者独立拥有。无产品 DDL／历史事实修改，未部署。

#### 11. 管理统计及历史消费者切换

- 状态：已完成；进度：100%；检查点：C2。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：管理首页、运营统计、筛选选项及 Provider runtime 等读取完全使用事实。
- 任务边界裁定：服务、仓储、DTO 与相关页面同步替换才能维持合同，归为同一切换；保留实际指标与 Transform 例外，移除纯投影状态信息。
- 实施入口：server/src/service/metrics/operations.rs、operations/response.rs、query.rs、usage.rs、dashboard.rs、provider_runtime.rs；controller/statistics.rs、controller/stat、controller/provider_runtime.rs；crates/database/src/statistics/operations_read；front/src/components/OperationsStatisticsEvidence.vue、pages/usage-statistics/UsageStatisticsPage.vue、pages/dashboard/components/DashboardHomeOverview.vue。
- 涉及范围：两视图、金额指标、当前／前周期、趋势、排名、过滤与钻取、Dashboard 和 legacy 外观接口中的真实功能。
- 证据引用：E3、E13、E14；4.2、4.8。
- 预期结果：服务委托任务 10 的 facts 仓储；不读取 minute/day、operations_*、lifetime、summary 或成本复制投影。
- 阻塞条件／解除条件：业务输出与独立事实 oracle 不一致时先定位口径；不能以原投影数据过期作为任意改变指标的理由。
- 任务特有要求：分页排序在完整匹配集合上定义；快照、范围、标签与覆盖一致；不出现固定 READY 和虚构 data_updated_at；查询无隐式写入。
- 验收标准：同一夹具管理结果与事实 oracle 一致；授权、过滤组合、Provider/模型冻结标签及钻取正确；目标接口在派生表无数据时可用；前端不依赖退休元数据。
- 构建与验证检查点：V2、管理 HTTP 测试、相关前端状态及构建；临时红态不允许。
- 实际完成：管理两视图当前／前周期／趋势／完整集合精确 limb 排名及冻结 options 已切换 facts；选中组有界折叠、单事务 lifetime／资源及 PG 逐语句剩余预算完成。Dashboard 同事务、Provider runtime／legacy 统计接入独立共享准入，兼容用量精确数量改为十进制字符串，原角色／partial／non-final 去重不变；显式 epoch-zero lifetime cutoff 和非法输入闭合。管理响应／前端／OpenAPI 退休水位／pending_projection／旧状态；query_complete 只表示保留事实查询完成。见[管理事实验证记录](evidence/database-facts-only/management-facts.md)。
- 验证记录：最终 SQLite 1 passed（2.55s）、专用 PG17 1 passed（8.45s）；27 类派生数据为空时原始行用量 oracle、全视图／分组／金额／排序／分页、跨 i64、联合筛选、前周期／趋势／冻结身份、真实跨阶段 Native 提交 snapshot 及只读行图通过。真实管理 HTTP 最终 2 passed（34.59s）；admin／manager／user／匿名权限、闭合 schema、legacy 和 Records 钻取均验证。共享准入服务 2 passed（1.37s）；PG 逐语句预算 1 passed（4.51s）；当前生产 check 零错误、log_lint／最终 fmt／diff 通过。前端最终 697 passed、build／i18n 双语 5319 零 warning／security 通过。初次清理锁、fixture 监督缺失及 helper 中间编译时序问题均已解决且未计通过；PG 0 用例选择明确作废，以完整名称 1 passed 为准。宽 workspace／release 留 C4，百万规模 SKIPPED_NOT_REQUIRED。
- 后续备注：运行入口核对确认原文列出的 legacy 旧文件已不参与编译；活跃入口均已验证，没有停止功能或隐藏 fallback。旧实现及 writer 由任务 14 删除。无产品 DDL／历史改写／上线，本项独立验证闭合；顺序进入任务 12。

#### 12. 个人首页、统计及历史消费者切换

- 状态：已完成；进度：100%；检查点：C2。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：三种身份自己的首页、统计、钱包和历史查询保持 User 绑定并直查事实。
- 任务边界裁定：个人仓储、服务响应与页面合同共同切换；已经正确直查的记录／账本仅清理残余依赖，不重构事实结构和扣款。
- 实施入口：crates/database/src/statistics/self_home.rs、self_usage.rs、self_usage/history.rs；query_v2/self_records.rs、query_v2/self_wallet_pricing.rs；server/src/service/self_account/statistics.rs、statistics/response.rs；controller/me/home.rs、statistics.rs、credit.rs、records.rs。
- 涉及范围：当前／历史拥有者边界、Key 生命周期、终身总数、个人趋势、模型分组、真实扣款和游标。
- 证据引用：E3、E9、E10、E14；4.2、4.5。
- 预期结果：删除 statistics_self_*、statistics_lifetime 等读取依赖；个人查询使用事实仓储和任务 8 预算。
- 阻塞条件／解除条件：出现其他 User 数据泄露、钱包金额偏差或老 Key 历史归属改变时必须修复后继续。
- 任务特有要求：禁止恢复全局 Key 钱包语义；角色转换不改变历史所有权；累计统计不被单次查询跨度截断；前端不重建页结果缓存。
- 验收标准：admin／manager／user 的个人页结果按当前 User 隔离；原币与 USD 缺失区分、宽整数、零额、旧 Key、分页和账号切换测试通过。
- 构建与验证检查点：V2、V3 个人部分；pre1_self_statistics、pre1_self_credit、pre1_user_console_http 及相关前端测试；临时红态不允许。
- 实际完成：个人首页／usage／历史选项委托 facts，同事务 User／币种／头／趋势／两完整集合 rank/page，显式 lifetime cutoff 及空周期完成。个人 DTO／UI／OpenAPI 退休状态／水位，未知／pending／部分钱包依据仍来自真实扣款。记录 count／page／32 请求批次数量同事务，u128 精确字符串替代无溢出证明的 SUM；原角色／分类／所有权保持。首页／记录／钱包共享独立读取预算、typed 400／404／明确忙／超期和 PG 剩余期限。见[个人事实验证记录](evidence/database-facts-only/personal-facts.md)。
- 验证记录：最终 SQLite 1 passed（1.97s）、专用 PG17 1 passed（5.48s），无派生数据 User 8／1、外 Key 空结果、联合筛选／分页、宽数量／记录、posted ledger oracle、时钟前推 2000 天 lifetime、真实跨阶段 Native snapshot 及只读图通过。真实 HTTP 最终 1 passed／4 ignored（58.70s）；控制器 2／1 ignored、服务 33、console 仓储 1／1 ignored、钱包 5／5 ignored、指定 PG 钱包并发 1 passed。规定旧个人统计首轮 14 passed／1 failed／15 ignored；过时四 marker 断言按任务 9 同步六 marker 后单独 1 passed（3.62s），未冒充整套重跑。前端最终 697、build（1.19s）／i18n 5319／security 通过；最新生产 check／当前源码 log_lint／最终 fmt／diff 通过。没有未解释的失败；宽 workspace／release 留 C4，百万规模 SKIPPED_NOT_REQUIRED。
- 后续备注：个人目录的业务配置缓存仍属保留范围。无产品 DDL／历史修改／上线；旧模块由任务 14 删除。本项独立验证完成，顺序进入任务 13。

#### 13. 通知事实评估及退休告警收尾

- 状态：已完成；进度：100%；检查点：C2。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：后台规则改读事实，并安全退出已退休的告警范围。
- 任务边界裁定：事实评估、退休规则判定、活动事件及发送准入须同时一致；只进行 4.7 已授权状态收尾，不删通知表、不重写配置。
- 实施入口：crates/database/src/operations/quality.rs、source.rs、budget.rs、repository.rs；server/src/service/operations/evaluation/projection.rs、coordinator.rs、owners.rs、events.rs、delivery.rs；crates/domain/src/operations/rules.rs、event.rs。
- 涉及范围：质量直方图、成本完整性、短预算推进、退休键、历史读取、pending gate 与未知发送结果。
- 证据引用：E7；4.7。
- 预期结果：评估不访问统计投影；旧 owner／PendingProjection 停止产生新告警，活动记录依现有状态机结束。
- 阻塞条件／解除条件：退休范围数据超出已授权键或需要改约束时停止该扩展并审核；无权扩大为任意旧通知清理。
- 任务特有要求：历史枚举不删；未知或部分覆盖不能当“正常”；DISPATCHING 不回写未发送；启动收尾与 delivery 准入不存在旧通知抢发窗口；不为性能日志 Writer 新增主动通知规则。
- 验收标准：V7 全部场景；旧配置加载、编辑其他规则、历史页面均正常；多页关闭可恢复；4 个批准状态表的变化可解释且计数一致；真实通知规则领域口径保持。
- 构建与验证检查点：pre1_operations_notifications、pre1_operations_notifications_http、pre1_operations_runtime 和通知服务测试；临时红态不允许。
- 实际完成：terminal／cost 原始事实读取、scope SQL 条件、500 分页／5 秒短预算；FactQualityJob 完整收到时间窗复用整数直方图／P95并复核源边界。纯领域精确退休五键，settings 保留且 CAS 双层禁止新增／重启，effective／每页 active 收尾停用；claim 开始 attempt 前识别退休，现有 close_by_configuration 事务更新 event/stage/outbox/gate，DISPATCHING／UNKNOWN／lease 语义保持。前端 selector 退休及历史 badge、文档同步；没有 DDL、配置重写或财务／源事实修改。
- 验证记录：领域退休专项 1 passed；pre1_operations_notifications 最终 25 passed、25 ignored（22.18s），指定 PG 退休专项 1 passed（1.16s）；通知服务 94 passed、12 ignored（15.47s），指定 PG Native 质量专项 1 passed（2.19s）；真实 HTTP 1 passed、1 ignored（9.09s）；runtime 联合集成 1 passed、1 ignored（90.14s）。前端 698 passed、build 2.46s、i18n 5320／5320／0 warning；production check 0 errors／248 既有 warnings、log lint／fmt／diff check 通过。首轮旧投影状态断言及 runtime 夹具同查询槽自等待已修正，最终门禁独立通过。详见[通知事实验证记录](evidence/database-facts-only/notifications-facts.md)。ignored 不作 PG 通过证据，百万测试／旧容量矩阵 SKIPPED_NOT_REQUIRED。
- 后续备注：前端不轮询不影响服务端通知评估与投递任务继续运行。

#### 14. 删除派生写入、维护 API 和配置

- 状态：已完成；进度：100%；检查点：C3。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：在物理删表前消除所有退休机制的生产依赖。
- 任务边界裁定：已完成读取切换后，删除 writer／sink／worker／API／配置及对应死页面；此任务尚不 DROP 表、不移除 64 Feature。
- 实施入口：server/src/service/metrics/service.rs、dispatch.rs；service/cost_analysis/mod.rs；request_evidence/writer/sink.rs；lifecycle/workers.rs、supervision.rs；controller/metrics/mod.rs、cost_analysis/mod.rs；config/metrics.rs、cost.rs；crates/database/src/statistics/recovery.rs、ingest_batch、summary.rs、query_v2.rs；终态统计 marker 插入；crates/database/src/runtime/execution.rs、lifecycle.rs 的 projection_pool 分支。
- 涉及范围：4.8 路由清单、专属 DTO／权限／审计 descriptor／OpenAPI、成本维护／USD 补齐组件、配置生成及运行时监督。
- 证据引用：E2—E7、E10；4.1、4.7、4.8。
- 预期结果：当前启动、请求提交、通知、查询和关机不再访问 29 张待删表；两个 retired Worker 不留空壳，保留真实 post-commit 职责。
- 阻塞条件／解除条件：发现未映射消费者先用既定事实合同迁移；需要新数据库对象时审核，不能保留隐蔽投影或停止真实业务来绕过。
- 任务特有要求：保留 cost_analysis/time 等仍被使用的纯工具；历史审计／通知枚举可读；普通 Prometheus 指标仍只反映当前进程；退休配置在检查器与升级说明有明确处置。
- 验收标准：逐一请求退休 API 不再提供旧功能；前端无死入口；生产依赖扫描证明 29 表零运行引用；保留例外仍可访问；监督／启动／退出／持久化屏障测试正确。
- 构建与验证检查点：Rust／前端相关完整测试、路由和配置门禁。测试中纯旧投影实现断言退休，事实／安全断言迁移；临时红态不允许。
- 实际完成：删除两个 reconciliation worker／维护路由／审计 descriptor／专属 UI／配置字段和无人使用的旧 sink fanout；监督 12 task，纯 time／Provider window 和真实 credit post-commit 保留。数据库 NORMAL pool、terminal／USD marker、旧统计仓储及维护／repair 模块删除；纯 query/page/record predicate 迁入 facts owner。历史 step-26 初始化仅留在 bootstrap，最终边界在任务15切换。测试按当前 Native 事实和权限／财务合同迁移，无 nop维护／假READY／恢复writer。
- 验证记录：完整 API lib 1546 passed／42 ignored（407.07s）；DB lib 164 passed／15 ignored（47.00s）、八个受影响目标43 passed／32 ignored（59.45s）；指定PG管理／个人／原子USD各1 passed（9.71s／7.21s／74.50s）、历史UNKNOWN HTTP 1 passed（1.95s）。管理HTTP2 passed（31.00s）、审计HTTP1 passed（140.63s）、个人矩阵1 passed（62.59s）、post-commit20 passed（3.84s）、12-task runtime1 passed（96.45s）、CLI10 passed（0.07s）。前端698 passed／build3.02s／i18n5320；production check0 errors／246 warnings；ConfigSpec生成逐字一致／最终log lint／fmt／diff check通过。两套原114表和52历史SQL hash不变。中间失败及修复详见[清理证据](evidence/database-facts-only/cleanup.md)，不计为通过；百万与旧容量矩阵SKIPPED_NOT_REQUIRED。
- 后续备注：历史 SQL 和历史验收记录不因关键字扫描而删除；基准代码不得反向迫使生产保留旧实现。

#### 15. 双库增量迁移与 32 列收敛

- 状态：已完成；进度：100%；检查点：C3。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：只实施白名单内 DDL，并使完整应用在无 64 Feature 下可编译、启动。
- 任务边界裁定：成对 migration、bootstrap 最终状态、当前 Schema／模型和 Feature 收敛不可分割；不改变历史 26 步及保留事实结构。
- 实施入口：新增 migrations/sqlite_r102/2026-10-12-090000_facts_only_queries/up.sql 与 postgres_r102 对应目录；crates/database/src/bootstrap/mod.rs、bootstrap/statistics_summary.rs、schema/sqlite.rs、schema/postgres.rs、schema/mod.rs、crates/database/Cargo.toml；新增受保护的 facts-only 双库迁移测试。
- 涉及范围：29 表、9 触发器、PG 9 函数、3 索引、27 步注册及最终结构验证。
- 证据引用：E1、E2、E6；4.1、4.9。
- 预期结果：正常启动自动达到 85 张当前业务表，最大 28 列；旧镜像不可直接读取新结构的边界明确。
- 阻塞条件／解除条件：清单外 FK／对象依赖、同名异定义索引或链漂移必须先获得具体审核；不借 CASCADE 或重建保留表推进。
- 任务特有要求：先删附属触发器／函数，再依赖顺序删表；最终启动验证不能访问摘要表；旧 source_* 测试 Schema 保持冻结语义；不得执行 USD 历史补齐或事实重写。
- 验收标准：空库、支持的历史前缀、26→27、重复启动、失败回滚及保留事实摘要相同；双库实际 catalog 差分仅有白名单；FK 检查通过；无 64 Feature 的生产与测试构建通过。
- 构建与验证检查点：V1、V11；cargo test --locked -p cyder-database、相关服务器集成、生产 release 构建。临时红态不允许。
- 实际完成：成对第27步只DROP批准29表／各9触发器／PG9函数、新增3非唯一索引；历史52 SQL hash不变。当前Schema85表最大28列，所有保留字段逐列／类型与基线一致，source_*原样；64 Feature移除。普通startup同事务应用历史26SQL后27，无废弃摘要扫描；历史26初始化只用于真实历史边界。最终校验85业务表／原列数／索引、退休表／PG函数缺席，保留无关既有对象。
- 验证记录：完整DB315 passed／0 failed／139 ignored、exit0；SQLite bootstrap5 passed／1 ignored（2.29s）、指定PG全部16—26前缀／3冲突回滚／重启1 passed（18.46s）；真实V19/V20金融26→27 SQLite1 passed（1.56s）／PG1 passed（5.10s），85保留表全列数据及PK/FK/CHECK/UNIQUE/default/trigger/index／保留PG函数定义完全相同、金融摘要相同、启动／重启旧Source读取0。最新release0 errors／243 warnings，32 Feature resolved且64缺席；12-task runtime1 passed（99.81s）、真实管理／个人HTTP3 passed（84.08s）、fmt／diff check通过。中间旧26/marker断言修复及ENOSPC构建恢复均如实记录，[迁移证据](evidence/database-facts-only/migration/README.md)与两个JSON可复核；不作百万／容量验证。
- 后续备注：只使用隔离测试数据库验证迁移，本任务不授权对生产实例执行破坏性测试。

#### 16. 双库整体验证及有限新旧比较

- 状态：已完成；进度：100%；检查点：C4。
- 优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：证明目标 Schema 下端到端行为正确、资源有界且可观测。
- 任务边界裁定：整合前述任务的正确性／故障测试并补齐跨模块路径；不重跑上一阶段性能矩阵，不要求证明所有历史查询快速。
- 实施入口：crates/database/tests/pre1_operations_statistics.rs、pre1_self_statistics.rs、pre1_self_credit.rs、pre1_operations_notifications.rs、usd_amount_kind_migration.rs；server/tests/pre1_operations_statistics_http.rs、pre1_user_console_http.rs、pre1_operations_notifications_http.rs、pre1_operations_runtime.rs；任务 2—8 新增测试。
- 涉及范围：真实终态提交→USD→事实统计→通知→日志→管理员导出完整链路，以及关机／重启与前端手动交互。
- 证据引用：E14；第 5 节。
- 预期结果：V1—V9 证据完整，同一有限数据集的新旧查询结果和资源记录可对照。
- 阻塞条件／解除条件：必跑门禁失败先修复对应已授权实现；PG 缺失单独标记，准备受保护测试环境后解除。
- 任务特有要求：对随机／并发测试使用可复现控制，不依赖真实睡眠等 300 秒；所有输出从事实验证；统计／USD／日志故障不得串扰其他实例。
- 验收标准：双库金额、权限、范围、取消、通知收尾、日志丢失／导出和全站无轮询全部通过；运行 broad tests 时不解禁百万用例；实际前后数据、时间和限制如实记录。
- 构建与验证检查点：V1—V9 全部相关必跑项；工作区测试、前端测试／构建和日志 lint；临时红态不允许。
- 实际完成：完成最终Schema整体验证、合法Native宽数量精确读取及共享预算修复；双库有限新旧对照逐字段解释USD和退休积压差异。
- 验证记录：最终Schema合法Native wide-record SQLite／PG精确和只读验证通过（PG3.23s），DB records/r102/personal15 passed（4.46s）；front699／build2.54s／i18n5320；两库24新观测与旧24对照已实测并逐项解释原子USD覆盖变化，非USD领域值相同；Transform quick 11/11及7/7闭合。共享2槽类型化读取在API回归中通过，修复后真实管理HTTP2 passed（37.47s）／个人矩阵1 passed（77.92s），生命周期3 passed（2.14s）／协调器1 passed（0.44s），log lint通过；最终workspace退出0，72条测试结果合计3369 passed／0 failed／186 ignored（未解禁规模测试）；[整体验证证据](evidence/database-facts-only/system-validation.md)。
- 审查补充验证：审查后当前前端703 passed／0 failed（含4项新回归），build4.01s／i18n5320／security通过；后端运行逻辑未变，原workspace与双库证据复用。[修复证据](evidence/database-facts-only/review-fixes.md)。
- 后续备注：有限测量只证明这些夹具和环境，不写生产容量或收益百分比保证。

#### 17. 配置、部署及操作文档交付

- 状态：已完成；进度：100%；检查点：C4。
- 优先级：P1；难度：中；任务量：M；上下文风险：中。
- 目标：交付与代码一致的升级、配置及日志导出说明。
- 任务边界裁定：纳入生成配置、Docker 本地演练、运行文档及旧陈述清理；不修改原历史任务验收结论，不自动发布生产。
- 实施入口：config.example.yaml、deploy/minimal/config.example.yaml、deploy/full/config.example.yaml、deploy/minimal/compose.yaml、deploy/full/compose.yaml、Dockerfile；docs/backend-architecture.md、docs/observability.md、docs/operation-audit.md、docs/operations-notifications.md、docs/portable-config.md、AGENTS.md；新增 docs/performance-logs.md。
- 涉及范围：300 秒缺省／覆盖、退休配置删除项、29 表及不可直接旧镜像回退、日志目录与限额、管理员导出流程和后续分析资料。
- 证据引用：E11、E12；4.4、4.6、4.8、4.9。
- 预期结果：普通 Docker 升级演练成功，服务可读事实且导出文件在容器更新后仍有原始日志来源。
- 阻塞条件／解除条件：发布资产、配置或说明与实现不一致时同步修复；无法运行 Docker 时说明环境阻塞，不冒充完成演练。
- 任务特有要求：check config 仍离线且无副作用；不新增日志 CLI、环境覆盖、热配置接口或手动 migration 机制；目录持久化沿用现有挂载。
- 验收标准：生成示例一致；只提供实际支持的字段／接口；隔离旧库容器升级、重启、管理员下载及日志轮转可验证；文档明确数据保留与已知缺口；明确标记生产发布状态。
- 构建与验证检查点：V10；构建后的镜像与实际配置样例演练；修改配置／UI 后重跑其对应门禁，临时红态不允许。
- 实际完成：运行／升级／USD／查询／性能日志说明及监控12任务资产同步；生成样例一致，完整镜像构建、真实旧容器26→27正常自动迁移／新容器更换、管理员导出／轮转、旧镜像拒绝新库及完整备份恢复演练完成。
- 验证记录：三配置离线check valid／0警告／无目录写；两Compose解析；最新release退出0，Docker镜像ID3afa39ed1532；85保留表两次全行摘要相等、两个真实gzip完整，上一轮1167记录逐条保留、临时文件清理、collector确定丢失0，正常容器停止均exit0；Prometheus12规则／15场景、前端资产4／security、文档链接及diff通过，[交付证据](evidence/database-facts-only/deployment/README.md)。
- 审查补充验证：审查修复后的正常Dockerfile重建退出0，当前镜像f164c44c623e；原3afa镜像的后端自动升级／重启／日志演练证据原样保留，不冒充新镜像重复演练。[修复证据](evidence/database-facts-only/review-fixes.md)。
- 后续备注：后续用户提供日志时，以导出元数据中的版本、采集设置和丢失信息解释结果，不默认认为样本完整。

#### 18. 最终范围审计与完成记录

- 状态：已完成；进度：100%；检查点：C4。
- 优先级：P0；难度：高；任务量：M；上下文风险：高。
- 目标：确认目标实现、白名单、验证和文档共同达到交付条件。
- 任务边界裁定：审计属于本计划已授权工作；范围内遗漏修复后更新记录。新数据库变化必须先审核，新的性能优化留到后续阶段。
- 实施入口：本文全部控制字段、白名单、验证矩阵和各任务记录；最终 git diff、双库实际 catalog、依赖 Feature、路由／配置／前端定时器扫描及 Docker 演练证据。
- 涉及范围：功能完成度、事实保留、日志／导出、监督与退出、历史例外、任务与运行文档一致性。
- 证据引用：E1—E14；第 1、4、5 节。
- 预期结果：交付说明列清已实现、真实验证、未上线状态和后续用户导出工作，不留下未说明的旧路径。
- 阻塞条件／解除条件：任何必跑验证缺失、白名单外变更或目标不满足均不能标记完成；补齐证据／修复／取得范围变更审核后解除。
- 任务特有要求：复用仍有效的门禁结果，无新变更不重复耗时验证；失效结果重新运行；不能以预算、任务文档写完或本地构建代替业务完成。
- 验收标准：全部任务符合目标；29 表／3 索引／附属对象／告警状态差分可解释；例外及历史事实保留；无生产查询缓存与业务轮询；所有必要测试有真实结果；无未批准数据库修改。
- 构建与验证检查点：V1—V11 全部有有效结果，V12 为 SKIPPED_NOT_REQUIRED；更新本文进度、检查点、最终结论及完成记录，V13 按实际状态填写。
- 实际完成：完成全diff、双库Schema／catalog／DDL白名单／原52 SQL／Feature、运行引用／timer／权限／例外和任务记录审计；修复CI旧容量入口与退役driver、接入有限PG选择器，清单脚本防原证据覆盖。范围内遗漏闭合，未引入清单外DDL或历史事实改写。
- 验证记录：独立final-audit.json结构断言通过，实际双库27／85／max28、原52哈希及85列定义不变、SourceSchema无差分；actionlint完整退出0，7选择器各1真用例，受影响OpenAPI1 passed、fmt／diff通过；复用当前workspace3369／front699／release／Docker有效门禁；V1—V11已填实际结果，V12 SKIPPED_NOT_REQUIRED，V13尚未上线。[最终自检与优化项](evidence/database-facts-only/final-audit.md)。
- 审查补充验证：审查发现的3项遗漏已修复；CI删除两个退役目标及无用库准备，Cargo metadata独立核对24个真实目标，新增常驻守卫和组件行为回归4项通过，完整actionlint及当前703前端／build门禁通过；未执行完整线上CI。[修复证据](evidence/database-facts-only/review-fixes.md)。
- 后续备注：完成本计划后，下一轮数据库事实结构优化和基于生产日志的热点优化分别另立需求。
