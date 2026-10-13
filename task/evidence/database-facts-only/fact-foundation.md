# 任务 10：共享事实读取与精确折叠

事实 header／组件／数量／成本／两类 USD／钱包依据的读取与解释从 operations_projection 迁入独立 statistics/facts。该目录没有 statistics_*、operations_projection 或 ingest_batch 读写依赖。原投影 writer 只通过类型／函数适配复用它；货币投影刷新和写入预算留在旧 writer 中，由任务 14 删除。新的 FactSnapshot、FactCell／Contribution／Totals 拥有纯领域解释，旧 Stats DTO 只保留别名；本项没有切换管理／个人／通知消费者的事实来源。

StatisticsFacts::fold 使用单个连接／事务，PG 为 REPEATABLE READ READ ONLY，SQLite 使用其读事务快照。事实条件绑定 User／Key／冻结模型／Provider／协议／来源／失败类别等，再以 received_at、record_id 稳定分页；每页最多 32 请求、256 组件、8192 数量及固定域限制的成本子项。一次 ID 查询加固定九项批量 child 查询，不逐请求／组件查库。每页解释后丢弃，当前／前周期取 union 后同一 snapshot 内按各自范围折叠；显式 lifetime 不偷换为 1827 天，普通单范围保持 1827 天上限。

个人 owner 一经绑定在后续 plan 验证中不可改为另一 User。SQL 参数保持独立绑定；通过无 join、无物化的参数声明 CTE 确保 SQLite 对条件构建中重排的 $N 名称按正确位置绑定。所有 SQL 内部模板，不记录 SQL 或参数。读取作用域在页间和返回前协作检查，Background 不继承交互 300 秒；通知短预算由任务 13 的消费者拥有。

聚合复用纯领域 u128／i128、原币 Map 的封闭货币域及版本化整数质量直方图；不进行浮点或 SQLite 原值 SUM。FactTotals 合并失败保持原值，未知排序位于已知 0 后，两方向保持 exact integer／稳定 group tie。跨页状态只由调用的有界聚合器拥有，不保存结果、TTL、共享计算或无界全请求图。具体管理模型页面排名与消费者响应由任务 11 完成，不把本项视为全站直查已完成。

新增 facts_read_foundation 有限双库用例：SQLite 1 passed（1.73s）、专用 loopback PG17 cyder_facts_read_foundation_test 1 passed（4.46s）。清空所有旧统计输出／marker／rebuild 数据，保留旧 terminal 暂需的零值 summary metadata；保留业务表全列行图不变。REQUEST 7 parent、COMPONENT 6 parent／7 component、两 User 的 6／1 隔离、双范围、一页／2 请求页结果一致、冻结名称和删除模型、真实 Native Writer 在首／后页之间提交均通过；同 snapshot 仍 6，下一显式读取 7。

实际观测证明单页及四页 SQL 差严格为 30，每增加一页固定十个语句；每次只有一个事务／数据库操作 owner。不是估算执行量，也没有把有限测试变成容量认证。新 facts 单元 7 passed，覆盖实际钱包核验、部分钱包 USD、未知／不适用、宽整数超过 i64、u128／u64 失败原子性、未知／零／稳定排序和 owner／lifetime 范围验证。旧 batch 对照 1 passed／1 ignored（1.93s）、单个最大合法请求 1 passed／1 ignored（8.46s），验证旧 writer 适配没有红态；旧运营目标编译通过。

最终生产 cargo check 零错误；fmt／当前源码 log_lint／git diff 检查通过。测试初始使用了错误的 model 列名，已改为当前 current_public_name，不改 Schema；其失败未计通过。没有 Schema／migration／历史数据写入或前端改动，宽 workspace 留 C4；百万规模及上一阶段容量矩阵 SKIPPED_NOT_REQUIRED。后台规则、全站 DTO／排名、用户历史与旧机制删除仍分别由 11—15 接续。
