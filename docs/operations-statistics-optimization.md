# 运营统计首轮优化

本文记录 PRE1-03 首轮优化的当前实现与验证边界。任务 1—17 已顺序实施、独立验证并更新记录；C1—C5及全部18任务已完成；用户2026-10-11明确“确定”确认具体最终审查，正式完成记录已落盘。生产 Metrics 与有限重建驱动共用有界批量摄取，状态读取使用事务维护的固定 16 分片摘要。当前配对迁移为 26 步，统计 epoch 保持 3，监督任务仍为 13 个；25→26 保留既有投影和来源/金融事实，不触发全量投影重建。

2026-10-11 用户明确本轮测试完成后无论性能结果如何完成任务 17 并继续任务 18，不再追加性能优化或复测。当前双库两轮四次 after、288 样本和 48 组确定性对比已完成；摄取收益与重复延迟、内存增长同时披露，严格比较性能门禁仍为未通过。任务 18 的默认回归和文档自检另行记录。

下文任务 1—16 的实施与验证记录按各自完成时的阶段保留；其中“当前 25 步”“下一任务”以及尚未接入的描述只对应该历史阶段。当前行为以本节、架构说明和末尾任务 17/18 的最终记录为准。百万级验证 SKIPPED_NOT_REQUIRED，十万重建未运行，debug 有界结果不作为生产容量或 release 吞吐认证。

## 语义与消费者保护矩阵

下列入口已有独立领域 oracle 或真实数据库断言。SQL 与解码实现不作为自己的语义 oracle。PG 专项均需显式逐条运行；默认测试的 ignored 不计为 PG 通过。

| 必须保持的行为 | 保护入口 | 消费者及边界 |
| --- | --- | --- |
| 无组件：REQUEST 计一个父请求，COMPONENT 不制造组件；直连、未知身份、缺 PRIMARY 保留实际归属 | domain `operations::tests::direct_unknown_and_missing_primary_keep_their_actual_attribution`；database `sqlite_undispatched_user_429_is_not_an_upstream_failure`、`sqlite_retained_native_and_legacy_source_boundaries` | 运营请求/组件视角、未执行失败质量 |
| 单组件与多组件的请求参与；同一模型重复组件计量相加但父请求去重；分组父请求数不可跨组求和 | domain `request_owns_all_leaves_money_and_wallet_once_under_frozen_primary`、`component_groups_count_unique_parents_and_cannot_sum_group_request_counts`；database `sqlite_family_ownership_and_distinct_parent_participation`、`sqlite_bulk_edge_source_matches_single_source_without_mutations` | 分组页、总计、完整桶与原始边缘 |
| 同一实际组件的 Model/Provider/API AND；REQUEST 用 PRIMARY 选择且拥有全部叶，COMPONENT 只拥有匹配叶 | domain `conjunctive_filters_use_primary_in_request_and_actual_target_in_component`；database `sqlite_component_filters_are_conjunctive_and_wallet_is_request_only`、`sqlite_record_drilldown_matches_source_projection` | 运营筛选、记录钻取、权限后的 User/Key 条件 |
| 冻结名称与历史身份，不读当前名称替换；相同名称仍按 ID 区分；标签顺序及空名称保留旧规则 | domain `deleted_and_rebound_current_models_have_no_effect_on_frozen_groups_or_key_names`；database `sqlite_current_names_do_not_relabel_frozen_history`、`sqlite_unicode_identity_names_ingest_and_read_all_families`；personal `sqlite_frozen_logical_labels_survive_rebinding_and_reverse_ingest` | 运营分组/选项与个人分组；REQUEST 旧 Provider 标签使用版本，旧 USAGE 使用当前 Provider 名称，各自保持 |
| 有效数量叶精确相加；容器、总量、明细不重复；缺失不猜零；宽整数 carry/borrow/overflow 原子 | domain `effective_leaves_exclude_containers_totals_and_details_and_reject_duplicates`；database `sqlite_usage_sums_remain_exact_above_i64`、`sqlite_actual_wide_sql_carry_borrow_and_errors` | 运营数量、token、旧统计与 lifetime；个人/旧列原有 i64 拒绝保持 |
| FREE/政策排除与未知金额分开；原币隔离、缺 FX、金额覆盖及重叠 gap 不重复父请求 | domain `source_currencies_and_missing_fx_remain_separate_from_wallet_debit`、`gap_counts_overlap_but_affected_requests_and_components_do_not`、`policy_and_zero_usage_exclusion_do_not_manufacture_missing_fees`；accounting `retained_free_v2_zero_is_unknown_in_new_money_rollups` | VALUATION/COST，原币与 USD，保留来源事实 |
| 钱包属于可信 User；REQUEST 钱包只计一次，COMPONENT 不分摊；已结算零值已知，未结算/不确定不能假完整 | domain `wallet_is_request_only_verified_and_currency_isolated`；database `sqlite_untrusted_retained_user_is_not_reassigned`；personal `sqlite_tools_and_zero_wallet_preserve_whole_request_coverage`；accounting `settled_zero_wallet_without_debit_is_known_zero_and_requires_no_fx` | 个人统计/首页、运营钱包；钱包与结算事实只读 |
| 两种迟到 USD 到达顺序独立；旧 usd_mask 可复原；已完成 marker 的 MONEY 调用仍执行必要刷新 | database `sqlite_late_usd_changes_only_the_money_snapshot`、`sqlite_late_usd_refresh_and_bounded_rebuild`；accounting `source_and_independent_usd_arrivals_converge_without_double_counting` | 运营 MONEY 替换、旧 SOURCE/USD 投影；其他 family 不加第二次 |
| 已完成/待办 family 混合、幂等重放、失败回滚与重启恢复；不顺带认领未指定 family | database `sqlite_atomic_epoch3_activation_and_restart`、`sqlite_concurrent_all_family_replay`；personal `sqlite_families_are_atomic_idempotent_and_resume_after_restart`、`sqlite_fingerprint_conflicts_never_double_count_personal_or_operator_metrics` | 三族事务、个人/旧投影/lifetime 同提交 |
| User 多 Key 合并与交叉条件保持所有权；移除来源后显式重建恢复而非修改金融事实 | `user_foundation_statistics::{sqlite_multi_key_user_rank_and_recovery,sqlite_user_and_key_filters_intersect_on_retained_facts}`；`statistics_recovery::sqlite_rebuild_cursor_recovers_history_and_reduces_lifetime_after_source_removal` | 个人首页、旧统计、lifetime、运营；重建与来源删除边界 |
| 当前/前周期、边缘、标签、排序分页同快照；BUILDING/LAGGING/READY 不伪造历史或 freshness | domain `comparison::tests`；database `sqlite_exact_edges_and_complete_buckets_match_source_oracle`、`sqlite_unified_operations_snapshot_includes_ranked_edges_and_full_heads`、`sqlite_operations_snapshots_survive_real_concurrent_writers`、`sqlite_projection_coverage_tracks_real_building_lagging_and_ready` | 运营页面/选项，个人 User 的 pending/coverage 保持独立 |
| 质量来自全请求真实时序；TTFT=first token−sent，组件不推断工具时延；正式诊断与真实流量分开；通知检查指定区间完整性 | domain `quality::tests`；database `sqlite_quality_uses_actual_milestones_and_primary_output`、`sqlite_invalid_retained_timing_is_missing_without_losing_requests`、`sqlite_formal_diagnostic_uses_its_persisted_source`；notifications `sqlite_evaluation_quality_projection_and_receive_time_ties`、`sqlite_evaluation_sql_budget_and_backend_completion` | 运营质量及通知质量读取；全局 READY 不能代替通知区间覆盖 |

## 单请求展开与字节边界

新增 [ingest_budget.rs](../crates/database/src/statistics/ingest_budget.rs) 定义保守行数上界。它是安全预算上界，不能称为所有极值可同时达到的精确行数，也不能作为 SQL 次数或数据库工作量的测量值。

令 C=`MAX_USAGE_COMPONENTS`=8，Q=`MAX_QUANTITIES_PER_COMPONENT`=32。来源 reader 有界读取组件 9 行、数量 257 行、cost issue 129 行，校验后分别不超过 C、C×Q、128；两类 USD 组件、钱包分配各不超过 C，USD append 不超过 2，钱包头不超过 1。issue 的 detail 与 canonical 正文不进入运营图。

