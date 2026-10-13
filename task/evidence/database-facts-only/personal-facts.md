# 任务 12：个人事实查询及历史

个人首页、usage 与历史选项委托 statistics/facts/personal 与 personal_history。User 为必填主体并在 SQL 和 FactReadPlan 前绑定；历史 Key 生命周期／角色转换／当前 model ACL 不改变保存的 User 归属。钱包币种、总量、趋势、完整集合的请求数排名及两个至多 100 组的分页／冻结名称在单事务完成，PG 为 REPEATABLE READ READ ONLY。个人 Token 复用有效 leaf 的纯领域定义；钱包复用核验过 Ledger／Settlement／分配一致性的观察，保持未知／pending／部分／已结算零额。没有借用运营 COMPONENT 的钱包排除或当前 FX 估算。

首页以显式 lifetime cutoff 扫描自己的所有保留事实，一次折叠同时产生今天及五分钟桶。数据库个人 usage／选项继续支持现有 32 天／1000 点边界，当前服务仍按六个既有 preset／DST 规划；该边界没有截断 lifetime。精确午夜空周期正常返回零／空桶及真实累计，无投影构建状态。query_complete 只说明保留事实查询成功；货币是否完整由实际 wallet observations 决定。响应、前端和个人 OpenAPI 移除 projection、snapshot_revision／水位；不显示虚构 READY／更新时间或因旧状态隐藏真实零。

已直查的记录发现每请求数量仍有未证明的 SQLite SUM，因此按既有用户历史合同修正：count／page／数量同事务，数量每批最多 32 个已选择的拥有请求、8192 leaves，以 u128 精确折叠；返回 Known 的五个量为十进制字符串，未知仍 null、已知 0 为 '0'，角色／维度范围保持原定义。UserRecord DTO、前端及闭合 OpenAPI 同步。历史选项 count／page 也共享事务；记录钻取／钱包定价事实未重定价或重写。钱包 summary／transactions 继续原有余额投影、实际 ledger、时间 cutoff 和位置游标。

首页／概览、个人记录和钱包读取接入既有 QueryReadExecutor 的 2 槽／128 准入／绝对读取预算。typed 400／404 通过结果 owner 保留，忙与超期以既有 1425 类的明确消息返回；JSON 响应构建在预算内，结果只属于当次调用。PG 钱包后续 plan/version／交易查询刷新剩余期限，不抬高写入／代理／后台预算。页面只保留当前显示、游标、账号代次及防重复点击，没有新增历史缓存。

最终 facts_personal SQLite 1 passed（1.97s，/tmp/cyder-personal-facts-snapshot-sqlite.log）、明确隔离 loopback PG17 cyder_facts_personal_test 1 passed（5.48s，/tmp/cyder-personal-facts-snapshot-pg17.log）。清空 27 类旧派生输出／进度，暂保留旧 writer 要求的零值 summary metadata；有限 Native／历史夹具 User 分别 8／1，联合 Key／操作／PRIMARY 模型筛选和外 User Key 空结果、两分页／越界页、冻结历史选项、宽 Token／记录字符串、钱包 exact posted owned ledger oracle、空周期及全表只读图均通过。只把受控查询时钟前推 2000 天，原不可变请求超出单次查询 cap 后 lifetime 仍完整，没有改写历史请求来造证据。实际 Native 在币种第一次读取后提交，币种、钱包、头、趋势、两 rank/page 保持原 snapshot，下一次明确读取才加一。

真实个人 HTTP 最终 1 passed／4 ignored（58.70s，/tmp/cyder-personal-facts-user-http-final.log），覆盖 admin／manager／ordinary 的当前个人 console、历史／钱包与原安全合同；先前轮次 59.28s 另有通过，不合并计数。控制器统计／预算 2 passed／1 ignored（10.99s）；个人服务 33 passed（1.76s）；User console 仓储 1 passed／1 ignored（7.22s）。钱包默认 5 passed／5 ignored（1.66s），明确选定 PG 并发钱包／计划 snapshot 1 passed（0.68s）；未做 ignored sweep。规定 pre1_self_statistics 首轮 14 passed、1 failed、15 ignored（60.39s）；唯一失败仍预期四个 marker，任务 9 原子 USD 已产生六个，修正该测试期望后单独 1 passed（3.62s）。未重跑整个旧目标，不把复验冒充新全套；其生产代码未改，旧投影专属用例由任务 14 退休。

前端最终 697 passed（/tmp/cyder-personal-facts-front-final.log）、含记录字符串的 build 通过（1.19s）、i18n 双语 5319／零 warning、security 通过。早期两处 graph fixture 的 projection 字段和两项旧 rebuilding 断言已同步并复验；生产阶段启动编译时 history 方法尚在创建的临时错误已解决。最新生产 check 零错误（248 warnings，/tmp/cyder-personal-facts-check-complete.log），当前源码 log_lint（/tmp/cyder-personal-facts-log-lint-complete.log）及最终 fmt／diff 通过。没有产品 DDL／历史事实改写／生产部署；workspace／release 留 C4，百万规模 SKIPPED_NOT_REQUIRED。任务 13 继续后台事实评估，旧机制由 14 物理删除。
