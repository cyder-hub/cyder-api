# 任务 13：通知事实评估及退休告警收尾（已完成）

范围严格为五个事件键：两个退休 reconciliation owner 各自的 OwnerFailure／PersistentBacklog，以及 CostCompleteness／PendingProjection。历史枚举、用户配置及历史事件保持解码；不修改 Schema，不直接清理或改写存量配置。测试只使用隔离 SQLite 与指定 loopback PostgreSQL 17，未部署生产。百万测试／旧容量矩阵 SKIPPED_NOT_REQUIRED。

## 实现

`operations/source.rs` 从 request_record／channel snapshot／detail 读取原始 terminal，完成与收到时间轴保持各规则定义。单次分页最多 500、短预算仍为 5 秒；scope 条件进入 SQL，覆盖计数／最大 record_id／最后 persisted_at 来自原始事实。读取本身不再等待 ingest／rebuild。当前四项成本缺口仍读原始事实、无历史下限；退休 PendingProjection 明确拒绝。

`FactQualityJob` 在完整业务收到时间窗口分页，复用 ServiceRuleScan 和既有整数直方图／P95／阈值。保留固定直方图、游标、覆盖和至多三个样本 ID；完整扫描后再次读取源边界，发生并发新增则返回 UNAVAILABLE。取消／超期不能提前推进游标。独立评估预算不借用交互式 300 秒。

纯领域精确识别五个退休键。旧 settings 可读，保持旧启用值；effective 配置强制停用。服务及数据库 CAS 双层阻止新增（包括新增禁用项）或 false→true，保留已有项及编辑其他 live 规则。UI 选择器不再列出退休 scope，历史保存项标为已退休且不可重新编辑启用，用户仍可删除保存 override。

事件 owner 每个 retained 页均识别退休项，settings revision 未变也继续关闭。使用既有 close_by_configuration 及 event/stage/outbox/gate 事务。Claim 在开始 attempt 前对退休 key 取消 PENDING／RETRY_PENDING，即便启动关闭扫描未完成也不会发送。DISPATCHING 不经过未发取消分支；实际 finish 与 abandoned lease 的 UNKNOWN 处理保持，后续重试由退休 fence 取消，但保留 last_outcome／attempt 历史。

## 专项与当前结果

- 领域：新增精确五键、历史 JSON round-trip、旧规则保留、新增／重启拒绝和真实 owner／成本规则保持专项，1 passed。
- 数据库默认目标：最终 25 passed、25 ignored，22.18s。新增退休专项验证仍 ACTIVE 时领取阻断、RETRY_PENDING 收尾、DISPATCHING 保留、stage 写失败整事务回滚、五次 CLOSED_BY_CONFIGURATION stage、pending/dispatching gate、UNKNOWN 历史不倒填、配置不自动修改、其他 live 编辑与重新启用拒绝；财务／源事实摘要不变。
- 指定 PG 退休专项：1 passed，1.16s；专属 cyder_pre1_operations_notifications_test，未 sweep ignored。
- 服务最终复核：94 passed、12 ignored，15.47s；包含 SQLite Native 原始质量专项、相同配置跨 retained 页与重启关闭以及已有网络／恢复／所有权用例。指定 PG Native 原始质量专项 1 passed，2.19s，数据库 cyder_facts_notification_quality_test。
- 前端：698 passed，0 failed，1.26s；build 2.46s，既有大 chunk warning；i18n 5320／5320，0 warning。
- HTTP 最终：1 passed、1 ignored，9.09s；真实 router 角色与敏感信息边界保持。
- Runtime 联合集成：1 passed、1 ignored，90.14s，保留实际 15 秒 lease／60 秒 backoff、10,000 有界通知队列、20 查询者／2 槽及 proxy 精确钱包／Evidence。首次被旧夹具的自等待阻塞而停止：占满查询槽后又在 proxy 校验里请求同槽个人记录接口。改为并发阶段直接核对 User-bound durable facts，个人 HTTP 断言移到占槽前；修正后完整通过，未放宽生产限制。
- Production check：0 errors、248 既有 warnings；log lint、fmt、git diff --check 通过。

工作区完整门禁／无 64 Feature 与最终 Schema 验证留给任务 14—16／C4；本项不将 ignored 或未运行目标视为通过。

首轮服务 90 passed／2 failed、DB 22 passed／2 failed 是旧投影状态和退休 scope 断言；已修正。中间 DB 再有一处 PendingProjection 被 unwrap 的旧断言，最终 25 passed 覆盖修正。未把失败或 ignored 标记为通过。旧 projection 实现及其纯实现测试将在顺序第 14 项物理删除，现有事实／质量安全覆盖已独立补齐。
