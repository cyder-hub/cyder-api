# Ollama Cloud

Ollama Cloud 渠道支持对话生成、公开模型目录和手动查询上游余额。admin 和 manager 可配置信息、导入模型和查询余额。普通用户使用自己的 Cyder Key，通过当前 Group 授权调用模型。自建 Ollama 的配置见 [OpenAI 兼容接入](ollama-openai-compatible.md)。

## 连接与导入

1. 新建 Provider，渠道选择 **Ollama Cloud**（`OLLAMA_CLOUD`），保存 Ollama Cloud API Key 为上游凭据。
2. API 根地址默认 `https://ollama.com/v1`。使用转发服务时，在覆盖地址中填写完整 API 根和反代前缀。Cyder 在根地址后拼接操作路径。按实际部署设置 `use_proxy`。
3. 在渠道的模型页打开目录并点击读取。公开目录执行匿名 `GET {root}/models`，将合法的 `data[].id` 列为候选。检查并勾选后显式导入，也可手工添加。上游 ID 原样保存，例如 `gemma4:31b` 或 `deepseek-v4-pro:0813`，保留冒号和标签。
4. 按现有 Group 规则授权物理或 Logical Model。确认有效 USD/CNY 事实，再用获准用户的 Key 发起测试请求。

目录包含供应商返回的全部合法候选，包括决策模型。模型的具体端点、工具、推理和视觉能力以实际调用为准。公开目录可读也无法证明保存的 Key 或套餐允许生成。导入默认开启对话，按 `COST_ONLY` 保存，无费率卡。输入、缓存输入、输出和分时价格按现有费率卡与日历维护，缺价为 Unknown。见 [公开目录](https://ollama.com/v1/models)、[模型维护](model-management.md)、[定价](periodic-pricing.md) 和 [Ollama 价格](https://ollama.com/pricing)。

## 对话

| 上游 API | 固定目标 | 鉴权 |
| --- | --- | --- |
| Chat Completions（默认） | `POST {root}/chat/completions` | Bearer |
| Responses | `POST {root}/responses` | Bearer |
| Anthropic Messages | `POST {root}/messages` | Bearer 和 `anthropic-version: 2023-06-01` |

这里的 Bearer 使用上游 Provider 凭据。下游调用者仍通过现有 OpenAI、Responses、Anthropic 或 Gemini 入口发送自己的 Cyder Key，例如 `/ai/openai/chat/completions`、`/ai/openai/responses` 和 `/ai/anthropic/messages`。现有生成策略选择并冻结一个已启用的上游 API，单次请求派发一次。三个目标均支持流式和非流式。使用 Gemini 下游时，Cyder 转换到选定的上游 API。见 [Cyder 协议矩阵](protocol-compatibility.md)、[Ollama OpenAI 兼容](https://docs.ollama.com/api/openai-compatibility) 和 [Ollama Anthropic 兼容](https://docs.ollama.com/api/anthropic-compatibility)。

Responses 使用完整历史和 `store:false`。普通函数由客户端执行，下一次请求提交函数结果。JSON 模式和普通函数的参数 schema 可用。JSON Schema 约束输出、强制工具选择、托管工具与 custom/freeform 回放会被拒绝。Chat 和 Messages 的远程图片 URL 也会被拒绝，读图请使用对应协议的内联 Base64 格式，并选择可读图的模型。独立生图、改图、Embedding、Rerank、Token Count 和音频操作不属于此渠道合同。见 [Ollama 结构化输出说明](https://docs.ollama.com/capabilities/structured-outputs)。

发生错误时，在请求记录中核对所选 API、物理及公开模型身份、状态和保存的用量。断流、取消和上游错误各自保留失败或取消终态。用量按对应协议采集，已知零和缺失字段分别保存。admin 和 manager 可用自己的管理会话对已保存目标执行正式诊断，核对实际用量和适用成本。诊断不扣个人钱包。见 [正式诊断](model-diagnostics.md)。

## 查询余额

在渠道列表或详情手动查询。Cyder 以当前启用的已保存 Key 向固定的 `GET https://ollama.com/api/balance` 发送 Bearer 请求，并沿用 Provider 的代理设置。生成地址覆盖只作用于生成和目录。

| 界面标签 | 上游字段 |
| --- | --- |
| 套餐余额 | `included.balance_usd` |
| 购买余额 | `purchased.balance_usd` |

两池分别显示 USD，金额为零时显示已知零。缺字段标为未知，非法值标为失败并保留另一池的合法金额。未证明归属的不同 Key 有独立结果。同一密钥的别名去重。401 表示鉴权失败，403 表示缺少查询权限，429 表示限流，可稍后手动刷新。响应超时、非法响应或查询期间凭据失效时，界面显示对应安全状态。查询只读取上游快照，用户钱包、请求定价和统计仍取各自的保存事实。见 [上游额度策略](provider-balance-and-usage.md) 和 [Ollama 余额接口](https://docs.ollama.com/api/balance)。

## 验证与真实账户核验

本地回环和浏览器夹具覆盖四种下游、三种上游 API、流式与非流式共 24 个组合，以及请求拒绝、计费、目录导入和两池展示。真实账户的生成、用量和余额尚未实测。

持有获准测试的真实账户时，通过 Cyder 以 `gpt-oss:20b` 为文本例，逐一验证三个目标的普通响应、SSE 终态用量及一次普通函数往返。以 `gemma4:31b` 为读图例，发送小型内联图像。模型下线时，记下当次目录和实际替代 ID。最后手动查两池，记录测试日期、模型、入口、状态和用量字段，记录中省略凭据、业务正文和余额明文。
