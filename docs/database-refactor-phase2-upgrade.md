# 数据库二期升级与恢复（第 29 步）

当前 SQLite/PostgreSQL 成对迁移链为 **29 步、55 张业务表、489 列，最大表 28 列**；另有 Diesel 登记表，共 56 张物理表。新增版本 `20261020120000`，目录 `2026-10-20-120000_database_refactor_phase2`。前 28 步 SQL 和一期转换边界保持冻结。目标字段、清理/保留动作以[目标 manifest](../crates/database/tests/fixtures/database_refactor_phase2/target-manifest.json)为准。

本文描述已经实现并在隔离环境验证的行为，未执行真实部署。完整合同见[二期任务](../task/database-refactor-phase2.md)，成套恢复见[任务32](../task/evidence/database-refactor-phase2/32-verification.json)，最终回归见[任务35](../task/evidence/database-refactor-phase2/35-verification.json)。[一期说明](database-refactor-phase1-upgrade.md)仍只描述第 28 步的历史行为。

## 结构与不可逆数据变化

请求和计价的核心四表共 82 列：

| 表 | 列数 | 当前职责 |
| --- | --- | --- |
| `request_record` | 28 | User/Key/模型/Provider 身份、协议、状态和请求时间 |
| `request_record_data` | 28 | 普通用量/三口径金额/时序摘要，以及 `detail_json`、`billing_json` |
| `request_record_tool` | 12 | 实际进入请求事实的工具身份、各口径 USD 份额与问题摘要 |
| `request_artifact` | 14 | 正文捕获、存储状态、大小及完整性元数据 |

新终结写入采用 Evidence V22，由归一化和冻结计价生成一份结果，Writer 原子提交请求事实、适用附属记录和实际钱包扣款。列表、排序和普通统计读取普通列；显式展开明细时才读 JSON。不保留旧 Usage/Cost/Settlement 表作为兼容读端，不按当前价卡重算历史。

**第 29 步清空以下 26 张源表的数据：**

| 范围 | 精确表集 |
| --- | --- |
| 请求图 14 | `request_record`、`request_record_detail`、`request_channel_api_snapshot`、`request_execution_component`、`request_usage_fact`、`request_usage_quantity`、`request_diagnostic`、`request_image_result`、`request_image_spec`、`request_artifact`、`request_diagnostic_context`、`request_transform_segment_projection`、`request_transform_issue_projection`、`request_sensitive_content_summary` |
| Cost/USD 7 | `cost_fact`、`cost_component`、`cost_line`、`cost_issue`、`cost_component_schedule_ref`、`cost_usd_fact`、`cost_usd_component` |
| 钱包历史 4 | `credit_transaction`、`credit_settlement`、`credit_settlement_component`、`credit_adjustment_receipt` |
| 周期历史 1 | `credit_replenishment_cycle` |

清理后，以下 **20 张旧表退出 schema**：上述请求图中的 `request_record_detail`、`request_channel_api_snapshot`、`request_execution_component`、`request_usage_fact`、`request_usage_quantity`、`request_diagnostic`、`request_image_result`、`request_image_spec`；上述全部 7 张 Cost/USD 表；`credit_settlement`、`credit_settlement_component`；`fx_rate_observation`、`fx_rate_source_state`、`credit_balance_projection`。仍保留同名的表按新合同重建，并新增 `request_record_data`、`request_record_tool`，不是删除全部 26 张清理表。

| 保留范围 | 第 29 步处理 |
| --- | --- |
| User、密码、角色、TOTP/恢复码、Key/Credential、组及成员 | 保留归属、身份、Secret、启停及合法版本；不再次乘千转换时间 |
| Provider/Credential、物理/Logical 模型、Patch、诊断选择、敏感策略 | 保留配置；读取和权限继续遵循固定身份合同 |
| 日历、模型场景及价卡绑定、调价规则 | 保留；从 Source28 升级不再次执行一期的统一 `VALUATION_ONLY`/无卡重置 |
| 钱包 | 保留 User 和币种，User ID 成为账户主键；available/consumed/unknown exposure 全归零，不造结转或抵消流水 |
| 钱包修订 | 旧余额 projection 的 revision + 1；更新时间取旧账户时间、旧余额时间、迁移时间的最大值，检查溢出 |
| 旧 CLOSED 钱包 | 删除独立 status/closed_at 限制，报告受影响 User；`users.is_enabled` 不变，不自动启用或停用 User |
| 计划 | 仅保留已有计划，停用，清空 next schedule 和 last processed key；revision + 1，保留创建时间 |
| 计划版本 | 按最大 `version_no` 保留最后保存版本及原 ID/创建时间，包括原尚未生效版本；其他旧版本退出，不按 effective_from 选择较旧版本 |
| FX | 只保留迁移时当前有效的 USD→CNY 事实、精确比率、ID/生效时间及真实来源信息；保留自动开关；无事实不补造 |
| 浏览器会话 | 同一事务撤销全部 admin/manager/user 旧会话；已经撤销的行不重新激活；密码和 TOTP 不重置 |
| 审计、运维设置/事件/投递 | 原记录、载荷、状态和租约保留；指向已清请求的链接安全缺失，不伪造关联或批量重发 |