| 常量 | 推导 | 当前值 |
| --- | --- | --- |
| `MAX_OPERATIONS_PREPARED_ROWS` | 两个桶宽 × (REQUEST 的 total/physical/Logical 三个 cell + 每组件八种选择 × total/physical/Logical) | 390 |
| `MAX_OPERATIONS_STORAGE_ROWS` | REQUEST 两个 total 桶 + 两桶 × (至多 1+7C 个选择 total + 8C 个 physical group)；单组件还会压缩 | 244 |
| `MAX_OPERATIONS_METRIC_ROWS` | 每键 key/request/usage 三行 + 最多 C×Q 个 quantity；两金额指标的覆盖/原币各最多 1+C，含撤回与新增两套；另加 REQUEST 钱包 8 行及质量/直方图 12 行 | 72,000 |
| `MAX_LEGACY_AND_PERSONAL_ROWS` | REQUEST 两桶 × (1+2C)；USAGE 与四种 MONEY 两桶 × 3C；个人 6、lifetime 2、marker 6、money_state 1 | 289 |
| `MAX_SINGLE_REQUEST_EXPANDED_ROWS` | 临时 prepared 390 + operations 72,000 + 既有派生/控制 289 | 72,679 |
| `MAX_BATCH_EXPANDED_ROWS` | max(单请求安全上界, 4096) | 72,679 |

当前来源表还有每请求 component_role 唯一约束，且只有 PRIMARY、HOSTED_IMAGE_TOOL 两种角色，因此目前可持久化最多两个组件。预算仍用领域 C=8，避免以更窄的持久化现状限制算法能力。新增 `sqlite_maximum_request_is_independently_ingestible` 和对应精确 PG 用例验证当前持久化最大形态：两个组件各 32 数量、128 cost issue，经同一生产单项入口处理全部 family、重放幂等且来源/金融摘要不变；同一用例另外构造 8 组件、各 32 数量、不同身份的合法领域图，验证原展开入口仍能独立准备且满足行数上界。没有删除唯一约束来伪造合法来源。

运营 `OperationsFrozenIdentity` 名称最多 256 Unicode 字符，因此 UTF-8 文本本身最多 1024 字节；序列化与 SQL/绑定编码负载须按实际字节计量。个人冻结 model name 现有限制是 256 字节，Usage V2 ID/name/spec label 分别为 128/256/64 字节，usage canonical 为 512 KiB，rating canonical 为 1 MiB。旧 rollup 标签及旧个人 Key/logical 来源文本不应被推定具有运营名称同样的字节上界。本轮不增加历史数据拒绝；无法证明上界的文本由后续写入入口按真实编码负载判断，超过常规字节预算的合法单请求单独处理。

最大 fixture 与预算回归为新增；其它矩阵用例复用既有 oracle。百万数据测试 `SKIPPED_NOT_REQUIRED`；十万重建未运行，本节无性能、release 吞吐或生产容量结论。

## 有界基线的采集基础

新增 [measurement.rs](../crates/database/src/runtime/measurement.rs) 仅在 `test` 或 `test-support` 编译启用。观测器归属于单个 DatabaseRuntime，并在实际 operation owner 内绑定连接；来源组装和行展开的 CPU 阶段通过同一个 task scope 计量。不引入生产配置、Prometheus 标签、SQL 历史、跨事务来源缓存或额外 owner。

实际采集 Diesel 的 Start/FinishQuery、Begin/Commit/RollbackTransaction 和 CacheQuery 事件。read/write/commit 的 query elapsed 与同步来源组装、展开耗时分开；查询耗时包含驱动/数据库往返和 prepare，不能称为纯服务端 CPU。`cache_preparations` 是实际缓存 prepare 事件数量，临时 prepare 总数及其独立耗时尚未采集，不能将它当成所有 prepare。数据库触发器内部更新不产生这些客户端事件，实际键更新和后续 16 分片触发器更新必须另行采集。

观测器在连接归还池之前清除，避免下一次 checkout 的校验 SQL 计入前一个 owner。关闭观测、参数拒绝产生真实 rollback、查询与贡献准备计数，以及两个并行数据库实例之间的隔离，均由新增有限测试目标直接保护。测试不存 SQL、绑定值、正文或连接凭据；只能输出受控计数快照。2026-10-08 最新有限保护结果：SQLite 4 passed；专用 PostgreSQL 17.10 测量及 bounded driver exact 均已通过；DatabaseRuntime 专项 20 passed、2 ignored；普通产品编译、格式与 diff 检查通过。PG 使用独立 `cyder_pre1_operations_statistics_optimization_test`，reset 前验证实际库名、用户与主版本。过程中的 E0716、观测泄漏和 rustc incremental ICE 及修正记录保留在任务文档。

已建立两个 `bounded_baseline_*` 精确 ignored benchmark。样本总来源请求严格为 32/256/1024：dense 原生请求使用一个 PRIMARY 共享模型；sparse 每个双组件请求使用独立冻结模型身份。少量既有历史事实覆盖 FREE；原生样本使用当前 WALLET_AND_COST 合同。部分 family 先完成，另有 valuation/wallet 两类 USD append 延后，采集阶段真实排空剩余待办。每档 plain 与 key_probe 各预热一次、测量五次；每键探针计数实际 UPDATE 与 no-op，其内部写入开销单独记录。Linux 客户端 CPU ticks、10ms 采样 RSS、进程生命周期 VmHWM 与专用 PG cgroup CPU/memory 分别输出，后者包含后台工作和 page cache。原生终态 persist 延迟也保存逐请求原始值。共享领域 oracle 在受支持的时间窗口验证结果，500 请求 reader 只用于有限校验。新增有限形态/驱动 SQLite 与 PG exact 已通过；最新 SQLite 有限目标 4 passed，原运营目标 31 passed/15 ignored（202.32s），普通产品 check 0 errors/244 既有 warnings。完整双库原始基准已各自 exit 0，独立脚本核验 24 组、144 个样本的全部 raw/median/max、设置、资源及领域/事实保留结果通过。待办排空不强行清除合法 AWAITING_USD 状态；这些等待在状态原始值及领域 oracle 中保持，不能因 pending=0 声称 READY。任务 2 最终 V0、V4 和受影响 PG oracle 精确回归全部通过，C1 已完成；任务 3 后续已独立完成，C2 后续已独立完成，下一阶段 C3。

基准原生命令固定为（PostgreSQL 由仓库外脚本安全提供专用测试 URL 和专用服务端 cgroup，禁止输出凭据）：

```sh
cargo test --locked -p cyder-database --test pre1_operations_statistics_optimization bounded_baseline_sqlite -- --ignored --exact --nocapture
cargo test --locked -p cyder-database --test pre1_operations_statistics_optimization bounded_baseline_postgres -- --ignored --exact --nocapture
```

校验和按各表主键稳定排序，分页最多 500 行后编码全部列；没有主键的表按全部列排序。来源摘要在摄取前后比较，投影摘要及最终行数单列输出；不能直接把包含不同控制表/时间字段的总投影哈希当成后续语义等价证明。新增有限保护另建测试私有的 515 行表，修改第二页最后一行的金额后摘要变化，恢复后摘要复原；没有修改业务事实。重建来源发现最多四页，待办排空最多八轮有限候选页。

首次 SQLite 基准因编码整表排序的校验成本主动中断，50 个已完成样本仅作过程证据，不计完整 V9 通过。日志和原始 JSON 保存在仓库外 `/tmp/cyder-pre1-03-opt/sqlite-baseline-interrupted-content-sort.*`。完整双库基准已以同一主键分页 helper 成功执行，前述中断不混入正式结果。最新有限 SQLite 4 passed（17.60s），PG 驱动 exact 1 passed（29.15s）。

## 有界优化前基线

构建为默认 Cargo test profile（debug assertions 开启），下列数据仅用于同条件优化对比，无 release 吞吐或生产容量结论。每个 backend 的 12 组各预热一次、正式测量五次；全部逐次值、观测阶段和资源原始值保存在配套 JSON。

### sqlite

环境：AMD Ryzen 9 7950X 16-Core Processor，32 logical CPUs；Linux-6.1.0-44-amd64-x86_64-with-glibc2.36；rustc 1.97.1 (8bab26f4f 2026-07-14)。执行 UTC 2026-10-08T08:52:34Z—2026-10-08T10:02:53Z，commit f05cd144eaddc02ca30b1e86453bb00dbaeba137（工作树包含本轮采集基础，逐文件 SHA256 在 JSON 中）。

