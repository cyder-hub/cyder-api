# 任务 14：生产派生机制清理（已完成）

尚未执行 DDL／27 步迁移或移除 64 Feature；历史 26 对 SQL 保持。本项独立构建与验收已闭合。

生产两个 reconciliation worker／sink／maintenance command、DTO／HTTP／权限映射／审计 descriptor／OpenAPI／设置及 FX 补齐 UI／旧 Cost 路由已删除。纯 time/calendar、ProviderRuntimeWindow、实际钱包同步和 Evidence post-commit 保留；监督 task 数为 12。移除 Runtime 独立 NORMAL pool，前台及后台都使用原 FULL 池；终态／USD 不再写 stats marker。原统计 read/writer/summary/repair/ingest 模块删除，保留 query/page/group纯 DTO与 record predicate，事实解析与读取独立所属。step-26 有限初始化仅在历史 bootstrap owner 中保留，随第 15 项最终启动边界审计。

## 测试迁移映射

不建立空成功维护接口／nop ingest／假 READY 或仅为旧断言恢复 runtime writer。以下纯投影实现目标退休，原历史通过结果仍保留在任务 1 与旧观测 JSON 中；当前事实／安全验证由实际仓储和 Native 图补齐：

| 原目标／机制 | 当前覆盖 |
| --- | --- |
| pre1_operations_statistics／statistics_snapshot | facts_management：纯领域 oracle／两周期／全 grouping/metric/order／精确全体 rank 和分页／过滤／冻结 options／只读／并发一致 snapshot |
| pre1_self_statistics／user_foundation_statistics | facts_personal：User/Key/model ownership／原币实际 Ledger／宽 Token/Record／终身／冻结 options／并发读取；user_console_reads 保留实际 catalog/group/key/record安全并改为 personal_facts_home |
| home_usage_accounting | facts_read_foundation、facts_atomic_usd、facts_management／facts_personal 与 domain tests：四模式／多组件／两类 USD／原币与缺失、posted wallet及精确整数；accounting_terminal 保留 V19 原事务／幂等／定价／Ledger／保留摘要，删除 marker/rollup/rebuild断言 |
| statistics_context | operations_facts_options／personal_facts_history_options 的冻结来源／去掉自身过滤／全量 SQL 搜索分页、安全归属 |
| statistics_recovery | 该 runtime 功能退休；Native 终态／USD 回滚、未完整 facts明确 unknown、原始图及历史摘要保持由事实专项覆盖 |
| pre1_operations_statistics_optimization／statistics_performance | 原实现 reader/writer probes 退休；历史性能证据保存；有限新旧对照移至任务 16，不执行旧容量矩阵或百万验证 |
| operations old projection quality | FactQualityJob Native 两库实际收到时间窗／scope SQL／原直方图／取消与源变化复核，替换旧分钟投影完整性测试 |
| metrics current worker／dispatch／maintenance audit tests | worker／维护接口已退休；当前 facts service共享有限准入、真实 native query／HTTP和 lifecycle／runtime金融断言保持 |
| statistics_performance／pre1_operations_statistics_performance／pre1_self_statistics_performance／images statistics_live_load | 旧容量矩阵 SKIPPED_NOT_REQUIRED；保留全部实际 protocol/receipt/accounting proxy测试，删除 ingest等待并直接验证 facts统计；运行集成继续验证有界 queue/2 query槽与 proxy 实际钱包 |

原 facts_only_baseline 读取已改为当前 StatisticsFacts，原基线文件不重写。server controller 的领域对照从当前 facts仓储读取；删除 rebuild准备不会弱化HTTP角色／Owner和实际已提交金额检查。

## 当前验证（尚待最终闭合）

八个 DB 目标 facts_read_foundation／facts_management／facts_personal／facts_atomic_usd／accounting_terminal／user_console_reads／r102_query_v2／pre1_operations_notifications：43 passed、32 ignored（59.45s）；ignored 不作 PG 证据。指定 PG 管理、个人、原子 USD 各 1 passed（9.71s／7.21s／74.50s）。管理第一次命令用了错误的 --exact 名称，0 selected 不作通过证据；已以实际完整测试名重新运行。

前端 698 passed、build 3.02s、i18n 5320／5320／0 warning；ConfigSpec 已实际生成根配置示例，退休字段不再输出。完整 API lib、真实接口／config_cli／runtime 和最终 log lint／fmt 仍在进行，后续仅按实际结果追加。

