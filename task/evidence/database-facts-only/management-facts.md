# 任务 11：管理事实查询与历史消费者

管理首页与运营两视图委托 statistics/facts 的独立仓储。当前／前周期、趋势、完整匹配集合的数据库排名／分页、选中至多 100 组的精确折叠、冻结名称、全历史累计及资源计数在单连接事务完成；PG 使用 REPEATABLE READ READ ONLY。父请求不会从重叠的 COMPONENT 分组相加。排名保留原请求数、已知 Output／USD 下界语义；16-bit limb SUM 的输入在聚合内部受有证明的基数上限保护，拒绝负值／超界，不使用金额或 Token 原值 SQLite SUM／浮点。页面／范围形状各自有界，动态参数／ID 页语句不进入无界预备语句缓存；每次读取重新计算。

冻结 options 直接查询历史身份并在完整匹配集合分页，保留解除自身筛选的行为、范围、搜索与只返回 id／name 的权限边界。管理 Records 的已有事实钻取保持不变。运行入口核对发现文档中的旧 query.rs／usage.rs／dashboard.rs／provider_runtime.rs 已不参与编译；没有把死文件误当生产路径。活跃的 system Dashboard、overview、today、usage_stats 和 Provider runtime 已接入同一两槽／128 准入与绝对查询预算。Dashboard 的数据库资源／请求／Provider 历史同事务；当前进程运行信号、监督及 Transform 例外保持原合同。

兼容 usage_stats 保留六维度、所有原 accounting role、KNOWN／UNKNOWN 计数和每请求 distinct partial／non-final 计数。其 known_quantity_sum 现为精确十进制字符串，前端类型及 Manager System OpenAPI 同步。封闭 UsageQuantityKey 至多 1080 个合法候选，单请求 seen 集合至多 256；没有任意身份分组 Map。epoch-zero 全历史入口使用显式 lifetime cutoff，非零范围保持 1827 天上限；空／非法用量范围按输入错误拒绝。旧 QueryV2 对外未使用实现与派生写入由任务 14 物理退休。

管理响应／页面／OpenAPI 删除 snapshot_revision、projection／watermark、coverage 投影状态和 pending_projection。成功的 query_complete 只说明查询完保留事实，不证明历史保留或货币证据完整；未知／部分金额与 USD 缺失由实际事实计数保持。前周期存在时按同样的保留事实查询比较，缺少前周期明确 PREVIOUS_UNAVAILABLE，零基线明确 ZERO_BASELINE。没有固定 READY 或虚构更新时间。statistics_epoch=3 仍是既有业务定义标识，不是存储水位。

独立仓储验证：最终 SQLite 1 passed（2.55s，/tmp/cyder-management-facts-sqlite-complete.log）；明确选定的隔离 loopback PG17 cyder_facts_management_test 1 passed（8.45s，/tmp/cyder-management-facts-pg17-complete.log）。Native V20／历史有限夹具清空 27 类旧派生输出／进度数据，保留旧写入暂需的零值 summary metadata。两视图／两分组／三个适用金额轴、三种排序及完整／分页／越界页对照纯领域 oracle；跨 i64 的 Token 总量、完整头／前周期／趋势及冻结标签、联合 User／Key／物理／PRIMARY／Logical／Provider／API／协议／操作／状态／模式／来源／失败筛选一致。兼容用量另对照逐条原始数量的独立 u128 oracle。实际终态在首次 ID 读取之后提交时，当前／前周期、趋势、rank／page、名称、累计和资源仍完全等于先前 snapshot；下一显式读取才新增。读取前后全表全列业务行图一致；并发追加另有明确断言。

真实管理 HTTP 最终 2 passed（34.59s，/tmp/cyder-management-facts-http-verified.log）：admin／manager 正常，普通 User 403、匿名 401；无派生数据时 home／usage／options、Records 钻取、各 legacy 和 Provider 接口可用，真实响应通过闭合 OpenAPI 校验，无隐式业务写入。初次清理 fixture 与尚在完成的 Artifact 审计发生锁冲突，已等待审计且用 5 秒有界清理事务；随后 Dashboard 暴露 router-only fixture 尚未启动监督的既有失败合同，测试专用 helper 如实把未运行任务设为 Disabled，保留真正运行的持久化 owner，生产行为不变。中间一次工具调用的 helper 编译时序错误已修正；失败未计通过。曾有 PG 部分测试名配 --exact 的 0 用例结果，明确未计验收，最终完整名称的 1 passed 才是依据。

共享准入服务 2 passed（1.37s，/tmp/cyder-management-facts-service-tests.log）：四种 legacy 读取共享 2 槽、各自计算；相同请求再读增加执行计数；关闭明确 ReadBusy。PG 剩余语句预算专项 1 passed（4.51s，/tmp/cyder-facts-pg-statement-budget.log），后续 SQL 只使用剩余毫秒且恢复原会话设置。最新生产 check 零错误（248 warnings，/tmp/cyder-management-facts-production-final.log）；log_lint 通过；最终 fmt／diff 通过。前端完整 697 passed（/tmp/cyder-management-facts-frontend-complete.log），build 通过（2.62s）、i18n 双语 5319／零 warning、安全检查通过；初轮两个旧投影合同断言同步后全部通过。既有 bundle 大块提示保留，未冒充新缺陷或优化收益。

本项没有产品 DDL／历史事实改写或生产部署。完整 workspace／release／新旧性能比较留 C4，百万规模及旧容量矩阵 SKIPPED_NOT_REQUIRED。任务 12 继续个人消费者；任务 13 继续独立短预算通知；任务 14—15 再删除旧机制／表。
