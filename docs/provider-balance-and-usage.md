# 渠道余额与用量

admin 和固定 manager 可手动查询上游快照；它与[本平台 User 钱包余额](provider-balance.md)独立，不参与准入、计价、扣款或渠道停用。

## Provider 固定额度策略

Provider 不接受 `balance_query_config`。策略由渠道代码固定；界面不提供额度专用 URL、鉴权、币种或表达式。

| Channel | 固定 GET / 流程 | 当前事实 |
| --- | --- | --- |
| `DEEPSEEK` | `https://api.deepseek.com/user/balance` | 各合法币种账户余额及赠送/充值分类，不跨币种求和 |
| `OPENROUTER` | `https://openrouter.ai/api/v1/key` → `https://openrouter.ai/api/v1/credits` | 独立展示当前 Key 的 USD 预算和账户 USD 余额；余额精确计算为total_credits−total_usage，Key未设上限不代表账户资金无限 |
| `CLINEPASS` | `https://api.cline.bot/api/v1/users/me` → 同账号钱包；独立 Pass 窗口 | 原生 Cline credits（钱包原始值精确除以 10,000）及 5 小时/周/月剩余比例 |
| `NEW_API` | 保存的部署根地址 + `api/usage/token/` | 原生 Key quota；独立账户 quota，绝不换算成货币 |
| `OPENCODE_GO` | `https://opencode.ai/zen/go/v1/usage` | 5 小时/周/月窗口剩余；精确 EntitlementError 表示未订阅 |
| `COMMAND_CODE` | `https://api.commandcode.ai/alpha/billing/credits` | 月度/购买/赠送原生点数独立池，以及启用的窗口剩余 |
| `OLLAMA_CLOUD` | `https://ollama.com/api/balance` | `included.balance_usd` 套餐余额和 `purchased.balance_usd` 购买余额，各自为 ACCOUNT/MONEY/USD |