| 形态 | 来源请求 | 摄取秒 median / max | 客户端 SQL | 写 SQL | 事务 | 来源组装 | 展开 | 最终投影行 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| dense | 32 | 0.710 / 0.903 | 6096 | 4089 | 127 | 130 | 90 | 1083 |
| dense | 256 | 5.329 / 5.623 | 38996 | 24081 | 939 | 970 | 706 | 2259 |
| dense | 1024 | 20.021 / 20.884 | 151798 | 92625 | 3723 | 3850 | 2818 | 6291 |
| sparse | 32 | 2.987 / 3.120 | 20886 | 18879 | 127 | 130 | 90 | 15129 |
| sparse | 256 | 31.150 / 33.278 | 191826 | 176911 | 939 | 970 | 706 | 147569 |
| sparse | 1024 | 132.119 / 136.686 | 777908 | 718735 | 3723 | 3850 | 2818 | 601649 |

| 形态 | 来源请求 | 探针摄取秒 median / max | 键实际 UPDATE | 无变化 UPDATE | 探针内部写入 |
| --- | --- | --- | --- | --- | --- |
| dense | 32 | 0.782 / 0.868 | 606 | 518 | 606 |
| dense | 256 | 5.951 / 6.203 | 3070 | 2982 | 3070 |
| dense | 1024 | 21.665 / 22.204 | 11518 | 11430 | 11518 |
| sparse | 32 | 3.272 / 3.482 | 3124 | 2714 | 3124 |
| sparse | 256 | 34.667 / 36.053 | 29108 | 25450 | 29108 |
| sparse | 1024 | 139.072 / 143.902 | 118196 | 103402 | 118196 |

plain 组未安装键探针，其键实际 UPDATE 为不可观测；key_probe 组的 UPDATE/no-op 是数据库触发器实际计数。每次键 UPDATE 还触发一条探针 UPSERT，以上“探针内部写入”明确计入其成本；探针组不能直接代表无探针的净收益。当前为 schema 25，摘要控制/16 分片尚未安装，内部摘要更新标为不可适用。

| 形态 | 请求 | 客户端 CPU 秒 median / max | 采样 RSS MiB median / max | PG cgroup CPU 秒 median / max | PG cgroup MiB median / max |
| --- | --- | --- | --- | --- | --- |
| dense | 32 | 0.70 / 0.92 | 40.66 / 40.77 | — | — |
| dense | 256 | 5.27 / 5.59 | 41.09 / 41.54 | — | — |
| dense | 1024 | 19.99 / 20.80 | 42.48 / 45.41 | — | — |
| sparse | 32 | 2.86 / 3.01 | 46.81 / 46.91 | — | — |
| sparse | 256 | 28.53 / 30.61 | 49.05 / 49.70 | — | — |
| sparse | 1024 | 119.45 / 123.85 | 52.55 / 53.90 | — | — |

RSS 为每 10ms 的客户端进程采样峰值；VmHWM 是进程生命周期高水位，原始 JSON 单列，不能称为某一轮独立峰值。PG cgroup 的 memory.current 包含 server、后台工作和 page cache；客户端与服务端资源不混算，主机其它既有服务未停止。

| 形态 | 请求 | 页面状态 ms median / max | projection_status ms median / max | 原生终态 ms median / max |
| --- | --- | --- | --- | --- |
| dense | 32 | 0.207 / 0.380 | 0.135 / 0.237 | 10.506 / 10.799 |
| dense | 256 | 0.269 / 0.517 | 0.144 / 0.302 | 11.373 / 11.785 |
| dense | 1024 | 1.125 / 1.236 | 0.447 / 0.501 | 11.395 / 11.491 |
| sparse | 32 | 0.281 / 0.286 | 0.178 / 0.180 | 12.829 / 13.206 |
| sparse | 256 | 0.519 / 0.549 | 0.280 / 0.298 | 12.293 / 13.383 |
| sparse | 1024 | 0.715 / 1.266 | 0.350 / 0.567 | 12.693 / 12.884 |

此表每轮先取其五次状态读取/各原生新请求终态提交的中位数，再对五轮取 median/max；每轮内最大值另存 JSON。终态提交计时包含真实 V20 persist，处于夹具准备阶段，不代表与摄取竞争时的延迟。pending 排空后合法 AWAITING_USD 保留，原值在 JSON；不能因此宣称 READY。

| 形态 | 请求 | read SQL 秒 median / max | write SQL 秒 median / max | commit 秒 median / max | 组装秒 median / max | 展开秒 median / max | 缓存 prepare median / max |
| --- | --- | --- | --- | --- | --- | --- | --- |
| dense | 32 | 0.060 / 0.071 | 0.241 / 0.262 | 0.044 / 0.046 | 0.017 / 0.021 | 0.005 / 0.007 | 12 / 12 |
| dense | 256 | 0.524 / 0.577 | 1.573 / 1.623 | 0.420 / 0.463 | 0.135 / 0.147 | 0.041 / 0.043 | 12 / 12 |
| dense | 1024 | 2.014 / 2.174 | 5.880 / 6.140 | 1.598 / 1.621 | 0.542 / 0.553 | 0.157 / 0.163 | 12 / 12 |
| sparse | 32 | 0.073 / 0.076 | 0.921 / 0.948 | 0.315 / 0.336 | 0.021 / 0.021 | 0.019 / 0.020 | 8 / 8 |
| sparse | 256 | 0.584 / 0.673 | 8.773 / 9.797 | 5.400 / 5.561 | 0.183 / 0.192 | 0.195 / 0.206 | 8 / 8 |
| sparse | 1024 | 2.372 / 2.510 | 35.627 / 37.409 | 25.278 / 25.761 | 0.738 / 0.772 | 0.790 / 0.833 | 8 / 8 |

read/write/commit 是实际 Diesel query elapsed（包含驱动往返及其 prepare），组装/展开是同步阶段 elapsed；PG 并发 2 时分项耗时可能重叠，不能相加当成 wall time。CacheQuery 仅覆盖实际缓存 prepare，临时 prepare 总数及独立耗时不可观测。

### postgres

环境：AMD Ryzen 9 7950X 16-Core Processor，32 logical CPUs；Linux-6.1.0-44-amd64-x86_64-with-glibc2.36；rustc 1.97.1 (8bab26f4f 2026-07-14)。执行 UTC 2026-10-08T10:07:31Z—2026-10-08T11:57:03Z，commit f05cd144eaddc02ca30b1e86453bb00dbaeba137（工作树包含本轮采集基础，逐文件 SHA256 在 JSON 中）。

| 形态 | 来源请求 | 摄取秒 median / max | 客户端 SQL | 写 SQL | 事务 | 来源组装 | 展开 | 最终投影行 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| dense | 32 | 1.859 / 1.873 | 6350 | 4089 | 127 | 130 | 90 | 1083 |
| dense | 256 | 12.233 / 12.324 | 40874 | 24081 | 939 | 970 | 706 | 2259 |
| dense | 1024 | 47.638 / 48.184 | 159244 | 92625 | 3723 | 3850 | 2818 | 6291 |
| sparse | 32 | 4.506 / 4.535 | 21140 | 18879 | 127 | 130 | 90 | 15129 |
| sparse | 256 | 39.152 / 39.172 | 193704 | 176911 | 939 | 970 | 706 | 147569 |
| sparse | 1024 | 156.562 / 156.952 | 785354 | 718735 | 3723 | 3850 | 2818 | 601649 |

| 形态 | 来源请求 | 探针摄取秒 median / max | 键实际 UPDATE | 无变化 UPDATE | 探针内部写入 |
| --- | --- | --- | --- | --- | --- |
| dense | 32 | 1.833 / 1.842 | 606 | 518 | 606 |
| dense | 256 | 12.200 / 12.748 | 3070 | 2982 | 3070 |
| dense | 1024 | 47.838 / 48.094 | 11518 | 11430 | 11518 |
| sparse | 32 | 4.529 / 4.681 | 3124 | 2714 | 3124 |
| sparse | 256 | 39.422 / 39.498 | 29108 | 25450 | 29108 |
| sparse | 1024 | 158.160 / 158.508 | 118196 | 103402 | 118196 |

plain 组未安装键探针，其键实际 UPDATE 为不可观测；key_probe 组的 UPDATE/no-op 是数据库触发器实际计数。每次键 UPDATE 还触发一条探针 UPSERT，以上“探针内部写入”明确计入其成本；探针组不能直接代表无探针的净收益。当前为 schema 25，摘要控制/16 分片尚未安装，内部摘要更新标为不可适用。

