# 任务 9：终态原子 USD

将现有 V3 VALUATION／WALLET_DEBIT 算法抽取至连接所属函数。V19／V20 的终态图在同一连接和原事务中插入 Cost、Settlement、Ledger 后生成适用 USD；后续诊断、Artifact 或敏感摘要失败仍回滚整张图。没有嵌套 Runtime、外部 FX 网络、Schema／Evidence 版本或历史数据改写。既有指纹字段顺序、pricing_at、原币、精确比例、半入舍入、覆盖与缺失状态保持。

FX 使用相同的 effective_at／observed_at 截止、时间／ID 逆序、规范化比例、日期及封闭元数据验证；只读取已持久化事实。缺失返回未知；实际数据库／完整性错误向外失败。Rate Cards 的 176 币种大于 FX 的五币种范围，合法但无适用 FX 的成本币种同样记录 USD_FX_UNAVAILABLE，避免原本允许的 cost-only 请求被新原子边界拒绝。

VALUATION 仍对应已知成本小计；不将 PARTIALLY_RATED 自动解释成小计未知。真正未知组件产生 PARTIAL／UNAVAILABLE，不能伪造 0。WALLET_DEBIT 仍只来自实际负向 Ledger 或领域认可的 SETTLED 零额。当前领域的新非计费零额没有结算资格，因此只生成估值 USD；历史 SETTLED 零额的共享函数另有既有专门测试。重复终态命中原 receipt 后立即返回，不再次换汇或扣款；后加 FX 不修复已冻结 USD。

提交后 CostAnalysis 只暂时维护原成本派生投影，不再生成 USD；启动不调用补齐恢复，维护启动入口返回 NoWork，不执行任何历史扫描。旧维护接口及不可达代码由任务 14 物理删除，中间阶段没有产品双写／补齐开关。旧审计操作仍可解码。

针对性记录：V19 四策略终态 SQLite 1 passed（0.88s）；相关五个数据库目标最终 22 passed／7 ignored（5.75s），包括 User-owned 终态、既有成本、USD 原币／CNY 钱包／历史冻结／SETTLED 零额及 V2 迁移字节。纯领域 rating V6 12 passed、settlement V3 6 passed（各 0.01s）。真实 Writer 敏感摘要故障及通知一次 1 passed（0.70s），sink 在收到通知时实际读取两类已提交 USD。退休命令／reconciliation 审计 1 passed（0.96s），既有金融源及 USD 数量不变。

新 `facts_atomic_usd` 目标使用同一有限 Native V20 夹具；SQLite 最终 1 passed（18.50s），PG17 最终 1 passed（59.67s）。覆盖 USD／EUR／GBP／AUD、已知／未知／零额、两类适用与不适用、多组件已知部分小计及真实未知、后加 FX、非规范 FX 完整性失败，以及两种 header／component 各四个故障点。每次故障比较全部业务表的完整行图，确认 rollback；恢复后实际提交、重试不变。既有 USD fact/component 全列行保留。只运行有名称／身份保护的 loopback `cyder_facts_atomic_usd_test` 专用库，没有生产访问。另明确选定 `cyder_accounting_migration_test` V2 字节案例 PG 1 passed（0.53s）；对应 SQLite 包含在上述五目标回归中。

最终共享 USD helper 专项 5 passed／1 ignored（0.97s），在最后 FX 元数据验证修改后重跑。最新生产 cargo check 零错误；当前源码 log_lint、fmt 和 diff 检查通过。旧 AWAITING_USD 断言改为原子提交后的 INGESTED，错误的零额／部分小计预期按既有纯领域合同修正，没有把初始失败计为通过。新增历史 V2 测试准备曾与既有 fixture 重复插入，已移除额外插入并由原 V2 专门用例验证；没有修改保留的 V2 行来让测试通过。完整 workspace 留 C4，前端本项未改，百万规模 SKIPPED_NOT_REQUIRED。
