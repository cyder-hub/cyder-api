# Portable Config V2 切换与恢复说明

Portable Config 是单管理员网关之间迁移白名单管理配置的加密文件格式。它不备份数据库、Manager 身份、运行证据或 Artifact，也不是运行时配置中心。Apply 提交后当前进程进入 `RESTART_REQUIRED`，必须由部署环境正常重启后才加载导入配置。

## 版本边界

文件扩展名为 `.cyderpc`。当前运维流程只使用 Container V1 中的
Resource V2；版本关系如下：

| 层 | 当前行为 | 生命周期 |
| --- | --- | --- |
| Container V1 | 包装 Resource V2，包含固定 Magic、受限明文 metadata、transport digest、Argon2id 参数和 XChaCha20-Poly1305 密文 | 继续保留；它不是待删除的 Resource V1 |
| Resource V2 | 当前唯一导出格式，也是受支持的当前恢复格式 | 持续写入和读取 |

Resource V1 Reader 已移除，Resource V1 包会在密码学派生与数据库访问前以不支持版本拒绝。这个退出不影响 Container V1；Container 与 Resource 是独立版本层。未知 Container、Resource Schema 或模块版本始终拒绝，不能通过猜测字段或忽略未知模块继续处理。

上传包上限为 32 MiB，明文 metadata 上限为 64 KiB。metadata 只用于有界的未信任概览，解密后的 Manifest 才是权威内容。口令按 NFC 规范化并要求 15—128 个 Unicode code points。解析先完成长度、结构、版本和尾部 digest 检查，再允许执行 KDF 或解密。

## 资源范围

Resource V2 使用固定六模块顺序：

- Provider Connectivity：Provider、Source、Provider Credential 和必要 Secret；
- Physical Model：Physical Model、Source selection、当前 Billing Mode 与 Rate Card 引用；
- Logical Model：单目标 Logical Model；
- Request Patch：Source/Model 归属的 Variant 与有序 Rule；
- Cost Configuration：V2 的 Rate Card、immutable Version、价格 Profile/档位/时段和 Model-only Pricing Adjustment；
- Downstream API Key：符合过滤规则的下游 Key 名称、描述、绝对过期时间、账户币种和认证材料。

启动 YAML、Manager Credential/会话/TOTP、API Key ACL/RPM/并发/请求与 Token 配额、运行计数、Credit 余额/流水、FX、Request/Usage/Cost/Evidence、Artifact、Metrics、日志和外部 Provider 状态都不在包内。

Provider Connectivity 还携带 Provider 根上的可选当前余额查询配置：完整 HTTP(S) GET URL、四类鉴权之一、冻结注册表中的币种代码、是否使用全局代理，以及受限 Decimal/Rhai 表达式。该字段缺失或为 `None` 时不写入 Manifest，因此既有未配置 Resource V2 黄金表示与摘要保持不变，旧包导入后默认为未配置；一旦包中出现该新字段，旧二进制会按 V2 的 `deny_unknown_fields` 边界拒绝，而不会猜测或忽略。配置来自当前 Provider 根并导入目标 Provider 根，不属于 ProviderVersion，也不创建额外版本。余额查询结果、运行错误和上次查询时间永远不进入包。

五字段、鉴权、精确表达式、管理端会话缓存与下游账户接口的完整操作说明见 [Provider 与 API Key 余额查询](provider-balance.md)。

Portable 只迁移 `use_proxy` 选择，不迁移启动 YAML 中的全局代理地址。配置要求代理时，目标部署仍须独立配置全局代理后才能执行余额请求；这不改变 Preview/Apply 的空目标、Secret 或 restart-required 合同。余额配置可能包含带 query 的 URL，因此 Snapshot/Apply 图的 Debug 输出会将其整体隐藏，普通日志和 Receipt 不得输出该字段。

Resource V2 保存当前终态合同。它只导出未删除的当前配置；每张 Rate Card 只保留导出时生效的当前 Version 和最早一个未来 Version，已取消及被取代的历史 Version 不导出。仍被 Model 引用的归档 Rate Card 会随绑定保留。Pricing Adjustment 保留绝对起止时间，已经自然到期的活动不平移或延长。导入为所有 Root/Version/Credential 分配新的本地 ID，并按目标 ID/AAD/当前 encryption key 重新加密 Secret；Provider Credential HMAC 同步重算。

Physical Model 的 public name 在所属 Provider 内唯一，直接请求始终使用 `provider/model` 两段名称；不同 Provider 可以使用相同的 Physical 名。Logical Model 及其公开 Patch 派生名使用独立的单段公共名称目录，因此 Logical 名也可以与某个 Physical 名相同。

