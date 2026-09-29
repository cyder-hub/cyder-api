# DeepSeek、ClinePass 与对话 API 策略

本页描述 Cyder 当前实现和本地验证边界。两个渠道复用 OpenAI、Responses、Anthropic、Gemini 四类 wire；不会增加公开协议、后台任务或请求内重试。远端模型、权限和付费账号需要管理员自行验证。

## 配置和选择

在 Provider 管理中选择 `DEEPSEEK` 或 `CLINEPASS`，添加对应 API Key，再明确配置物理模型的上游名称和允许操作。DeepSeek 不重写官方模型名；ClinePass 使用完整 `cline-pass/...` 标识，不会自动给无前缀模型加上付费产品前缀。平台返回的 `model` 不改变请求已经冻结的模型身份。

| 渠道 | 初始 API root | 生成 API | 请求路径 | 鉴权 |
| --- | --- | --- | --- | --- |
| DeepSeek | `https://api.deepseek.com` | `chat_completions` | `/chat/completions` | Bearer API Key |
| DeepSeek | 同上 | `responses` | `/responses` | Bearer API Key |
| DeepSeek | 同上 | `messages` | `/anthropic/v1/messages` | `x-api-key` |
| ClinePass | `https://api.cline.bot/api/v1` | `chat_completions` | `/chat/completions` | Bearer API Key |

可覆盖 API root，固定的请求路径仍由渠道代码拥有。渠道配置是 Provider 的版本化管理数据；不增加 process YAML 字段、Secret 环境变量或用户 path override。

当前 Provider Config V2 必须包含 `generation_api_policy`。示例：

```json
{
  "base_url_override": null,
  "use_proxy": false,
  "generation_api_policy": {
    "default_api": "chat_completions",
    "disabled_apis": []
  }
}
```

DeepSeek/ClinePass 初始默认是 Chat Completions，OpenAI 初始默认是 Responses，Gemini 初始默认是 GenerateContent。管理员可以在多入口渠道选择默认与禁用生成 API；默认必须启用，禁用项不能重复或属于其他渠道，至少保留一个生成 API。Embedding、Rerank、CountTokens 独立于生成策略。ClinePass 只有一个生成入口，因此其有效策略固定为启用该入口。

执行时先排除禁用、操作不匹配、Patch 不适用和无法表达关键语义的 API，然后按合法同协议 → 实例默认 → 其余入口选择。其余入口先比较语义损失，再用明确的固定优先级决胜。没有合法入口就在派发前拒绝。最终请求校验或远端失败不会导致删参数重发、换 API、换模型或换渠道。

类型切换预览按请求契约保留适用默认和禁用设置，展示清除项、默认重置及冲突；修正冲突后才保存。禁用 API 不删除其 Patch。现有检测始终只向实例有效默认发送一次简单非流式请求，不证明其他 API、流式、工具或图像可用。

## 非流式 ClinePass 包装

2026-09-18 用户提供的响应观察表明，非流式正文由平台包装：

```json
{
  "data": {
    "object": "chat.completion",
    "choices": [{
      "index": 0,
      "finish_reason": "stop",
      "message": {"role": "assistant", "content": "Hello! How can I help you today?"}
    }],
    "usage": {
      "prompt_tokens": 38,
      "completion_tokens": 42,
      "completion_tokens_details": {"reasoning_tokens": 32},
      "total_tokens": 80
    }
  },
  "success": true
}
```

这是说明结构的摘录，非完整 fixture。Cyder 先校验外层 `success` 是布尔 `true`，且 `data` 是有效 completion，再从 `data.choices` 转换内容；独立计量从 `data.usage` 观察。四种下游接收解封后转换的响应。上游原始 Artifact 保留完整包装字节，下游 Artifact 保留实际交付字节。

HTTP 2xx、`success:false`、缺失或非法 `success`、非对象 `data`、畸形 completion 和内层 error 都不能被记为网关成功。已派发失败仍保存真实派发与独立可信用量；没有可信值时保留未知，不能制造零。解封只作用于被冻结为 ClinePass 的非流式响应；用户业务 JSON、其他渠道和 SSE 的 `data` 字段不能被误解封。

ClinePass 流式使用独立的平铺 SSE 合同，不套用此包装。正常 DONE、`finish_reason=error`、错误帧、缺终态 EOF 和取消分别处理。物理 Artifact 捕获完成不等于协议请求成功。

## 已验证的支持与拒绝边界

[生成的兼容矩阵](protocol-compatibility.md)列出四个新增 API × 四下游的 16 个定向单元和对应可执行测试。以下结论来自本地 fixture、真实 Router、mock 上游、Writer、SQLite 和隔离 PostgreSQL 17，未使用真实付费账号。

