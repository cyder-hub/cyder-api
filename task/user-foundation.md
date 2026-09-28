# 下游用户基础、共享钱包与治理迁移执行任务

## 0. 执行控制台

| 字段 | 值 |
| --- | --- |
| 生成时间 / 最后更新 | 2026-09-24 / 2026-09-27 |
| 证据基线 | 2026-09-26 从干净的 6e41abea 建立独立 `feat/user-foundation` 分支；任务 1—9 的双库源快照、纯 User 合同、候选迁移、聚合仓储、Memory/Redis 用户治理、V20 终态、用户补充调度、统计读侧与候选 Manager User 接口均有独立验证，前序完成审计仍只作为源合同参考 |
| 提交 | 6e41abea0112437de2a111cef2bef4a39247eabf |
| 核心证据范围 | User 领域、正式第 17 步双库 Schema、User/Key/钱包仓储、User Memory/Redis 治理、Evidence V20、User 补充、User 统计与 Manager User 接口已建立并接入正式运行；旧 Key 配额与账户管理入口退出、监督目录 11 项；前端 User 管理、首页、使用统计和 Record 已切换到 User 展示与筛选；真实代理多 Key/钱包竞态、双库百万行可见负载、原生备份恢复及旧二进制拒绝均已通过；最终全局门禁通过，CI PostgreSQL User 测试缺口已补齐，用户已确认完成审计与 User 范围钱包入口；见第 3 节 |
| 计划过期触发 | `crates/database/src/bootstrap/mod.rs` 迁移链、`crates/domain/src/request_evidence/v19.rs` 或 `credit/settlement_v3.rs`、`crates/database/src/statistics/`、`server/src/controller/statistics.rs`、`front/src/pages/usage-statistics/`、API Key/钱包/补充生命周期、`server/src/proxy/runtime/transport/mod.rs` 或 `service/lifecycle/supervision.rs` 的合同变化，以及用户修改本文已确认的迁移或统计范围 |
| 文档模式 | migration-plan |
| 模式选择原因 | 保留现有业务数据，将下游归属与钱包由 Key 提升至 User，同时迁移限流、补充和管理展示合同 |
| 执行权限 | 可执行 |
| 待确认事项 | 无；迁移名称边界、新增使用统计范围、User 范围钱包入口和第 7.2 节审计均已确认 |
| 当前状态 | 已完成 |
| 状态说明 | C1—C5 与任务 1—16 全部完成；技术门禁、遗漏修复和完成审计已记录 |
| 总体进度 | 100% |
| 当前检查点 / 下一检查点 | 无 / 无 |
| 任务量汇总 | M 4 / L 12；共 16 项，权重合计 44 |
| 上下文风险 | 高 |
| 下一步任务 | 无；生产发布和生产恢复需另行安排，不属于本计划实施 |

### 0.1 状态与维护口径

- 状态只使用：未开始、进行中、部分完成、阻塞、已完成、不再执行。解释单列为状态说明。
- 任务量权重：S=1、M=2、L=3。总体进度为 round(sum(任务权重 × 任务进度百分比) / sum(任务权重))。只有记录取消原因后才从分母移除“不再执行”的任务。
- 当前检查点表示正在执行或部分完成的检查点；没有正在执行的检查点时写“无”，下一检查点写第一个未完成检查点。
- 本文是独立实施指南。后续执行、状态查询和维护以本文及最新工作区为依据，不需要原始对话或旧 Profile 决议。
- 每项任务完成后更新实际完成、验证、进度、剩余阻塞、检查点、控制台及维护记录。实现偏离本文时，同步修正文档，不保留过期指示。
- 不重排任务编号；新增任务追加编号；取消项保留编号及原因。
- 完成审计先向用户报告发现；用户确认后才写入审计结论或追加审计跟进任务。

### 0.2 执行目标与停止条件

| 用户目标 | 执行范围 | 停止条件 |
| --- | --- | --- |
| 完成任务 X | 只执行该任务 | 未完成前置任务、门禁、必要环境或证据复核 |
| 完成 Cn | 只执行该检查点的未完成任务 | 更早检查点或本检查点前置条件未满足 |
| 完成到 Cn | 从当前状态顺序完成至该检查点 | 首个未解除阻塞、必跑验证失败或计划过期 |
| 全部完成 / 一次性完成 | 顺序执行全部未完成任务至最终审计 | 同上；停止前更新真实进度 |
| 查看状态 | 先列检查点，再列所有任务 | 使用“任务 / 检查点 / 标题 / 文档状态 / 实际状态判断 / 阻塞项 / 下一步动作”表，注明无法核实的状态 |

实施由用户指定执行目标启动，并遵守任务 1 的开工前复核门禁。生产发布及生产数据库恢复不包含在代码实施范围内。

### 0.3 全局执行与验证规则

1. 以已提交的 6e41abea 为源代码起点，任务 1 先锁定源库与可比保留夹具。新的事实导致核心合同无法成立时，阻塞相关任务并明确冲突；不得静默改写已确认的产品决策。前序完成审计不代替本计划的新迁移与 User 维度验证。
2. 不覆盖工作区其他在途修改。使用独立开发分支或工作树组织实施；不得将中间状态部署到现有实例。
3. 候选迁移先在测试夹具中应用，任务 10 才接入正式启动链。任务 4—9 的新所有者通过候选 Schema 的测试上下文验证；正式运行切换前不创建第二套产品运行模式或临时功能开关。
4. 每项任务结束时 Rust 必须能编译，任务指定测试必须通过；不允许把编译失败留给下一任务。新所有者完成前，既有生产入口继续使用现有所有者；任务 10 执行一次协调切换。任务 10—12 属于未发布的前后端合同切换阶段，必须完成 C4 后才能进行整体验收。
5. 所有 SQL、模型和迁移同时覆盖 SQLite/PostgreSQL。数据库事务、约束、版本校验和失败回滚属于数据库层；领域不依赖数据库、Tokio 或应用配置。
6. Money 使用现有精度、币种和舍入合同；同一请求只形成一次原有 Usage/Cost/Settlement，不增加第二条计费链。不同币种不得直接求和。
7. 先跑任务定向测试，再跑相关模块；任务 16 执行全局验证。未经实际运行，不得记录为通过。环境缺失的必跑验证必须标为阻塞，不能用跳过代替验收。
8. 验证使用原生 Cargo/npm 命令；执行器遵守仓库外层命令运行器约定，不把运行器写入代码或脚本。不使用 just。
9. 数据测试使用专用临时库和模拟上游，不读取生产凭据或调用真实供应商。PostgreSQL 使用现有专用回环测试库校验模式；禁止对任意连接字符串执行清库测试。
10. 本文只改造既定领域。不得增加登录、RBAC、分组、租户、用户模型权限、用户 Rate Card 关系、支付充值、预扣、重试或回放骨架。

## 1. 背景、目标与范围

系统继续由一个管理员管理渠道、模型、定价及下游接入。本任务建立正式 User 数据层，使后续登录身份能够关联同一个 user_id。本期 User 没有登录能力。

交付目标：管理员创建用户及钱包，在用户下创建多个 Key；Key 共享该用户钱包、RPM 与最大并发；管理员从用户角度查看使用情况；底层保留每把 Key 的事实与统计。

必须保留已有 API Key 凭据、模型及关联配置、Rate Card 及其版本和绑定、钱包余额与账本、补充计划、请求历史和计费证据。本任务不清理请求历史，不重算历史价格，不重新扣费。

实施起点是 6e41abea 已提交的 16 步 SQLite/PostgreSQL 迁移链，最后三个版本为 20260924120000、20260924130000、20260924140000。任务 1 必须在隔离夹具中固定这个源库和保留快照；实施前若尾版本变化，先更新本计划。早于本起点的生产库跨越旧 R10 重建迁移，不属于本任务承诺的数据升级路径；不得让其绕过预检后自动运行旧的破坏性迁移。

成功标准：旧 Key 原值可继续调用；每把旧 Key 有明确用户；多 Key 共享资源且不会因新增 Key 获得额外吞吐；管理员展示全部转为用户；Key 统计仍可查询；迁移前后原事实及财务值一致；用户停用和启用补充符合第 4 节。

## 2. 决策摘要

| 主题 | 固定合同 |
| --- | --- |
| 用户资料 | user_id 稳定；username 全局唯一且不可修改；nickname 可修改、允许重名；没有备注 |
| 用户名 | 严格匹配 [a-z0-9_-]{1,64}；大写、空格和其他非法字符直接拒绝，不 trim、不大小写转换、不自动修复 |
| 用户生命周期 | 创建、编辑昵称与限制、启用、停用；本期没有删除、归档或转移用户接口 |
| Key 生命周期 | 每个 Key 必须且只能属于一个用户；归属创建后不可修改；保留凭据发放、查看、设置、轮换、启停、过期、撤销/软删除及现有 ACL |
| 钱包 | 一个用户一个 Credit Account；账户 ID 独立；创建用户原子创建钱包；创建/删除 Key 不创建/关闭钱包；零 Key 用户仍保有钱包 |
| 调用治理 | 只保留用户级 RPM 和最大并发；独立可空，空表示不限制，设置值必须为正整数；Key 不再配置这两项 |
| 配额移除 | 移除每日请求数、每日 Token、每月 Token 的产品配置、准入、计数恢复、同步回调及专用任务；统计和历史事实保留 |
| ACL | 保持现有 Key ACL 及默认动作；本期不引入 User/分组模型授权或授权占位结构 |
| 在途行为 | 用户、Key、钱包、渠道、模型的管理变化仅影响外部准入；请求规格冻结后继续使用冻结规格执行和结算 |
| 钱包准入 | 保留余额为正时准入、终态结算、允许负余额；不增加预估、预占或余额触发的流式中断 |
| 停用与补充 | 用户停用期间不执行周期补充；用户状态和计划启停均必须允许，补充才可执行 |
| 固定增加 | 不追补错过的周期；启用用户或计划不立即发放；正常执行的零金额结果仍记周期，不记资金流水 |
| 补足到目标 | 启用用户或计划时，当前周期无周期记录且余额不足则立即补足；无需补足时不新增周期记录及流水；不追溯更早周期 |
| 管理页面 | 用户列表 → 用户详情；详情包含钱包、计划、RPM、并发和 Key 凭据管理；顶部支持用 Key 前缀或后缀搜索所属用户 |
| 管理员统计 | 首页、使用统计、请求列表/详情中的归属展示、筛选和排行使用 User；Manager 统计展示合同不暴露 Key 消费或使用排行 |
| Key 统计 | 保留底层按 Key 查询用量、费用和钱包消费的能力及回归覆盖，供二期用户后台复用；本期不建设用户后台 |
| 旧数据映射 | 每把旧 Key 创建一个独立用户；username=原 Key name，nickname=原 Key name；原 Key 和账户 ID、认证材料保持不变。所有已部署环境名称符合新规则；仍须在迁移前核验全部 Key 根，冲突时停止，不自动改名 |
| 后续范围 | 登录、会话、密码、角色、用户分组、模型可见范围、用户 Rate Card 关系、用户删除均不实施 |

被拒绝方案：继续使用 profile_id；每 Key 一个钱包；只把限制复制到多把 Key；保留日/月配额服务；管理员同时展示 User/Key 两套统计入口；将补足零金额结果记为新周期；清空请求解决迁移；Key 转移用户；预建登录/权限占位层。

待确认事项：无。

## 3. 证据摘要

下列路径均相对仓库根目录。新文件在任务中明确标记，不应被误认为现有入口。