直接从 Source28（73 表/667 列）进入 29 才适用上述保留条款。从连续 16—27 步源升级会先执行原第 28 步的一期转换/重置，再执行 29；不会跳过一期边界。新建模型仍默认 `COST_ONLY`、无卡，缺价保持 Unknown。

准备阶段先验证源 catalog、canonical hash、归属、基数及保留引用，再在同一外层事务完成转换、清理、重建、约束校验和登记。坏 hash、非标准单位、仍有保留引用的不支持币种、名单外强引用或整数溢出使整笔迁移失败，不扩删、不改价、不留下 staging。错误只输出受控代码、表/字段路径和数字身份，不输出 Secret、正文或原始行。

## FX 与 Pricing V5

`fx_rate_fact` 恰好九列：`id`、`base_currency`、`quote_currency`、`rate_numerator`、`rate_denominator`、`source`、`provider_date`、`manual_reason`、`effective_at`。保存精确正有理数，来源为 ECB/MANUAL，只新增 USD→CNY 行；反向计算交换分子/分母。API 的 `rate_picos` 是输入/展示映射，不是新增数据库列。开关使用封闭业务设置 `fx.automatic_enabled`，不恢复任意 System Config。

**没有有效 FX 时，四种核算模式的模型派发都被阻止。** 登录、基础 health/ready 和管理读取仍可用；失败请求保留未派发事实，不造上游用量或扣款。在管理端 FX 页面取得自动结果，或人工输入 1 USD 对应的 CNY 数值后再开放业务。不存在预置参考汇率。已有有效事实时，刷新失败显示异常但继续使用最后有效值。

人工提交携带同一状态的 `expected_revision` 和 `expected_fact_id`（无事实为 NULL），保存同时关闭自动开关；目标已满足可返回现状，真正冲突要求显式检查后再提交，不自动替换期望值重放。自动刷新丢弃过期在途结果。每个模型请求在派发前冻结当时已提交且生效的一份 FX，执行期间更新不替换本请求版本。最近刷新时间/错误属于本进程内存，重启不以事实生效时间冒充最近成功抓取。

Pricing V5 删除所有可编辑 `pricing_quantity`：Token 固定每 **1,000,000**，Image 和 Request Count 固定每 **1**。标准/周期分支、总输入阶梯、图片规格及默认价均使用该固定单位。USD/CNY 价卡的合法单价、ID、时间线、取消/归档和绑定保留并重算 V5 payload/hash；非标准旧基数使升级失败，不自动换算或舍弃价项。其他币种整卡仅在没有保留引用时删除，否则先在旧版本处理引用再升级。

金额以整数 picos 保存，价卡和请求/统计金额、数量通过十进制整数字符串传递。各主体应用自己的倍率并执行非负 half-up 一次；请求总额不再次调价。缺价/未知用量不冒充免费零；钱包参与模式必须有有效的场景价卡绑定。管理接口和编辑器不接受旧可配置基数。

## 钱包、计划与读端

钱包由 User 唯一拥有，Key 是从属凭据；没有独立钱包 ID 或关闭开关。晚到的已接纳请求可使余额为负。手工 ADD/DEDUCT/SET_TO 仍接受最多六位小数所对应的安全整数 micros，流水保存精确 picos；同一 `operation_id` 重放返回原回执，不按当前余额重算历史结果。合法零 SET 可以只有回执、没有伪造流水。

保存计划不隐式启用，编辑保留原开关；启用/停用是独立命令。FIXED_GRANT 上限可空表示不限，也允许低于额度。User 停用不改写计划启停状态，调度不为停用 User 发放；恢复后只按当前规则处理当前周期，不自动补历史周期。启用 TOP_UP_TO 可按正常规则即时补足。个人 credit 的周期列表独立展示真实规则版本、时区边界、执行前余额与实际流水，不从当前钱包反推历史。

管理记录默认计价，可切换成本/实际钱包口径；个人始终绑定当前 User 的钱包口径。明细读保存的 `billing_json`，非钱包价格不向个人泄露。已知实际扣款 0 仍是已知值，计价/用量未知及结算不完整另列；不因它们生成未来待扣款，也不自动补扣。

请求总量/排名默认读普通摘要；仅展开模态/用量细分时读取 JSON。工具只占保存的金额/用量份额，主请求次数只计一次，工具不增加独立调用或 TPS。生成 TPS 和端到端 TPS 各自按合格成功样本求总比率，不平均逐请求比率；近似只标 `≈`。输入已知且缓存读为零时显示 0%，不是不可用。

操作审计格式不重写。MISSING_FX、PENDING_PROJECTION 及两旧 reconciliation owner 的六个运维键已退役，由现有机制按 CLOSED_BY_CONFIGURATION 分页关闭并在 claim 前设屏障；在途投递保留实际/未知结果。NO_SAMPLES/UNAVAILABLE 不能证明恢复。通知不参与代理计价事务，也不新增诊断恢复、审计前后值或投递结构优化。