| 形态 | 请求 | 客户端 CPU 秒 median / max | 采样 RSS MiB median / max | PG cgroup CPU 秒 median / max | PG cgroup MiB median / max |
| --- | --- | --- | --- | --- | --- |
| dense | 32 | 0.97 / 1.00 | 28.76 / 28.81 | 1.36 / 1.38 | 722.39 / 760.01 |
| dense | 256 | 6.17 / 6.22 | 30.05 / 30.25 | 8.83 / 9.03 | 931.78 / 973.69 |
| dense | 1024 | 23.83 / 23.85 | 31.12 / 31.92 | 35.28 / 36.22 | 1063.41 / 1070.86 |
| sparse | 32 | 3.19 / 3.19 | 29.95 / 29.95 | 3.85 / 4.01 | 1080.74 / 1089.94 |
| sparse | 256 | 29.01 / 29.25 | 30.66 / 30.69 | 34.70 / 34.96 | 1816.20 / 1840.62 |
| sparse | 1024 | 117.34 / 117.78 | 32.33 / 32.44 | 140.72 / 141.39 | 2129.53 / 2161.40 |

RSS 为每 10ms 的客户端进程采样峰值；VmHWM 是进程生命周期高水位，原始 JSON 单列，不能称为某一轮独立峰值。PG cgroup 的 memory.current 包含 server、后台工作和 page cache；客户端与服务端资源不混算，主机其它既有服务未停止。

| 形态 | 请求 | 页面状态 ms median / max | projection_status ms median / max | 原生终态 ms median / max |
| --- | --- | --- | --- | --- |
| dense | 32 | 1.143 / 1.316 | 0.683 / 0.952 | 11.009 / 12.478 |
| dense | 256 | 1.182 / 1.601 | 0.965 / 1.359 | 10.450 / 10.584 |
| dense | 1024 | 2.094 / 2.317 | 1.912 / 2.103 | 10.631 / 11.085 |
| sparse | 32 | 1.180 / 1.515 | 0.764 / 1.028 | 16.217 / 16.578 |
| sparse | 256 | 1.430 / 1.627 | 1.078 / 1.226 | 14.283 / 14.856 |
| sparse | 1024 | 2.189 / 2.249 | 1.858 / 2.110 | 14.291 / 14.864 |

此表每轮先取其五次状态读取/各原生新请求终态提交的中位数，再对五轮取 median/max；每轮内最大值另存 JSON。终态提交计时包含真实 V20 persist，处于夹具准备阶段，不代表与摄取竞争时的延迟。pending 排空后合法 AWAITING_USD 保留，原值在 JSON；不能因此宣称 READY。

| 形态 | 请求 | read SQL 秒 median / max | write SQL 秒 median / max | commit 秒 median / max | 组装秒 median / max | 展开秒 median / max | 缓存 prepare median / max |
| --- | --- | --- | --- | --- | --- | --- | --- |
| dense | 32 | 1.040 / 1.119 | 1.882 / 1.938 | 0.439 / 0.501 | 0.013 / 0.014 | 0.005 / 0.005 | 23 / 25 |
| dense | 256 | 7.562 / 7.806 | 11.602 / 11.730 | 3.168 / 3.454 | 0.098 / 0.099 | 0.030 / 0.031 | 25 / 26 |
| dense | 1024 | 30.785 / 31.499 | 44.550 / 45.181 | 12.259 / 12.772 | 0.385 / 0.388 | 0.118 / 0.119 | 26 / 27 |
| sparse | 32 | 1.207 / 1.227 | 5.975 / 6.109 | 0.467 / 0.555 | 0.018 / 0.018 | 0.016 / 0.016 | 19 / 19 |
| sparse | 256 | 8.793 / 8.870 | 55.689 / 55.913 | 3.709 / 3.871 | 0.139 / 0.140 | 0.142 / 0.144 | 22 / 22 |
| sparse | 1024 | 33.350 / 33.747 | 225.221 / 225.836 | 13.520 / 14.637 | 0.554 / 0.564 | 0.575 / 0.584 | 22 / 22 |

read/write/commit 是实际 Diesel query elapsed（包含驱动往返及其 prepare），组装/展开是同步阶段 elapsed；PG 并发 2 时分项耗时可能重叠，不能相加当成 wall time。CacheQuery 仅覆盖实际缓存 prepare，临时 prepare 总数及独立耗时不可观测。

百万：SKIPPED_NOT_REQUIRED；十万：未运行。本节为首轮前测，尚不包含优化收益、初始化/索引成本或容量认证。

双库 V9 共 144/144 样本已独立核验；任务 2 最终产品构建 exit0（0 errors/245 warnings）、格式/diff检查、SQLite有限目标4 passed及7条串行PG exact均通过，C1已完成。

## 有限来源查询复用

任务 3 已完成。九条单请求来源 SQL 复用现有 Statement，缓存身份由 SQL 与 bind metadata 决定，HAS_STATIC_QUERY_ID=false。[query.rs](../crates/database/src/statistics/operations_projection/source/query.rs)（新增）让 1—32 请求按 1/2/4/8/16/32 六种宽度绑定 ID；零值 padding 不匹配两库 CHECK(record_id>0) 的来源。LIMIT 也绑定，仍按实际请求数计算每种子项的分配/损坏守卫。来源字段、解码、assembler、指纹和输入次序保持；33—500 请求边界页继续使用原有 uncached 原始查询，没有新增无限 ID 缓存。

九个单项加六乘九个批量形态，最多新增 63 个来源缓存形态/连接（静态上界，不能当作整条连接的全部缓存占用或实际 prepare 次数）。新增双库有限用例在同一 48 来源夹具交错执行全部 1—32 请求大小、不同 ID 和逆序；每种宽度预热 10 次覆盖五连接池，并单独核对 33/48 边界与单项冻结图。实际观测如下：

| Backend | 单项冷态 / 热态缓存 prepare | 批量冷态 / 热态缓存 prepare | 热批次读取 / 写入 | 边界读取 / 缓存 prepare | 内部触发器更新 |
| --- | --- | --- | --- | --- | --- |
| SQLite | 18 / 0 | 108 / 0 | 288 / 0 | 18 / 0 | 0 |
| PostgreSQL 17.10 | 18 / 0 | 108 / 0 | 288 / 0 | 18 / 0 | 0 |

这些是实际 CacheQuery 事件。旧 uncached 路径的临时 prepare 总量不可直接观测，故不估算优化前后全部 prepare 差值；证据证明热形态实际复用及只读来源路径无触发器写入。全部解码图、来源/金融摘要与旧领域 oracle 保持。

独立门禁：V0 格式/diff/普通产品 check exit0（0 errors/245 warnings）；V1 31 passed/15 ignored（217.62s）；V4 5 passed/5 filtered（22.91s）。以 -- --list 固定清单后，9条 PG --ignored --exact 串行全部1 passed，包含新增缓存、观测、driver、17种构造/来源保护、批量来源、精确边缘、统一快照、90天/native plans 和 Unicode。ignored 未执行不计通过。原始有限观测及每条检查摘要见 [来源缓存核验 JSON](operations-statistics-source-cache-validation.json)（新增）；完整原始日志在仓库外 /tmp/cyder-pre1-03-opt/task3-*。百万 SKIPPED_NOT_REQUIRED，十万未运行，无容量结论。

## 单事务摄取 context

任务 4 已完成。[ingest_context.rs](../crates/database/src/statistics/ingest_context.rs)（新增）只在持有请求锁的事务 callback 内创建并销毁，保存不可重赋的 request ID/epoch、惰性的旧请求头、个人来源、运营来源和 prepared rows。三个公共单项方法保持签名、run_projection_db owner、锁、事务及指定 family；连接内方法执行同一份业务计算，供后续批量 owner 复用，不嵌套 run_db。当前生产 worker 仍按原入口调用。

同一组不可变金额输入负责当前和旧 usd_mask 的 wallet 验证、覆盖和指纹。旧金额从同次已加载输入恢复，缺失 append 和旧指纹不符仍拒绝；不会再读取九条来源 SQL。原始序列化字段及顺序保持。prepared storage 只展开一次，旧金额复用同一 selector/键/标签，仅按现有领域 contribution 算法重投影 money cell。MONEY 刷新仍在 Existing 判断之前；指纹无变化时 prepared rows 保持未展开。REQUEST 的旧 Provider 版本标签、USAGE 的当前 Provider 标签，以及个人/旧统计/lifetime 的计算与提交顺序保持。

新增 test-support-only 单请求事务适配调用六种现有连接内过程。两库 dense/sparse 各16来源（每个有限用例共32来源）均验证：

| 路径 | 实际事务 | 来源组装 | prepared 展开 | 保护 |
| --- | --- | --- | --- | --- |
| 单事务六 family | 1 | 1 | 1 | 所有 marker 正确完成，独立领域 oracle 与金融/来源摘要一致 |
| SOURCE 已 Existing、USD 后到 | 1 | 1 | 1 | MONEY mask 0→3，原始来源只读，旧贡献撤回正确 |
| 已完成 marker 重放 | 1 | 1 | 0 | MONEY 仍检查刷新，完整投影摘要不变 |
| 中途非法 family | 1（rollback） | 有界 | 有界 | 已写 REQUEST/个人/旧统计/lifetime 全部回滚，完整投影摘要恢复 |

