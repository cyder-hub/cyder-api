# Portable Config 1.0 运维说明

Portable Config 是单管理员网关之间迁移白名单管理配置的加密导出/导入工具。它不是数据库、Artifact 或整套应用的备份，也不是运行时配置中心；Apply 提交后必须重启当前进程，导入的配置才会被运行时加载。

## 适用范围

Portable Config V1 使用独立、稳定的业务聚合，不镜像当前数据库的表、列、数据库 ID、时间戳、revision、Diesel 类型或 Manager DTO。固定六个模块及其业务资源为：

- Provider Connectivity：Provider、Source、Provider credential 的必要元数据和 Secret；
- Physical Model：Physical Model 及 Source selection；
- Logical Model：单目标 Logical Model；
- Request Patch：Patch variant 与 rule；
- Cost Configuration：Rate Card、Version、price item、time window、model binding 与 Promotion；
- Downstream API Key：符合本说明过滤规则的下游 API Key 认证材料、名称、描述、绝对过期时间和账户币种。

启动配置、Manager 身份与会话材料、ACL、RPM、并发、请求/Token 配额、运行计数、Credit 余额/流水、FX、Request/Usage/Cost/Evidence、Artifact、Metrics、日志和外部 Provider 状态都不在包内。

## V1 文件格式

导出文件扩展名为 `.cyderpc`，使用固定的 V1 Container：固定 Magic、受限的明文 metadata JSON、完整性 Digest 和认证加密的完整 Manifest。metadata 只用于有界的未信任概览；资源 Manifest 才是权威内容。当前格式固定六模块顺序、Resource Schema V1、大小/计数上限、Argon2id KDF 和 XChaCha20-Poly1305 AAD，禁止压缩、bincode、算法协商、未知字段/模块忽略和猜测性版本兼容。

口令在服务端按 NFC 规范化并要求 15—128 个 Unicode code points。上传包上限为 32 MiB，明文 metadata 上限为 64 KiB；解析器先完成长度、结构和尾部 Digest 检查，再允许 KDF 或解密。口令、Secret、完整 URL、Patch 值、verifier、Manifest ID、包 Digest 和数据库/目标 ID 不应写入日志、浏览器持久化、Artifact、Metrics 或其他业务持久化。

V1 Reader 是长期兼容入口：未知未来 Container/Resource Schema/模块版本必须拒绝；R9.9 及后续仍支持导入的版本只能替换当前 translator、snapshot adapter 或 apply adapter，并必须继续通过仓库提交的 R9.4 V1 golden Manifest 与完整 package fixture。当前 Exporter 不能在兼容性测试中现生成历史包作为替代输入。

## 下游 API Key 规则

导出只考虑 active、未删除且在导出时有效的 Key。disabled、deleted、已过期、无效 credential 或 Secret/verifier 不一致的记录被排除，并通过低敏计数说明；ACL、限额、运行计数和 Credit 不导出。

每个导出的 Key 使用严格 credential variant：

- 可在源端解密并通过 SHA-256 校验的 Secret 以 `PLAINTEXT_SECRET` 迁移；目标端用目标实例的 Secret 加密域重新加密，可继续认证和按当前 reveal 能力处理；
- 只能取得认证 verifier 的 Key 以 `SHA256_VERIFIER_V1` 迁移；它可继续按同一 verifier 认证，但不能 reveal，包内只保留受限的 prefix/last4 提示和必要业务字段。

Apply 时重新计算目标域 ID、Secret AAD 和 Provider credential HMAC。目标端已有、未删除且 verifier 相同的 Key 原样跳过，不修改该记录；目标端相同 verifier 的 soft-deleted Key 可重建。新建 Key 默认启用、默认动作 `ALLOW`、RPM/并发/请求配额/Token 配额无限制、ACL 为空，Credit Account 按包内币种创建且余额为零。Apply 时已过期的 Key 不创建，并计入 `skipped_expired`。

## 操作流程

### 导出

1. 确认目标管理员拥有当前 Manager 会话，并准备一次性 Portable Config 口令。
2. 在 Manager 的 Portable Config 页面执行 Export。Export 会再次执行 `secret_governance` 再验证，并在一个数据库 snapshot 中生成一个完整加密包。
3. 只把加密 `.cyderpc` 文件交给受信任的目标管理员；不要把口令和文件放在同一渠道。

Export 不生成明文包、部分模块包或可直接恢复整个应用的备份。下载文件名由服务端安全生成，不使用客户端原始文件名。

### 检查、Preview 与 Apply

