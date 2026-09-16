# Provider 与 API Key 余额查询

Cyder 提供两条相互独立的余额能力：管理员在 Provider 页面手工批量查询外部上游余额；下游调用方用自己的 Cyder API Key 读取本平台已入账的信用账户余额。两者都是只读即时视图，不参与生成路由，也不保存查询结果。

## Provider 外部余额查询

### 配置归属与入口

余额查询配置属于 Provider 根的当前状态，不属于 `ProviderVersion`。修改它仍使用 Provider 的 `expected_revision` CAS 并推进根 revision，但仅修改余额配置不会创建历史 ProviderVersion；同时修改需要追溯的 Provider 字段时，整个更新只创建一个新 Version。

管理员可以在 Provider 编辑页的“余额查询”区域保存配置。保存不访问上游；Provider 列表的“查询余额”按钮才会触发一次完整批次。对应 Manager API 为：

- `GET {base_path}/manager/api/provider/balance-query/options`：返回完整鉴权枚举和冻结币种注册表，不访问上游；
- `PUT {base_path}/manager/api/provider/{id}`：`balance_query_config` 省略表示保留，`null` 表示清除，对象表示完整替换；
- `POST {base_path}/manager/api/provider/balances/query`：请求体必须是 `{}`，目标只能由服务端选择。

Provider 只有同时满足以下条件时才进入批次：Provider 当前启用、根上存在有效配置，并且至少有一个启用且未删除的 Provider Credential。Source 是否存在、是否启用、使用哪个 profile 或代理设置均不参与余额查询。

### 五个配置字段

| 字段 | 规则 |
| --- | --- |
| `url` | 完整 HTTP(S) GET URL，最多 4096 UTF-8 bytes；保留 path/query，拒绝 userinfo、fragment、控制字符和非 HTTP(S) scheme |
| `auth_type` | `BEARER_API_KEY`、`ANTHROPIC_API_KEY`、`GEMINI_API_KEY` 或 `VERTEX_OAUTH` |
| `currency` | 从 options 返回的完整活动 `CurrencyCode` 注册表中选择；这是显示/汇总币种，不从响应或 Source 推断 |
| `use_proxy` | `false` 使用共享直连客户端；`true` 使用启动配置中的全局代理，未配置代理时该 Key 失败 |
| `expression` | 最多 2048 UTF-8 bytes 的受限 Decimal/Rhai 数字表达式 |

Manager options 接口仍返回完整活动币种注册表，后端与 Portable 也继续接受其中的合法代码；当前管理控制台的币种下拉暂时只提供 `CNY` 和 `USD`，前端新建或修改余额配置时同样只接受这两项。

四种鉴权都复用该 Provider 已保存的 Credential，不存在额外的“余额 Key”字段：

| `auth_type` | 请求行为 |
| --- | --- |
| `BEARER_API_KEY` | `Authorization: Bearer <Provider Credential>` |
| `ANTHROPIC_API_KEY` | `x-api-key: <Provider Credential>` |
| `GEMINI_API_KEY` | `x-goog-api-key: <Provider Credential>` |
| `VERTEX_OAUTH` | 将 Credential 作为既有 Vertex service-account JSON，换取并发送 OAuth Bearer token |

只发送所选鉴权所需的头，不叠加 Source header、生成协议 header 或 Request Patch。所有启用 Credential 都会分别查询；同一个上游账户 Secret 若保存多次，会被查询并重复计入 Provider 小计。若某种上游只允许专用管理凭证，而该凭证不适合生成流量，当前合同不会把它隔离成另一类余额专用 Key。

### 表达式

表达式仅允许：

- `num("/JSON/Pointer")`；Pointer 支持数组下标及 JSON Pointer 的 `~0`、`~1` 转义；
- 有限十进制常量、括号、空白、一元正负号和 `+ - * /`；
- 最多 32 个 `num` 调用、32 层表达式深度、256 个运行操作；响应 JSON 最多 64 层。

不允许变量、赋值、属性访问、其他函数、方法、条件、循环、数组/map、模块或脚本语句。选中的 JSON 值可以是 JSON number 或可解析的 decimal string。所有计算使用 checked Decimal；缺失 Pointer、非数值、除零或溢出都会使该 Key 失败，不会替换成零。结果使用普通非指数十进制字符串，去除无意义尾零，零固定为 `"0"`；不会按币种强制保留两位小数。

