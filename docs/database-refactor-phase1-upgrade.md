# 数据库一期升级与恢复（第 28 步）

> 本文仅记录已冻结的第28步历史边界，不是当前29步的升级指引。当前55表/489列、V22/V5、旧会话撤销及精确成套恢复限制见[二期升级与恢复](database-refactor-phase2-upgrade.md)。跨越28的旧源仍先执行本文的一期行为。

本阶段的历史目标为 SQLite/PostgreSQL 成对的 **28 步、73 张业务表、667 列**；加上 Diesel 迁移记录表为 74 张物理表，最大业务表为 27 列。第 27 步的 85 表/766 列是冻结源基线。新增版本为 `20261014120000`，目录为 `2026-10-14-120000_database_refactor_phase1`；前 27 步 SQL 不变。

本文描述已经实现并在隔离环境验证的行为，不表示已对真实环境部署。完整决议、目标字段和逐项证据见[一期任务文档](../task/database-refactor-phase1.md)、[升级验收](../task/evidence/database-refactor-phase1/upgrade-acceptance-task32.json)与[整链回归](../task/evidence/database-refactor-phase1/gateway-regression-task33.json)。

## 数据变化

新增 `user_admission_policy` 与 `system_setting`；删除以下 14 张配置表：

- `api_key_version`、`api_key_version_acl_rule`、`user_key_policy`、`user_model_access_policy`。
- `rate_price_profile`、`rate_price_band`、`rate_price_item`、`rate_image_spec_price`、`rate_schedule_window`、`rate_card_schedule_ref`。
- `pricing_schedule_rule`、`pricing_schedule_interval`、`pricing_schedule_include_date`、`pricing_schedule_exclude_date`。

下列 **27 张表只清空数据，表仍存在**：

| 范围 | 表 |
| --- | --- |
| 请求图 14 | `request_record`、`request_record_detail`、`request_channel_api_snapshot`、`request_execution_component`、`request_usage_fact`、`request_usage_quantity`、`request_diagnostic`、`request_image_result`、`request_image_spec`、`request_artifact`、`request_diagnostic_context`、`request_transform_segment_projection`、`request_transform_issue_projection`、`request_sensitive_content_summary` |
| 成本/USD 7 | `cost_fact`、`cost_component`、`cost_line`、`cost_issue`、`cost_component_schedule_ref`、`cost_usd_fact`、`cost_usd_component` |
| 钱包历史 4 | `credit_transaction`、`credit_settlement`、`credit_settlement_component`、`credit_adjustment_receipt` |
| 调价和补款周期 2 | `pricing_adjustment`、`credit_replenishment_cycle` |

User、密码、角色、会话、TOTP/恢复码、Key 及其 Credential、组、Provider/Credential、模型、Patch、诊断消费 Key 和敏感策略等独立配置保留。会话的五个时间列和 TOTP `enabled_at` 按明确列集 checked ×1000 转为毫秒；User 原毫秒字段、TOTP 步号、refresh generation 和 revision 不乘千。删除 `session_version` 不会单独使正常旧会话/refresh 失效，其余安全检查保留。

钱包保留账户 ID、User、币种和状态，余额投影的 available、consumed、unknown exposure 归零；没有结转或抵消流水。补充计划及版本保留，但统一停用、`next_scheduled_at=NULL`；首次启动不补款、不回补旧周期。以后管理员人工启用仍按正常 `TOP_UP_TO`/`FIXED_GRANT` 规则执行，`TOP_UP_TO` 可以即时补足。

每个既有模型场景保留 profile 根，旧 profile 版本退出，建立一个 `VALUATION_ONLY`、无价卡的新版本。新建模型默认 `COST_ONLY`、无价卡。管理员需要检查转换结果，再逐场景明确重绑 V4 价卡；缺价保持 Unknown，不是免费零金额，也不会自动恢复扣钱包。

FX 三表、操作审计两表、运维七表及其 payload、状态和租约原样保留。审计指向已清请求的旧链接按缺失处理。已完成通知不重新入队，未完成通知沿用原租约、过期及退避处理；迁移不批量重发。

## 价格转换报告

日历保存为版本 JSON（格式 1），规则、日期和原 canonical digest 保持一致。当前价卡是 Pricing V4：无分档或仅总输入 token 分档，`schedule_id` 独立于价格 JSON。迁移先重建并验证源内容和 hash，再转换，绝不跳过损坏内容。

合法 V3 无分档/总输入分档可转换；V2 版本全部舍弃，V3 输出或输入子维度分档整版舍弃，某根没有剩余版本时一并退出。未知格式、hash 不符、坏引用、名称冲突及溢出使整个迁移失败。保留版本的价格 hash 按 V4 重算；取消、归档、历史/未来生效时间与 ID 保留。