1. 在目标实例先确认启动配置和 Manager 身份已经存在，且白名单配置域为空；不能用 Portable Config 覆盖、合并、删除或同步非空目标。
2. 可先执行 Inspect。Inspect 只读取有界 outer container 和 transport Digest，不接受口令、不执行 KDF/解密、不查询业务配置，也不返回业务身份；结果标记为 `UNTRUSTED_METADATA`。
3. 上传同一文件并输入口令执行 Preview。Preview 会重新认证、解密、严格解析引用/依赖/领域不变量、检查目标资格，并返回无状态的低敏计划和 compatibility disposition。安全详情只展示 Provider/Source/credential 的名称、状态、依赖、掩码提示、Model/Logical Model 目标、Patch variant/rule 数、Rate Card/Version 状态与绑定、Promotion 状态/目标和下游 Key 的名称/expiry/认证能力；不会返回 URL、Patch target/value、Secret、verifier digest 或任何实体 ID。Preview 不在服务端保存文件、解密结果、Session 或 Token。
4. 只有在管理员审阅 Preview 后，才提交同一文件、同一口令以及 Preview 返回的 contract version、Manifest ID、package Digest 和 plan fingerprint。Apply 会重新执行完整解析和目标资格检查，不能把 Preview 当作授权凭证。
5. Apply 在 SQLite 的 `BEGIN IMMEDIATE` 或 PostgreSQL 的 `SERIALIZABLE` 单事务中写入完整 graph 和最终收据；成功结果为 `APPLIED_RESTART_REQUIRED`。当前进程不会热加载，也不会由 API 自动重启。

Export、Preview 和 Apply 都需要 `secret_governance` 再验证；Status 不需要该再验证。所有 Manager 响应使用 `Cache-Control: no-store`。路由和字段以 [Manager Portable Config OpenAPI](openapi/manager-portable-config.openapi.yaml) 为准。

### Preview 的 Source credential 映射

V1 可以用 credential_ref 表示 Source 与 Provider credential 的稳定业务关系，但当前数据库/runtime 只支持 Provider credential pool 加 provider_api_key_mode，没有 Source 级 credential 外键。导入时，若该引用指向 Provider 唯一的启用 credential，Preview 会返回 MAPPED disposition，并通过当前 Provider pool 表达同等执行选择；当前 Exporter 不虚构 Source 级绑定。若 Provider 有多个启用 credential、引用的 credential 未启用或无法证明 pool 等价，Preview 返回 typed 1562 PORTABLE_CONFIG_SEMANTIC_UNSUPPORTED，不允许静默丢失 Source pinning。

## 失败恢复与重启

- 错误口令、Digest/metadata/密文篡改、未知版本、引用/领域错误、目标非空、目标竞态和事务 failpoint 都必须在提交前失败或整体回滚；不留下半套 graph、孤立 receipt 或重复导入。
- 目标资格、期望字段或 plan fingerprint 变化时，不自动重试；重新上传同一文件并重新 Preview。SQLite busy/lock conflict 与 PostgreSQL serialization failure 也由管理员重新操作。
- 如果 Apply 已提交但响应丢失，使用同一包和同一期望值重试。精确相同的 receipt 返回已提交的幂等结果，不会再次创建配置；不同包 Digest 或不同 Manifest 会被拒绝。
- 提交成功后当前进程进入 restart-required 隔离：`/health` 仍只表示进程存活，`/ready` fail-closed，四类 Proxy 在认证、pipeline 和 dispatch 前返回 typed 503；Manager 仅保留认证、Portable Config Status/Inspect/Apply 相关操作和静态 UI 所需路径。
- 按部署环境的正常停止/启动流程重启服务；不要从 Manager API、Portable Config 页面或脚本触发进程退出。新进程启动并加载成功后，activation 回到 active，旧的进程级 latch 不持久化。

若需要恢复业务，应先保留失败响应中的稳定错误码和低敏 details，确认目标数据库仍为干净状态，再按原因修正输入或目标环境后重新 Preview。Portable Config 不提供回滚、恢复到旧版本、Merge、Replace、Delete、Sync 或应用级备份恢复语义。

## 备份责任与安全边界

Portable Config 只迁移明确的配置业务聚合。生产备份仍由管理员和基础设施分别负责：数据库用数据库原生备份，Local Artifact 用文件系统能力，S3 Artifact 用对象存储能力；这些介质的时间点一致性和恢复流程不由 Portable Config 保证。Portable Config 文件不能替代上述备份，也不包含启动配置、Manager 身份、下游 ACL/Credit 或运行证据。

上传文件和口令只在当前请求内存中使用，前端不写入 localStorage、sessionStorage、IndexedDB、Cookie 或其他浏览器持久化。完成 Apply、取消、换文件、路由离开或认证状态变化后，前端清理文件引用和口令；页面不显示 Secret、verifier、URL、Patch value、数据库 ID、Manifest ID 或 package Digest。
