# Provider 与 User 钱包余额查询

Cyder 提供两条独立的只读余额能力：admin/manager 手工批量查询固定支持渠道的上游余额；下游调用方用自己的 Cyder API Key 读取所属 User 已入账钱包。两者不保存查询结果，不参与生成路由。

## Provider 固定策略

Provider 不再有 `balance_query_config`。URL、鉴权和币种由代码中的渠道策略决定，界面没有 URL、表达式、鉴权或币种表单。

| Channel | 固定 GET URL | 币种与响应解析 |
| --- | --- | --- |
| `DEEPSEEK` | `https://api.deepseek.com/user/balance` | CNY；必须恰有一个 `currency=CNY` 的条目，解析其 `total_balance` decimal string |
| `OPENROUTER` | `https://openrouter.ai/api/v1/credits` | USD；精确计算 `data.total_credits - data.total_usage` |
| `SILICONFLOW` | `https://api.siliconflow.cn/v1/user/info` | CNY；要求 `code=20000` 且 `status=true`，读取 `data.totalBalance` decimal string |

这些地址和解析规则描述当前实现，不证明真实供应商凭据、套餐或外部服务可用。其余渠道不进入余额批次；`OPENAI_COMPATIBLE` 即使填写相同 base URL 也不获得品牌策略。不猜测备用端点、不执行表达式、不按生成 base URL 拼接余额路径。

使用同一 Provider 已保存、启用且未删除的 Credential，发送 Bearer 鉴权；没有余额专用 Secret。网络客户端沿用该 Provider 当前渠道配置的 `use_proxy`，开启时要求启动配置中有全局代理。生成 API 策略和 Request Patch 不作用于余额请求。

管理入口为：

- `GET /api/admin/provider/balance-query/options`：返回固定策略，不访问上游。
- `POST /api/admin/provider/balances/query`：请求体必须是 `{}`，由服务端选择未删除、启用、渠道支持且有可用凭据的 Provider。
- Provider 更新不接受旧余额配置；旧字段会被拒绝，不会保存为隐式扩展。

每条启用 Credential 单独查询，重复保存同一上游账户可能重复计入小计。每次执行前重读 Provider 的渠道/状态及 Credential 状态，排队期间失效的凭据不会发送；前端仅接收当前会话的完整响应。

## 并发、结果与错误

所有批次共享 16 个 Credential permit，每条取得 permit 后有 5 秒绝对 deadline，覆盖重读、解密、网络和解析。排队时间不计入 `duration_ms`；没有 5 秒批次总超时。不自动重试、不跟随 redirect；原始和解码 body 分别最多 64 KiB，关闭/重启会取消等待与在途工作。

金额使用 checked Decimal，输出普通十进制字符串；缺字段、错误类型、业务失败或溢出都不替换为零。

| 结果 | 含义 |
| --- | --- |
| `SUCCESS` | 全部选中凭据成功，`balance` 为本批精确合计 |
| `PARTIAL` | 至少一项成功且一项失败，只计本批成功结果 |
| `FAILED` | 无成功金额，`balance=null` |
| `SUM_OVERFLOW` | 单项可能成功，但合计不可表示，Provider `balance=null` |

单项安全错误包括 `CREDENTIAL_UNAVAILABLE`、`PROXY_NOT_CONFIGURED`、`AUTH_FAILED`、`TIMEOUT`、`CONNECT_ERROR`、`UPSTREAM_HTTP_ERROR`、`RESPONSE_TOO_LARGE`、`UNSUPPORTED_ENCODING`、`INVALID_JSON`、`INVALID_RESPONSE`、`UPSTREAM_BUSINESS_ERROR`、`CANCELLED`、`INTERNAL_ERROR`。结果只含 ID、备注、`key_mask`、金额、毫秒时间、耗时和封闭错误，不返回 Secret、原始 body、header 或客户端错误链。

界面区分成功、部分成功与失败，零显示为零，未查询或不支持的行不伪造金额。再次查询时保留旧值；完整响应一次替换批次，不把旧凭据结果补入新合计。配置/凭据变化使相应缓存失效，登出 abort 并隔离迟到响应。缓存仅在 Pinia 页面会话，刷新/登出清空；响应 `no-store`，无轮询或数据库结果表。

## 本平台 User 钱包自助余额

下游调用方使用自己的当前 API Key：

```http
GET /ai/account/balance
Authorization: Bearer cyder-...
```

该路由独立于 `/ai/openai`、`/ai/responses`、`/ai/anthropic` 和 `/ai/gemini`，不接受账户 ID、另一个 Key ID 或非空 query 参数，也不开放公共 CORS；路径固定为 `/ai/account/balance`。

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
| 403 | `API_KEY_DISABLED` / `API_KEY_EXPIRED` | 当前 Key 或所属 User 停用，或 Key 过期 |
| 503 | `ACCOUNT_UNAVAILABLE` / `SERVICE_UNAVAILABLE` | 账户/投影缺失，或进程正在关闭/数据库不可用 |

所有响应都带 `Cache-Control: no-store`，401 另带 `WWW-Authenticate: Bearer`。该读取使用当前 credential hash、Key/User 启用状态、Key 过期状态与 User 钱包投影的持久快照；它不经过生成 ACL 或 User RPM/并发准入，不创建 RequestRecord、UsageFact、CostFact、信用流水或 Evidence，也不修改钱包。它只显示已经入账的 available balance，不包含尚未生成或尚未入账的实时费用。不存在独立的 Key 钱包。

## 升级与恢复

第 28 步退出旧余额配置，不把它转换为另一套用户可编辑策略。Provider 名称位于根，凭据使用 `key_mask` 与独立 revision CAS；改名不制造 Provider 配置版本。完整备份、27 表限定清理、钱包归零、计划停用及正文恢复要求见[一期升级说明](database-refactor-phase1-upgrade.md)。

接口见 [Manager Provider OpenAPI](openapi/manager-provider.openapi.yaml) 与 [Account Balance OpenAPI](openapi/account-balance.openapi.yaml)。Portable Config 当前不可用，不是备份或回退路径。
