# 任务 8：独立读取预算与缓存退休

新增启动配置 `query_read.timeout_seconds`，程序默认 300 秒；显式 3600 秒可用，零值及 Duration／截止时刻溢出拒绝。ConfigSpec、脱敏报告、CLI 只读检查、生成示例和两套部署示例同步，没有增加环境覆盖项。

统计读取改由实例所属 QueryReadExecutor 管理，每次调用独立执行，不保存结果、键、TTL、失效状态或合并相同查询。固定 2 个执行槽、128 个有限准入票；从准入起共用绝对截止时间，贯通数据库排队、连接和操作。管理运营统计及个人首页／统计旧缓存消费者已经迁入此边界，事实来源由任务 10—13 切换。

QueryReadScope 只作用于同一 Runtime 的 Foreground 操作；其他实例、Background、代理及写入保留原有预算。PostgreSQL 保存连接原 statement_timeout／idle_in_transaction_session_timeout，按剩余预算设置，事务继承设置，正常／失败／异步异常／同步构造异常后恢复；设置或恢复失败使连接不可复用。SQLite 保留原锁等待和运行所有权，分页间可以协作检查；没有新增 SQL 即时中断能力。

HTTP 取消／超期可以丢弃上层接收者，已接受的数据库任务仍持有 Scope 和执行槽，直到实际后端及连接所有者释放。服务关闭及绝对期限排空单独加入数据库排空之前，不改变全局退出期限。纯计算或尚未进入 SQL 的取消任务可立即结束。

针对性验证：数据库 Scope 4 passed；数据库 Runtime 回归 32 passed／4 ignored（5.06s）；服务／配置 query_read 5 passed（0.01s）；个人输入规划 3 passed；实际个人 HTTP 2 passed／1 ignored（10.81s）；运营独立读取 1 passed（0.77s）；观测传播 2 passed（0.39s）；生命周期 49 passed（1.67s）；最终 config_cli 10 passed（0.06s）。相同读取各自启动、128／2 限制、排队跨原 1 秒、数据库操作跨原短预算、跨实例／后台隔离、取消实际 SQL 所有权及关机均有断言。

明确选定 PostgreSQL 17 专用 loopback 数据库 `cyder_facts_query_read_test`，最终 1 passed（1.53s）。连接原期限 1 秒，3 秒 Scope 内事务 pg_sleep(1.1) 成功；50ms Scope 中 pg_sleep(0.5) 失败；正常、失败及两种异常后原设置恢复。只重置有名称／身份保护的测试 schema，没有访问生产。

最新生产 cargo check 0 errors；受影响 pre1_user_console_http 与 pre1_operations_runtime 编译通过；后者明确选定 SQLite 真实运行集成通过，关闭有界读取后不再启动等待者，代理／钱包／Evidence 故障隔离继续通过。当前源码 log_lint、cargo fmt、git diff --check 通过。Runtime 及生命周期宽回归在最终异常构造保护的局部修正前运行；修正后 PostgreSQL、个人输入规划、真实运行集成和生产检查通过。不将编译当执行；运行集成日志 `/tmp/cyder-query-read-runtime-integration-final.log`。旧断言要求共享 Arc／缓存命中已改为独立读取合同，初始断言失败不记为通过。完整 workspace 留 C4；前端本项未改，不重复其门禁；百万规模及旧容量矩阵 SKIPPED_NOT_REQUIRED。
