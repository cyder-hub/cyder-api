# User 钱包余额与渠道快照

上游渠道余额与用量的六类策略、精确单位、归并、管理 API 和只读详情见[渠道余额与用量](provider-balance-and-usage.md)。它与下述当前 User 的已入账钱包独立。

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