## 操作顺序

1. 准备匹配的新程序/UI、选定 YAML 与恢复介质，运行 `cyder-api check config --format human`。检查只读、不联网、不迁移，不能证明外部连接或凭据有效；没有新增迁移产品命令。
2. 在入口停止新业务，让旧进程完成现有两阶段 shutdown、请求/stream grace、Evidence/Artifact Writer drain 和数据库关闭。新旧程序不得并发写同一数据库、对象前缀或 cache namespace。
3. **在新程序和清理器启动前形成成套备份**：旧二进制/镜像及 UI、完整一致性 DB、实际 Local 根或 S3 桶/前缀对象、选定 YAML、JWT 与当前/previous 加密密钥。保持目录 0700、Secret YAML 0600，不输出内容或凭据。SQLite 关闭后备份，或使用包含 WAL 的一致性方式。
4. PostgreSQL 使用可恢复的**物理备份及所需 WAL**，检查备份并实际恢复到隔离实例。本项目严格验证源列布局和约束目录；验收发现 `pg_dump` 逻辑还原会压紧已删除列的序号、改写约束表达式树，不能替代已演练的精确恢复。不要放宽 catalog/hash 校验来接收它。物理恢复按集群边界规划，使用隔离实例保护其他业务。
5. 用独立 DB、对象存储位置、cache namespace 和合成凭据演练正常 `cyder-api serve`。支持空库和合法连续 16—28 步源；已经 29 的普通启动仅校验，不再次归零、停计划或撤销新会话。不能手改标记或将非连续/未知 schema 当支持源。演练关闭自动 FX 外部路径并发布本地人工事实，Provider/通知固定本地接收器。
6. 核对 29 个登记、55/489/最大28 catalog、四请求表列数、26 表限定清理、20 表退出、完整 FK/不可变约束、无 staging；核对保留身份/Secret/组/配置/审计/通知、钱包/计划状态及受影响 CLOSED User。新登录验证三身份权限/TOTP、Key/组准入、FX 初始化、实际计价/单笔扣款、读取和正常关闭，再决定真实切换。真实部署仍需后续明确指令。

新钱包缓存使用 `credit_balance:v3` 和 User ID/单修订。旧 v2 不读取、不迁入，按原 TTL 退出，不清空 Redis 全库。恢复演练使用独立 namespace，不能把旧运行缓存直接带回新事实。

## 正文回收与回退限制

SQL 只清正文元数据，不删除外部对象。正常 ArtifactReconciler 依据对象原修改时间、`orphan_grace`、活跃 Writer 和当前 DB 引用渐进回收当前可访问后端；DB 查询失败不能证明无引用，必须跳过删除。已超过宽限的旧对象可能在新进程第一次 tick 被删除，不能等升级后才补正文备份。没有迁移专用删除器或旧存储位置遍历，也不承诺 SQL 提交时正文已清完。

迁移未提交失败时，原 schema、数据、约束、触发器和连接设置整体恢复，29 不登记，可排除原因后重试。**提交后没有能恢复丢失历史的 down.sql。** 旧程序拒绝 29，不能用旧程序打开新 schema 或改登记绕过保护。

回退先停新服务、独立保留新环境，再恢复匹配的旧程序/UI、旧 DB、正文、YAML/Secret 与隔离缓存；数据库快照本身不构成正文恢复集。恢复旧快照会放弃切换后的新请求、钱包和会话事实，新数据不能自动合回旧库。需要保留它们时保留新环境并另行验证前向修复，不宣称无损降级。

## 已验证范围

SQLite 与实际 PostgreSQL17 已覆盖合法前缀、非空源、五故障回滚、坏 hash/归属/币种/基数/溢出、并发/重复启动、目标约束和新事实。任务32验证匹配旧程序的双库/Local 恢复与旧程序拒绝29，并以物理备份/WAL恢复 PostgreSQL；内存 mock S3 验证独立对象备份、完整性及缺失处理。

任务35最终工作区 **3974 通过、0 失败**，前端 **764 通过**及全部构建/静态门禁通过；额外 **316 个 PG 用例**和 Redis 环境四家族 **55 项**通过（家族含普通/内存用例，实际 Redis 命名用例单独留证）。13 次 CI 浏览器调用取得通过结果，含真实 Chrome、内存/Redis 正式诊断和运维联合场景。默认 379 ignored、空套件、无环境返回或零匹配不算相应环境通过。

这些结果不等于远端 GitHub CI、真实 S3/MinIO 服务、真实 Provider/通知或部署验证；本期未执行这些外部操作。百万规模测试统一 **SKIPPED_NOT_REQUIRED**，历史结果仅作为历史证据保留。当前 OpenAPI：[管理请求](openapi/manager-request-record.openapi.yaml)、[个人控制台](openapi/self-account.openapi.yaml)、[价卡](openapi/manager-rate-card.openapi.yaml)、[FX](openapi/manager-fx-rate.openapi.yaml)、[User/钱包/计划](openapi/manager-user.openapi.yaml)。
