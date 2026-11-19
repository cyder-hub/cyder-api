# OpenCode Go 与 Command Code

两者是现有渠道注册中的原生渠道，继续使用 OpenAI、Responses、Anthropic、Gemini 四种 wire。现有 OpenCode Zen 独立保留，不改名、不自动切换地址或配置。当前共有 18 种 Source，使用同一严格配置与能力注册合同。

## 生成与目录

下列路径相对各自 root；生成均使用已保存 API Key 的 `Authorization: Bearer`。

| 渠道 | 默认 root | 已注册生成入口 |
| --- | --- | --- |
| `OPENCODE_GO` | `https://opencode.ai/inference/go` | `/openai/v1/chat/completions`、`/openai/v1/responses`、`/anthropic/v1/messages`、`/google/v1beta/models/{model}:generateContent` 和 `:streamGenerateContent` |
| `COMMAND_CODE` | `https://api.commandcode.ai/provider/v1` | `/chat/completions`、`/responses`、`/messages` |

两者默认生成 API 均为 `chat_completions`。沿用既有渠道级默认/禁用 API 选择：同协议且已启用的入口优先，否则进入所配置默认入口及现有转换；不按模型名称猜测接口。生成策略仍受现有兼容性和约束拒绝，不能据注册接口推断远端模型或套餐一定支持请求。流式、工具、reasoning、多模态、usage 和正式诊断使用各 wire 现有实现。没有模型级 endpoint 配置、重试、fallback 或第五协议。

可保存 `base_url_override` 与 `use_proxy`，override 只替换生成/目录 root。Go 目录是 root + `/v1/models`，需要一个当前启用凭据。Command 目录是 root + `/models`，公开目录匿名读取，不要求预先创建凭据；若显式选凭据则仍验证其当前归属/状态，但不会向公开目录发送 Secret。发现模型后仍需显式选择并导入，目录不代表生成权限。

Command Code 的 Chat 流式思考与 [OpenRouter Chat](openrouter-opencode-zen.md) 使用相同规则。`delta.reasoning_content`、`delta.reasoning` 和 `delta.reasoning_details` 中的 `reasoning.text` 都能提供首 Token 的明文证据。Chat 下游保留上游推理字段。跨协议时，相同的明文只转换一次，互相冲突的文本、签名和加密块会返回转换诊断。

## Go 固定会话

Go 的 `channel_config` 示例（Provider API 使用，不是 startup YAML）：

```json
{
  "channel_type": "OPENCODE_GO",
  "config": {
    "base_url_override": null,
    "use_proxy": false,
    "generation_api_policy": {
      "default_api": "chat_completions",
      "disabled_apis": []
    },
    "options": { "fixed_session_id": "operator-chosen-session" }
  }
}
```

`fixed_session_id` 可省略/null/清空。非空值必须是合法 HTTP header 值、1—256 UTF-8 字节，无控制字符且无首尾空白。设置后，在共享 Request Patch 完成后最终写入 `x-opencode-session`，覆盖下游输入和 Provider/Model Patch 的 SET/REMOVE；普通生成和正式诊断一致。保存/重启后仍使用配置值。清空后回到现有普通 header/Patch 规则，不生成替代随机值、不匹配历史对话。

切换离开 Go 会丢弃其专属选项；切回时重新设置。它不会附加在额度查询或模型目录请求上。供应商没有保证跨对话共用固定值的远端行为；这里验证的是本地最终 header 及配置语义，真实账户接受程度未实测。

## 额度

Go 只用同一已存 Key 查询固定 `https://opencode.ai/zen/go/v1/usage`，独立显示三个窗口。Command 只查询固定 `https://api.commandcode.ai/alpha/billing/credits`，月度/购买/赠送原生 credits 分池，5 小时/周窗口另列。生成 root override 不改变这些来源。查询权限不足显示安全状态，不增加管理 Key、组织探测或消费统计；详见[额度合同](provider-balance-and-usage.md)。

## 证据边界

上游接口参考：[OpenCode API](https://opencode.ai/v2/docs/console/api)、[Go](https://opencode.ai/v2/docs/console/go)、[用量读取源码](https://github.com/anomalyco/opencode/blob/dev/packages/core/src/usage-limits.ts)、[Command Provider](https://commandcode.ai/docs/provider)、[窗口说明](https://commandcode.ai/docs/resources/usage-limits)。Go/Command 的接口配置与本地行为按仓库合同实现；Command alpha 额度还参考供应商仓库[一手请求记录](https://github.com/CommandCodeAI/command-code/issues/1081)，不能推断其远端稳定性。

真实 Router 与本地模拟上游覆盖生成、header、错误、工具/usage、取消、唯一扣款及正式诊断。具体生成单元和拒绝边界见生成的[兼容矩阵](protocol-compatibility.md)。这些测试验证本地合同，不证明供应商账号权限、套餐额度或付费服务的远端可用性。