Ollama Cloud 的两池分别显示并保留已知零。缺值按未知处理，非法值按分项失败处理，另一项可用时仍显示。两个池不合计，归属不明的不同 Key 独立展示。同一 Key 的别名按既有 HMAC 规则分别在各池去重。生成地址覆盖只作用于生成和目录。余额请求使用启用且已保存的 Bearer Key 和 Provider 的代理配置。旧 `session`、`weekly` 和套餐上限不产生指标。见 [Ollama 余额接口](https://docs.ollama.com/api/balance)。

OpenRouter 的 Key 预算与账户余额不同。[官方账户余额文档](https://openrouter.ai/docs/api/api-reference/credits/get-remaining-credits)仍标注Management Key要求，但2026-11-03用户实测现有Key可返回total_credits和total_usage。当前实现使用已保存的同一Key分别尝试两个只读接口，以各项实际响应判断可用性，不按Key类型预先拒绝、不新增管理Key配置，也不由余额读取成功反推Key类型。任一接口失败只使该分项失败，另一项成功事实仍保留。账户接口没有归属ID，不同Key的相同余额不会被猜测为同账户或直接加总；同密钥别名仍按现有HMAC证明去重。Key预算无限仅指该Key未设预算上限。

上述是实现合同及合成测试依据，不证明真实账号权限、套餐或供应商外部服务可用。硅基流动额度接口已退出；其正常渠道、模型和凭据继续保留。兼容渠道不会因 URL 相同而获得品牌策略。除 New API 的部署根外，生成地址 override 不改变额度端点。

管理入口 `POST /api/admin/provider/balances/query` 支持 `{}` / `{"provider_id":null}` 全量和 `{"provider_id":123}` 定向。仅 admin/manager 的 ProviderManagement 权限可用，保留浏览器同源检查。非法/未知字段 400；定向对象不存在或已删除 404；停用、无启用凭据、不支持渠道返回 HTTP 200 中一个 FAILED Item（keys 为空）；进程开始关闭后 503。

只使用当前 Provider 已保存、启用、未删除的凭据。查询遵循当前 `use_proxy`，不受生成 Patch、Go 固定生成 session 或其他生成头影响。每个 HTTP 步骤前重读配置/凭据身份，发布前再次核对整份快照。查询不写请求事实、消费统计、Evidence、钱包或财务流水。

## 并发、归并与展示

所有范围共享 16 个 flow permit。每个完整流程取得 permit 后使用一个 5 秒绝对 deadline（含 Cline 多步骤）；排队时间不计入执行耗时。不自动重试或跟随重定向；每个响应原始/解码 body 各最多 64 KiB；进程关闭会取消排队与在途工作。

新 DTO 为 `keys[].metrics[]` 和可追溯到凭证 ID 的 `groups[]`，移除旧单金额合同。MONEY、POINTS、WINDOW 各自携带事实；每个指标具有 ACCOUNT/KEY/SUBSCRIPTION scope 和 AVAILABLE/UNLIMITED/NOT_SUBSCRIBED/UNKNOWN/FAILED state。零是已知事实，缺字段不会变成零。合法已知比例即使重置时间缺失或非法仍保留，非法重置另附安全错误。

归并仅在同 Provider、同上游根、同已证明归属/池/单位下去重；相同密钥别名共用流程，归属不明的不同密钥保留独立组。只有证明独立、同币种账户钱包才可求和。点数池、Key 预算、窗口和不同币种均不相加。溢出保留原始分项并标部分失败，不伪造总额。

金额使用精确 decimal 字符串（最多 28 位小数），显示三位小数；点数保留全部有效小数和大整数。只把已验证 0—100 的窗口百分比转成 CSS 宽度。界面只映射封闭错误码，不显示上游 body、Secret、header 或任意错误消息。

Pinia 仅在当前登录会话内缓存。全量/定向分范围单飞，按请求开始序号和配置 epoch 拒绝旧响应。整份失败保留上次成功快照及原时间，另记最新失败状态；部分成功整份替换，绝不拼回旧失败指标。配置/凭据变化失效相应缓存；登出/换身份全部取消并清空。诊断完成或跨过重置时刻只更新本地状态，不自动查询。列表、详情页和弹窗均不显示“旧快照 · 手动查询以更新”文字；快照时间和实际失败原因仍在明细中保留。支持查询的渠道在列表打开额度明细 Dialog。不支持策略的渠道在桌面、移动列表及详情中仅显示不可点击的 `/`，详情不提供查询或 Key 明细操作。刷新页面清空缓存；响应 no-store，无自动额度轮询、数据库缓存或消费统计。

首次额度查询发生网络或HTTP失败时，即使没有成功快照，详情页及列表弹窗也显示封闭的安全错误，不退回“未查询”，不生成快照时间或额度零值。已经由FAILED结果自身说明的分项/整体错误不在外层重复显示；有成功快照时仍保留其原始值和时间，同时显示最新失败原因。

渠道列表只展示额度摘要，不显示“x组额度”。已知账户余额直接显示币种及金额，独立Key预算放在展开明细；账户余额不可读时仍保留可读的Key预算。点数显示对应池及精确剩余值，省略重复单位；为0的点数分项不显示，`0.000`和`-0.000`同样处理，微小非零点数保持原始精度。此筛选仅作用于列表，详情页与列表弹窗仍保留零点数；零金额和0%窗口不隐藏。每个周期的名称、剩余比例和进度条同一行，窄屏收束名称，比例保持可读；重置说明、余额构成及凭证来源仍放在展开明细。

展开明细在详情页与弹窗中复用同一视图：每份已归并额度仅展示一次，按相同凭证来源集合组织，始终保留备注和脱敏Key；不按相同金额猜测同一账户。明细保留列表摘要之外的信息，包括余额的赠送/充值构成、独立Key预算（含无上限）、各点数池、各周期的剩余与状态，以及重置时间和必要失败原因。零、负余额、未知、未订阅和失败保持可区分；点数精度不变。

不再同时重复groups与keys中的相同指标；不展示内部ID、归并术语、成功计数、逐Key时间/耗时或重复范围标签。每个视图只显示一次快照时间；WINDOW分别显示有效绝对重置时间、未提供或时间非法，后两者不影响已知比例。失败原因就近展示在对应指标下，凭证/整体层级不再复述同一原因；重置时间非法使用具体说明替代泛化响应错误。查询失败仍保留既有快照及实际失败原因，移除重复的旧快照文字提示。弹窗只保留内建关闭入口，辅助描述仅供无障碍读取。原始DTO事实不变。

## 详情与操作入口

`/app/admin/provider/{id}` 是只读长页面，依次包含基础信息、余额与用量、模型、凭证、Request Patch。五个固定锚点是 `#base`、`#allowance`、`#models`、`#credentials`、`#request-patch`。额度明细已在页面内完整展示，支持的渠道仅保留手动查询按钮，不再设置额外“查看明细”按钮或额度弹窗；渠道列表仍可打开额度明细弹窗。仅模型按现有每页 50 条分页；凭证与 Patch 保留完整列表。进入详情、展开规则、切页或锚点均不查询额度、不读取 Key 原文。

模型区的渠道能力只展示当前可执行项，过滤停用能力并省略重复的“启用”后缀，与模型列表和渠道编辑页保持一致；模型本身的启停状态仍单独显示。

列表名称/查看、运行状态及审计资源链接进入详情。凭证和 Patch 审计分别定位 owner 的固定 section；失效或当前身份无权限时没有链接。支持查询的余额摘要打开额度明细 Dialog，不改变 URL。详情编辑携带固定 `from=detail`，编辑返回同一 Provider 详情；直接进入旧 edit 地址则返回列表。保存后仍留编辑，来源参数不接受任意返回 URL。

模型/凭证的单项、批量和高级测试复用现有正式诊断。批量使用全部已保存目标，模型分页不缩小执行集合。先由 admin 选择当前消费 Key，再经 PREVIEW/PREPARE/真实执行；User 治理、请求证据、费用与钱包扣款照常生效。费用和 Token 留在诊断结果中，不成为上游额度。诊断结束仅将相应快照标旧。

## 来源、限制与验证

2026-11-02 核对：[DeepSeek](https://api-docs.deepseek.com/api/get-user-balance/)、[OpenRouter 当前 Key](https://openrouter.ai/docs/api/api-reference/api-keys/get-current-api-key)、[Cline SDK](https://github.com/cline/cline/blob/main/sdk/packages/core/src/account/cline-account-service.ts)、[Cline 点数格式](https://github.com/cline/cline/blob/main/apps/vscode/webview-ui/src/utils/format.ts)、[New API Token 源码](https://github.com/QuantumNous/new-api/blob/main/controller/token.go)、[OpenCode 用量读取](https://github.com/anomalyco/opencode/blob/dev/packages/core/src/usage-limits.ts)。Cline Pass 和 Command alpha 返回形状还参考供应商仓库的[一手调用记录](https://github.com/cline/cline/issues/13707)、[Command 记录](https://github.com/CommandCodeAI/command-code/issues/1081)，不将这些记录描述为稳定正式 schema。

测试覆盖精确十进制、按身份归并、七种策略的传输、超时/取消/配置变更、同源和角色、旧快照保留及移动端。固定官方 host 的浏览器展示通过 CDP 注入管理响应，服务层用回环上游验证请求目标和鉴权。Ollama Cloud 真实账号的权限、余额和付费调用未实测。百万级验证按用户要求 SKIPPED_NOT_REQUIRED。

见 [Manager Provider OpenAPI](openapi/manager-provider.openapi.yaml)、[Ollama Cloud](ollama-cloud.md)、[OpenCode Go 与 Command Code](opencode-go-command-code.md) 和[部署说明](deployment.md)。