指定 REQUEST 的正常旧调用也验证不认领 USAGE/MONEY。源码 SQL 字面量独立比对确认写入及其它读取保持，只有三份相同请求头读取合并成一份。没有跨事务来源缓存、第二套生产算法、迁移/epoch/owner 改变。

最终独立门禁：V0 格式/diff/普通产品 check exit0（0 errors/245 warnings）；V1 31 passed/15 ignored（193.10s），V2四target共24 passed/20 ignored，V4 6 passed/6 filtered（37.70s）。六target先 -- --list 固定32条有限PG清单，再逐条 --ignored --exact 串行全部1 passed，包含当前/历史三族、迟到USD、恢复、金融摘要、个人归属/零钱包/冻结标签、真实并发、边界及最大来源。ignored 默认未运行不计通过，百万 SKIPPED_NOT_REQUIRED、十万未运行。原始计数、每条检查、精确清单和最终源码SHA256见 [事务 context 核验 JSON](operations-statistics-transaction-context-validation.json)（新增）；仓库外 task4-* 保留完整日志，首次作用域/测试次数误写及 accessor 编译失败在 task4-attempt1 与 RTK 原始日志保留，不混入最终通过结果。

## 无变化键更新

任务 5 已完成。write_key 保持原始标签 CASE/COALESCE、row_key 和维度；冲突 UPDATE 增加条件：输入(label_received_at, record_id)严格较新，或 updated_at 真正不同。较新 stamp 本身必然改变至少一个持久字段；非较新 stamp 的标签与 stamp 全部保留，因而只需检查非NULL updated_at 是否变化。这同时覆盖NULL标签和真实处理时间变化，没有用Rust调用数冒充实际UPDATE减少。

[storage.rs](../crates/database/src/statistics/operations_projection/storage.rs)的顺序label reducer为后续键accumulator提供直接测试的基础。它必须以已持久化标签/stamp作为初始状态，不能把独立子序列盲目预折叠后当作交换律结果覆盖旧行；任务7/9仍须保存高水位与有效候选或读取初始状态。当前adapter每步从真实持久状态开始，将reducer结果与同一生产SQL writer逐项比较，再由测试的独立预期检查所有六标签与时间/ID/updated_at。后续生产accumulator尚未接入，该基础方法的default dead_code warning如实保留。

两库NULL/非NULL初始状态各10步、58键：同stamp、较早时间、同时间较小ID、较新NULL、同时间较大ID、真实updated_at变化及处理时间回退全部通过。每组四个真实变化步骤，共232次实际触发器UPDATE，所有unchanged UPDATE为0；每次真实UPDATE产生的probe内部UPSERT由计数单列，不混算客户端SQL。normal dense/sparse生产family driver同样断言unchanged UPDATE=0；测试私有的显式noop仍独立证明探针能计数。来源/金融摘要保持。

独立门禁：V1 31 passed/15 ignored（200.28s），V4 7 passed/7 filtered（50.36s）；两个target先-- --list固定20条有限PG，用--ignored --exact逐条串行全部1 passed，覆盖新增键规则、共享/重放/来源、Unicode/冻结名称、真实并发、完整桶/排序/边界/最大请求等。fmt/diff通过。普通产品check因rustc1.99.0增量ICE首次exit101；保留日志后用CARGO_INCREMENTAL=0重做普通默认feature检查，最终exit0，四crate共246 warnings（包含尚待任务9接入的reducer基础）。该选项只控制编译，不是产品配置。

stable工具链在原基线后已变为1.99.0；原1.97.1 (8bab26f4f 2026-07-14)仍安装并已核实。任务17必须显式使用cargo +1.97.1，确保前后同编译器，不能混用这些语义测试耗时作为性能收益。实际四组计数、22条检查、20条精确清单、最终源码SHA256和工具链上下文见 [键更新核验 JSON](operations-statistics-key-update-validation.json)（新增）；原始日志在/tmp/cyder-pre1-03-opt/task5-*。百万SKIPPED_NOT_REQUIRED，十万未运行，无容量结论。

## 批量事务、预算与失败隔离

任务6已完成。[ingest_batch.rs](../crates/database/src/statistics/ingest_batch.rs)（新增）拥有1—32请求的真实子批事务，复用现有DatabaseRuntime owner；PG先获得重建共享锁，再按请求ID升序锁定，SQLite使用IMMEDIATE。锁序与业务输入次序分开，连接内context仅本事务使用。锁内读取当前marker，核对已完成项及待办指纹，REQUEST/USAGE不重复累计，MONEY仍先检查快照刷新。当前epoch的WALLET_SOURCE待办绑定Evidence指纹，完成后保存wallet计算指纹，沿用既有发现/持久化合同。单项入口保持签名和指定family语义，委托相同owner及连接内算法。

多请求在SQL之间检查1秒执行预算，PG语句超时不超过剩余操作期限；单请求沿用原有期限。失败先整批回滚，再有限二分，N请求最多2N-1次尝试；永久坏项报告失败，其余子批继续处理。5秒调度轮到期后停止派发，并在owner接受后、事务开始前再次检查，未处理项留待后续恢复。事务体成功而提交回执失败、回滚错误或运行时截止均停止拆分，保留原始诊断并报告延期；下次锁内读取持久marker保证幂等。调用方取消后，已接受工作仍由原owner排空。扫描发现游标不充当投影完成水位。

两库各五类有限专项验证覆盖混批/重放/迟到USD、失败树、预算/单请求恢复、取消排空、反向输入竞争、指纹冲突、非法批次、32请求与提交回执丢失。dense/sparse三请求原批各实际提交1次，source assembly/prepared expansion各3；单坏项5次尝试、2次提交、3次回滚且坏项无写入，四坏项7次尝试全回滚。预算注入实际1次回滚后2个单请求提交；取消排空aborted0；实际提交后回执丢失只尝试1次并延期，后续全Existing且投影摘要保持。默认预算下32请求最终全部入账，独立oracle及不可变事实摘要保持。合法最大单请求的双库回归也通过。

最终独立门禁：V0 fmt/diff及普通产品check通过（CARGO_INCREMENTAL=0，246 warnings）；V1 31 passed/15 ignored（208.25s），V2四target共24 passed/20 ignored，V4 12 passed/12 filtered（87.97s）。六target先列精确清单，再逐条--ignored --exact串行执行，38条PG全部通过。独立核对41条检查退出码、38精确用例、12组实际counter及13源码SHA256，见 [批量事务核验 JSON](operations-statistics-batch-ownership-validation.json)（新增）。初次钱包待办指纹错误、产品错误分类遗漏及主动中断的前次门禁原始日志均保留，未计最终通过。

当前仍使用逐行writer；贡献/展开行字节预算与集合写入在任务7—9，生产worker接入在任务10，摘要分片预锁在任务12。没有改变epoch3、迁移25或13个owner，没有新增产品配置。百万SKIPPED_NOT_REQUIRED，十万未运行，无容量结论。

## 批内可加贡献

任务7于2026-10-09完成。[ingest_batch/accumulator.rs](../crates/database/src/statistics/ingest_batch/accumulator.rs)（新增）按实际表和冲突键合并REQUEST、USAGE、quantity、质量/稀疏直方图、个人、既有分钟/日以及lifetime贡献。原连接内核心生成同一套贡献，单项和批次共用整数writer；test-support未合并模式仅关闭合并，用相同算法和writer提供顺序比较。计数checked i64、宽值checked u128，完整校验后才替换累计值，失败不留下半个合并。样本、missing、NA、精确和、极值和稀疏桶分别处理；组件/全局归属和同组件AND继续由原领域算法负责。

legacy标签与创建时间保持首次插入规则，个人标签按最新stamp整组替换，币种规则保持。Ops键目前仍按输入次序即时写入，另保存记录高水位与每标签最后有效候选stamp，供任务9集合写入；不会把标签当作交换律加法。四组NULL/非NULL、较高/较低持久watermark的双库真实SQL比较证明候选与原顺序规则相等。

展开前根据实际组件/quantity数预留行数，最大合法单请求仍等于任务1受保护的72679行界。先测量源码字符串，再检查聚合实际绑定负载及本请求临时展开空间；正常负载4MiB，合法超常规单请求保留原处理能力。多请求超限整Tx回滚后有界拆分。预算0测试证明三个失败多请求事务均未展开图，四个合法单请求各展开一次后提交，实际7尝试/3回滚/4提交。

