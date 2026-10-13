# 任务15：双库第27步迁移（已完成）

只新增批准 up.sql：29表、各9摘要触发器、PG9函数、3非唯一索引；无 CASCADE、IF EXISTS、保留表重建或事实重写。52历史 up.sql hash未变。当前Schema85表／最大28列，所有保留 typed columns与原 inventory逐列／类型相同；source_*冻结Schema原样、均不超过32列，64-column-tables已移除。

正常startup外层事务只应用step26原SQL后step27，不扫描／初始化马上丢弃的旧派生行；历史26测试边界仍真实初始化，不伪造marker。最终catalog验证仅85表原列数、3索引及退休PG函数缺席，不访问摘要。普通重启再验证最终catalog。

SQLite bootstrap5 passed／1 ignored（2.29s），覆盖空库、全部16—26历史前缀、当前27重启、3种索引同名异定义实际DDL失败并回滚29表／9触发器／marker；修复冲突后正常升级。指定PG同组1 passed（18.46s），同样覆盖全部前缀、3种冲突回滚114表和9函数。生产check在无64Feature下0 errors／243 warnings。

有限真实V19/V20金融fixture26→27：SQLite1 passed（1.51s）、PG1 passed（19.52s）。每一保留表全列／排序行在同次升级前后完全相同；85表最大28列；原保留PK/FK/CHECK/UNIQUE/default/trigger/index catalog完全相同（只排除批准新3索引），金融快照相同。升级和重启探针旧marker／moneyState／summary source读取均0。sqlite.json／postgres17.json保存85表逐表SHA256／列数／行数与catalog金融hash，不输出Secret内容。

数据库完整默认门禁、受影响服务集成及release构建已闭合。百万及旧容量矩阵 SKIPPED_NOT_REQUIRED；未上线生产。

完整DB首轮停在lib：165 passed／1 failed／16 ignored（42.74s）。旧unregistered-startup测试要求保留无关自建表，本项并未授权删除此类对象；最终校验调整为检查85个批准业务表原列数且29退休表缺席，不把无关表当成业务表或改写它。旧测试对应marker更新27及最新两版本；重新跑完整默认门禁。两库JSON各85表，其中56表有行／263行，全列digest升级前后相同；数据规模有限，不代表容量证据。

最终release／完整DB重建一度因本地/home磁盘满而中断（ENOSPC），不作通过。仅清理target/debug/incremental中30分钟前的172个过期编译目录，空间恢复至144GiB；没有改源码／数据库／证据。升级后12-task真实runtime1 passed／1 ignored（99.81s）；管理HTTP第二项仍含旧DELETE29表准备，已替换为实际85表及29表缺席断言，保留真实所有权／敏感审计完成屏障／金融和全表只读摘要，再独立运行。

空间恢复后的真实管理／个人HTTP 3 passed（2 suites，84.08s）、release0 errors／243 warnings通过。迁移catalog追加保留PG函数的完整定义对照（仅排除批准9函数）；专项重跑SQLite1 passed（1.56s）、PG1 passed（5.10s），JSON已更新。完整DB执行至旧审计目标时13失败均为共用marker数量26旧断言；已将相关正常启动测试／夹具更新27及最新版本，并以批准29表精确白名单替换原笼统statistics_跳过，保留失败回滚全表对照与成功升级全部非退休表对照；全门禁继续，不算已通过。

正常27的测试边界不再提供退休epoch（0表示无此机制）；冻结16—26仍保留原epoch。个人console升级旧“派生表为空”SQL改为对应表缺席，当前Version与重启记录27，保留Group不自动授予与历史金融断言。纯历史epoch helper为test-support，不改变operations_definition中的固定质量定义版本。

完整DB已执行30 suites：262 passed／1 failed／89 ignored；失败是前一轮已编译的user_console_migration旧“清空派生表”读取，源码已在运行期间修正为表缺席与当前无epoch。正在以最新源码重跑完整默认门禁并收集所有目标；前面通过不会被冒充为整包通过。

完整DB全目标46 suites：313 passed／2 failed／139 ignored，最后2失败为Source frozen snapshot 的5个退休统计键、V20 terminal 的marker断言。原snapshot.json不修改，事实／金融／身份／定价／USD基线按原值保持，只排除明确5个退休统计键；V20改断言同事务两类真实USD。修正专项3 passed／3 ignored（1.88s），最后完整默认门禁再运行，暂不标完成。

## 最终独立验收

最新完整数据库默认门禁：**315 passed／0 failed／139 ignored**，46个结果集（含0项doc-test），进程exit0。ignored不作为PG证据；明确选择的PG全前缀／冲突／重启1 passed（18.46s）、PG真实金融26→27全表／函数保留1 passed（5.10s）。SQLite两类专项均通过，最新真实保留1 passed（1.56s）。完整门禁内历史Source金融／USD冻结基线、V20终态事实／归属／幂等保持；原snapshot.json和52个迁移SQL未改写。

升级后的12-task runtime1 passed／1 ignored（99.81s）；真实管理／个人HTTP3 passed（84.08s）；最新release0 errors／243 warnings、fmt／diff check通过，resolved Diesel features包含32且不含64-column-tables。源码当前Schema85表最大28列、保留字段逐列同基线；frozen source_*不变。

本项没有修改任何保留表或历史业务事实；正常升级外层事务和失败回滚维持。最终校验允许既有无关对象，检查85个业务表和29表退休，不删除非产品数据。C3闭合，顺序进入C4任务16；尚未生产部署。