Config CLI 10 passed、12-task runtime 1 passed／1 ignored（96.45s）；真实管理 HTTP 旧 marker 断言在共用诊断夹具中失败，已替换为实际 User/Key 归属的 UsageFact／CostFact+VALUATION USD 原子事实断言，重新验证中。审计 HTTP 的已退休维护生产断言同步移除，保留现有诊断／Provider／FX STARTED release barrier、结果／取消／秘密／source稳定验证；不清理历史审计枚举。log lint 已通过。

完整 API 首轮 1529 passed／17 failed／42 ignored（388.61s），不作为验收通过。已定位并修正：ConfigSpec 中 query_read 插入 performance_log 字段组导致生成重复 YAML key（生成顺序修正，字段总数 109→98）；历史 Usage V2 的合法 UNKNOWN 完整度保持 unknown，不伪造 COMPLETE；退休投影 DTO／BUILDING 与两个 task 的剩余测试断言同步迁移。真实审计 HTTP 1 passed（140.63s）、管理 HTTP 2 passed（31.00s）；个人管理矩阵仍有两个已退休 POST 的旧 403 断言，改以完整退休路由 404 集成验证覆盖，保留六个实际 forbidden commands 的财务及审计不变断言。

源码扫描另发现无人使用的旧统计 sink fanout；已物理删除其类与 re-export。实际 Credit post-commit sink、失败隔离、lease release／notification drain 保留；错误名改为 StateSyncFailed 以对应现存状态同步职责。历史 step-26 bootstrap及冻结 schema/test SQL单独归类，不把关键字命中冒充生产消费者。

删除 Runtime projection pool 后的数据库 lib 全量：164 passed／15 ignored（47.00s）；其中后台与前台统一 FULL、deadline／cancel／drain 实际行为通过。个人权限矩阵预期审计集合同步保留六个未退休命令，重新验证中。

当前两套 114 表 Schema 与原 source-inventory 逐列完全一致，52 个历史 up.sql SHA256 与原基线相同；本项未执行 DDL。ConfigSpec 最终生成文件与 tracked example 逐字一致，performance_log／query_read 各只输出一节。最终 post-commit 专项 20 passed（3.84s）、个人真实 HTTP 1 passed（62.59s）、CLI 10 passed（0.07s）、log lint／fmt 通过。API 修正后全量 1544 passed／2 failed／42 ignored（412.34s），剩余监督夹具名／disabled Fx已修正；Artifact 未改动的释放资源等待超时，正在按 8 test threads 重跑全量，不作全量通过结论。PG HTTP 首次 0.01s 失败因为专用库未创建，已创建确切保护库再跑；不算已通过。

## 最终独立验收

完整 API lib 在限定 8 test threads 下 **1546 passed／42 ignored（407.07s）**。先前 Artifact 资源释放等待超时未改生产或弱化断言，本轮原用例通过；监督 fixture 使用实际 Fx 启用状态和 ops_notification_delivery 名。最后 post-commit 专项 20 passed（3.84s），实际 lease／通知 drain／失败隔离保持。SQLite DB lib 164 passed／15 ignored（47.00s），八个受影响集成目标 43 passed／32 ignored（59.45s）。指定 PG 管理、个人、原子 USD各 1 passed（9.71s／7.21s／74.50s）；指定历史 Usage UNKNOWN 管理 HTTP 1 passed（1.95s）。

真实管理 HTTP 2 passed（31.00s）、审计 HTTP 1 passed（140.63s）、个人角色矩阵 1 passed（62.59s）；退休 8 个 method/routes 对匿名／admin／manager／user均404，实际六个 forbidden commands 的角色、财务和唯一 DENIED stage 保持。12-task runtime 1 passed（96.45s），CLI 10 passed（0.07s）。前端 698 passed、build 3.02s、i18n 5320／5320。production check 0 errors／246 warnings，最终生成配置逐字一致、log lint／fmt／diff check 通过。

不将忽略、首次零选中或中间失败计为通过；百万与旧容量矩阵 SKIPPED_NOT_REQUIRED。52 个历史 SQL hash、两套原114表定义逐列与基线一致；未执行 DDL、未部署生产。退休表在本项之后仅剩 schema／历史 step26 bootstrap／冻结测试边界，物理 DROP与最终启动边界由任务15闭合。