示例：

```text
num("/balance")
num("/data/total_credits") - num("/data/total_usage")
num("/credit/available") - num("/credit/held")
```

### 执行、并发与错误

每次点击只发起一个非流式批次，所有页面消费者共享同一个在途 Promise。服务端对所有同时进行的批次共享 16 个 Key permit；每个 Key 取得 permit 后有 5 秒绝对 deadline，覆盖凭证重读/解密、Vertex token、请求 header、响应 body 和表达式求值。排队时间不计入该 Key 的 `duration_ms`，也不存在 5 秒 batch timeout，因此大量 Key 时整个批次可以明显超过 5 秒。

请求不自动重试且不跟随 redirect。原始和解码后的响应 body 各自最多 64 KiB；非 2xx、连接失败、超时、不支持的编码、非法/过深 JSON 和表达式失败均只影响对应 Key。关闭/重启要求会取消排队及在途工作。

| 状态/错误 | 含义 |
| --- | --- |
| `SUCCESS` | 所有已选 Key 成功，`balance` 是本批成功结果的精确和 |
| `PARTIAL` | 至少一个成功且至少一个失败，只显示本批成功小计 |
| `FAILED` | 没有成功结果；`balance` 为 `null` |
| `SUM_OVERFLOW` | Key 自身可能成功，但 Provider 合计溢出；Provider `balance` 为 `null` |
| `CREDENTIAL_UNAVAILABLE` | Snapshot 后 Credential 被停用、删除或变得不可读 |
| `PROXY_NOT_CONFIGURED` | 配置要求代理但启动配置没有可用全局代理 |
| `AUTH_FAILED` | 本地鉴权材料无法构造，例如 Vertex credential/token 失败 |
| `TIMEOUT` / `CONNECT_ERROR` | 单 Key deadline 到期或无法连接上游 |
| `UPSTREAM_HTTP_ERROR` | 上游返回非 2xx；仅保留 HTTP status |
| `RESPONSE_TOO_LARGE` / `UNSUPPORTED_ENCODING` | 响应越界或编码不受支持 |
| `INVALID_JSON` / `EXPRESSION_ERROR` | 响应或受限表达式无法得到金额 |
| `CANCELLED` / `INTERNAL_ERROR` | 生命周期取消或内部安全失败 |

结果只包含 Provider/credential ID、备注、既有 prefix/last4 遮罩、金额、时间、耗时和安全错误码；不会返回 Secret、header、URL、表达式、原始 body 或底层客户端错误。

### Provider 页面会话语义

- 未配置或尚未查询的行为空白；零明确显示为 `0 币种`，FAILED 不伪造金额；
- SUCCESS、PARTIAL 和 FAILED 使用不同形状图标，点击/触屏/键盘均可打开逐 Key 明细；
- 再次查询期间保留旧值；完整成功响应一次替换整个批次，绝不把旧 Key 结果补入新小计；
- 整体 HTTP 失败保留旧值和旧完成时间；
- Provider 配置、启用状态或 Credential 新增/备注/启停/删除会使对应 Provider 缓存失效；
- 缓存只在当前 Pinia/浏览器页面进程内，路由往返保留，刷新或登出清空；登出会 abort 请求，迟到响应不能回填新会话；
- 前后端响应都使用 `Cache-Control: no-store`，没有轮询、数据库结果表、localStorage、sessionStorage 或 IndexedDB 缓存。

### 常见上游配置

以下示例以 2026-09-16 的上游官方合同为依据；上游可以独立变更，配置前应重新核对其官方文档。

DeepSeek 官方余额接口是 `GET https://api.deepseek.com/user/balance`，Bearer 响应中的 `balance_infos[*].total_balance` 为 decimal string。若目标币种位于样例的第一个元素，可配置：

```json
{
  "url": "https://api.deepseek.com/user/balance",
  "auth_type": "BEARER_API_KEY",
  "currency": "CNY",
  "use_proxy": false,
  "expression": "num(\"/balance_infos/0/total_balance\")"
}
```

