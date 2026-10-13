# Portable Config 开发期不可用

R10 渠道开发期间，普通可移植配置导入与导出暂时关闭，正式产品合同将在 R10.10 重建。
当前不读取或写入 Container/Resource 包，也不提供旧 Resource V2 暂态导入器、永久功能开关或 Portable CLI。

## 当前 HTTP 与界面边界

五条原路径仍经过普通 Manager access 认证；未认证请求仍返回 Manager 认证错误。
认证成功后统一返回 HTTP `503`、`Cache-Control: no-store`，JSON 包含
`code: 1563`、`symbol: PORTABLE_CONFIG_UNAVAILABLE` 和开发期不可用说明。
这不是可重试的包解析失败，不返回 `Retry-After`。

| 方法 | 路径（默认 base path） |
| --- | --- |
| GET | `/api/admin/portable-config/status` |
| POST | `/api/admin/portable-config/inspect` |
| POST | `/api/admin/portable-config/export` |
| POST | `/api/admin/portable-config/import/preview` |
| POST | `/api/admin/portable-config/import/apply` |

处理器在读包、读密码、包 KDF、解密及写库之前拒绝，不提供旧业务 DTO 或结果状态。
不要求 Secret governance 密码再验证，因为根本不执行配置或 Secret 操作。
完整当前合同见 [Manager Portable Config OpenAPI](openapi/manager-portable-config.openapi.yaml)。

Manager Settings 保留一段不可用说明和禁用的导入/导出按钮，没有文件或密码输入、Preview、Apply 或下载入口。
旧前端深链接 `/portable-config` 仍转到认证后的 `/settings#portable-config`，不会恢复旧页面。

## 与其他领域的隔离

Portable 专属 Domain/Database/admin 服务、Reader/Writer/Apply graph 与 process-local restart latch 已撤除。
普通 Manager 认证、共享密码算法及 Secret 加密/轮换、Provider 与 API Key 余额查询、Proxy、readiness、
Evidence/Artifact 和固定生命周期监督继续使用各自所有者，不依赖 Portable 运行状态。

R10.2 不读取旧数据库 receipt 或旧业务 SQL，也不能用 Portable 路径启用导入。
唯一的冻结源输入属于 feature-gated 认证搬迁夹具，只复制允许的 Manager 认证和 active API Key 材料；它不是 Portable 产品，也不恢复旧业务图。

## 数据保留责任

不要因为普通 Portable 关闭而删除旧数据库、YAML/Secret、Redis 或 Artifact 空间。
数据库和 Local/S3 对象仍需按其原生备份能力保留；本产品不承诺这些介质间的统一时间点。
旧配置包如需保留，应按可能包含认证材料的敏感文件处理；当前不能上传或导入它们。
生产切换由管理员自行进行，开发期自动化验证不访问生产数据或真实供应商账号。

## 性能日志导出

设置页的性能日志下载是独立的 admin-only 观测入口，不是 Portable Config 包，也不恢复这些停用接口。其来源位于已有数据目录挂载内，限制、保留及丢失说明见[性能日志](performance-logs.md)。
