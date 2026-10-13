# 任务16：最终Schema整体验证（已完成）

任务1—15证据仍有效；本项新增最终27／85表下的整包与跨模块复核。百万及旧容量矩阵 SKIPPED_NOT_REQUIRED。尚未上线。

合法Native V20两组件图片输入各2^62，total=9223372036854775808：原管理详情SQL SUM产生SQLite integer overflow（实际已成功终态落库，不是伪造行）。已将已选记录32根／8192叶片有界读取和u128精确归并用于列表／详情，同TX snapshot、PG readonly repeatable及范围收敛；5摘要数量和明细数量／计价单位以十进制文本输送，前端BigInt格式化，未知仍null。管理记录列表／详情补接同一实例2槽／128等待／300秒可覆盖预算；只读和角色边界不变。

DB事实records／r102／personal 15 passed／4 ignored（4.46s），PG Native精度1 passed（3.23s）；front699 passed／build2.54s／i18n5320覆盖；production check0 errors／244 warnings。共享2槽类型化读取专项、工作区／真实HTTP／最终log lint仍在进行。Transform quick gate replay=true／contract11/11／accounting_closed／benchmark7/7。

两库各24次有限读和一次新终态已实际测量，存于new-observation；current-facts保留当前8根领域oracle及catalog。不覆盖baseline／old-observation。当前与旧USD事实行数9→13，来自任务9两个新生成Native提交（V19 3001与V20 4200）当次原事务；有限Oracle中估值／归属成本各增加80、known-USD组件增加1，wallet实际USD不变。旧pending_projection字段退休为0；这些差异需在最终对照逐一记录，不宣称原实现和新实现所有输出完全相等，也不把旧欠采集状态当正确性标准。原币／Token／质量及保存历史金融基线保持，财务Oracle来自当次实际facts。

有限比较comparison.json已生成：两库24旧／24新，除逐项校验的任务9 USD覆盖变化和任务13 pending退休外，所有领域debug字段完全一致（仅规范化结构类型名）。SQLite读耗时median6400→6323.5μs，PG19932→37466.5μs；旧观测SQL集合SQLite[6,16,35,47]／PG[7,17,36,42]，新[15,34]／[16,35]；终态SQL28／29→40，包含新增USD同事务。指标来自八根夹具，旧reader不同分支／缓存与新无缓存路径不作生产收益比例。process RSS/HWM来自整个进程，不声称query heap或CPU。

工作区首次编译发现原proxy数量断言按数字DTO写，已在测试读取层将十进制文本精确解析为i64叶片（单叶本来有此范围约束），保留原协议／费用／幂等值断言；不是恢复数字wire格式。原Raw数量和计价单位公开DTO统一十进制文本，个人明细同步更新；OpenAPI、前端699／build2.54s／i18n5320闭合，全workspace进行中。

完整workspace第三次编译／运行：API lib1546 passed／1 failed／42 ignored（396.65s），唯一失败为协调器旧UPDATE已删rebuild表；已移除准备、保留真实NoSamples／task计数。进程信号2失败为13旧task count，修正12，保留SIGINT/SIGTERM stop-accept／退出0／实际owner running验证。真实管理／个人HTTP出现stack overflow abort：管理record共享预算新增了深层future，正在以明确Box::pin边界减少内联future栈占用，绝不设置RUST_MIN_STACK掩盖；针对性真实HTTP、协调器、信号复验中。尚未通过工作区，任务16保持进行中。

Box边界真实管理HTTP 2 passed（37.47s），没有调整线程栈或断言；协调器旧状态准备修正后1 passed（0.44s），生命周期SIGINT/SIGTERM／startup3 passed（2.14s）。管理类型化读取仍共享QueryExecutor，JSON组装在预算内；Box只分隔future栈帧，不改变query／scope生命周期。个人矩阵与最终全workspace再次验证当前代码。

最终全工作区（当前代码、默认线程栈）：`cargo test --locked --workspace --no-fail-fast -- --test-threads=8`退出0，72条结果合计3369 passed／0 failed／186 ignored；API lib1547 passed／42 ignored，包括管理记录／个人／统计共享2槽验证。实际管理HTTP2 passed（30.85s）、个人矩阵1 passed（51.59s）、生命周期3 passed（2.16s）、运行集成1 passed（91.08s）；原故障均在当前代码复验通过。原失败尝试保留为排错历史，不作为通过证据。最终log lint、fmt／diff、699项前端／build／i18n及精确PG记录专项均有效。未增加线程栈，未执行百万或旧容量矩阵。