报告的 `versions` 列出版本 ID、`RETAINED`/`DISCARDED` 及 `LEGACY_V2`、`UNSUPPORTED_TIER_BASIS` 等原因；`roots` 最后一项说明迁移时是否还有有效价格。舍弃中间版本可能形成时间线空缺；保留根不保证现在有有效价格。管理员重绑前应读取实际 `effective_from`、取消状态、日历版本和场景，不按发布时间或版本 ID 推断生效。

[SQLite 合成报告](../task/evidence/database-refactor-phase1/conversion-sqlite.json)和[实际 PG17 合成报告](../task/evidence/database-refactor-phase1/conversion-postgres-task32.json)逐字段一致。样本保留 3 个根/5 个价格版本/2 个日历版本，舍弃 7 个 V2、1 个不支持档位版本及 4 个空根；有 1 个保留根没有当前有效价。这是隔离样本，不代表真实库的数量。启动不会额外导出包含 Secret 或正文的转换文件。

## 操作顺序

1. 准备匹配的新程序、配置与恢复介质。用唯一产品二进制运行 `cyder-api check config --format human`；检查只读、不联网、不迁移，也不能证明外部连接或凭据有效。没有额外的迁移命令。
2. 在入口停止接收新请求，让旧进程完成既有两阶段 shutdown、请求/stream grace、Evidence/Artifact Writer drain 与数据库关闭，再确认旧服务完全停止。不要让新旧程序共享数据库、对象前缀或 Redis namespace。
3. **在新进程和清理器启动前做成套备份**：旧二进制/镜像、选定 YAML、当前及 previous 加密密钥、JWT 等 Secret、完整数据库，以及实际 Local 根目录或 S3 桶/前缀的正文对象。SQLite 应在关闭后备份，或使用能覆盖 WAL 的一致性备份方式；PostgreSQL 使用可恢复的一致性备份。仅复制 DB 文件不构成正文恢复集。保留服务账户权限和配置 0700/0600 要求，不在日志中输出 Secret。
4. 用备份副本在隔离数据目录、数据库、对象存储和 cache namespace 演练正常启动。SQLite 与 PostgreSQL 都支持空库及已支持的连续 16—27 步源，按原链到 27 再执行 28；已是 28 的库只校验，不再清理、归零或停计划。不能手改 migration 标记、绕过约束或把任意非连续 schema 当受支持源。
5. 核对 28 个标记、73/667 catalog、无 staging、完整 FK/不可变约束、27 表限定清理、账户和计划状态，以及应保留的配置/FX/审计/通知。核对价卡转换与当前有效版本，检查三身份登录/TOTP、Key/组准入与权限、实际计价/钱包、查询、任务就绪和正常关闭。生成验证使用本地 mock；不要把演练自动连到真实 Provider/通知目标。
6. 真实切换需要操作者后续明确部署指令。按相同恢复集与正常启动流程切换，通过就绪与业务校验、明确重绑所需价格/钱包策略后，才重新开放入口。本文实施没有执行此步骤。

## 正文与回退

迁移只清请求正文元数据，不删除外部对象。正常 ArtifactReconciler 按对象**原修改时间**、`orphan_grace`、活跃 Writer 和数据库 COMPLETE/PARTIAL 引用渐进处理当前可访问的 Local/S3；DB 查询失败不能证明对象无引用，必须跳过删除。旧对象可能在新进程第一次清理 tick 就满足条件。升级成功不保证同步删完，也不会扫描旧根目录、旧桶或旧前缀。

迁移未提交时，28 不登记，原数据、结构、约束、触发器及连接 PRAGMA 全部回滚；排除原因后可重试。旧程序只能连接仍保持原边界的数据库。

**迁移已提交后不存在能恢复丢失历史的 `down.sql`。** 如需回退，先停止新服务、保留新环境作为独立证据，再恢复匹配的旧程序、旧 DB、正文、YAML/Secret 和独立 cache namespace。新事实不能合回旧库，不能用旧程序打开新库。新流量产生后，恢复旧快照会放弃这段新事实；如要求保留它们，应保留新库并制定单独验证的前向修复。没有自动降级、合库或恢复工具。

## 本期边界与验收

新请求唯一生产 Writer 为 Evidence V21 / RatingContext V6 / CostFact V7 / Settlement V3；Diagnostic Context V1、诊断事件/时间线与 Artifact V4 格式不扩展。M06 请求 Patch 的三个快照列、旧诊断恢复、M10 成本自身结构，以及 M11—M13 全模块优化留待二期；历史审计格式不重写。`system_setting` 仅承接两项已定策略，不恢复旧 System Config 控制面。

SQLite/PG17 已验证空库、合法前缀、非空升级、五故障点、坏数据、约束、重复启动及新事实。任务 33 完整工作区 90 suites：3,609 passed / 0 failed / 274 ignored；独立 PG Current 4 项和 Redis User 准入 7 项实际通过。前端 720 项、i18n、类型/构建、日志 lint 和转换 quick 均通过。ignored 不是通过；百万规模为 **SKIPPED_NOT_REQUIRED**。Local 和内存 mock S3 验证不等于真实 S3 服务验证。
