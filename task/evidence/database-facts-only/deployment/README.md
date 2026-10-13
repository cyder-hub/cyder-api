# 任务17独立交付验证（已完成）

根配置ConfigSpec生成与当前debug/release输出字节一致；root/minimal/full三个替换测试占位Secret后的样例离线check均valid、0警告、exit0且未创建data目录。两份Compose `config --quiet`通过；config_cli10项含于当前workspace。最新生产 `cargo build --locked -p cyder-api --release --bin cyder-api`退出0（2m31s）。普通Dockerfile真实构建退出0，新镜像`cyder-api:facts-only-c4` ID `sha256:3afa39ed1532b542bac5afe88473e3c896f1d00a57c885e617574be89e7cc0a2`，旧镜像beta.33 ID `e73f4d72ba21`。

SQLite隔离数据目录先用真实旧镜像正常serve/bootstrap，并通过其正常管理API关闭自动FX来源；旧库26步、114表。停旧容器、备份整个目录、更新受支持YAML、启动新容器，自动27步／85表；登录前85保留表全行SHA256逐项相等，admin登录与User绑定事实Home读取通过。轮转仅为有限文件演练：1MiB单文件、16MiB总量、50ms flush，不是产线配置或容量测量。会话24批×20 CLIENT事件接纳、下一批429；实际SERVER查询产生有界观测，文件轮转2份，第一次gzip42319字节／1167完整来源记录、逐条原样相等、EOF完整且临时文件清理、导出槽归还、确定丢失计数均0。

正常停止退出0，更换成新容器复用同一挂载；启动前后85表再次相等、同instance／不同boot。第二次gzip42871字节／1173来源事件，包括先前1167条全部原样保留及两次boot。最后停止退出0。复制新库给旧镜像正常启动返回exit1、未知27迁移注册；独立恢复完整26步备份给匹配旧镜像，readiness返回ok且停止退出0。没有down migration、手工产品SQL或恢复生产数据。

初次Docker bridge登录403是现有HTTP origin真实peer限制，改用Linux host网络并绑定127.0.0.1:55482后通过；未改安全规则。初次测试配置包含不存在的fx_rate YAML字段，checker警告并忽略；该测试尝试产生的公共ECB刷新留在弃用夹具目录，不列为通过。最终移除此字段，通过正常FX API保存禁用，重取旧库基线后完成以上演练；最终实际Docker配置check valid／0诊断。只验证本地隔离容器；未访问供应商账号或发布生产。

监控资产同步12任务，Prometheus rule check12条／test15场景及前端资产4项最终通过（早期annotation／旧面板数量误改断言已修正）；security check、文档本地链接及diff通过。运行文档同步27步、300秒覆盖、退休配置、无缓存／轮询、原子USD／例外，新增docs/performance-logs.md。历史52 SQL、原baseline／old-observation与旧任务验收保留。百万／旧容量矩阵SKIPPED_NOT_REQUIRED。

附带JSON摘要、哈希清单和两个真实gzip只含封闭观测字段；检查不包含测试密码／JWT／加密Secret。原本地夹具与Secret保持0700/0600在/tmp/cyder-facts-docker-c4，不加入仓库。生产状态：尚未上线。