双库dense/sparse各16来源：所有投影列摘要与未合并写入完全相等，独立运营oracle和lifetime全部11字段源事实oracle通过，来源/金融事实摘要保持。实际客户端writes分别2707→2064、7113→6682；这些功能计数及语义测试耗时不作为性能收益或容量结论。

最终独立门禁：V0 fmt/diff/普通产品check通过（CARGO_INCREMENTAL=0，247 warnings）；纯测试5 passed、统计领域80 passed、V1 31 passed/15 ignored（189.04s）、V2共24 passed/20 ignored、V4 15 passed/15 filtered（136.33s）。六target41条PG逐条--ignored --exact串行全部通过，原混批deadlock用例额外两次exact复测也通过。共48条检查、14计数组、12源码SHA256及五个读取helper独立比对见 [贡献合并核验 JSON](operations-statistics-contribution-validation.json)（新增）。

过程中修正了直方图父表写入次序、机械移除的读取helper、SQLite lifetime UPDATE占位符首次出现顺序，以及personal即时minute→day与字母排序day→minute造成的PG死锁。提交表序现明确保持personal minute→day、lifetime随后；没有降低并发或添加重试。失败门禁保留task7-attempt1/task7-attempt2，未计最终通过。

MONEY撤回仍在任务8，集合SQL/键候选写入在任务9，生产worker在任务10。epoch3、迁移25、owner13与产品配置层均保持。百万SKIPPED_NOT_REQUIRED，十万未运行，无容量结论。

## 金额刷新与撤回聚合（任务 8）

四种 MONEY family、个人钱包和旧分钟/日金额 rollup 都使用事务内聚合。运营金额沿用原 source/projection 指纹与 prior usd_mask 校验；旧贡献与新贡献保存到独立 map，非负 i64/u128 精确合并。flush 先处理全部撤回，再处理追加；EXISTS 和 affected=1 拒绝缺失旧行，数据库非负与宽整数借位约束拒绝无效扣减。USD 完成时旧 pending 单独撤回，新增金额无法覆盖无效撤回。money_state 和 marker 在同一事务中，最终 flush 失败不会留下部分状态。

金额阶段先于其它投影，分钟/日保持固定锁序。冻结来源后增加保守负载预测，明显超出常规预算的多请求在任何键/marker 写入之前拆分；这只是预测，实际聚合4MiB guard仍然独立检查，合法超大单请求沿用原路径。首轮V4曾出现预算回滚的实际写SQL浪费，已修复并保留失败日志，不隐藏回滚工作。

新增六组双库直接用例覆盖两种USD独立到达、Existing SOURCE混批与重复、四类缺行/借位故障及整次回滚、并发USD追加等待来源锁。每个语义case16来源请求，只有合法append会创建新USD事实；已捕获来源/金融摘要保持。最终V0、纯6、V3 80、V4 SQLite21、V1 31、V2 24、六目标47条PG exact及两次PG锁序复测全部通过；全部投影列、运营oracle和全部11个lifetime源事实字段独立验证。完整记录见[金额验证JSON](operations-statistics-money-validation.json)。集合SQL/有限缓存和worker接入仍属于任务9/10；epoch3、迁移25、owner13保持。百万SKIPPED_NOT_REQUIRED，十万未运行，本节不作性能或容量结论。

## 资源有界的集合写入（任务 9）

单项与集合SQL使用同一份字段/增量编码。固定顺序为字典、全部金额撤回、追加，以及quality父表先于hist、分钟先于日和lifetime最后。有限二次幂批宽同时受900绑定、256行和256KiB实际SQL加保守typed bind负载限制；绑定值保持在SQL之外，动态prepare身份由SQL与绑定metadata决定。零宽整数增量保留原值；旧行EXISTS和affected数量检查、借位/溢出及事务回滚保持。合法超大单行独立执行，旧标签无新增字节拒绝。原4MiB/72679行预算、1秒多请求和5秒轮次检查、原单请求期限及owner排空保持。

维度键先按hash合并，保存每个非空标签的有效候选stamp，以及与标签独立的最终输入水位。集合CTE将每个候选与原持久头比较，NULL和逆序输入不能用最终水位错误覆盖已有标签；原条件UPDATE保留no-op抑制。真实SQL savepoint对照四组58键，覆盖NULL/非NULL、较低/较高已有水位、相同/逆序/空值输入。

新有限对比在两库各使用dense/sparse16来源请求；集合与单行全投影列、领域/11字段lifetime源事实oracle和金融摘要一致。相同合并图的实际write SQL为1006→174及5610→501；内部key UPDATE为4/118、no-op为0且两路径完全一致。原逐marker同源83提交降为dense1/sparse4；不将它当成性能或容量结论。真实边界SQL在隔离optimization_*存储测试900绑定、256行，901/重复提交前拒绝并回滚，350KB单行完整保留；这些形态不伪造原生来源或放宽领域限制。

最终V0、纯7、V3 80、V1 31、V2 24、V4 SQLite23、受影响通知SQLite2、七目标51条PG exact及两次锁序复测全部通过，ignored未运行不计通过。观测的collection计数表示writer提交调用，实际backend查询/事务由独立事件记录，key内部更新由真实触发器记录。完整证据见[集合写入JSON](operations-statistics-collection-validation.json)。任务10生产worker/重建驱动接入仍未完成；当前epoch3/迁移25/owner13。百万SKIPPED_NOT_REQUIRED，十万未运行，性能同条件对比仍属任务17并固定cargo +1.97.1。

## 生产与重建统一接入（任务10）

现有Metrics owner按请求去重，≤32请求一批，保持PG2/SQLite1并发及operation_gate。请求级队列最多833身份、4998 marker；source received_at/id水位先给予一个新到达批机会，余量服务旧待办。5秒绝对期限与取消共享于本轮全部批；未尝试split分支跨轮保存，坏single只进入下一轮。原REQUEST的既有metrics成功后保留跨轮标记，恢复由数据库PENDING权威提供。调用者退出只关派发；一个有限envelope消费所有已接收回执后释放gate，DB callback也保留guard。已接收single沿用原期限，允许超过派发截止排空。

有限optimization driver及旧重建fixture使用同一批量核心；显式逐marker参考只用于同图语义与计数对照。双库候选去重/游标、拆分取消恢复、坏前缀不重复、真实owner排空与截止后零派发通过；服务层使用同调度器的1秒/1请求屏障观察三轮原生新到达和积压推进，生产常量仍5秒/32请求。833个synthetic身份仅测内存边界，不创建大来源样本。取消后gate、重启数据库恢复及源/金融摘要保护通过。

独立67检查完成，包括V4 27、V1 31、V2 24、53条核心PG exact及2条服务PG；metrics46、个人服务和生命周期回归通过，普通产品check/fmt/diff通过。旧十万夹具仅编译检查，未执行；百万SKIPPED_NOT_REQUIRED。完整记录见[worker与驱动验证JSON](operations-statistics-worker-validation.json)。C3完成；当前epoch3/迁移25/常驻supervisor13，不引入配置或常驻owner。性能与容量未据此认证，成对同条件测量仍归任务17，固定cargo+1.97.1。

## 摘要候选与初始化基础（任务11）

固定时间戳2026-10-08-100000的双库候选资产新增单行control、16分片和marker epoch/time、epoch/status/time及money updated_at索引，保留全部旧投影。触发器分别维护当前epoch的pending/awaiting/ingested与独立money usd_mask；有效指纹、时间和跨shard变更推进版本，no-op不推进，rebuild另有control版本。SQLite整型/nonnegative约束与PG bigint溢出均令原语句回滚。

caller事务包围DDL、分页初始化、initialized切换和最后版本注册。两来源按主键各取500窄列页，固定16组checked累计、30秒跨页预算；PG设置迁移局部statement_timeout并恢复原值，失败由事务恢复。DDL/索引与页工作成本分开记录，不把页预算说成SQLite/DDL全部语句的硬中断。没有来源图加载或旧投影重建。

双库候选保留、预算与两来源页故障回滚、no-op/同毫秒指纹/跨shard/溢出及合法legacy V17级联通过，V19/V20不可删除保护保持。1024来源仅用于多页覆盖：4358marker9页、1024money3页，最大页500；旧投影和源/金融摘要保持，独立两来源oracle一致。14检查完成，五条PG显式exact、默认V4 32/V1 31/V2 24及普通产品check/fmt/diff通过；54份历史迁移字节未变。完整证据见[摘要候选JSON](operations-statistics-summary-candidate-validation.json)。

生产链仍25步、epoch3和supervisor13；显式fixture可到26。生产登记、预锁及当前schema在任务12激活，状态读取仍走旧路径。百万SKIPPED_NOT_REQUIRED，十万未运行，1024不作为容量认证，耗时不作性能收益结论。