## Downstream API Key

导出只考虑 active、未删除且在导出时有效的 Key。disabled、deleted、已过期、无效 credential 或 Secret/verifier 不一致的记录被排除并通过低敏计数报告。Apply 时再次检查绝对过期时间，届时已过期的 Key 计入 `skipped_expired`。

凭据有两种闭合形态：

- `PLAINTEXT_SECRET`：源端可解密且通过摘要校验；目标端在自己的 Secret 域重新加密，可继续认证；
- `SHA256_VERIFIER_V1`：只能迁移 verifier；目标端仍可认证，但 `can_reveal=false`。

目标端存在相同、未删除 verifier 时原样跳过，不改写该 Key。新建 Key 默认启用、默认动作 `ALLOW`、ACL 为空，RPM/并发/请求/Token 配额无限制；同时创建币种匹配、零余额的 Credit Account。Portable 不恢复额度余额或累计用量。

## Inspect、Preview、Apply 与 Export

所有入口都位于头像菜单进入的 Manager `Settings` 页面中“Export and import”区段；旧 `/portable-config` 只重定向到 `/settings#portable-config`，产品没有额外的 Portable CLI。HTTP 合同见 [Manager Portable Config OpenAPI](openapi/manager-portable-config.openapi.yaml)。

1. Inspect 只解析 Container V1 的受限 metadata 和 transport digest，不接受口令、不解密、不查询配置域，结果标记 `UNTRUSTED_METADATA`。
2. Preview 需要当前 Manager Session 的 `secret_governance` 再验证。它解密并严格校验 Resource V2、重建引用图、检查空目标资格，并返回无状态低敏计划、处置原因和 plan fingerprint。服务端不保存文件、口令、解密结果或 Preview Session。
3. Apply 再次要求 `secret_governance`，客户端必须重传同一文件、同一口令以及 Preview 给出的 `preview_contract_version`、Manifest ID、package digest 和 plan fingerprint。服务端重新计算全部内容与目标资格。
4. SQLite 使用 `BEGIN IMMEDIATE`，PostgreSQL 使用 `SERIALIZABLE`，完整 graph 与 typed Receipt 在一个事务中提交。成功结果为 `APPLIED_RESTART_REQUIRED`；同一 Manifest+digest 的丢响应重试返回原结果，不会重复创建。
5. Export 再验证后在一个数据库 snapshot 中生成 Container V1 + Resource V2 的加密包。它不生成 V1、明文包、部分模块包或应用备份。

Inspect/Preview/Apply/Export 响应使用 `Cache-Control: no-store`。前端不把文件、口令、Manifest ID 或 digest 写入 LocalStorage、SessionStorage、IndexedDB 或 Cookie；换文件、取消、Apply 完成、离开页面或认证变化都会清理内存引用。日志、Receipt 和安全计数不得包含 Secret、完整 URL、Patch value、verifier、数据库 ID 或真实资源明细。

## 新空环境切换与恢复验收

下列流程用于当前 V2 新空环境切换。先在同一维护窗口记录旧/新镜像、数据库类型和低敏预期数量；Portable 包、口令、旧镜像、旧 YAML/Secret、旧数据库、Redis 位置和 Artifact 位置都必须保留，且包与口令分开存放。

新目标初始为空，因此切换后不会保留旧库中的 Request/Diagnostic/Usage/Cost Evidence、Quota 累计、Credit 余额与流水、FX、Metrics、Manager 身份/会话、Artifact 元数据或对象。Portable 仅恢复上文白名单中的配置；启动 YAML、Artifact 对象和其他介质必须按各自备份方案处理。不能把“新库为空”理解为已安全删除旧数据。