| 编号 | 已检查证据 | 当前事实及作用 |
| --- | --- | --- |
| E1 | crates/domain/src/api_key/entity.rs、versioned.rs；crates/database/src/api_key/{mod,repository,versioned_write}.rs | Key 包含全部治理字段；版本与凭据独立；创建 Key 创建钱包，删除 Key 关闭账户并停止计划 |
| E2 | crates/database/src/schema/{sqlite,postgres}.rs；crates/database/migrations/sqlite_r102/2026-09-19-090000_r102_image_capability/up.sql | credit_account.api_key_id 唯一；请求引用 Key 版本和凭据；流水引用请求，不能独立清请求 |
| E3 | server/src/service/billing_context/accounting.rs；server/src/service/runtime/credit/{types,service,memory_store,redis_store}.rs | 钱包按账户运行，但快照含 api_key_id 并按 Key 校验；只检查余额为正，无金额预占 |
| E4 | crates/database/src/credit_replenishment/{plan,query,cycle}.rs；crates/domain/src/credit/{plan,schedule}.rs | 日历周期、版本、计划与账户锁、周期唯一记录；两种模式当前均记录零金额周期，正金额才写流水 |
| E5 | server/src/service/credit_replenishment/mod.rs | 当前存在有界历史周期补执行，需要按新模式合同替换 |
| E6 | server/src/service/runtime/api_key_governance/{service,memory_store,redis_store,types}.rs；crates/database/src/query_v2.rs | 治理按 Key；日/月基线从请求和 Usage 重建；落库回调及后台任务同步基线 |
| E7 | server/src/service/bootstrap/mod.rs；server/src/service/lifecycle/{workers,supervision}.rs | 配额恢复仍独立受监督；当前目录固定 12 项，移除专属配额任务后须统一为 11 项 |
| E8 | crates/domain/src/request_evidence/v19.rs；crates/domain/src/credit/settlement_v3.rs；crates/database/src/terminal_v19.rs；migrations/*_r102/2026-09-24-120000_home_usage_accounting/up.sql | 已提交的活动写入为 Evidence V19、Cost V6、Settlement V3。结算仍记录调用 Key 与账户 ID；当前旧库关系约束要求账户属于该 Key，新合同须改为同属 User，并保留旧证据字节与摘要 |
| E9 | crates/database/tests/accounting_migration.rs、fixtures/accounting_transition/mod.rs；task/home-usage-accounting-evidence/task-21-audit.md | 前序任务已验收新旧证据共存、原财务值与流水 ID 保留、故障回滚及重复落库，并记录完整工作区结果；本次仅检查代码和历史记录，未重新运行业务测试 |
| E10 | crates/domain/src/statistics.rs；crates/database/src/statistics.rs、statistics/{read,snapshot,usage,money,recovery,options}.rs；server/src/service/metrics/{statistics,query_cache}.rs | 现行统计有 Key 粒度、分钟/日投影、历史边缘查询、恢复游标及查询缓存；User 筛选和排行须接入同一事实并保持请求一次、多组件金额及投影新鲜度语义 |
| E11 | server/src/proxy/runtime/{executor,transport}/mod.rs；server/src/service/lifecycle/request_registry.rs | 计价边界复查与最终派发证据冻结有明确顺序；请求关闭栅栏另属进程生命周期 |
| E12 | server/src/controller/{api_key,credit_account,request_record,statistics,stat}/；server/src/service/account_balance.rs；server/src/controller/account_balance.rs；docs/openapi/manager-statistics.openapi.yaml | Manager 统计现有 `/statistics/*` 合同直接暴露 API_KEY 选项、筛选及排行；下游 `/account/balance` 是独立只读路径 |
| E13 | front/src/pages/api-key/、pages/dashboard/components/DashboardHomeOverview.vue、pages/usage-statistics/、pages/record/；front/src/composables/statisticsQueryState.ts；front/src/router/{index,nav-items}.ts | 钱包与治理仍在 Key 详情；新首页和使用统计共享统计查询状态，使用统计具有 Key 筛选与排行；Record 仍用 Key 筛选与展示 |
| E14 | front/package.json；server/Cargo.toml；.github/workflows/ci.yml；server/src/bin/ | 原生 Cargo、Node tests、i18n、类型构建及日志/持久化边界 lint 是已有验证入口 |
| E15 | 2026-09-26 用户确认及原已确认方案 | 新增使用统计页面与 Manager 统计合同统一转为 User；底层保留 Key 查询；已部署环境名称符合规则，迁移仍失败即停止且不自动改名；其他用户、钱包、治理与补充决定保持 |
| E16 | crates/database/src/bootstrap/mod.rs；task/home-usage-accounting.md；task/home-usage-accounting-evidence/task-21-audit.md | SQLite/PostgreSQL 当前均为 16 步，尾版本 20260924140000；前序任务 1—21 已完成、审计获确认。其业务回归记录是历史基线，不是本次文档更新重新运行的测试 |

事实：上述代码尚未实现 User；旧 Key 名称最多 120 字符且只对未删除 Key 保证名称唯一，新 User 用户名规则更严格。推断：预检通过时，固定 Key→User 映射允许无损保留历史；该推断必须由双数据库迁移与旧事实一致性测试证明。设计决定：采取追加迁移、保留旧证据语义、新写入捕获用户身份的方案；对不合规或冲突名称在变更前明确报错，不自动改名、重新计价或历史重放。

## 4. 目标方案与实施边界

### 4.1 所有权与最小数据模型

- 新增 domain::user：用户身份、username 校验、昵称、状态、RPM/并发策略及纯状态转换。沿用项目 ID 类型、ID 生成能力和 CAS 修订模式。
- 新增 users 表：id、username、nickname、is_enabled、rate_limit_rpm、max_concurrent_requests、revision、created_at、updated_at。nickname 必填且不能全为空白。用户名唯一性由两种数据库约束保证，更新入口与数据库共同禁止改名。
- api_key 根增加必填 user_id 外键；不把可变用户状态复制成每把 Key 的独立权威值。Key 归属由领域和数据库共同禁止修改。
- credit_account 所有者改为唯一 user_id；移除现行账户对 api_key_id 的所有权依赖。金额、计划、流水继续归账户领域负责。
- request_record 增加 user_id 查询投影和必要索引。旧行通过固定 Key 映射填充新增投影列，原列、证据版本、摘要一律保留；旧 user_id 是迁移归属，不伪称旧请求已捕获 User 快照。
- 新请求由新 Evidence 版本捕获 UserIdentity（user_id、username）以及原有 Key、凭据、模型、计价和账户身份。当前基线的新版本命名为 V20；任务 1 发现版本被其他工作占用时必须先更新本文及夹具再实施。
- Usage/Cost/流水等依赖事实沿请求或账户关联用户，不机械增加所有表的 user_id。昵称作为管理展示资料读取，不回写旧证据。
- User 汇总与保留的 Key 明细共用现有请求、组件、结算事实及按 Key 存储的分钟/日统计投影；User 聚合通过不可变的 `api_key.user_id` 关系读取，不新增一套按 User 写入的请求/用量/金额 rollup。统计查询缓存必须按 User 筛选和源投影修订正确失效。不建立第二条事实摄入链，不引入用户与模型、Rate Card、分组的关系表。
- Manager 认证保持独立。既有管理员不会因新增 users 表而被隐式迁成一个下游用户。

### 4.2 用户、Key、钱包生命周期

1. 创建用户与账户、初始额度事务原子完成。新用户默认启用，两项速率限制默认空。计划未配置时无补充；配置并启用计划时执行第 4.4 节规则。
2. 创建 Key 必须指定已存在用户，不再接收初始钱包或限流/日月配额配置。Key 名称、ACL、有效期、凭据生命周期沿既有合同保留。
3. Key 撤销/软删除只作用于该 Key；删除最后一把 Key 不关闭账户、不清余额、不改变用户或计划状态。
4. 用户停用阻止其 Key 的后续执行及补充；不逐把修改 Key.is_enabled。再次启用用户也不恢复原本单独停用、过期或撤销的 Key。
5. 计划启停是独立持久状态。用户停用不把管理员的 plan.enabled 覆盖成 false；执行资格要求 user.enabled、plan.enabled、account.open 同时成立，避免恢复用户时误开启管理员已停用的计划。
6. 用户启用、计划启用和定时补充必须在一致锁序下复核用户/账户/计划状态，资格确认、周期去重、入账、余额更新处于同一事务。并发启用或重试不能重复发放。
7. user_id 由认证后的 Key 解析；不信任下游正文、Header 或查询参数自报的 user_id。
8. 下游余额查询仍通过 Key 认证，解析其用户账户；同一用户不同有效 Key 返回同一余额。停用用户拒绝该身份的访问，查询不消耗模型执行 RPM/并发、额度或生成请求证据。

### 4.3 用户限流与冻结边界

- 新增 UserGovernanceService 及 Memory/Redis 存储，按 user_id 共享 RPM 和并发租约。保留当前 RPM 窗口口径，不增 TPM 或按模型速率配置。
- 普通模型执行、免费/不扣钱包执行，以及使用真实下游 Key 的管理诊断都进入用户治理。模型目录和只读余额查询维持既有非执行路径，不虚增执行计数。
- 两种存储使用原子准入：验证限制并登记计数/租约。一次通过的执行准入计一次 RPM，失败终态不退还 RPM；限流拒绝不成功登记租约。并发租约覆盖流式生命周期，并在所有结束、失败和取消路径释放。
- 无并发上限的用户也跟踪在途租约，以便管理员在请求执行中收紧上限时能计入现有在途请求。收紧只影响后续准入，不终止现有请求。
- 用户状态/策略使用独立修订和发布栅栏；更新提交但缓存发布未成功时，后续准入拒绝陈旧状态。并发回填不能覆盖新状态。Redis 新命名空间不读取旧 Key 治理计数作为回退。
- 定义唯一 AdmissionCommit：用户与 Key 状态、ACL、用户限流、钱包准入均已通过，执行目标、补丁、上游凭据、计价和账户规格完成冻结。管理变更与该边界有明确先后关系；边界后不得因上述配置变化重选目标、重查余额并拒绝或改写计价。
- 现有计价 generation/周期边界一致性校验属于规格准备阶段，必须完成在 AdmissionCommit 前；不能把中间路由选择误认为完整规格冻结。
- 客户端取消、上游错误、超时、进程故障及既有两阶段关闭继续产生正常终态。用户要求的“执行完成”指不被后续管理状态变更打断，不意味着保证外部系统成功或取消绝对关闭期限。
- 移除 ApiKeyGovernanceService 的日/月恢复链、数据库配额查询、专用 rollup、落库同步回调及 ApiKeyGovernanceReconciliation。现行 Key DTO/缓存不再读写治理限额；旧不可变版本中的历史限额数据保留为只读历史，不再参与运行判定，新版本不产生有效旧限额。
- 当前监督目录由 12 项改为 11 项，同步 Manager、Prometheus、Dashboard、启动屏障、关闭和测试合同。禁止保留空转的配额任务维持数字，也不新增一个无职责的用户配额任务。

### 4.4 补充计划的精确规则

周期沿现有计划的日/周/月及其时区日历计算，不能使用“过去 24 小时”代替。余额上限和目标金额算法继续使用现有 CreditReplenishmentTerms。

| 触发 | 固定增加 FIXED_GRANT | 补足 TOP_UP_TO |
| --- | --- | --- |
| 正常运行的本周期到期 | 按原增加额及上限执行一次；含零金额周期记录 | 当前周期没有记录时计算差额；正金额才记周期与流水 |
| 用户从停用变启用 | 不立即发放；安排下一正常周期 | 计划启用且账户开放时，检查当前周期并尝试一次补足 |
| 计划从停用变启用/首次启用 | 不立即发放；安排下一正常周期 | 用户启用且账户开放时，检查当前周期并尝试一次补足 |
| 用户停用期间 | 不发放 | 不发放 |
| 服务重启或历史周期恢复 | 不追补启动时已错过的发放；安排下一正常周期 | 仅处理当前周期，不逐个回放历史周期 |
| 本周期已有周期记录 | 不再次执行 | 不再次执行 |
| 本次差额/增加额为零 | 记周期，不写资金流水 | 不新增周期、不写资金流水 |

技术边界：

- 正常运行的调度 tick 延迟不是新的发放机会；每个周期至多一次有记录的执行。固定模式跨周期积压直接跳过，恢复入口不得复用旧循环追补；当前进程正常 tick 与启动恢复入口明确区分。
- 零金额 TOP_UP_TO 仍推进 next_scheduled_at 到下个周期。不能因没有周期记录而让每个后台 tick 都给已经消费的余额重新补满。
- 显式启用允许再次检查当前周期。因此本周期先前零金额未留记录，后来消费后由管理员停用再启用，可以产生一次补足。这是确定的产品行为。
- 真实状态转换才触发启用处理；对已经启用的用户重复提交 enabled=true 不制造新触发。正金额发放受周期唯一约束保护。
- 普通计划编辑不伪装成启用，继续沿现有计划版本生效规则；显式启用处理使用启用时已生效条款，不提前使用未来版本。首次配置的条款从创建时生效。
- 为启用补充显式表达执行原因与实际发生时间；周期标识取当前周期，使用实际生效版本。不能按本周期起点反查当时尚不存在的计划版本。
- 去重沿稳定计划 ID 与日历周期标识，不因同一计划增加版本而获得第二次发放。计划不得通过反复创建新根绕过已有周期。
- 已存在的零金额周期记录完整保留，仍作为历史记录参与该周期去重；本次只停止写入新的零金额 TOP_UP_TO 周期，不删除或改写旧记录。
- 资金不足包含负余额；补足计算实际差额。未知用量暴露等现有账本字段不因用户启用或补充被重置。

### 4.5 迁移、保留和切换

预检必须在任何可能改变数据的启动步骤前确认源 Schema。允许空库安装和任务 1 锁定的最新源 Schema 升级；未知或更早源库停止并给出诊断，不自动跨越旧 R10 数据重建链。

迁移步骤固定为：

1. 在维护窗口前对全部现存和已软删除 Key 根验证源标记、外键、Key/账户关系、名称严格符合新 username 规则及全局唯一性；输出具体冲突 Key ID 和原因。用户确认所有已部署环境名称合规；测试仍须覆盖过长、非法字符、软删除重名和冲突，并证明预检先于任何写入、失败整体回滚。不得自动改名或生成替代用户名。
2. 为每个保留的 Key 根分配一个独立 User ID，并在同一事务建立映射。使用现有 ID 生成合同，不依靠可编辑昵称、哈希截断或 Key 名称推导主键。已软删除但被历史引用的 Key 也必须有归属。
3. username、nickname 原样取当前 Key name；不转换大小写，不静默加后缀。有效 Key 根对应用户初始启用，原 Key 自身停用/过期状态继续保留；软删除根对应用户初始停用，原账户关闭状态保持。
4. 原 RPM、并发限制迁至 User；原来未设置仍未设置。请求/Token 配额退出现行合同，不迁移为 User 配额。
5. 保留账户 ID、币种、余额、累计消费、未知暴露、流水、调整回执、计划、计划版本及周期 ID；只改变账户所有权。迁移本身不触发启用补充或初始额度发放。
6. 为请求补充 user_id 投影，原有字段和摘要逐字段相等；对应约束改为请求 Key 属于该 User、结算账户也属于该 User。新写入纳入新的 User 身份校验，旧证据继续使用原版本解释。
7. Key 粒度统计历史继续保留；User 的范围、趋势与排行通过不可变 `api_key.user_id` 关联现有 Key rollup，原始时间边缘查询使用 `request_record.user_id` 投影，并为这两条路径建索引。不新增第二套 User rollup；只重建必要派生投影，不重复入账或重计请求。
8. 提交前检查完整外键图、保留清单和映射覆盖率。失败回滚数据、DDL 和迁移标记；再次启动不得重复建用户或发额度。

保留清单包括 Provider/凭据、物理及 Logical Model/版本、补丁、Rate Card/版本/明细/绑定、Pricing Schedule、Pricing Adjustment、FX、Key/版本/凭据/ACL、诊断设置、Manager 认证、请求/Usage/Cost/USD/Settlement、Artifact 引用、账户与全部账务资料。旧不可变 Key 版本的配额字段属于历史兼容边界，不作为现行运行配置暴露。

发布采用单实例维护窗口：停止接入，排空冻结请求、Evidence Writer 和补充写入，停止旧进程，保存数据库及 Secret 配置、Artifact 的原生备份，运行迁移并启动新程序，完成核验后恢复接入。不依赖当前关闭的 Portable Config，不构造通用导入器。

数据库迁移失败使用事务回滚。新 Schema 不允许旧程序直接启动；正式接入新流量前的回退使用完整备份恢复。开始新流量后不得通过恢复旧备份丢弃新账务，必须停止接入并进行保留新事实的修复。本文不授权生产发布或恢复操作。

### 4.6 查询与统计

- 底层 StatisticsFilters 增加 user_id，保留 api_key_id；同时出现时执行所属校验与严格交集，不能因拼错范围返回另一用户的数据。Manager `/statistics/*` 展示 DTO 的下游身份筛选只接收 user_id，Provider/Model 等既有筛选保持；底层 Key 过滤与查询接口留给仓储/服务和回归测试。
- User 汇总与 Key 明细来自同一请求及组件事实。加入 user_id 不建立第二份 Usage/Cost，也不能把用户行和 Key 行相加形成全局总数。
- Key 软删除、凭据轮换、昵称改变不改变历史归属；历史统计不得过滤掉已删除 Key。
- 请求数按请求计一次；多组件请求的用量/金额按原组件合同计算。钱包消费来自真实结算/流水，成本和估值继续按现有 amount_kind 区分。
- 现有按 Key 消费查询能力保留在数据库/服务及其测试中，供未来用户端复用。本期不新增用户公开 API 或权限占位；管理员前端不调用 Key 消费查询。
- Manager 统计的 `/statistics/context`、home/usage 查询和响应排行将 API_KEY 下游身份维度替换为 USER；保持现有时区、范围、Provider/Model 过滤、钱包与成本分类、请求一次与组件加和、精确金额、投影状态、缓存和轮询合同。移除前端 Key 统计条件、排行榜、卡片和请求归属列。后台原有 Key ID 仍可留在诊断证据和真实凭据配置中。
- `/usage-statistics` 的 `st_api_key` URL 参数退场，改用独立 `st_user`；旧参数不得被当作 user_id 复用。首页和使用统计的 User 排行、资源数以及可见页面刷新必须来自同一 User 归属，不因一用户多 Key 重复计数；现有提交到页面的 10 秒可见目标仍须验证。
- 管理诊断配置仍必须选择实际消费 Key，用于真实凭据、ACL 与请求路径；该选择是执行配置，不作为 Key 统计维度暴露。
- 不在 Prometheus 增加逐用户/逐 Key 高基数标签。现有资源计数中的管理员展示改为用户数/启用用户数；进程指标预算和当前进程语义保持。

### 4.7 Manager 与页面

- 新增受现有 Manager 认证、same-origin 和敏感操作规则保护的 User 控制器及 admin 服务；控制器只做 DTO/HTTP 映射。
- 新接口基路径为 /manager/api/user：创建、分页列表、详情、昵称/治理编辑和显式启停。没有 DELETE，也没有 username 更新入口。
- Key 创建必须携带 user_id；用户详情按 user_id 获取 Key 列表。现有 Key 凭据和 ACL 操作沿原 owner 保留；钱包管理使用 `/manager/api/user/{user_id}/wallet` 与其调整路由，服务端按 User 定位稳定的 credit-account ID 并校验账户所属关系。用户已确认采用该 User 范围入口，不恢复旧全局 Credit Account Manager 路由。
- 对现行写入 DTO 中退休的钱包创建参数、Key 速率/配额字段明确拒绝，不静默忽略。User/Key 的旧新写入合同不双轨长期运行。
- 前端新入口 /user，详情 /user/:id。昵称作为主展示，用户名作为可识别次级信息；内部 ID、修订和证据版本不堆在常规页面。
- 列表显示用户状态、钱包及必要用户汇总；支持用户名/昵称搜索及 Key 前缀、后缀查找。Key 查找读取凭据元数据，不解密、不展示完整 Secret；按 User 去重，服务端分页。
- 用户详情包含钱包/补充计划、RPM/并发、用量消费汇总、Key 管理。复杂子实体使用现有 Drawer/Dialog、分区或详情内 Tabs 保持上下文；不恢复全局 User/Key 两个统计页签。
- 创建用户不强制同时创建 Key；创建 Key 只在指定用户上下文操作。不可修改 username 的界面使用只读展示，后端仍必须拒绝更新。
- 单 Key 卡片/抽屉只展示凭据、状态、有效期、ACL 与相关操作，不显示单 Key 消费和治理配额。
- 旧 /api_key 页面入口重定向到 /user；旧 api_key_id 深链接解析归属后进入该用户的 Key 管理区域。旧 Dashboard/Record 的 api_key_id 及使用统计的 `st_api_key` 查询条件不当作 user_id 数字复用，移除并使用明确的 User 筛选状态。
- 复用现有 Vue、Pinia、`front/src/services/http.ts` 导出的 request、ui primitives、CrudPageLayout、亮色灰阶和中英文 i18n；桌面和移动端均验收，不引入新的 UI 框架。

## 5. 风险与验证

| 风险 | 必须证明的结果 |
| --- | --- |
| 迁移误触旧 R10 清理链 | 起点预检先于变更；不支持的旧库拒绝；最新源库完整保留 |
| API Key 仍按单钱包处理 | 多 Key 共用同一账户、删除 Key 不关账、余额查询一致 |
| 缓存/Redis 继续按 Key 放行 | 多 Key 汇总 RPM/并发；用户停用和收紧策略影响新准入；旧缓存回填被拒绝 |
| 冻结与管理操作竞态 | 在边界前后分别暂停并操作用户/Key/钱包/渠道/模型，验证边界后规格与扣费不变 |
| 计划启用和 worker 重复发放 | 事务/唯一约束保证一次正金额发放；零补足不写记录但推进调度；管理员再启用例外成立 |
| 清配额误删统计 | User 总量可与 Key 明细核对，历史 Usage/Cost/账本不变；新首页和使用统计不漏用新用户维度 |
| User 维度拖慢现有统计 | 多 Key 用户与历史 Key 的范围、趋势、排行、缓存和恢复并发回归；保持已验收的首页/使用统计读延迟及提交到页面可见性边界 |
| 任务目录残留 | 配额回调及专属任务消失，11 项监督目录与所有投影一致，无空转占位 |
| UI/API 意外保留 Key 统计 | 首页、使用统计、请求记录的管理员筛选/排行/归属均为 User；Manager 统计 DTO 不保留 API_KEY 展示维度，底层 Key 查询及凭据管理仍可用 |

验证命令中带“新增”的测试目标由对应任务创建，不代表当前已存在。

| 编号 | 验证族与原生命令/方法 | 触发任务 | 当前结果 |
| --- | --- | --- | --- |
| V1 | cargo fmt --all -- --check；cargo check --locked --workspace --all-targets | Rust 修改后、各检查点 | 任务 16 在最终真实代理测试补充后再次执行格式检查与全工作区 all-targets 编译，通过：0 错误、210 条警告；其后仅文档变化 |
| V2 | cargo test --locked -p cyder-domain | 用户、治理、补充、证据、统计领域 | 任务 8 运行通过：417 项领域测试，含 User、V20 摘要、User 周期恢复及统计交集；后续领域修改仍须重跑 |
| V3 | cargo test --locked -p cyder-database --test user_foundation_migration（新增）；--test user_foundation_repository（新增）；--test user_foundation_terminal（新增）；--test user_foundation_replenishment（新增）；--test user_foundation_statistics（新增） | 对应数据库任务 | 任务 14 SQLite migration 7 例、正式 startup 4 例、原生备份恢复 1 例通过；数据库全套 204 通过/63 ignored。此前 repository SQLite 3 例、V20 terminal 1 例、User 补充 8 例、User statistics 2 例和源统计专项 21 例已通过 |
| V4 | 同五个新增目标中的 postgres17_ 用例，带 -- --ignored --nocapture；使用 CYDER_TEST_POSTGRES_URL 指向校验过名称的专用 cyder_user_foundation_test PostgreSQL 17 库 | 迁移、事务并发、历史统计 | 任务 16 按新增 CI 过滤方式在专用 PostgreSQL 17 库复跑 migration 5、repository 4、V20 terminal 1、User 补充 7、User statistics 2 及正式 startup 1 例，全部通过；任务 14 的原生恢复三段各 1 例和源基线 2 例仍有效 |
| V5 | cargo test --locked -p cyder-api user_foundation；cargo test --locked -p cyder-api credit_replenishment；cargo test --locked -p cyder-api account_balance | 新增用户路径集成测试及既有补充/余额 | 任务 13 服务端全套 1282 通过/17 ignored；之后扩充的在途 User 发放/扣费及 Model/Provider 停用真实代理测试定向通过。多 Key 共享 RPM/钱包、User/Key/Model/Provider 停用在途屏障、余额耗尽/负余额、计划发放并发、V20 持久化一次及关闭回归通过；最终 workspace 2661/81 ignored |
| V6 | 现有 Memory/Redis 治理合同测试迁至 user_governance；实际 Redis 并发测试使用独立命名空间并明确记录后端 | 限流及冻结边界 | 任务 13 真实代理 Memory 四项集成、服务端全套 User 治理合同及专用回环 Redis 7 DB15 的四项并发/栅栏/续租测试通过；Redis 运行使用 User 命名空间，未清空其它数据 |
| V7 | npm --prefix front test；npm --prefix front run i18n:check；npm --prefix front run build；npm --prefix front run security:check | 前端合同、页面、最终检查点 | 任务 16 四项在 User 详情用量汇总补充后复跑通过：386 项前端测试、双语各 4008 项且 0 告警、Vue TypeScript/Vite 构建和 Web security check |
| V8 | 新增 front/tests/browser/user-foundation-smoke.mjs，node front/tests/browser/user-foundation-smoke.mjs；模拟上游，本地桌面/移动视口 | 用户操作、搜索、迁移后界面、统计展示 | 任务 16 User 烟测及其串行的首页/使用统计与表格桌面/390px 烟测全部通过，包含 Key 深链接、User 搜索/编辑、按 User 过滤的详情用量汇总、统计可见轮询、Record 和移动弹层 |
| V9 | cargo test --locked --workspace；cargo run --locked -p cyder-api --bin log_lint；cargo run --locked -p cyder-api --bin persistence_boundary_lint；cargo run --locked -p cyder-api --bin compatibility_matrix -- --check | 最终完整回归 | 新增真实代理回归后 workspace 43 个目标 2661 通过/81 ignored，日志 lint、持久化边界 lint、兼容矩阵 `--check` 全部复跑通过 |
| V10 | cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick | 最终 CI domain 变更门禁；不修改协议算法 | 任务 16 最终 quick gate 复跑通过：replay=true、合同 11/11、会计闭合、基准检查 7/7 |
| V11 | 双数据库迁移前后原列摘要、财务快照、Key 认证和旧证据幂等对照；故障注入、重复启动、备份恢复演练 | 数据安全与发布验收 | 任务 14 正式双库启动及候选迁移对照保留原 Key/账户/流水/请求/Cost/Rate Card 列；SQLite `.backup`/`.restore` 与 PostgreSQL `pg_dump -Fc`/`pg_restore` 恢复后的源快照及再次升级均一致。旧提交实际 release 二进制对两种第 17 步库均立即报迁移注册错误，SQLite 文件拒绝前后 SHA-256 相同。任务 13 双库真实代理继续确认旧 Key 可执行和统计归属 |
| V12 | git diff --check；文档路径、任务/检查点覆盖、进度、禁用范围和接口说明一致性检查 | 文档变更 | 最终 User OpenAPI/前端 DTO 对照 1 例、Rust Manager OpenAPI YAML/本地引用闭合 1 例通过；16 份改动文档本地链接无缺失，CI 工作流 YAML 无解析/重复键错误，`git diff --check` 通过。16 项总权重 44、任务与检查点均完成；7.2 已记录用户确认及 User 范围钱包入口选择 |
| V13 | 扩展现有 `crates/database/tests/statistics_performance.rs` 和 `scripts/statistics-load.mjs` 的多 Key/User 隔离夹具；显式运行 `cargo test --locked -p cyder-database --test statistics_performance -- --ignored --nocapture --test-threads=1`，以及 `node scripts/statistics-load.mjs --backend=sqlite --output=/tmp/cyder-user-foundation-statistics-sqlite.json` 和 `node scripts/statistics-load.mjs --backend=postgres17 --output=/tmp/cyder-user-foundation-statistics-postgres17.json`；PG17 使用经核验的专用测试库，不覆盖前序原始验收文件 | 任务 8、12、13、16 的 User 统计读侧及发布前回归 | 任务 16 复核任务 13 两份原始报告，均 `accepted=true`、无失败/终态错误；每库 7200 请求、错归属 0、User 过滤 4800/2400、可见阶段 3600 提交/观察一致，最慢可见 SQLite 5400/PostgreSQL 5931 毫秒。任务 14 后仅新增源链对已升级 Schema 的提前拒绝，不改变当前迁移/代理/统计执行路径，因此复用已通过的完整 12 分钟/库负载结果 |

不验证真实生产数据、供应商余额/凭据、支付、登录和用户后台；它们不属于本任务。常规 workspace 测试不替代显式 PostgreSQL/Redis/browser 验证。全局回归结果不能覆盖未运行的专项门禁。

## 6. 交付与下一步

最终交付为单管理员操作的下游 User 系统：每个用户有共享钱包和两项限流，Key 归属固定，管理员按用户查看数据，底层保留 Key 明细能力。所有历史事实与凭据保留，用户登录仍未开放。

当前进度为 100%（任务 1—16 权重 44/44）。C1—C5 的实现、专项测试、最终门禁、文档与审计均已完成；用户确认见第 7.2 节。生产发布与真实数据恢复不在本次执行范围。

## 7. 维护记录

### 7.1 文档更新

| 日期 | 类型 | 说明 | 验证 |
| --- | --- | --- | --- |
| 2026-09-24 | 基线 | 产品方案与路径已确认；按当前工作区细化 16 项任务；开工前复核作为外部前置门禁；未执行实现 | 代码证据审阅和 V12 文档检查通过；业务测试未运行，本次未修改实现 |
| 2026-09-26 | 证据与范围修订 | 以已提交 6e41abea 替换在途基线；解除外部阻塞，保留任务 1 的数据基线；纳入新增使用统计页面及 Manager 合同的 User 维度；更新迁移名称预检、入口、验证与性能门禁。任务仍未实施 | 本次仅审阅代码及前序审计记录；V12 静态一致性检查通过，业务测试未重新运行；目标文件处于现有 `/task/` 忽略规则下 |
| 2026-09-26 | 任务 1 完成 | 在独立分支固定 16 步源库及 `user_foundation_baseline` 双库保留快照；覆盖软删除 Key、账户缺失和名称冲突源风险，保留原财务/凭据/ACL/定价/周期/Artifact/USD/统计数据；V20 未被占用，运行切换仍待后续任务 | 新夹具 SQLite 2 例、PostgreSQL 17 2 例通过；既有 accounting_migration、statistics_recovery、accounting_terminal 在 SQLite 与 PostgreSQL 17 均通过；V1 通过。未运行候选 User 迁移或生产升级 |
| 2026-09-26 | 任务 2 完成 | 新增纯 `domain::user`：严格 Username、UserIdentity、可恢复状态与 CAS 修订、两项用户限制、固定 Key 归属、租约身份及治理错误；更新入口不携带可变用户名，也无登录、备注或模型权限字段 | 新增 6 项 User 测试通过；`cargo test --locked -p cyder-domain` 414 项通过；V1 格式与 workspace all-targets 编译通过。正式 Key 与运行治理仍由后续任务切换 |
| 2026-09-26 | 任务 3 完成 | 新增未注册的 SQLite/PostgreSQL 候选 SQL 与独立事务运行夹具；严格源标记/全部 Key 根名称及账户预检，IdGenerator 生成 User 映射；原 Key/账户/请求证据归属切换、User 约束与索引、旧配额 rollup 退出；真实 V19 旧请求和全源原列保留验证 | SQLite migration 目标 7 例、专用 PostgreSQL 17 migration 目标 5 例通过；覆盖空库、有数据源库、实际旧起点、名称/孤儿、ID 碰撞、后段 DDL 回滚、重复应用及迁移后错配拒绝。V1 通过，未将候选迁移接入正式启动 |
| 2026-09-26 | 任务 4 完成 | 新增候选 Schema 专用 User/Key/钱包仓储：User 与账户/初始流水原子创建、CAS 编辑和启停，Key 发放/凭据/ACL/软删除不触及钱包，旧 Key 哈希解析，按用户名/昵称及 Key 前缀/尾号搜索去重分页；新旧 Key 可共用 User 账户 | SQLite repository 2 例、专用 PostgreSQL 17 repository 2 例通过，覆盖并发同名、重复哈希事务回滚、轮换与软删除、历史凭据、ACL、搜索和钱包保留；原有数据库 Key 单测 10 例、服务端 Secret 单测 9 例及启动轮换 12 例通过（另 1 例按原标记忽略）；V1 全工作区编译与格式通过。正式入口切换仍待任务 10 |
| 2026-09-26 | 任务 5 完成 | 新增独立 UserGovernanceService、Memory/Redis 原子运行存储、单调策略发布与管理更新栅栏；无并发上限仍追踪在途请求，独立 User Redis 命名空间，流式租约自动续期与取消释放；未接旧 Key 路径并行计数 | Memory 4 例、候选库服务 3 例、专用回环 Redis 7 DB15 4 例通过，覆盖 20 路争抢、跨 Key/跨 User、收紧策略、发布失败、旧回填、TTL 与取消；领域 414 例、V1 通过。Redis 不可用时直接报错，正式显式后端选择待任务 10 |
| 2026-09-26 | 任务 6 完成 | 新增 V20 平面规范证据，摘要冻结 UserIdentity，沿用 V19 的 Usage V2/Cost V6/Settlement V3；候选双库 Schema 增加 User/Key/账户归属与不可变用户名投影约束，终态事务验证所有者并保留旧证据字节和幂等；Writer 接受 V20 并向提交后通知传递 User 钱包快照 | 领域 416 例、SQLite 候选迁移 7 例及 V20 终态 1 例、PostgreSQL 17 候选迁移 5 例及 V20 终态 1 例、既有 SQLite 会计迁移/终态 4 例、服务端 Writer V20 1 例通过；覆盖多 Key 共账户、错配拒绝、错误/取消/流式/多组件、重复投递和 V19 历史摘要保留。V1 格式与全工作区 all-targets 编译通过（0 错误、182 警告）；正式 Proxy 冻结入口待任务 10/13 |
| 2026-09-26 | 任务 7 完成 | 候选双库周期增加执行原因/时间和不可变约束；新增 User 补充仓储与候选 scheduler，计划启用和 User 重新启用在账户事务内处理当前周期补足；正常/启动恢复分离，固定发放跳过旧周期，TOP_UP_TO 零额只推进日程；到期查询直接排除停用 User | 领域 417 例、SQLite 补充 8 例、PostgreSQL 17 补充 7 例、服务端补充相关 7 例通过；候选迁移双库 7/5 例和 V20 终态双库 1/1 例复跑，覆盖 DST、105 个停用计划、并发、版本、负余额、历史零额与双事务回滚；V1 全工作区编译 0 错误、189 警告。正式 Manager/worker 接线待任务 9—10 |
| 2026-09-26 | 任务 8 完成 | 底层 User 与 Key 严格交集过滤原始请求、分钟/日投影和请求列表；候选快照在同一可重复读事务按完整 Key 分组聚合 User 排行，提供用户/启用用户资源数和 User 选择器；新增共享账户 User 消费仓储及服务、User 请求时间索引与读规模夹具，保持 Key 明细和旧统计投影 | 领域 417 例，SQLite/PostgreSQL 17 User 统计各 2 例及源统计 21 例、服务端统计 13 例和消费单测 1 例通过；覆盖多 Key 共账、已删 Key 历史、跨 User 错配、V20 幂等与恢复；双库百万行 User 筛选/全局快照均通过 P95 ≤2 秒，SQLite 211/875 毫秒、PostgreSQL 17 492/504 毫秒，原始请求命中 User 时间索引；V1 全工作区编译 0 错误、189 警告。Manager DTO/页面切换待任务 12 |
| 2026-09-26 | 任务 9 完成 | 候选 Manager User owner 与 User 子路由覆盖创建、搜索、启停、共享钱包幂等调整、计划及 Key/ACL/凭据生命周期；用户名及 Key 归属不可编辑，旧钱包/Key 配额写入字段拒绝；敏感凭据操作复用现有 Manager 近期再验证守卫；正式路由与共享运行态待任务 10 | User 服务/控制器 3 例、治理 7 例、候选 repository SQLite 3 例与 PostgreSQL 17 3 例通过；可恢复 Secret 揭示/轮换及无效会话拒绝覆盖，User 计划原子重启用沿任务 7 双库测试；V1 全工作区编译 0 错误、213 警告，格式和差异检查通过 |
| 2026-09-27 | 任务 10 完成 | 第 17 步双库 Schema、正式 User Manager 路由、Key→User 准入/钱包/证据 V20、User 补充 Worker 和 11 项监督目录同步切换；旧 Key 配额与账户管理入口退出，冻结源 Schema 仅供历史测试。生产 Key 摘要读取所属 User 钱包；进程关闭、定价与迁移前缀测试分别改用当前 User 聚合或明确源库入口；服务端测试 SQL 收归数据库夹具，兼容矩阵同步测试证据 | `cargo test --locked --workspace -- --test-threads=4` 43 目标 2655 通过/76 ignored；全工作区 all-targets 编译、双 lint、兼容矩阵检查、格式及差异检查通过。专用 PostgreSQL 17 正式 Schema 及历史周期定价、Redis 7 DB15 四项治理并发、源 Schema 双库契约均通过；未运行生产迁移 |
| 2026-09-27 | 任务 11 完成 | `/user` 与 `/user/:id` 取代全局 Key 管理入口；User 搜索/分页、只读 username、共享钱包/补充计划、两项限额、启停与 Key 凭据/ACL 在所属 User 上操作；旧 `/api_key?api_key_id=` 用只读 owner 路由解析并打开 Key 抽屉；凭据返回使用一次性内存对话框，敏感操作复用 Manager 再验证并禁止自动认证重放 | 前端 V7 四项通过：383 测试、双语 i18n 0 告警、构建、安全检查；V8 用户管理烟测桌面/移动视口、多用户同前缀搜索、零限额拒绝、Key 弹层及旧深链接通过；服务端 User 控制器 2 例通过、`cargo check --locked -p cyder-api` 0 错误，格式与差异检查通过。统计展示留待任务 12 |
| 2026-09-27 | 任务 12 完成 | Manager 统计选择器、过滤、资源数和请求/用量/金额排行统一为 User；系统首页/概览与 Record 显示 User 归属，Key ID 留在请求诊断；前端 `st_user`、Record `user_id`、中英标签与旧 Key URL 清理同步，底层 Key 查询仍可用 | Manager 统计 6 例、系统概览合同 1 例、认证边界 10 例及代理子进程 1 例、SQLite/PostgreSQL User 统计各 2 例通过；V7 386 例、双语 4002 项及构建/安全检查通过；V8 User/首页/九图/Record 桌面和移动烟测通过；V1 全工作区 all-targets 0 错误、格式与差异检查通过。全服务端测试曾有 1225 通过/3 失败，其中两处缺少 User Schema 的认证夹具已修复并定向通过，另一个并行重编译造成的子进程可执行文件缺失已串行复测通过；最终全量重跑留在任务 16 |
| 2026-09-27 | 任务 13 完成 | 新增真实代理 User 冻结/共享钱包回归及迁移后多 Key 容量夹具；同一 User 多 Key 限流与扣费、跨 User 隔离、Key/User 后置停用、在途流取消、钱包调零形成负余额和后续拒绝、`TOP_UP_TO` 首次发放与在途扣费均由确定性上游屏障及 V20 flush 验证 | 服务端全套 1282 通过/17 ignored，后补发放竞态定向通过；专用 Redis 7 DB15 四项通过；SQLite/PostgreSQL 17 百万行、20 RPS、各 7200 实时请求全 200，错归属 0，User 读回 4800/2400 准确；SQLite 首页/使用统计/Chrome 可见 P95 2.85/484.28/5019 毫秒，PostgreSQL 为 2.85/317.14/4980 毫秒；V1 全工作区 all-targets 0 错误、格式与差异检查通过。正式输出分别在 `/tmp/cyder-user-foundation-statistics-{sqlite,postgres17}.json` |
| 2026-09-27 | 任务 14 完成 | 在合成 SQLite 与专用 PostgreSQL 17 执行有数据的正式启动迁移、源快照逐字段对照、非法起点/约束/DDL 失败回滚、重复启动；SQLite 原生 `.backup`/`.restore` 和 PostgreSQL `pg_dump -Fc`/`pg_restore` 到独立库后再次升级。隔离 worktree 构建旧提交 `6e41abea` release 二进制，分别对两种第 17 步库试启动且均先于监听拒绝；旧 worktree 已清理 | SQLite startup 4、migration 7、原生恢复 1 例及旧二进制夹具 1 例；PostgreSQL startup 1、migration 5、原生恢复三段 3 例均通过；数据库全套 204/63 ignored，源 Schema 契约 SQLite 26/PostgreSQL 23 例通过。旧二进制两次退出码 1 且日志明确未知第 17 步标记；SQLite 拒绝前后文件哈希相同；恢复库约束有效。V1 全工作区 0 错误、格式与差异检查通过；未接触生产数据 |
| 2026-09-27 | 任务 15 完成 | 新增现行 User 产品/升级合同及 Manager User OpenAPI，退役全局 Key/Credit Account 文档路径；同步 README、AGENTS、架构、首页/用量、余额、定价、诊断、Prometheus、部署与容量说明，并将 System OpenAPI 的任务数校为 11、移除不被当前响应引用的旧 Dashboard Schema；历史 R10.2/Task19 记录明确留作历史 | 前端 OpenAPI/DTO 对照 1 例、Rust 全部当前 Manager OpenAPI YAML 与本地引用闭合 1 例通过；13 个 User 控制器路由与文档逐项对照，User 错误/DTO 与服务层核对；改动文档本地链接无缺失，`git diff --check` 通过 |
| 2026-09-27 | 任务 16 首轮审计 | 首轮 V1—V13 通过并复核 Redis、双库负载、原生恢复与旧二进制拒绝；发现 CI 未执行 User PostgreSQL ignored 合同，补独立 PG17 服务及串行步骤 | workspace 2660/81 ignored、前端 386、浏览器 User/首页/表格、V10 11/11 与 7/7、专用 PG17 CI 过滤用例 20 例均通过；远端 CI 尚未执行，本地无 actionlint |
| 2026-09-27 | 任务 16 深度遗漏审计 | 修正新流量后的回退说明以保留新账务事实；补 User 详情独立的 30 天请求/Token/钱包消费汇总及浏览器验证；补 Model/Provider 在途停用真实代理屏障测试。发现第 4.7 节 credit-account ID 入口与当前 User 范围入口不一致，已向用户提出合同选择 | 前端 386 测试、i18n 4008/4008、build/security、User/首页/表格浏览器复跑通过；真实代理新测试定向通过；Rust workspace 与最后 lint/gate 复跑中。完成审计尚未写入 7.2 |
| 2026-09-27 | 任务 16 完成审计 | 用户确认完成审计，并明确选用现行 User 范围钱包管理入口；第 4.7 节及合同说明已与实现统一，7.2 记录结论 | 最终 workspace 43 套 2661 通过/81 ignored；日志 lint、持久化边界 lint、兼容矩阵、Transform quick gate 均复跑通过；前端和专项证据见 V1—V13 |

### 7.1.1 逐项自检

| 计划范围 | 实现与证据 | 状态 |
| --- | --- | --- |
| User、Key 与共享钱包归属 | 纯领域约束、双库原列/财务快照对照、User/Key/账户仓储、V20 终态和真实代理多 Key 扣费；V2—V5、V11 | 已验证 |
| 治理、冻结与补充 | Memory/Redis 共享租约，User/Key/Model/Provider 在途屏障，计划发放/扣费事务和 11 项监督目录；V5/V6、V9 | 已验证，最终 V9 复跑通过 |
| 统计、管理员页面及容量 | User 与 Key 底层交集、Manager User 维度、详情 30 天汇总、双库各 7200 请求及 Chrome 可见性；V7/V8、V13 | 已验证 |
| 迁移、恢复与旧程序拒绝 | 双库正式第 17 步、源快照和原生备份恢复、旧二进制拒绝；V3/V4、V11 | 已验证 |
| 钱包 Manager 路径 | 用户选定 `/manager/api/user/{user_id}/wallet`；账户 ID 稳定保留于内部并做归属校验，第 4.7 节已修订 | 已确认 |
| 交付质量 | 文档、OpenAPI、CI PG17 测试补齐、全局门禁；V1、V9/V10、V12 | 本地最终 Rust 门禁复跑通过；远端 CI 尚未执行 |

后续可独立优化：逐步清理现有 Rust 编译警告（当前 210 条），处理 Vite 大块提示，并在远端运行新增 CI 工作流。这些不影响本次已验证的 User 合同。

### 7.2 完成审计

| 日期 | 证据范围 | 结论 | 用户确认 | 追加任务 |
| --- | --- | --- | --- | --- |
| 2026-09-27 | V1—V13、任务 1—16 的归属/治理/证据/补充/统计/Manager/UI/迁移/恢复/容量与文档；最终 workspace 2661 通过/81 ignored，前端 386 通过，双库各 7200 请求 accepted | 发现的 CI PG17 覆盖、详情汇总、Model/Provider 在途测试和回退文字遗漏已修复；钱包管理入口按用户选择统一为 User 范围合同；无未解决的本计划阻塞。远端 CI 未运行、本地无 actionlint，生产发布及真实数据恢复不在本计划范围 | 用户确认“确认审计并完成”，并选择“保留现行 User 范围入口（推荐）” | 无 |

## 8. 任务清单

### 8.1 检查点

| 检查点 | 阶段 | 任务 | 前置要求 | 完成条件 | 必跑验证 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| C1 | 最新基线与迁移护栏 | 1—3 | 6e41abea 已提交；无外部阻塞，任务 1 首先锁定源库和保留夹具 | 最新证据已复核；用户领域与候选迁移可在隔离夹具验证保留及失败回滚 | V1、V2、V3/V4 迁移部分、V11 基线 | 已完成 |
| C2 | 新业务所有者 | 4—8 | C1 完成 | 聚合、限流、证据、补充、统计所有者在候选库可独立验证 | V1—V6 对应部分、V13 数据库读侧 | 已完成 |
| C3 | Manager 与生产运行切换 | 9—10 | C2 完成 | 新 Schema、服务与入口协调启用；旧配额退出；监督目录一致 | V1、V5、V6、后端 workspace 测试 | 已完成 |
| C4 | 管理员用户视图 | 11—12 | C3 完成 | 用户管理、搜索、钱包、Key 操作及 Manager 统计与全局用户展示完整 | V5 统计合同、V7、V8 | 已完成 |
| C5 | 迁移演练与交付审计 | 13—16 | C4 完成 | 竞态矩阵、双库迁移/恢复、User 统计容量、文档与全部验证完成；审计发现已处理 | V1—V13 | 已完成 |

### 8.2 任务概览

| 任务 | 检查点 | 标题 | 优先级 | 量 | 风险 | 阶段 | 主要验证 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | C1 | 已提交源库与保留基线 | P0 | M | 高 | 基线 | V1、保留快照、现有定向测试 |
| 2 | C1 | User 与治理领域合同 | P0 | M | 中 | 领域 | V2 |
| 3 | C1 | 双数据库候选迁移 | P0 | L | 高 | 数据安全 | V3/V4 迁移、V11 |
| 4 | C2 | User/Key/钱包聚合持久化 | P0 | L | 高 | 共享基础 | V3/V4 仓储 |
| 5 | C2 | 用户级 RPM/并发运行态 | P0 | L | 高 | 核心运行 | V2、V6 |
| 6 | C2 | User 请求证据与终态持久化 | P0 | L | 高 | 核心运行 | V2、V3/V4、终态幂等 |
| 7 | C2 | 停用和补充调度合同 | P0 | L | 高 | 钱包 | V2—V5 补充 |
| 8 | C2 | User 汇总与 Key 明细统计 | P1 | L | 高 | 查询 | V3/V4 统计、V13 读侧 |
| 9 | C3 | Manager 用户管理接口 | P1 | L | 中 | 管理接口 | V5、路由与认证 |
| 10 | C3 | 准入与启动切换、配额退出 | P0 | L | 高 | 集成切换 | V1、V5/V6、workspace 后端 |
| 11 | C4 | 用户列表、详情和 Key 管理 | P1 | L | 中 | 管理页面 | V7/V8 |
| 12 | C4 | Manager 统计合同与页面改为 User | P1 | L | 高 | 统计接口与管理页面 | V5、V7/V8、User/Key 核对 |
| 13 | C5 | 冻结边界与共享资源集成回归 | P0 | L | 高 | 验证 | V5/V6、V13、并发屏障 |
| 14 | C5 | 双数据库升级与恢复演练 | P0 | L | 高 | 发布边界 | V3/V4、V11 |
| 15 | C5 | 产品合同与运维文档同步 | P1 | M | 中 | 文档 | V12、契约对照 |
| 16 | C5 | 全量验证与完成审计 | P0 | M | 高 | 审计 | V1—V13 |

### 8.3 任务详情

以下每项继承第 0 节的执行、禁止、验证与维护规则；不以局部通过宣称整个检查点完成。

#### 1. 已提交源库与保留基线

- 状态：已完成；进度：100%；检查点：C1；优先级：P0；难度：高；任务量：M；上下文风险：高。
- 目标：把已提交的 6e41abea 固定为可重复的源库及保留测试夹具，防止把前序审计结果误当成本任务的升级验收。
- 边界：纳入已提交代码/Schema/DTO/测试复核和保留夹具；不纳入 User 产品功能。此任务先于所有实现。
- 实施入口：E1—E16，重点 `crates/database/src/bootstrap/mod.rs`、`crates/database/src/terminal_v19.rs`、`crates/database/src/statistics/`、`server/src/service/billing_context/accounting.rs`、`server/src/service/lifecycle/workers.rs`。
- 涉及范围：16 步源库及尾版本 20260924140000、Evidence V19/Cost V6/Settlement V3、冻结位置、12 项监督目录、现行 `/statistics/*`、新首页/使用统计与请求记录；新增 `crates/database/tests/fixtures/user_foundation_baseline/`。
- 预期结果：保留清单有机器可比快照；源库和下一证据版本号无冲突；迁移前名称/归属风险可复现。
- 阻塞：无外部阻塞；若 6e41abea 之后上述合同再次变化，则先复核差异并更新本文后继续。
- 验收：原事实、财务、Key 凭据/ACL、定价绑定、周期记录、USD 金额分类及统计都有基线；保留旧证据摘要/重复写入结果；全部 Key 根名称和账户归属预检有可复现样本；非当前迁移起点不被承诺自动升级。
- 构建与验证：V1 和现有 accounting_migration、statistics_recovery 定向测试；不得借本任务执行生产升级。临时编译红态不允许。
- 实际完成：以初始干净 HEAD `6e41abea0112437de2a111cef2bef4a39247eabf` 建立独立实施分支；锁定 16 个迁移标记、尾版本 `20260924140000` 和未占用的 V20。新增 `crates/database/tests/fixtures/user_foundation_baseline/` 与双库测试，固定 V17/V18 历史、旧 Key/账户、上下游凭据、ACL、Manager 认证、Provider/Model、Rate Card 与计划绑定、周期、Artifact、Cost/Settlement/USD 分类及 Key 粒度统计；生成 ID 和钱包 USD 摘要在同一数据库重启前后逐值比较。复核运行时为 Evidence V19/Cost V6/Settlement V3、派发前冻结、12 项监督目录及现行 Manager/前端 Key 统计合同；名称非法、过长、软删除重名和缺账户样本在两种数据库均可复现。
- 验证记录：`cargo test --locked -p cyder-database --test user_foundation_baseline`：SQLite 2 通过、2 忽略；专用回环 PostgreSQL 17 `cyder_user_foundation_test` 中 `-- --ignored --test-threads=1`：2 通过。现有 `accounting_migration`：SQLite 3 通过、PG 1 通过；`statistics_recovery`：SQLite 2 通过、PG 1 通过；`accounting_terminal`：SQLite 1 通过、PG 1 通过，覆盖 V19 原摘要/终态重复写入。`cargo fmt --all -- --check` 与 `cargo check --locked --workspace --all-targets` 通过；仅使用模拟数据，未执行生产升级。
- 后续备注：当前启动仍接受旧迁移前缀，任务 3/10 必须在数据变更前收窄为本源库或空库；本任务的夹具风险检测仅为测试 oracle，不是正式迁移预检。已修复源夹具 FX 派生值 `MANUAL`→`DIRECT` 以使 USD 投影能真实生成；未改变已发布迁移或产品行为。任务 3 必须用本快照做迁移前后逐项对照。

#### 2. User 与治理领域合同

- 状态：已完成；进度：100%；检查点：C1；优先级：P0；难度：中；任务量：M；上下文风险：中。
- 目标：形成身份、状态、两项限制和归属不变量的纯领域合同。
- 边界：新增用户领域及新运行策略；此步不切生产入口、不修改旧证据序列化。
- 实施入口：新增 crates/domain/src/user/；现有 api_key/{entity,versioned,governance}.rs、credit/{plan,schedule}.rs、lib.rs（E1、E4、E6）。
- 涉及范围：Username 校验、UserIdentity、昵称、状态/修订、UserGovernancePolicy、租约及领域错误。
- 预期结果：User/Key/钱包角色明确，后续服务可直接使用类型和状态转换。
- 阻塞/解除：任务 1 未完成则阻塞；基线固定后解除。
- 验收：Chen、首尾空格、超长、非法字符拒绝；昵称可改、用户名不可改；限制空值与正整数有效、零/负值拒绝；Key 转移被拒绝；不增加备注/登录/权限字段。
- 构建与验证：V1、V2；现有旧版本领域测试继续通过；临时红态不允许。
- 实际完成：新增 `crates/domain/src/user/` 并从 `lib.rs` 导出。Username 严格按 ASCII `[a-z0-9_-]{1,64}` 原样解析；User 根保存不可变身份、原样昵称、启停、独立可空 RPM/并发、修订和时间。创建默认为启用且不限制；更新计划在 CAS 下区分 Noop、真实重启用及修订增加；所有者类型固定 Key→User，解码入口重新校验身份与策略；新增用户级租约身份和准入错误。旧 API Key 不可变版本与证据未改动。
- 验证记录：`cargo test --locked -p cyder-domain user::` 新增 6 项通过；随后 `cargo test --locked -p cyder-domain` 全部 414 项通过；`cargo fmt --all -- --check`、`cargo check --locked --workspace --all-targets` 均通过（0 错误，164 条既有警告）。覆盖大小写/空格/超长/非法字符、空白昵称、两项限制零/负值、CAS/启用幂等、改名及 Key 转移拒绝、无效状态与反序列化。
- 后续备注：旧 Key 不可变版本的历史限额解释保留；User Key/钱包正式持久化与运行状态分别由任务 4—5 实施，任务 10 才切换生产入口。

#### 3. 双数据库候选迁移

- 状态：已完成；进度：100%；检查点：C1；优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：证明用户映射和账户所有权变更不损失历史。
- 边界：候选 DDL、映射、约束及迁移测试；暂不注册正式启动迁移。
- 实施入口：新增 crates/database/tests/fixtures/user_foundation_transition/、tests/user_foundation_migration.rs；E2、E8、E9 和 bootstrap/mod.rs 的事务边界。
- 涉及范围：users、api_key.user_id、credit_account.user_id、request_record.user_id、索引、去重/不可变约束、配额专用 rollup 退出、保留快照。
- 预期结果：空库候选终态和最新有数据源库都可到达目标 Schema，原列及财务完全一致。
- 阻塞/解除：任务 2 及基线夹具未完成则阻塞；目标合同与快照就绪后解除。
- 验收：chen/zhaoyi 映射；软删除 Key 有历史归属；全部 Key 根先验严格用户名格式与全局唯一性，过长/大写/非法字符及软删除重名给出具体 Key ID 后停止且不写入；无自动改名/补款；孤儿关联、ID 分配失败全事务回滚；二次应用不重复；迁移不改旧 Hash、Cost、Rate Card、流水和 Artifact 引用。
- 构建与验证：V1、V3/V4 的 migration 目标、V11；缺 PostgreSQL 环境不能关闭本任务。临时红态不允许。
- 实际完成：新增 `crates/database/tests/fixtures/user_foundation_transition/` 中的候选版本 `20260926120000`、双库 SQL、事务夹具与真实 V19 终态输入，以及 `tests/user_foundation_migration.rs`。预检精确要求 16 步 `20260924140000` 源标记、完整外键、每个活动和已软删除 Key 根的合法唯一名称及一对一旧账户；冲突报告 Key ID。使用现有 IdGenerator 分配独立 User ID，在单事务中创建 User、转移 Key/账户所有权、填充请求 `user_id`、重建约束与索引、替换结算同 User 校验、移除旧配额 rollup，并只在完整性审计后写候选标记；未注册正式启动迁移。保留 V17—V19 的证据原列、财务事实、账本 ID、Rate Card/计划、凭据、Artifact 与现有统计投影；新请求 Schema 允许 V20，旧证据摘要不改写。
- 验证记录：`cargo test --locked -p cyder-database --test user_foundation_migration`：SQLite 7 通过、5 个 PG 专项忽略；专用回环 PostgreSQL 17 `cyder_user_foundation_test` 的 `-- --ignored --test-threads=1`：5 通过。真实 V19/Cost V6/Settlement V3 插入和重复投递先经现有 Writer 验证；迁移前后对所有保留源表的每个原列逐字段比较（仅排除被明确替换的 `credit_account.api_key_id` 和已退场的配额表），生成 ID/钱包 USD 摘要及静态财务快照一致。注入重复 User ID 与后段 DDL 故障均完整回滚；实际 13 步旧库、非法/过长/空格/大写/软删除重名、缺账户及孤儿关系在写前拒绝；空库和再次执行通过。`cargo fmt --all -- --check` 与 `cargo check --locked --workspace --all-targets` 通过（0 错误，168 条警告）。
- 后续备注：候选 SQL 与预检目前只由隔离测试调用，任务 10 需把同一事务/ID 生成和 16 步源库护栏接入正式启动并同步 Diesel Schema；任务 4—9 使用此候选测试上下文。已发布历史迁移未改写，未执行生产数据库升级或备份恢复。

#### 4. User/Key/钱包聚合持久化

- 状态：已完成；进度：100%；检查点：C2；优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：由用户拥有账户，凭据成为用户的子资源。
- 边界：新聚合仓储和事务接口，在候选库测试；生产路由切换由任务 10 完成。
- 实施入口：新增 crates/database/src/user/、tests/user_foundation_repository.rs；现有 api_key/、credit_account/、credit.rs、provider/api_key.rs（仅确认上游凭据不受影响）。
- 涉及范围：用户创建/编辑/启停、CAS、Key 发放和软删除、账户查找、前后缀查用户分页。
- 预期结果：创建用户/钱包原子，用户无 Key 也可存在，创建/删除 Key 无钱包生命周期副作用。
- 阻塞/解除：C1 未完成则阻塞；候选 Schema 可用后解除。
- 验收：双库并发唯一 username；拒绝改 username/user_id；不把上游 Provider Key 绑定下游 User；搜索不解密并按 User 去重；旧 Key 凭据可认证；用户 ID 与账户 ID 类型/用途清晰。
- 构建与验证：V1、V3/V4 repository；Secret 存储和轮换相关既有测试；临时红态不允许。
- 实际完成：新增 `crates/database/src/user/` 的 User 根与钱包事务、Key 子资源发放/解析/撤销、User 名称及凭据元数据搜索；`tests/user_foundation_repository.rs` 在任务 3 的真实候选 Schema 上验证。创建用户与钱包/初始流水在同一事务，零 Key User 可存在；新 Key 不接收旧钱包或 Key 级限额，账户始终由 `user_id` 查找，删除最后一把 Key 只撤销凭据而不关闭账户。用户名与归属的数据库不可变约束由任务 3 的双库测试覆盖；上游 Provider 凭据与 Manager 凭据保留独立。
- 验证记录：repository SQLite 2 例、专用 PostgreSQL 17 2 例通过；并发同名仅一个 User/钱包成功，重复凭据哈希整笔回滚，CAS 失配无写入，旧 Key 原哈希及新映射均可解析，双 Key 共钱包，轮换后旧哈希失效，最后一把 Key 撤销后账户和余额/流水保留；前缀/尾号搜索仅查元数据、转义通配符并按 User 去重分页。既有 `api_key::tests` 10 例、`secret_encryption::tests` 9 例、`secret_encryption::startup_tests` 12 例通过（1 例原标记忽略）；`cargo fmt --all -- --check`、`cargo check --locked --workspace --all-targets` 通过（0 错误，177 条警告）。
- 后续备注：此仓储只在候选 Schema 测试使用；正式启动、Manager/Proxy 服务与旧 Key/钱包仓储协调切换属于任务 9—10。历史/新 Key 的完整下游运行认证及备份恢复仍待任务 13—14；未执行生产升级。

#### 5. 用户级 RPM/并发运行态

- 状态：已完成；进度：100%；检查点：C2；优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：Memory/Redis 都按 User 原子管理速率和在途租约。
- 边界：新增运行 owner、策略快照和发布栅栏；不保留 Key 子限额，不增加配额恢复 worker。
- 实施入口：新增 server/src/service/runtime/user_governance/；现有 runtime/api_key_governance/、runtime/backend.rs、cache/types.rs、catalog/service/trust.rs。
- 涉及范围：跨 Key 准入、租约释放/超时、用户状态与策略 CAS 发布、缓存命名空间、错误与 Retry-After。
- 预期结果：新增 Key 不提高用户总吞吐；收紧限制只约束后续请求。
- 阻塞/解除：任务 4 的用户仓储和策略类型已完成，前置阻塞解除。
- 验收：多 Key 并发争抢、无上限→有限上限、同用户/不同用户隔离、重复释放、取消/流式完成、缓存回填竞态；不依赖 Usage 落库维持限流。
- 构建与验证：V1、V2 对应领域、V6 两种真实存储；复用现有合同测试结构；临时红态不允许。
- 实际完成：新增 `server/src/service/runtime/user_governance/` 中独立 User 策略修订、Memory/Redis 原子 RPM/并发准入与无上限仍登记的在途租约。策略发布单调修订，旧回填不可覆盖新状态；服务读取候选库 User、用读写栅栏排定管理提交与准入的先后，提交后发布失败时显式阻断旧策略，成功重发布才恢复。`user_governance:v1` Redis 命名空间不读取旧 Key 配额状态；Redis 故障向调用方报错，不静默切换后端。租约守卫定期续期、显式完成与取消均释放；成功准入计一次 RPM，结束不退款，拒绝不占租约。不依赖 Usage 落库或配额恢复任务。
- 验证记录：Memory 合同 4 例，候选 SQLite 管理发布/栅栏/长流式/取消 3 例，专用回环 Redis 7 DB15 真实合同 4 例通过；含 20 路并发争抢仅 3 路准入、跨 Key 同 User 共享、不同 User 隔离、无上限→有限、停用/重新启用、重复释放、过期/续期、旧 Key 命名空间隔离和正确 Retry-After。`cargo test --locked -p cyder-domain` 414 例通过；V1 格式及全工作区编译通过（0 错误，180 条警告）。
- 后续备注：此运行 owner 暂不接生产 Proxy/Manager 或替换旧监督目录；任务 9—10 负责入口切换及显式后端选择，任务 13 覆盖完整派发冻结/关闭竞态。长流式租约守卫和续期已可供切换使用，未在当前旧 Key 路径并行计数。

#### 6. User 请求证据与终态持久化

- 状态：已完成；进度：100%；检查点：C2；优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：新请求冻结 User、Key、账户归属，历史证据保持原语义。
- 边界：新 Evidence 版本、Writer 输入和数据库原子图；不改历史 Cost/Rate Card 计算，不重复实现计费引擎。
- 实施入口：新增 domain/request_evidence/v20.rs、database/terminal_v20.rs（基线版本名受任务 1 核对）；现有 v19.rs、terminal_v19.rs、service/request_evidence/{handle,writer}/、billing_context/accounting.rs。
- 涉及范围：UserIdentity、冻结准入上下文、请求 user_id 投影、账本关联校验、摘要、幂等与兼容读取。
- 预期结果：一次请求对应唯一 User/Key/账户身份，旧证据重复投递不会重新扣费。
- 阻塞/解除：候选 Schema 与任务 5 的 User 运行上下文已就绪，前置阻塞解除。
- 验收：同用户多 Key 使用同账户；不同用户账户拒绝混配；V19 及更早请求新增归属投影不改原摘要；新证据摘要覆盖用户身份；Settlement V3 的 api_key_id 继续指向本次调用 Key，数据库将旧的“账户属于该 Key”关系改为“请求 Key 与账户属于同一 User”，同时保留历史结算字节语义；错误/取消/流式与多组件终态均可持久化。
- 构建与验证：V1、V2、V3/V4 仓储及终态用例；复用会计 golden/故障注入；临时红态不允许。
- 实际完成：`domain/request_evidence/v20.rs` 将 UserIdentity 与原 V19 图展开为平面规范证据并以 V20 域计算摘要；`database/terminal_v20.rs` 借用 V19 图插入事务，在同一事务中验证 User、调用 Key、账户及不可变用户名，写入请求归属投影，重复摘要幂等且拒绝错配；SQLite/PostgreSQL 候选 Schema 允许旧 V18/V19 记录保留旧字节，为 V20 设置用户名快照和同属 User 约束。Writer 新输入分支按 User 钱包取提交后快照，旧分支继续原快照语义。
- 验证记录：领域 416 例；SQLite 候选迁移 7 例、V20 终态 1 例、既有会计迁移/终态 4 例；专用 PostgreSQL 17 候选迁移 5 例、V20 终态 1 例；服务端 Writer V20 1 例均通过。V20 终态覆盖同 User 两把 Key 共账户、错 User/用户名/账户、流式成功、上游失败、取消、准入前拒绝及双组件单次扣费，旧 V19 摘要与重复投递保持不变；V1 格式及全工作区 all-targets 编译通过（0 错误、182 警告）。
- 后续备注：版本升级只发生在实际改变的证据合同；Cost V6 与 Settlement V3 未复制计费引擎。正式 Proxy 冻结和管理变更竞态随任务 10、13 一起切换和验证。

#### 7. 停用和补充调度合同

- 状态：已完成；进度：100%；检查点：C2；优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：实现第 4.4 节的模式、状态、周期和零金额规则。
- 边界：领域计算、账户/用户/计划事务及 worker 调度共同完成一个补充合同；不增加新 supervisor 任务。
- 实施入口：domain/credit/{plan,schedule}.rs；database/credit_replenishment/{plan,query,cycle,mapping}.rs；service/credit_replenishment/；service/admin/credit_account/。
- 涉及范围：显式计划启用、用户启用回调、当前周期补足、启动恢复、零结果调度推进和去重。
- 预期结果：停用期间无发放，固定增加不追补，补足只针对当前周期且无需补足时不写新记录。
- 阻塞/解除：User/账户事务和新证据归属未就绪则阻塞；任务 6 完成后解除。
- 验收：用户/计划启停排列组合；负余额；目标已满足→消费→管理员再启用；并发 worker+启用；已有正额/零额历史周期；跨月、DST、计划版本生效、停机恢复；事务失败不产生半笔钱。
- 构建与验证：V1、V2、V3/V4 repository、V5 credit_replenishment；临时红态不允许。
- 实际完成：候选迁移给周期补充 `execution_reason` 与 `executed_at`，保留历史周期与资金原值并重新建立双库的所有者、版本、金额和不可变约束。新增 User 补充仓储：同一事务处理计划首次/再次启用、真实 User 重新启用 CAS 与本周期 TOP_UP_TO、到期执行和余额/周期/流水；零额 TOP_UP_TO 只推进计划时间，零额 FIXED_GRANT 保留周期。正常与启动恢复分开，固定模式不追补旧周期，补足仅处理当前周期；旧零额周期继续去重。候选 worker 在 SQL 中过滤停用 User，使用有界 keyset 页及启动截止时间；源 worker 未切换。
- 验证记录：领域 417 例通过；候选 SQLite 补充 8 例、PostgreSQL 17 补充 7 例，含计划/用户启停、负余额、worker 并发、旧零额周期、DST、未来版本、启动跳过、溢出回滚；服务端补充相关 7 例通过，含 105 个停用计划不占到期页及启动截止时间；候选迁移双库 7/5 例、终态双库 1/1 例复跑通过。V1 格式及全工作区 all-targets 编译通过（0 错误、189 警告）。
- 后续备注：正式 Manager、Proxy 钱包运行缓存与监督目录在任务 9—10 协调切换；候选调度服务的余额发布通过显式 publisher 接口保留给该切换接线，当前源运行不使用候选 worker。

#### 8. User 汇总与 Key 明细统计

- 状态：已完成；进度：100%；检查点：C2；优先级：P1；难度：高；任务量：L；上下文风险：高。
- 目标：增加用户分析能力并保留未来用户后台需要的 Key 明细。
- 边界：领域过滤、数据库查询/派生投影、统计恢复、查询缓存和应用服务；不建设页面、Manager DTO 或用户开放 API。Manager 统计合同由任务 12 切换。
- 实施入口：`crates/domain/src/statistics.rs`；`crates/database/src/{query_v2,statistics}.rs`、`crates/database/src/statistics/{read,snapshot,usage,money,recovery,options}.rs`、`crates/database/src/credit_account/consumption.rs`；`server/src/service/metrics/{statistics,query_cache}.rs`、`server/src/service/admin/credit_account/consumption.rs`；新增 `crates/database/tests/user_foundation_statistics.rs`。
- 涉及范围：user_id 与 api_key_id 底层严格交集、通过 Key→User 关联读取现有 rollup、请求原始边缘查询、User 趋势/排行与历史聚合、已删除 Key 的稳定归属、用户与启用用户资源计数、统计恢复游标、查询缓存键及失效、钱包消费/估值/成本、既有 100 万行查询计划。
- 预期结果：同一事实支持 User 总量及其 Key 明细，金额与请求不重复计算；现有统计投影不因加 User 维度重放财务事实。
- 阻塞/解除：新旧证据归属未完成则阻塞；任务 6—7 完成后解除。
- 验收：一用户多 Key 与另一用户隔离；删除 Key 后历史仍在；User 总量与 Key 明细对账；多组件请求只计一次；重启/重复摄入/恢复游标不翻倍；不同币种和金额分类、半开时间范围、Provider/Model 互斥、投影状态保持；按 User 查询命中当前数据量级下的受控索引路径，查询缓存不串用户或返回旧归属。
- 构建与验证：V1、V2 统计、V3/V4 statistics 与现有 statistics_recovery、V13 数据库读侧部分；临时红态不允许。
- 实际完成：`StatisticsFilters` 和请求列表新增独立 `user_id`，User+Key 使用严格交集；分钟/日读侧通过不可变 Key 归属筛选，原始时间边缘通过 `request_record.user_id` 筛选。候选快照在同一可重复读事务中合并完整 Key 分组到 User 请求/Token/金额排行，并查询用户及启用用户数；User 选择器可按昵称/用户名搜索。新增共享账户 User 消费批量仓储和服务，结算/扣费仍按请求及 Key 原事实读取。候选 Schema 新增 `user_id,received_at,record_id` 索引；旧 `request_snapshot` 和 Key 粒度读合同保留。
- 验证记录：`cargo test --locked -p cyder-domain` 417 例；`user_foundation_statistics` SQLite 2 例、专用 PostgreSQL 17 2 例；源 `statistics_snapshot`/`statistics_recovery`/`statistics_context`/`r102_query_v2` 共 21 例及服务端 `statistics` 13 例、消费聚合 1 例通过。多 Key 与另一 User 隔离、V20 双投递、Key 删除后历史、请求/用量/金额对账、恢复游标与重建不翻倍均验证；SQLite 使用 User 请求/Key 归属索引。百万行 User 筛选/全局性能夹具双库通过 P95 ≤2 秒，SQLite 211/875 毫秒、PostgreSQL 17 492/504 毫秒且原始请求走 User 时间索引。`cargo fmt --all -- --check`、全工作区 all-targets 检查 0 错误/189 警告、`git diff --check` 通过。
- 后续备注：Manager 统计 DTO/页面由任务 12 切换；不得为简化管理员页面移除 api_key_id 底层事实或查询能力。百万行容量夹具使用只读语义相同的生成归属列，实际迁移与历史保留由任务 14 演练。

#### 9. Manager 用户管理接口

- 状态：已完成；进度：100%；检查点：C3；优先级：P1；难度：中；任务量：L；上下文风险：高。
- 目标：提供完整 User 管理与用户上下文中的 Key/钱包契约。
- 边界：新 admin 服务、控制器、DTO、认证与请求校验；路由正式合入及旧合同退出由任务 10 协调。
- 实施入口：新增 service/admin/user/、controller/user/；现有 controller/{api_key,credit_account,request_record,stat}/、service/admin/api_key/、account_balance.rs、controller/mod.rs。
- 涉及范围：分页、名称/Key 元数据搜索、用户启停、Key 创建与凭据操作、账户资料、User 查询参数。
- 预期结果：业务流程均通过正式服务 owner，仍只接受 Manager 身份。
- 阻塞/解除：C2 未完成则阻塞；所有者与查询就绪后解除。
- 验收：拒绝改用户名和转移 Key；无删除用户路由；拒绝旧 Key 钱包/配额配置；计划启用幂等；错配 user/account/key 明确错误；原密码再验证/敏感 Secret 操作规则有效；无普通用户登录能力。
- 构建与验证：V1、V5 user_foundation 控制器测试，复用现有 auth 与 credit_account 测试方式；临时红态不允许。
- 实际完成：新增候选 `UserAdminService`、User 管理 DTO 与 `/manager/api/user` 子路由定义，覆盖 User 创建/分页搜索/详情/昵称与启停、User 钱包余额与操作 ID 幂等调整、User 补充计划、User 内 Key 发放/列表/ACL 与元数据编辑/凭据揭示、设置、轮换及撤销。用户名和 Key 所有者没有更新入口，写入 DTO 拒绝旧 Key 配额和钱包参数；User 钱包调整在同一事务写收据、流水和余额投影，Key 操作核对路径 User。凭据操作复用现有 Manager 近期再验证守卫，只有 Manager 控制器调用服务；候选路由待任务 10 合入正式受保护路由树。
- 验证记录：`cargo test --locked -p cyder-api user_foundation` 3 例通过：User/双 Key 共钱包、计划、启停、Key 元数据与轮换，以及可恢复 Secret 揭示和跨 User 拒绝、候选路由无 DELETE 且无效 Manager 会话被拒。`cargo test --locked -p cyder-api user_governance` 7 例通过、Redis 4 例按标记忽略，此处未重跑 Redis；候选 repository SQLite 3 例、专用 PostgreSQL 17 3 例通过，含钱包 ADD 重放/冲突及 DEDUCT/SET_TO。既有任务 7 双库计划重启用测试覆盖当前周期原子发放及重复重启用幂等。`cargo fmt --all -- --check`、全工作区 all-targets 检查 0 错误/213 警告、`git diff --check` 通过。
- 后续备注：任务 10 将候选路由合入正式 Manager 树、注入与 Proxy 共享的 User 治理后端和缓存失效，并运行真实鉴权/近期再验证 HTTP 集成；前端不可自行计算余额或拼接多个 Key 总额替代 User 服务。

#### 10. 准入与启动切换、配额退出

- 状态：已完成；进度：100%；检查点：C3；优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：一次协调启用已完成的新所有者，形成可运行的 User 后端。
- 边界：只有启动/路由/Proxy/Writer 装配和旧治理退出；新算法必须由前置任务完成。本任务必须协调切换，因为新 Schema、发 Key、鉴权和结算不能以互相矛盾的合同启动。
- 实施入口：bootstrap/mod.rs、schema/{sqlite,postgres}.rs、migrations/{sqlite_r102,postgres_r102}/（新增尾迁移）；service/{bootstrap,app_state,runtime/backend,cache,admin}/；proxy/auth/、runtime/{executor,transport,api_key_lease}；lifecycle/{workers,supervision}；controller/mod.rs。
- 涉及范围：候选迁移正式注册、实际路由、AdmissionCommit、User 缓存、余额查询、管理诊断、新 Writer、11 项任务目录与运行投影。
- 预期结果：生产依赖图使用 User 治理；无 Key 配额恢复、同步回调、空转任务和旧账户所有权读取。
- 阻塞/解除：任务 3—9 任一 owner/迁移验证未完成则阻塞；全部就绪并确认候选 SQL 无漂移后解除。
- 验收：启动前起点检查有效；原 Key 可调用；多 Key 钱包/限流共享；冻结后管理变更不打断；新请求记录 User；老图仍可读；旧限额参数拒绝；监督屏障、readiness、关闭、Prometheus/Manager 目录统一。
- 构建与验证：V1、V5/V6；cargo test --locked --workspace；log_lint、persistence_boundary_lint；Schema 资产/契约脚本同步。临时编译红态不允许。
- 实际完成：正式第 17 步 SQLite/PostgreSQL 迁移已注册，并由启动预检限定源起点、执行映射与审计；Manager User 路由、User 治理后端及 Key→User 认证/限流接入。余额读取、计价账户解析和 User 钱包运行态切换，账本投影可审计/重建；生产补充 Worker 使用 User 仓储。新代理请求携带认证 User 身份并由终结器提交 V20；旧 Key 配额恢复 Worker 和 Writer 同步回调已退出，旧 Key/账户 Manager 路由已从正式树退出，监督目录及相关 Manager/Prometheus 合同为 11 项。当前 Diesel Schema 与第 17 步对齐，冻结 16 步 Source Schema 独立供迁移回归，旧 Key 钱包写入及旧 Manager 账户服务仅在测试构建中存在；生产 Key 摘要从 User 钱包读取。旧 Key 补充 Worker 及其历史服务测试已删除；服务端测试直接 SQL 已移至数据库测试夹具。进程级关闭测试改由正式 User→Key 仓储发放凭据；历史周期定价测试显式使用源库启动入口。无旧 Key 钱包所有权读取或旧配额回调进入生产依赖图。
- 验证记录：2026-09-27 生产/全目标编译 `cargo check --locked --workspace --all-targets` 0 错误；`cargo test --locked --workspace -- --test-threads=4` 为 43 个测试目标、2655 通过、76 ignored；`cyder-database` 全套 28 个目标、204 通过、58 ignored。正式启动 SQLite 4 项、PostgreSQL 1 项，Manager User/auth、V20 终态、迁移 Key 渠道、模型目录、余额、监督屏障、关闭及 Prometheus 路由包含于通过集；User 治理专用 Redis 4 项、当前 Diesel Schema 双库直连各 1 项、源 16 步契约 SQLite 26/PostgreSQL 23 项、专用 PostgreSQL 历史周期定价 1 项分别通过。`log_lint`、`persistence_boundary_lint`、兼容矩阵 11 项及 `--check`、`cargo fmt --all -- --check`、`git diff --check` 均通过。先前完整库测试出现源 Key 夹具故障，按 13→2→0 修复；workspace 早期发现矩阵引用、进程级 Key 夹具和历史前缀入口，分别定向复核后完整门禁通过。专用 PostgreSQL、Redis 均为隔离测试容器；本任务未运行生产迁移。
- 后续备注：此阶段前端旧工作流尚待任务 11—12，禁止发布；不得添加旧新合同自动适配让半成品进入生产。

#### 11. 用户列表、详情和 Key 管理

- 状态：已完成；进度：100%；检查点：C4；优先级：P1；难度：中；任务量：L；上下文风险：中。
- 目标：交付用户列表→详情的管理员操作闭环。
- 边界：User 管理、钱包/计划、两项限流及 Key 凭据管理；不展示单 Key 使用统计。
- 实施入口：新增 front/src/pages/user/、services/users.ts、services/types/users.ts；现有 pages/api-key/、services/apiKeys.ts、services/creditAccounts.ts、router/{index,nav-items}.ts、i18n/locales/。
- 涉及范围：列表分页及前缀/后缀查用户、创建/编辑/启停、钱包和计划启用、Key 发放/轮换/ACL、旧深链接。
- 预期结果：管理员无需在全局 Key 列表理解用户和钱包；所有敏感操作沿现有组件和鉴权机制。
- 阻塞/解除：C3 未完成则阻塞；接口与错误契约可用后解除。
- 验收：username 严格校验且不可编辑；无备注/删除；昵称展示；不限值与零分离；新 Key 继承用户上下文；停用和恢复反馈明确；无 Key 消费面板；桌面/移动端、键盘/触屏可达。
- 构建与验证：V7、V8 用户管理部分；新增 front/tests/user-foundation.test.mjs（纯状态/表单）；更新既有 Key/wallet 测试；临时红态不允许。
- 实际完成：新增 User 服务 DTO 与 Owner scoped 请求、`/user` 列表和 `/user/:id` 详情；User 创建/编辑、钱包调整、计划启停、Key 发放/编辑/ACL/轮换/设置/揭示/撤销与 Secret 对话框均在 User 上下文；旧 `/api_key` 重定向并通过只读 Key owner 查询解析 `api_key_id`，抽屉打开所属 Key。ACL 使用现有 Provider/Model/Logical Model 名称选择，Username 只读，空限额与 0 严格区分，单 Key 无消费面板。最终遗漏审计补 User 详情独立的近 30 天按 User 过滤的请求数、已知 Token 下界和按币种精确钱包扣款，保留局部加载、错误重试和部分数据标记。
- 验证记录：`npm --prefix front test` 383/383、`i18n:check` 双语 3998 项 0 告警、`build`、`security:check` 均通过；`node front/tests/browser/user-foundation-smoke.mjs` 桌面/移动、搜索多匹配、限额 0 拒绝与有效保存、Key 嵌套弹层及旧深链接通过；`cargo test --locked -p cyder-api controller::user::tests -- --test-threads=1` 2/2；`cargo check --locked -p cyder-api`、Rust fmt 和 `git diff --check` 通过。
- 后续备注：完整 Secret 不参与搜索；同前缀多用户由服务端去重分页且页面展示全部匹配。详情汇总复用任务 12 的 Manager 统计合同；前端 386 测试、i18n 4008/4008、build/security 和桌面/移动浏览器烟测复跑通过。钱包入口按用户确认采用 User 范围合同，见 7.1.1。

#### 12. Manager 统计合同与页面改为 User

- 状态：已完成；进度：100%；检查点：C4；优先级：P1；难度：高；任务量：L；上下文风险：高。
- 目标：首页、使用统计和请求记录的管理员展示与 Manager 统计 API 同时切为 User 维度，底层 Key 明细不受影响。
- 边界：现有 `/statistics/*` Controller/OpenAPI、首页/使用统计/Record DTO 与页面状态；不增加用户后台或 Key 使用排行。后端和前端合同同一任务切换，避免 Manager 返回值与活动页面互不兼容。
- 实施入口：`server/src/controller/statistics.rs`、`server/src/controller/statistics/response.rs`、`server/src/controller/request_record/record.rs`、`server/src/controller/stat/{dashboard,overview}.rs`、`server/src/service/admin/request_record/mod.rs`、`crates/database/src/user/request.rs`、`docs/openapi/{manager-statistics,manager-request-record,manager-system}.openapi.yaml`；`front/src/pages/dashboard/components/DashboardHomeOverview.vue`、`front/src/pages/usage-statistics/{UsageStatisticsPage.vue,components/UsageChartGroup.vue}`、`front/src/pages/record/{RecordPage.vue,components/RecordFilters.vue,components/RecordTable.vue,components/RecordOverviewPanel.vue}`、`front/src/composables/statisticsQueryState.ts`、`front/src/services/types/{statistics,records,dashboard}.ts`、`front/src/pages/record/composables/useRecordQuery.ts`。
- 涉及范围：`/statistics/context` 的 USER 选项、home/usage 的 User 筛选与排行、请求记录归属与筛选、历史 Key 归属、卡片/资源数、`st_user` URL 状态、旧 `st_api_key` 参数退场、昵称/用户名标签、缓存与可见轮询、Supervisor 任务名称。
- 预期结果：管理员展示和筛选以 User 为下游身份；每个 User 汇总多把 Key，历史记录保持可识别，Provider/Model 和金额统计行为不变。
- 阻塞/解除：任务 8、11 未完成则阻塞；User 查询与页面基础完成后解除。
- 验收：Manager 统计 DTO 与 OpenAPI 不暴露 API_KEY 展示筛选/排行，USER 选项可包含有历史的已删除 Key 所属用户；首页、使用统计和 Record 无 Key 消费/使用排行入口，`st_api_key` 与旧 api_key_id 不误当 user_id；用户筛选切换、取消、刷新和 URL 往返不泄漏旧状态；后台单 Key 查询仍有通过的回归；钱包金额不被多个 Key 重复相加；九图、精确金额、时区/DST、投影 BUILDING/LAGGING/READY 状态、桌面和移动视口保持。
- 构建与验证：V1、V5 Manager 统计定向测试、V7、V8 统计部分；更新现有 `front/tests/{statistics-state,home-statistics-presentation,dashboard-restoration,record-usage-cost}.test.mjs` 和 Controller/OpenAPI 合同断言；临时红态不允许。
- 实际完成：Manager `/statistics/context`、请求/用量/金额排行与资源数改用 User，旧 API_KEY 筛选和排行合同退场；`/system/dashboard`、`/system/overview` 返回 User 资源数；Record 列表/详情经归属查询返回 User，列表筛选改为 `user_id`，Key ID 保留为诊断证据。前端首页、使用统计、Record、URL 状态和中英文本同步切换，旧 `st_api_key`/`api_key_id` 不映射为 User。底层 Key 统计仍可独立查询。
- 验证记录：Manager 统计 6 例、系统概览 User/Key 合同 1 例、认证边界 10 例及代理环境子进程 1 例通过；SQLite User 统计 2 例与专用 PostgreSQL 17 User 统计 2 例通过；前端 386 例、i18n 4002/4002 零告警、构建与安全检查通过。统一浏览器 V8 覆盖 User 管理、九图统计、User 筛选、Record 归属、桌面/390px 与轮询取消；Record `user_id` URL→Manager 查询补充烟测通过。格式、差异检查通过；全工作区 all-targets 编译结果见 V1。
- 后续备注：Key 凭据管理、认证错误诊断及实际诊断 Key 配置不属于要删除的统计维度；复用共享统计查询状态，不另造页面专用请求客户端。

#### 13. 冻结边界与共享资源集成回归

- 状态：已完成；进度：100%；检查点：C5；优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：以真实代理路径证明新资源边界、在途合同和补充竞态。
- 边界：跨 owner 集成验证及修复；不重写已通过的纯函数单测，不访问真实供应商。
- 实施入口：新增 `server/src/proxy/direct_execution_regression/user_foundation.rs`；现有 `server/src/proxy/direct_execution_regression/images/{accounting,statistics_load}.rs`、`server/src/proxy/entrypoints_regression/`、`server/src/proxy/model_diagnostics/tests.rs`、新 `server/src/service/runtime/user_governance/`、`server/src/service/request_evidence/writer/tests.rs`；现有 `scripts/statistics-load.mjs`。
- 涉及范围：多用户多 Key、Memory/Redis、流式/非流式、多组件、免费/扣钱包模式、错误/取消和管理并发；扩展真实统计负载夹具，使 User 筛选/排行与可见页面刷新在双库受测。
- 预期结果：对准入前、AdmissionCommit 后设置确定性测试屏障，所有管理变更只作用于前者。
- 阻塞/解除：C4 未完成则阻塞；正式端到端可运行后解除。
- 验收：用户/Key/钱包/渠道/模型逐项变更；余额耗尽与负余额；发放和扣费并发；重复证据不重复扣费；凭据轮换不转移历史；正常超时和关闭期限仍有效；现有有限负载的首页 P95 ≤1 秒、使用统计 P95 ≤2 秒、每请求提交到 Chrome ≤10 秒，且 User 查询结果不串归属、不把多 Key 账户重复相加。
- 构建与验证：V1、V5、V6、V13 双库运行时 User 维度部分；持久化断言等待现有 Evidence flush/receipt，不依赖固定 sleep；临时红态不允许。
- 实际完成：新增真实代理 User 基础回归，验证多用户三把 Key 的 User RPM/钱包隔离与准确统计归属、Key/User/Model/Provider 在 AdmissionCommit 后停用只阻挡新请求、在途流取消一次；上游屏障验证钱包调零后的在途扣费形成负余额并拒绝后续请求，以及首次 `TOP_UP_TO` 发放和在途扣费各一次。负载夹具在源库灌入历史事实后迁移当前 User Schema，实时请求轮换同一 User 的两把 Key 与另一 User 的一把 Key，逐请求对照 User 终态归属、User 过滤计数与 Chrome 可见刷新。
- 验证记录：新增真实代理 4 例定向通过（含最终遗漏审计补充的 Model/Provider 停用）；服务端全套首次 1282 通过/17 ignored，后补发放竞态和 Model/Provider 测试定向通过，最终 workspace 43 套 2661 通过/81 ignored；专用 Redis 7 DB15 四项合同通过；SQLite/PostgreSQL 17 正式 V13 各在百万历史行、20 RPS、两阶段各 180 秒下 7200 请求全为 200、错归属 0，User 过滤分别精确返回 4800/2400；SQLite 首页/使用统计 P95 2.85/484.28 毫秒、Chrome 提交到可见 P95 5019 毫秒；PostgreSQL 为 2.85/317.14 毫秒、4980 毫秒，全部 ≤1/2/10 秒。全工作区 all-targets 0 错误、格式与差异检查通过。
- 后续备注：现有服务端回归继续覆盖模型/Provider、流式多组件、错误/超时、凭据轮换、证据幂等与关闭；Redis 为专用回环服务，浏览器为本机 Chrome，均未访问真实供应商。

#### 14. 双数据库升级与恢复演练

- 状态：已完成；进度：100%；检查点：C5；优先级：P0；难度：高；任务量：L；上下文风险：高。
- 目标：验证正式启动路径的数据保留、失败回滚和发布前恢复。
- 边界：隔离的 SQLite/PostgreSQL、Secret 测试材料和模拟 Artifact；不运行生产迁移。
- 实施入口：tests/user_foundation_migration.rs、fixtures/user_foundation_baseline/、database/src/startup/tests.rs、test_support.rs、bootstrap/mod.rs；既有 migration/schema 契约脚本。
- 涉及范围：正式嵌入迁移、空库、最新源库、非法旧起点、失败点、重启、原生备份恢复、升级后代理调用和查询。
- 预期结果：升级保留清单逐项一致，旧 Key 无须重发，账户与统计无重复初始化。
- 阻塞/解除：任务 13 未通过或专用 PostgreSQL 不可用则阻塞；完成后解除。
- 验收：余额/流水/请求/Cost/Rate Card/Key 摘要对照；原不可变列逐字段一致；无自动补发；迁移标记一致；错误库拒绝早于破坏性迁移；旧二进制不得连新 Schema；发布前备份恢复成功。
- 构建与验证：V3/V4、V11、startup 定向测试；SQLite foreign_key_check 与 PostgreSQL 约束检查均无异常；临时红态不允许。
- 实际完成：正式启动链在双库升级有数据 16 步源库，原始 Key 摘要、钱包/流水、请求/Cost/Rate Card 及全部不可变列逐字段对照；源链在第 17 步 Schema 上先于配置连接写入拒绝。SQLite 用原生 `.backup`/`.restore` 恢复源库后重放升级；PostgreSQL 17 在专用库升级前 `pg_dump -Fc`，将备份 `pg_restore` 到独立库后比较源快照、再次升级并核对约束。旧提交 `6e41abea` 的实际 release 二进制分别连接两种已升级库，均因超出其 16 步迁移链立即退出；SQLite 拒绝前后主库 SHA-256 未变化。
- 验证记录：SQLite 正式启动 4 例、候选迁移 7 例、原生备份恢复 1 例和旧二进制夹具 1 例通过；专用 PostgreSQL 17 正式启动 1 例、候选迁移 5 例、准备/升级/恢复三段原生演练各 1 例通过；数据库全套 204 通过/63 ignored。源 Schema 独立契约 SQLite 26 例、PostgreSQL 23 例通过；正式升级后 User 真实代理与查询由任务 13 双库负载验证。旧二进制两次 `serve` 均退出 1，日志明确报告未知第 17 步标记；SQLite 备份测试的 `foreign_key_check=0`，PostgreSQL 恢复库无未验证约束；V1 全工作区 all-targets 0 错误，格式与差异检查通过。
- 后续备注：所有操作限于合成 SQLite 文件与专用回环 PostgreSQL 17 测试库；原生 PostgreSQL 备份及源快照分别保留在 `/tmp/cyder-user-foundation-pg-source.dump` 和 `/tmp/cyder-user-foundation-pg-recovery-source.json`，未运行生产迁移。

#### 15. 产品合同与运维文档同步

- 状态：已完成；进度：100%；检查点：C5；优先级：P1；难度：中；任务量：M；上下文风险：中。
- 目标：让实现后的维护者和管理员准确理解新合同及切换步骤。
- 边界：更新当前有效产品/架构/API/运维文档；不修改历史交付记录使其伪装为新合同。
- 实施入口：`AGENTS.md`、`docs/backend-architecture.md`、`docs/home-usage-accounting.md`、`docs/openapi/{manager-credit-account,manager-statistics,manager-request-record}.openapi.yaml`、`docs/prometheus-metrics.md`、`docs/capacity-acceptance.md`；新增 `docs/user-foundation.md`、`docs/openapi/manager-user.openapi.yaml`；相关现行 Key/余额/治理说明。
- 涉及范围：User 归属、用户名规则、限流、补充模式、历史与统计、首页/使用统计的 User 维度、11 项任务目录、User 容量回归结果、维护窗口与回退前提、二期边界。
- 预期结果：当前文档不再宣称一个 Key 一个钱包或日/月配额仍有效；仍清楚说明单管理员与未开放用户登录。
- 阻塞/解除：任务 14 未完成则阻塞；最终接口和操作行为稳定后解除。
- 验收：接口、错误、UI、Supervisor 与代码一致；所有保留和不支持路径明确；没有要求加载旧 Profile 决议或原始对话；命令真实存在。
- 构建与验证：V12，OpenAPI 路径/DTO 对照和现有文档契约检查；实现类测试不因纯文档重复运行。
- 实际完成：新增 `docs/user-foundation.md` 与覆盖 13 个控制器路径、User/Key/钱包/补充 DTO 和 Manager 错误的 `docs/openapi/manager-user.openapi.yaml`；全局 Key/Credit Account OpenAPI 改为明确无路径的退役墓碑；README/AGENTS/后端架构、统计、余额、成本、诊断、Prometheus、部署与容量文档统一 User、V20、17 步和 11 项监督目录。保留历史 R10.2 与 Task19 交付说明并标明历史基线；清理 System OpenAPI 中不属于当前响应的旧 Schema。
- 验证记录：前端当前 Manager OpenAPI/DTO 对照 1 例通过，读取控制器并核对 13 个 User 路由；Rust serde_yaml 当前 Manager OpenAPI YAML/本地引用闭合 1 例通过；服务层请求/响应与错误映射人工逐项核对，修改文档的本地链接无缺失，`git diff --check` 通过。实现类专项测试留在任务 16 的最终门禁。
- 后续备注：Task 16 按 V1—V13 复核，不能以当前文档校验代替双库、Redis 或浏览器专项结果。

#### 16. 全量验证与完成审计

- 状态：已完成；进度：100%；检查点：C5；优先级：P0；难度：高；任务量：M；上下文风险：高。
- 目标：证明最终用户基础系统完整，并形成真实的交付记录。
- 边界：全部门禁、代码/文档一致性和遗漏审计；不扩大至登录、分组、权限或支付。
- 实施入口：第 5 节验证矩阵、全部新任务产物、.github/workflows/ci.yml、本文控制台和记录。
- 涉及范围：数据保留、聚合所有权、准入、账务、统计、Manager 安全、UI、监督与关闭。
- 预期结果：全部必须验证均有真实结果；未完成项显式阻塞；用户确认审计后写入完成记录。
- 阻塞/解除：任一前置任务、数据库/Redis/browser 门禁失败或未运行则阻塞；全部处理后解除。
- 验收：完整覆盖第 1—5 节；无旧 Key 钱包/配额运行路径；无管理员 Key 统计面板；底层 Key 统计通过；无新的高基数指标；用户要求均能对应实现与测试。
- 构建与验证：V1—V13，先复用本计划已有效且代码未变化的专项结果，新增修改影响的检查重新执行；最后执行 V9/V10 全局门禁。前序会计统计任务的历史结果只证明源基线，不能替代 User 维度的 V13。临时红态不允许。
- 实际完成：V1—V13 已对照执行或复核仍有效的专项原始证据；审计正式路由、前端导航、User/Key/钱包归属、Manager 统计与 Record、11 项监督目录及指标标签。发现并修复 CI migration-smoke 未执行 User PostgreSQL ignored 合同、User 详情缺用量汇总、真实代理缺 Model/Provider 在途停用屏障，以及新流量后回退说明不明确的问题。用户确认钱包管理采用现行 User 范围入口，第 4.7 节已按此修订。旧 Key 配额模块仅测试编译，旧全局 Key/Credit Manager 入口未注册，V20 正式 Writer 通知为 User 钱包，底层 Key 查询仍在数据库层；未发现新的高基数 User/Key 指标标签。
- 验证记录：`cargo fmt --all -- --check`、全工作区 all-targets check 0 错误/210 警告；最终 `cargo test --locked --workspace -- --test-threads=4` 43 套 2661 通过/81 ignored；前端 386 项、i18n 双语各 4008 项、build/security、含 User 详情汇总的 User/首页/表格浏览器烟测均通过；日志 lint、持久化边界 lint、兼容矩阵、Transform quick gate（replay=true、合同 11/11、会计闭合、基准 7/7）最终复跑通过。专用 PostgreSQL 17 按 CI 新命令复跑迁移 5、仓储 4、V20 终态 1、补充 7、统计 2、正式启动 1 例；CI YAML 解析无错，`git diff --check` 通过。V11 的 PG dump 与 SQLite 文件 SHA-256、旧二进制拒绝日志已再次核对；V13 原始 SQLite/PG 报告各 7200 请求、错归属 0、失败 0、`accepted=true`，代码后续只增加源链已升级库拒绝护栏。
- 后续备注：本地没有 actionlint，远端 GitHub workflow 尚未执行；其 YAML 已用 Node YAML 严格解析，新增 PG 测试命令已在同身份专用库逐条验证。未运行生产迁移或真实供应商请求，这些超出任务范围。用户已确认审计与钱包路径，7.2 完成记录和 C5/任务 16/总体 100% 状态已更新。