## 摘要生产激活（任务12）

双库正常启动链到26并校验epoch3、initialized控制行与完整16分片；当前schema/test-support边界更新，固定25候选沿同一bootstrap runner停在明确历史边界。PG batch取得rebuild共享/request升序后预锁所需shard升序，USD同序单shard；native终态在插入前取得rebuild共享防线，rebuild/scan排他锁后预锁16分片。SQLite沿用IMMEDIATE。trigger独占计数与版本维护，应用不重复累计，重建不重置版本。

独立150检查全部exit0，发现名单一致128条PG exact逐条各1通过。V4 SQLite36通过（包括激活4项）、V1/V2、所有修改过迁移/schema目标及固定24/25通知升级通过；普通无test-support产品check、旧十万驱动仅compile、fmt/diff通过。双库25→26来源/旧投影保留、native/USD无Metrics同事务计数、反序batch与USD/rebuild交错、终态真实重建锁等待通过；首次窄源扫描、重启0扫描且仅control/shard固定读。核验源码及54历史迁移SHA256，证据docs/operations-statistics-summary-activation-validation.json。

激活后正常restart不重新扫描摘要。曾有3项旧测试把跨重建/故意指纹变更的单调revision当作可重置列；现保留业务逐列比较，新增摘要源oracle/版本推进及完整拒绝回滚断言。审计升级当前表白名单补入新派生control/shard两表，来源/金融保护断言保持；PG敏感内容普通空库当前启动的陈旧22断言修正26。四个冻结PG Source16库夹具改用与SQLite一致的显式Source测试入口，版本/事实/回滚断言保留，生产支持起点16—26不扩大。全部失败日志保留，修正后重跑受影响完整门禁。PG功能发现排除V9基准，性能留任务17。生产26，明确21/22/24/25历史边界保留；百万SKIPPED_NOT_REQUIRED，十万未运行，epoch3/owner13不变。读取切换属于下一任务13。

## 一致性摘要读取（任务13）

运营页面/选项与当前projection_status使用同一固定16分片状态解码；单SQL materialized元数据与分片属于一个数据库快照，checked累计拒绝不完整/非法/溢出状态。marker/money/retained/覆盖极值LIMIT1复用已有索引。运营保留全部marker+money时间，projection_status保留INGESTED/AWAITING marker时间。版本串由epoch/generation/rebuild/16 mutation构成，<=448字节，不新增客户端解析义务。旧Source状态仅cfgtest/test-support适配，普通产品无历史COUNT/SUM回退；个人pending和通知区间覆盖不改。

独立82检查全部exit0，PG发现清单72条exact逐条各1通过；summary纯2、读取SQLite3、V4 SQLite39、V1 31/15 ignored、V2 24/20 ignored通过，Metrics46/2 ignored、个人账户33及无test-support产品check/fmt/diff通过。双库空库/同毫秒指纹/no-op/失败语句原子回滚/原时间集合/合法legacy级联后极值正确；保留金融snapshot相等。SQLite覆盖索引LIMIT1与PG实际16状态行、单行极值计划已保存；既有current/prior/边缘/标签/分页真实并发快照用例通过。核验9源码和54历史迁移SHA256及任务12未改源码，证据docs/operations-statistics-summary-read-validation.json。

首次空库完成返回值及SQLite覆盖索引SCAN断言修正，原日志保留；误指定名称的0测试smoke不计通过。PG新写16来源/76key小表覆盖最小值先选廉价Seq Scan，正常VACUUM更新可见性后用idx_operations_range；没有修改优化器参数，两份计划都保留，不声称所有小表计划恒用索引，任务17仍需真实同条件费用/耗时复评。百万SKIPPED_NOT_REQUIRED、十万未运行；schema26/epoch3/owner13保持。下一任务14处理恢复/修复。

## 摘要恢复与重建边界（任务14）

显式StartupDatabaseConnection同步启动期修复在服务/writer启动前事务完成；精确26与合法initialized/完整16分片/rebuild epoch3前置，PG先rebuild排他再16分片升序，SQLite IMMEDIATE。复用迁移500窄页/16 checked累计，仅控制/分片重算并generation+1，mutation/rebuild版本保持。普通重启只验证不扫描、不自动修复，增加rebuild/control epoch一致拒绝；显式投影重建沿触发器归零恢复，迁移不调用它。没有新增维护CLI/HTTP/config/owner。

独立87检查全部exit0，PG发现清单76条exact逐条各1通过；summary纯2、启动默认12/4 ignored、恢复SQLite4、V4 SQLite43、V1 31/15 ignored、V2 24/20 ignored通过，Metrics46/2 ignored、个人账户33及普通产品check/fmt/diff通过。双库真实deferred FK COMMIT失败整体回滚25/DDL/登记并重试26；修复预算/marker-money页/真实提交失败保留旧摘要和版本，生产启动入口generation1→2→3，mutation/rebuild不重置，源/金融及旧投影SHA保持。损坏控制、epoch、缺shard及版本溢出闭合拒绝；重建归零恢复/lifetime oracle/完成no-op与重启0扫描通过。核验6源码/54历史资产及已激活26资产未变，证据docs/operations-statistics-summary-recovery-validation.json。

首次重建完成no-op断言遗漏驱动排空后显式完成步骤；修正fixture并重新运行四项及完整门禁，原失败日志保留。修复仅面对可解释的派生计数漂移并显式要求合法结构，未知/半初始化/缺shard不静默重建。生产helper与测试复用一算法；实际提交故障注入只在fixture拥有的deferred FK表。百万SKIPPED_NOT_REQUIRED、十万未运行；26/epoch3/owner13保持。C4完成，下一任务15双库组合事务验证。

## 双库组合事务与并发（任务15）

新增两个现有fixture组合场景：16条Sparse来源与新native终态，暂停两项批摄取时并发两种USD独立提交，冻结read barrier保持整DTO旧快照，新读取total+3/usd mask3；16条Dense来源调用方abort后已接受callback仍由runtime持有，重建等待并归零/生产批恢复，源与lifetime oracle及重放/重启稳定。无生产代码、数据规模或业务合同变更。

独立112检查全部exit0，PG发现清单102条逐exact各1通过，含全部有限V1/V2/V4及通知PG24；组合SQLite2、完整V4 SQLite45、V1 31/15 ignored、V2 24/20 ignored、summary纯2、启动12/4 ignored及普通product check/fmt/diff通过。混批/重复/真实rollback及COMMIT失败/坏项隔离/读写交错/重建与调用断开/两种USD/锁序/legacy级联/同毫秒revision/迁移初始化恢复均双库通过。源与金融SHA及领域/lifetime oracle保持；核验4测试源码、54历史资产及已激活26资产。证据docs/operations-statistics-combination-validation.json。

初次新增fixture编译使用revision而非既有snapshot_revision字段，修正后双SQLite、双PG定向及完整门禁重跑通过，初始失败日志保留。首次并行集因读屏障内同步checksum/audit超原deadline，移至释放后且native在读前构造；保持产品预算和默认并行，重跑全门禁。新终态/USD为合法追加，checksum在其完成后取值；不改历史事实，不将ignored计通过。百万SKIPPED_NOT_REQUIRED、十万未运行；26/epoch3/owner13保持。C5继续，下一任务16消费者/预算/生命周期回归。

## 消费者、预算与生命周期（任务16）

验证任务，复用既有生产HTTP、owned cache读、Metrics批调度、个人账户、通知和生命周期/进程夹具，源/测试代码未变。3秒含队列、2实际read owner、128 ready/inflight键、同键合并与取消/clear/迟到不入cache保持；角色/User隔离、通知质量/分页及真实终态/钱包事实保持；13 owner、实际信号stop-accept/force cancel/ordered join及绝对global deadline保持。

独立37检查全部exit0；V6 Metrics46/2 ignored、个人账户33、lifecycle49，V7生产HTTP2、通知24/24 ignored、真实运行SQLite1/1 ignored，V8真实信号process3通过。PG发现清单27逐exact各1通过，含Metrics生产批调度2、真实runtime1和通知24。双库20统计caller/2占用槽/18排队及既有10000通知队列/TLS等待时，4并发真实proxy在5秒内继续落terminal/debit事实；clear无排队初始化/迟到cache，重启保留金融事实且真实15秒lease/60秒backoff保持。普通产品check/fmt/diff、13源码及54历史/26激活资产SHA核验通过，证据docs/operations-statistics-consumer-validation.json。