1. 在旧 Manager 中 Export 当前 Container V1 + Resource V2 包，并用 Inspect 核对 Container/Resource 版本和 transport digest。不要把包、口令或响应中的标识写入普通日志。
2. 正常停止旧实例并等待两阶段 shutdown 完成 drain。保留旧镜像、旧 YAML/Secret、数据库、Redis 和 Local/S3 Artifact 位置，不删除或覆盖。
3. 为新实例选择全新的 data 目录、SQLite 文件或专用 PostgreSQL 数据库，以及新的 Local 根或 MinIO Bucket。新旧实例不能共享或并行写入任一数据库、Redis 状态或 Artifact namespace。
4. 对新 YAML 执行 `cyder-api check config --format human`；有效报告只证明本地配置可启动，不证明数据库、Redis、S3 或 Provider 可达。完整版应先启动依赖并手工建立专用私有 Bucket。
5. 启动新空实例，通过 Web Bootstrap 建立新的 Manager 身份；先确认 Portable 状态为 `NO_IMPORT/CLEAN` 且没有旧 RequestRecord。
6. 在 Portable 页面 Inspect 和 Preview 第 1 步导出的 V2 包，核对六模块低敏计数、核心依赖、Key plan、reset warning 和 `READY_TO_APPLY`。任何意外跳过或依赖变化都应停止切换。
7. Apply 同一文件和口令，核对 `APPLIED_RESTART_REQUIRED`。此时 `/ready` 关闭，四类 Proxy 在认证/派发前返回 typed 503；不要在旧进程内验证导入配置。
8. 使用部署环境正常停止并重新启动新实例。新进程加载成功后核对 activation 为 `ACTIVE`，Provider/Source/Credential/Model/Logical/Patch/Cost/API Key 的聚合计数与依赖一致。
9. 用一条实际恢复的 Downstream API Key 对一个恢复的 `FREE` 模型发起代表请求，确认认证、Source、Provider Credential、模型、Request Evidence 和新 Artifact 写读正确。新 Key 为 enabled/ALLOW、空 ACL、无限配额和零余额；公开流量前应按实际治理要求重新配置。METERED 模型还必须由管理员另行确认 Rate Card、FX 和资金条件。
10. 若验收失败，先正常停止新实例，再以原镜像、原 YAML/Secret、原数据库、原 Redis 和原 Artifact 位置恢复旧实例；确认旧历史和已知 Artifact 仍可读。不要只切换 image tag 后让旧镜像打开新数据库。

实际包、口令、Secret、资源名称和请求内容不得提交到仓库或复制到日志。

实际执行后只记录以下低敏字段；布尔项用 `PASS`/`FAIL`，计数只写聚合数字：

| 类别 | 记录字段 |
| --- | --- |
| 环境 | 执行日期、旧/新二进制版本、源/目标数据库类型、操作者确认 |
| V2 Preview | 六模块聚合计数、Key plan/reset warning、核心依赖一致、无意外跳过 |
| Apply 与重启 | `APPLIED_RESTART_REQUIRED`、新进程 `ACTIVE`、恢复后六类核心资源聚合计数一致 |
| 恢复执行 | 恢复 Key 的 FREE 请求、Source/Provider Credential/Model/Evidence 身份、新 Artifact 写读一致 |
| 退回 | 新实例已停止；原镜像/YAML/Secret/数据库/Redis/Artifact 组合恢复；旧历史和已知 Artifact 可读 |

记录中不写数据库地址、文件路径、Manifest/digest、资源 ID/名称、模型请求内容、金额明细、Secret 或口令。任一 `FAIL` 都保留阶段和稳定错误码，停止把该轮视为验收通过。

## 失败与退回

- Preview 或 Apply 提交前失败：保留稳定错误码和低敏 details，确认新目标仍为空，修正输入或环境后重新 Preview。目标竞态、plan fingerprint 变化、SQLite lock 或 PostgreSQL serialization failure 都不自动重试。
- Apply 已提交但响应丢失：用同一包和同一组 expected 值重试。精确 Receipt 返回幂等结果；同 Manifest 不同 digest 或同 digest 不同 Manifest 冲突。
- Apply 后重启失败：停止新版，保留新目标用于排障。若旧二进制和未修改的旧数据库仍在，可把旧部署配置重新指回旧库后启动旧版本；旧二进制不能读取新 Schema。
- 已删除或覆盖旧数据库：不能声称可恢复旧运行历史、余额、FX、Manager 身份或 Artifact。只能修复新版环境，再从外部 Portable 包重建白名单核心配置，并由其他备份分别恢复其拥有的数据。
- 新版验收失败且要退回：先停止新版并完成 drain，再切回保留的旧二进制+旧数据库组合。不要让两个版本同时写任一数据库或 Artifact namespace。

Portable Config 不提供数据库 rollback、Merge、Replace、Delete、Sync、热加载、自动退出或应用级备份恢复语义。当前操作只使用 Resource V2；承载 Resource V2 的 Container V1 继续保留。

本格式的再验证、Secret、扫描和真实部署验收边界汇总在
[Security hardening and acceptance](security-hardening.md)。

## 备份责任

数据库使用数据库原生备份，Local Artifact 使用文件系统备份，S3 Artifact 使用对象存储能力。Portable Config 不保证这些介质之间的时间点一致性，也不包含启动 YAML、Manager 身份、ACL、Credit、FX 或运行证据。`.cyderpc` 文件和口令应分开保管，并按包含认证材料的敏感备份处理。