`currency` 必须与选中的数组元素一致；表达式不会按 `currency` 搜索数组。HTTP 2xx 且表达式成功就是该 Key 成功，`is_available` 不作为额外判据。参见 [DeepSeek 查询余额](https://api-docs.deepseek.com/zh-cn/api/get-user-balance/)。

OpenRouter 官方 Credits 接口是 `GET https://openrouter.ai/api/v1/credits`：

```json
{
  "url": "https://openrouter.ai/api/v1/credits",
  "auth_type": "BEARER_API_KEY",
  "currency": "USD",
  "use_proxy": false,
  "expression": "num(\"/data/total_credits\") - num(\"/data/total_usage\")"
}
```

当前官方接口要求 Management Key；普通 Key 可能返回 403。Cyder 仍只查询 Provider 已有的启用 Credential，不新增另一套管理 Key 字段，也不会从 OpenRouter 账户自动发现凭证。参见 [OpenRouter Get remaining credits](https://openrouter.ai/docs/api/api-reference/credits/get-remaining-credits)。

一个 Cyder 实例也可以作为另一个实例的只读余额上游：将完整 URL 配为 `https://gateway.example{base_path}/account/balance`，使用 `BEARER_API_KEY`，把 B 实例发行的下游 API Key 保存为 A 的普通 Provider Credential，并使用 `num("/balance")`。显示币种仍由 A 手工配置，必须与 B 返回账户币种保持一致；Source 不参与这条调用。

## 本平台 API Key 自助余额

下游调用方使用自己的当前 API Key：

```http
GET {base_path}/account/balance
Authorization: Bearer cyder-...
```

该路由独立于 `/openai`、`/responses`、`/anthropic` 和 `/gemini`，不接受账户 ID、另一个 Key ID 或非空 query 参数，也不开放公共 CORS。默认 `base_path` 为 `/ai`。

成功响应直接返回 JSON，不使用 Manager envelope：

```json
{
  "balance": "29.050000000001",
  "balance_number": 29.050000000001,
  "currency": "CNY"
}
```

`balance` 从持久化 `available_amount_picos`（`10^-12`）直接规范化，最多 12 位小数，允许正、零和负值，是精确计算字段。`balance_number` 是同一文本写成的原始 JSON number，只方便不能消费 string 的客户端；IEEE-754 double 解析可能损失精度，不能用它做精确金额计算。`currency` 来自与余额相同的账户快照，仅为 `CNY` 或 `USD`。

| HTTP | `error.code` | 含义 |
| --- | --- | --- |
| 400 | `INVALID_REQUEST` | 带有非空 query 参数 |
| 401 | `INVALID_API_KEY` | Bearer 缺失/畸形，Key 未知、已删除或 credential 已撤销 |
| 403 | `API_KEY_DISABLED` / `API_KEY_EXPIRED` | 当前 Key 停用或过期 |
| 503 | `ACCOUNT_UNAVAILABLE` / `SERVICE_UNAVAILABLE` | 账户/投影缺失，或进程正在关闭/等待 Portable 重启/数据库不可用 |

所有响应都带 `Cache-Control: no-store`，401 另带 `WWW-Authenticate: Bearer`。该读取使用当前 credential hash、Key 生命周期和账户/投影的一条 SQL snapshot；它不经过生成 ACL、RPM、并发或请求/token 配额，不创建 RequestRecord、UsageFact、CostFact、信用流水或 Evidence，也不修改账户。它只显示已经进入持久投影的 available balance，不包含尚未生成或尚未入账的实时费用。

## Portable、升级与回退

Provider 根的五字段配置随 Portable Resource V2 导出/导入；查询结果、错误和查询时间不进入包。旧包缺字段时导入为未配置，未配置 Provider 的既有黄金表示不变；包含新字段的包会被不认识该字段的旧二进制按 `deny_unknown_fields` 拒绝。Apply 仍要求正常重启后生效，Secret 按目标 ID/AAD 和目标 encryption key 重加密。

SQLite/PostgreSQL 增量迁移只给 `provider` 根增加 nullable 配置列并更新已知 Schema 前缀。回退本次 migration 会丢失新增配置，因此回退前必须按既有运维流程备份；它不会回写 ProviderVersion、余额结果、账户、凭证或历史 Evidence。不要让旧二进制打开已经应用新 Schema 的数据库。

更完整的接口结构见 [Manager Provider OpenAPI](openapi/manager-provider.openapi.yaml) 和 [Account Balance OpenAPI](openapi/account-balance.openapi.yaml)；Portable 边界见 [Portable Config V2](portable-config.md)。