通知10000行是既有有界队列fixture，runtime网关来源仅10条；未调用旧百万HTTP竞争或十万容量入口。双库有限baseline/loaded单轮耗时原值保存，只用于隔离回归，不替代任务17成对两轮收益判定。百万SKIPPED_NOT_REQUIRED、无部署；26/epoch3/owner13保持。C5继续，下一任务17同条件两轮有界收益与剩余候选复评。

## 最终有界对比与收尾（任务17）

当前冻结版本 2d96c0 在 SQLite/PG 各完成两轮完整 after，共 4 次运行、288 样本（240 正式、48 预热）。所有样本 source/oracle 通过、pending=0、SQL 执行错误=0；48 组独立确定性比较失败为 0，事务和保守客户端写上界严格下降、无变化 key UPDATE 为 0，最终投影行数只增加摘要的 17 行。

| 后端 | 摄取耗时中位变化 | 客户端 CPU 中位变化 | 事务中位变化 | 保守客户端写 SQL 上界变化 | 当前精确 RSS 峰值 |
| --- | --- | --- | --- | --- | --- |
| sqlite | -81.99% 至 -42.64% | -81.46% 至 -42.86% | -99.06% 至 -92.24% | -93.70% 至 -93.23% | 85.75 MiB |
| postgres | -74.71% 至 -47.47% | -75.65% 至 -56.54% | -99.06% 至 -92.24% | -93.70% 至 -93.23% | 48.19 MiB |

范围取该后端两轮各 12 场景的五正式样本中位变化；dense/sparse 同时改变组件数和身份复用，不能单独归因于存储布局。触发器内部更新及 key_probe 探针内部写入已独立记录，不能把客户端 SQL 下降当作数据库内部工作同比例下降。

两轮的五样本中位和最大值都上升时才列为重复退化。以下 4 项满足该标准：

| 后端/场景 | 指标 | 第一轮中位/最大变化 | 第二轮中位/最大变化 |
| --- | --- | --- | --- |
| sqlite dense 32 key_probe | page_state_us_sample_max | +0.76% / +0.66% | +13.70% / +2.07% |
| sqlite sparse 32 plain | projection_state_us_sample_median | +4.55% / +13.90% | +27.71% / +3.83% |
| postgres dense 256 plain | projection_state_us_sample_max | +0.98% / +4.15% | +3.63% / +16.72% |
| postgres dense 256 key_probe | native_terminal_us_sample_max | +20.93% / +10.72% | +3.73% / +11.48% |

sample_median/sample_max 先对一个样本内的状态调用或原生请求延迟取中位/最大，再对五个正式样本取中位和最大；它们不是稳定 p99。PG Dense1024 plain 首轮原生 sample_max 的最大值 58.955 ms（旧 before 17.883 ms）仍保留，虽未满足两轮重复标准，也不删除尾值或宣称普遍改善。

两库共 24 场景相对原 before 的旧 RSS 中位/最大两轮增加；相对此前已接受 remediated_after 仍有 17 场景两轮新增，SQLite 5、PG 12。这些新增不被写成原 24 项 RSS 例外已覆盖：任务17按 2026-10-11 最新用户裁定完成，严格性能门禁保持未通过。
sqlite 相对已接受版本的各组旧 RSS 中位差额为 -6.824 至 +10.777 MiB；全部逐样本、分轮中位/最大与场景清单见最终内存对照。
postgres 相对已接受版本的各组旧 RSS 中位差额为 +2.664 至 +4.207 MiB；全部逐样本、分轮中位/最大与场景清单见最终内存对照。

旧 before/已接受 after 只有近似 VmRSS，缺少 smaps_rollup，因此不能计算可信的历史精确 RSS 差额或作分配原因归属。当前 after 保留旧指标并在同一 10ms 采样循环增加精确 RSS，额外观察成本包含在测量中。原 before 两轮经 Rust 1.97.1、锁文件、硬件和 PG durability 核验后复用；不是新交错 before/after，时间相关负载是限制。初始化 24 次结果仅因第26步 SQL 与 helper SHA 未变而复用，不作为本轮 runtime 样本。

PG 第二轮 Dense1024 plain sample3 有 1 次 observer SQL display 失败，SQL 执行错误为0、source/oracle通过；已知写数7090、保守上界7091。格式失败不能精确分类，原值和阶段 capture 零格式错误断言失败均保留；保守上界已加全部未知语句且仍严格下降。没有修改冻结产品代码、二进制或追加测试。

本轮最终版本在 SQLite 将六整数分片传输改为既有 SQLite 支持的 json_array，PG SQL保持；状态解码直接 checked 累加，固定16分片/LIMIT17/单快照/有界版本不变。来源 SQL 参数化、事务 context、集合写入和 native 固定 literal 缓存保留已验证合同；失败的固定SQL聚合、stack以及Native typed-plan候选均已撤回。全部失败、中断和计数脚本错误保留在 choice1-validation 及各阶段 raw，未将中断计为整次通过。

O4其他聚合共享值得后续单独设计，但本轮仅测状态探针，替代完整页面聚合的净收益未验证；O5严格一对一布局须先证明领域和升级等价，稀疏金额/计量不合为巨大宽行；O6须在O5后先量化真实组件基数与精确边界占比；O7保持P2，待最终布局后再评估整数/键/索引，保持全精度和唯一性。本轮只复评，不自动实施或追加任务。当前相关六源码 SHA 与原复评证据一致。

证据：[任务17完成记录](operations-statistics-task17-completion.json)、[完整最终raw](operations-statistics-choice1-json-status-formal-raw.json.gz)、[最终内存逐样本对照](operations-statistics-task17-final-memory-comparison.json)、[完整历史与阶段记录](operations-statistics-choice1-validation.json)。最终raw SHA256 5bc7151360e06c60901210e4f8bd95185383455f5ee4cf8baa9611192cf19935。

## 最终默认回归与完成审查（任务18）

最终默认回归范围已补齐。两个整体workspace尝试的失败历史（1534passed/14failed和1546passed/2failed）保持原值，未改记为整体exit0；依据执行文档0.3，修复后仅复测受影响模块与此前未运行目标。server lib的1546已通过用例保留，两项新增失败通过exact和Metrics46passed/2ignored复核；此前14失败exact及PG四exact均通过，受影响PG取消恢复再次精确命中1项并通过。所有检查源码前后SHA一致。

其余workspace包及doc共1856passed/242ignored、API二进制与集成共63passed，ignored及一个未选中的浏览器fixture不计通过。API个人控制台旧断言把合法拒绝审计算成业务副作用；真实差异仅operation_audit/stage各追加8条DENIED/FORBIDDEN，其余112表不变。测试现保留业务/金融全字节不变，并验证8条同manager/sequence0/全部操作类型的唯一拒绝阶段，exact通过。fmt、普通产品check、log_lint、diff均exit0；没有剩余测试，未追加性能复测。

首轮14失败修正包括：历史test-support epoch1/2复用同一family核心、避免加载epoch3运营图；当前32字节marker校验保持，旧HTTP fixture补全cost摘要占位；冻结auth/current统计adjunct使用生产第26步DDL和同一500页/16组initializer、不伪造迁移登记、不改变来源/金融事实。完整视图测试通过有限真实worker排空后断言，产品1秒多请求/5秒派发/30秒操作与3秒/2读/128键保持。所有最初失败、E0599、E0308与控制台失败原值保留。

65条验收逐项映射到50份当前源码/行为证据，历史1—25步54份资产全部保持；当前两库第26步DDL与initializer匹配实际24次初始化证据，生产26/epoch3/owner13保持。原投影、来源/金融事实、金额/标签/快照及跨消费者预算均有独立实际验证。完整审查见[任务18正式完成审查](operations-statistics-task18-review.json)，完整失败与通过日志见[任务18原始验证证据](operations-statistics-task18-verification-raw.json.gz)。

任务17性能数据属于冻结2d96c0版本；本任务只修正测试/历史fixture边界，未将修正后完整二进制声明为又一次性能认证。4重复延迟、24旧RSS与17额外RSS场景如实保留，严格性能门禁未通过，但依据2026-10-11裁定任务17已完成。百万SKIPPED_NOT_REQUIRED、十万NOT_RUN、无release/生产容量认证、无提交部署。剩余O4—O7仅评估是否值得另行设计，不追加实现任务。

用户2026-10-11回复“确定”，确认已报告的具体完成审查；依据执行文档0.2与18.4写入正式记录，65要求核对闭合，任务18/C5及整体已完成100%。此次仅更新文档和完成状态，没有追加测试、性能优化、提交或部署。72原始验证记录归档SHA202914dc60cf345d535f0f0bf9e5eb3405b19677c6226533f55825a7de3858f4保持；所有历史失败和已披露性能退化保留，O4—O7候选仅供另行设计裁定。