| 能力 | 当前边界 |
| --- | --- |
| 基础文本、非流式与 SSE | 四个新增 API 到四下游均通过；正常终态只出现一次 |
| 明文思考与两个函数工具 | 两种响应模式均通过；保留工具 ID、序号、arguments 和独立思考，不伪造签名 |
| Anthropic 原生网页搜索 | `web_search_20250305` 请求选择 DeepSeek Messages 同协议入口并原样保留；非流式 `server_tool_use` / `web_search_tool_result` 响应同协议透传，不转换为其他协议的工具语义 |
| 多轮工具历史 | 保留调用与结果引用；Gemini 对象型结果到 DeepSeek Chat/Responses 或 ClinePass Chat 在派发前拒绝，DeepSeek Messages 支持该夹具；此限制不等同于拒绝所有文本工具结果 |
| JSON Schema | 非流式严格 Schema 夹具：DeepSeek Responses/ClinePass Chat 支持，DeepSeek Chat/Messages 派发前拒绝；不静默删掉 strict 或 Schema |
| 图像理解输入 | URL 与 inline/base64 两种形式、两种响应模式均通过；保留图像数。Cyder 不抓取图片，远端模型权限仍需实测 |
| 音频与文档输入 | 此渠道合同派发前拒绝；不转换成普通文本冒充支持 |
| opaque reasoning/history | 仅保留已证明的原生载体；无等价目标表示时拒绝，不冒用其他厂商签名或加密状态 |
| HTTP 错误、EOF、取消 | 保存真实已报告用量、失败终态、精确已知部分结算和完整/部分原始 Artifact；不重试 |
| 用户组模型权限、Key 过期、User RPM/并发、费率与钱包余额 | 当前治理边界保持；准入前拒绝不产生费用与结算，后续拒绝不增加第二次上游调用 |

DeepSeek Beta/FIM、Files、跨请求思考补全或缓存、图片生成、套餐查询与计价、模型远端发现、价格导入和其他 Cline 付费产品不在本次合同中。

DeepSeek 原生 Responses 多轮历史允许原样回传合法的 `reasoning` 输出项，
包括明文 `content`、`summary`、`encrypted_content` 和消息元数据。
[官方兼容说明](https://api-docs.deepseek.com/guides/responses_api/)明确其使用明文
`content`，不支持 `summary`/`encrypted_content` 的语义；不能仅因返回项携带这些字段
就在网关拒绝，也不能宣称其支持 OpenAI 加密推理状态。跨协议转换仍拒绝无法表达的
opaque history。对应回归使用完整原生历史和 mock 上游，不代表真实账号复测。

## 用量、费用与历史

四个新增 API 使用各自的 Usage producer。没有 total 不自动否定独立可信计量；缓存拆分缺证据时保留未知。样本的输出是 42，其中思考 32 已包含在输出内，不能再加成 74 或加到 total 80。DeepSeek 的缓存字段不会被直接套用到 ClinePass 的 producer。

费用使用内部版本化 Rate Card、FX 和 Pricing Adjustment，生成不可变 CostFact、USD 估值和 Credit 结算。平台 `usage.cost`、`gateway_cost`、routing/attempts 或 provider metadata 不决定 Cyder 的费用、实际 API 身份或派发次数；平台内部多个 attempts 也不增加 Cyder 的一次 dispatch。

当前写入为 Config/Rules V2、Evidence V18、CostFact V5、Diagnostic Event V5 / Timeline V3；旧 V17/CostFact V4 财务事实保持可读且不重计价。R10.2 更早的业务基线切换移除了当时更旧的历史读取器；当前记录使用冻结的默认、禁用项、完整候选选择证明及 API 身份，不从现行 Provider 反推。新周期过渡的保留与回退边界见[周期计价操作说明](periodic-pricing.md)；普通 Portable 仍不可用，不导入旧资源包。

## 管理员手动真实账号验证

这些步骤供管理员执行，不是开发通过证据。先在隔离实例配置目标账号、明确可用模型、下游 Key、内部费率与 Credit readiness；使用允许的目标账号，不使用生产事实作为测试夹具。

1. 保存 Provider 策略，运行一次默认检测，核对返回的实际 API；分别启用并选择需要验证的 DeepSeek API。用四个公开下游入口中的目标入口发送一次简短非流式文本请求，记录 Request ID。
2. 在 Record 中检查被冻结的渠道/API、Provider/Model 版本、选择原因、派发次数、响应状态。ClinePass 上游正文应有包装，下游正文应为解封后的对应协议响应；响应内容及 usage 来自 `data`。
3. 用同一合法输入开启流式，观察内容及唯一正常终态；ClinePass 应按平铺 SSE 处理。核对实际返回的 token 与 UsageFact，缺失字段应显示未知。
4. 按模型权限发送明文思考及两个函数调用，再携带原调用 ID 和结果完成下一轮。按矩阵选择适用的 Schema 测试，检查业务字段保持及不支持入口的派发前拒绝。
5. 使用自己控制的可访问图片 URL 和 inline 图片分别验证图像理解，检查最终上游请求及图像输入计数；不要把本地 URL/base64 转换通过当作远端识图权限通过。
6. 在 Cost/Record 中核对内部 Rate Card/FX 版本、原币种费用、USD/账户结算，以及四个 Artifact 的捕获状态、原始字节与摘要。费用与平台报价值不同并不自动表示 Cyder 计价错误，应依据内部费率逐项核算。
7. 修改默认或禁用项后发送新请求，核对新请求按新策略执行，而原 Request ID 的历史仍显示旧冻结身份。恢复预期配置后结束验证；不触发自动重发或外部通知。

真实账号、模型支持、远端限额/套餐及外部 S3 结果须由管理员另外记录。当前开发验收没有这些结果，也不声明其可达性或凭据有效性。
