# 任务18最终范围自检（已完成）

任务1–17按顺序完成各自验证与详情记录后执行本项。最终git diff覆盖新增源码／迁移／前端／配置／文档和任务证据（intent-to-add仅使文件可审阅，未创建提交）。本项新发现并修复：CI可选容量job和旧压测driver仍引用已删除投影测试；移除这些入口，保留原容量验收数值并标历史，接入六个有限facts PG目标和一个精确迁移前缀用例。完整actionlint退出0，七个选择器各匹配一个实际用例；这不是ignored全仓扫跑。历史清单脚本可记录当前85／27，禁止覆盖原baseline／old-observation，拒绝测试exit2且未创建文件。受影响self OpenAPI专项1 passed、fmt／diff通过；无新Rust运行逻辑，复用当前workspace／release及前端已通过门禁。

## 结构和事实边界

final-audit.json独立核对最终typed schema与冻结inventory：两库114→85仅少批准29表，85表列名和类型逐项相等，最大28列。逐条解析新迁移只有29 DROP TABLE、9 DROP TRIGGER、PG9零参数函数及3个非唯一索引，名称和索引定义全部匹配白名单，没有ALTER／DML／CASCADE／IF／UNIQUE；原52份历史SQL SHA256全部相同，冻结source schemas无差分，resolved Diesel只含32不含64。实际SQLite Docker库及专用PG preservation库均27／85／max28。任务15同库迁移的85表全部行、保留PK/FK/CHECK/UNIQUE/default/index/trigger／PG函数对照有效；没有清单外数据库改动或历史事实改写。

新终态USD／金融故障回滚、重试、后加FX不重算、V2/V3保存事实、Wallet实际交易、User所有权由任务9–16双库／领域／真实HTTP证据覆盖。当前生产没有派生Writer、统计rebuild／reconcile、USD补齐、NORMAL派生池或查询结果cache。旧引用限于不可变历史SQL、冻结source schema、受控历史bootstrap测试／兼容目标和明确否定断言；旧枚举可读不是新生产者。退休八条维护method/route在四身份下均404；退休配置8+3及cost_analysis父节点被拒绝，provider runtime独立字段与固定五环境覆盖保留。

credit_balance_projection作为钱包当前状态保留；两张Transform projection和现有读/UI保留，生产插入路径尚未确立，明确列为本阶段不修复的已知缺口。固定监督12任务、真实Evidence/Artifact/credit/FX/operations所属及有界排空保持，性能Writer在原全局预算内。操作审计和敏感读取释放屏障、固定三身份权限、四线协议及普通OPENAI_COMPATIBLE Ollama路径未扩大。

## 观测、交互与发布边界

生产性能日志不含Secret／正文／SQL文本或参数，默认开启、有界队列／事件／细节／字节、轮转／保留、丢失和未确认尾部可见；CLIENT不当SERVER/金融证据。admin设置与后端同权限，单导出固定句柄／长度、128MiB gzip、取消／EOF临时清理通过，真实换容器两次boot下载证明来源保留。原始gzip亦核对未含夹具密码/JWT/加密Secret。全站timer复核仅剩认证／TOTP／审批时钟、搜索防抖、UI清理/显式焦点、分析计时/调度与性能上传；业务空闲和visibility不轮询。钱包Map仅为分页游标，历史页结果不复用。任务7真实Chrome六页面65秒／focus、双击防重入与三身份隔离证据保持有效。

当前完整workspace3369 passed／0 failed／186 ignored；实际PG精确数量和迁移／金融／业务门禁有独立记录，忽略不冒充PG通过。前端699、i18n5320、build／security通过；修改监控后4项专项和Prometheus12规则／15场景通过。最新release与正常Dockerfile镜像构建均exit0；三配置离线valid／0warning／无数据目录写，两Compose可解析，真实26→27升级／重启／轮转／admin gzip／旧镜像拒绝／完整备份恢复通过。原有限baseline／old-observation未覆盖，当前oracle逐字段只允许已校验的当次原子USD覆盖和退休pending变化。

百万数据、旧容量矩阵、全仓ignored sweep均SKIPPED_NOT_REQUIRED。没有上线生产，Docker/PG均本地专用夹具；未操作生产数据库、配置或供应商账号。原桥接HTTP403演练已如实记录并改用回环host网络，没有放宽鉴权。

## 结论与后续优化

18项完成，C1–C4及V1–V11具备有效证据；目标和数据库白名单无未解决偏差。V12按授权跳过，V13尚未生产部署。已授权范围内发现的遗漏均修复，未引入新审批、结构、缓存、汇总或容量承诺。

有限8请求夹具中PG读median从19932到37466.5μs，SQLite6400到6323.5μs；这是不同读取/缓存路径的有限观测，不是生产收益或容量结论。后续先用导出日志分辨操作频率、准入等待、SQL、精确归并/排序/序列化与前端耗时，再单独评审优化；新增索引或其他事实结构变更仍须用户审核。现有编译警告可另立代码清理，Transform持久化缺口须独立领域任务，不在本阶段冒充已修复。

## 审查后的独立修复验证

前次自检遗漏了CI两处退役测试目标、记录刷新混用旧分页和FX隐藏挂载卡在loading。三项均已修复并加入可复现回归；当前frontend703、完整actionlint／24个Cargo目标存在性、build／i18n／security和新Docker镜像f164c44c623e通过。完整线上CI未运行；旧后端／迁移及日志导出证据仍有效。当前完成结论以本轮修复后结果为准，详见[审查修复](review-fixes.md)。
