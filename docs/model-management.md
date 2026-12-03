# 模型维护与价格试算

本说明面向唯一 admin 和固定 manager。两者均可维护渠道及上游凭据、物理/Logical 模型、Request Patch 的普通维护、重新启用、Explain 和 Registry、价格、用户组和成员关联，也可发现或导入模型、有限批量维护、价格试算、查询渠道余额和运行正式诊断。上游凭据明文查看需要本人 `secret_governance` 二次验证。用户账号、他人钱包、计划、限额、Key 和全局 Key 数量策略仅限 admin 管理。见[固定权限矩阵](user-foundation.md#fixed-browser-identities-and-permissions)。普通 User 在 `/app/account/models` 查看当前可见模型和[接入示例](connection-examples.md)，在本人记录中查看普通请求的实际钱包扣款。

## 调用名与授权

物理模型调用名为 `provider_key/public_name`，转发使用独立的 `upstream_model_name`。新建时单个名称输入同步两者；开启自定义调用名后分别填写，trim 后必须非空且不同。公开名最多 255 个字符，上游名最多 1024 个字符，控制字符非法。取消自定义会恢复相同名称。改名立即影响当前目录和新调用，历史记录保留冻结身份。

Logical Model 是单目标快捷别名，沿用当前目标的价格和场景配置。其自身必须获得显式或有效组默认 ALLOW；目标的静默拒绝可以透传，Provider 或物理模型的显式 DENY 仍然阻止调用。Logical 停用或显式 DENY 同样阻止调用。物理授权不会反向授权 Logical，Logical 授权也不会开放物理直连、其他别名或独立图片工具。改绑只影响新请求；已经派发的请求和历史钱包证据保持原目标。

组默认 ALLOW 会让新建模型立即被已有授权用户看到并调用。维护前检查组规则、模型启用与允许直连开关。详见 [User 与模型授权](user-console.md) 和 [Logical API](openapi/manager-logical-model.openapi.yaml)。

## 从已保存渠道读取模型

1. 保存 Provider 及其凭据，再在渠道编辑页打开读取模型弹窗。读取使用已保存配置；未保存的渠道、URL 或 Secret 编辑不参与请求。
2. 需要认证的目录选择一条启用且兼容的已保存凭据，只有一条时自动选中。ClinePass 使用所选凭据作为读取上下文。Command Code 和 Ollama Cloud 的公开目录可匿名读取，若 API 调用显式传入凭据 ID，仍检查其归属、类型及状态。三者的公开目录请求均不发送 Secret。
3. 等待完整读取，再搜索、勾选条目并添加。初始不选中任何条目；本页选择有明确范围，每批最多 100 个，超过上限不会默默截取。部分读取会展示失败原因及已取得条目，但不能勾选添加，需手动重新读取。

固定适配覆盖 19 种 Source 中的 18 种。

| Channel | 固定名单路径（相对已解析根） | 名称与认证 |
| --- | --- | --- |
| OpenAI、OpenAI Compatible、Responses Compatible、DeepSeek、SiliconFlow、OpenRouter、OpenCode Zen、xAI | API root + `/models` | Bearer；`data[].id` |
| Anthropic、Anthropic Compatible | API root + `/models` | `x-api-key` 与固定 Anthropic 版本；游标分页 |
| Gemini、Gemini Compatible | API root + `/models` | `x-goog-api-key`；分页；只移除资源名首个 `models/` 前缀 |
| CLIProxyAPI、New API | deployment root + `/v1/models` | Bearer；`data[].id` |
| OpenCode Go | API root + `/v1/models` | Bearer；`data[].id` |
| Command Code | API root + `/models` | 公开目录，读取模型 ID；匿名；显式所选凭据仅提供读取上下文 |
| Ollama Cloud | API root + `/models` | 公开目录，匿名读取 `data[].id`，保留冒号和标签 |
| ClinePass | API root + `/ai/cline/recommended-models` | 公开目录，只读取 `clinePass[].id`，保留 `cline-pass/` 前缀 |
| Vertex AI | 不支持本轮名单读取 | 手工添加模型 |

读取不猜测备用 URL、不跟随重定向、不重试、不发生成请求、不导入能力或价格。目录条目只证明候选 ID 由配置的目录返回。凭据、套餐及所需操作的可用性由添加后的实际请求确认。Ollama Cloud 按精确 ID 导入，包括仅支持部分操作的候选。见 [Ollama Cloud](ollama-cloud.md)。

读取复用 `outbound_http.auxiliary_total_timeout_seconds`，默认 60 秒；网络、解码、解析及所有分页共用一个 deadline，测试另以 10 秒验证整段超时。当前进程最多同时读取两个 Provider，同一 Provider 一个，忙时拒绝而不排队。最多 50 页、5000 个去重 ID；每页 raw/decoded 各 4 MiB，累计各 16 MiB，返回投影 16 MiB。超限、重复游标、无进展、非法结构、超时或配置版本改变均不能报告完整。关闭弹窗或切换渠道、凭据会取消请求并隔离迟到结果。

## 默认添加及部分结果

匹配按同一 Provider 的精确上游 ID，包含停用但未删除模型；删除模型和其他 Provider 不参与匹配。名称不折叠大小写、不截断、不自动改名。初始公开名和上游名相同；非法名称或公开名冲突需要手工处理。允许手工创建多个指向同一上游名的别名，不新增全局上游名唯一约束。

默认添加创建启用、允许直连、CONVERSATION 场景、`COST_ONLY`、无价卡、无默认图片工具的模型，不创建 Logical。**已有授权用户可能立即调用，主调用不扣钱包；无价卡时内部估值仍未知。** 名单元数据不成为能力或价格配置。

逐项添加分别提交，单项失败保留其他成功。结果 `CREATED` 表示新建，`EXISTS` 表示已存在且没有新增版本，`FAILED` 表示该项失败，`COMMITTED_SYNC_FAILED` 表示数据库已提交但运行时同步失败，包含真实模型 ID/revision。重新读取当前配置后再处理失败项；丢失响应时先读回，不自动重放。请求断开后已经开始的项由现有 writer 完成，尚未开始的项停止。

完整名单才能勾选是界面规则。独立管理添加 API（admin/manager） 接收 Provider 版本及 1—100 个上游 ID，自行检查名称、当前版本和重复项；不要求发现会话、名单凭证或再次联网。见 [Provider 与模型 API](openapi/manager-provider.openapi.yaml)。

## 只读价格试算

已保存模型的场景价卡面板，以及新建/编辑价卡的草稿入口，共用试算弹窗。保存模型按 expected model/profile revision、场景和指定 `pricing_at` 选择有效价卡、时段及价格调整；草稿按当前未保存价格结构与货币计算。

输入手工用量，或选择短请求、日常、长上下文、缓存读/写、1/4 张图片、图片输入 1k/8k 等预设。预设是人为假设，不是能力承诺或供应商保证。保存模型的图片规格选项来自试算时间生效的未取消价卡版本，支持历史与未来版本的不同质量/分辨率；草稿选项来自当前草稿。仍需按实际请求填写规格。未知用量明确保持未知，省略用量按合同为零；总输入用于阶梯匹配，缓存分区分别计价，不重复收费。

结果显示原币精确金额、各行、调整前后额、价格/时段选择及覆盖或缺价原因。价格缺失或用量未知不会伪装为完整零金额。试算共用生产整数数学、舍入与匹配规则，不发上游请求，不写模型、价卡、请求、Usage、CostFact、结算或账本，不进行 FX 转换，也不模拟钱包/成本策略。实际钱包扣款以请求冻结事实和真实账本为准。

修改用量、时间、草稿、绑定或版本会令结果失效；配置冲突需要刷新后重新试算。草稿结构校验不要求先满足发布时刻条件。具体时段边界与 DST 见 [时段价格](periodic-pricing.md)，金额语义见 [估值、成本与钱包](request-cost-usd.md)，字段见 [Rate Card API](openapi/manager-rate-card.openapi.yaml)。

## 有限批量维护

模型库和已保存 Provider 的模型列表都支持桌面表格、移动卡片选择及分页。最多选择 100 个当前范围内的模型；切换页面上下文会清空选择。先选择操作，再预览，确认后逐项提交。

| 操作 | 可修改字段 | 保持不变 |
| --- | --- | --- |
| 模型状态 | 启用、允许直连 | 名称、Provider、能力、所有场景配置 |
| 指定场景计费策略 | 扣钱包、计入成本 | 价卡绑定、其他场景、模型状态及名称 |

每个字段独立选择保持/开启/关闭；保持意味着不发送该字段，明确关闭发送 `false`。两类操作互斥。指定场景必须已受模型支持并有配置；扣钱包开启时必须已单项绑定价卡。预览不写版本，也不是锁或提交凭证。确认时重新核对每个 model/profile revision、当前绑定及场景；陈旧项失败，其他项继续。相同值返回 `NOOP`，不创建版本。

四种策略为 `VALUATION_ONLY`（均关闭）、`WALLET_ONLY`（只扣钱包）、`COST_ONLY`（只计入成本）、`WALLET_AND_COST`（均开启）。策略不改变同一价卡的试算数学。批量不提供价卡绑定、替换或解除，也不批量改名或改绑 Logical。

结果 `APPLIED`、`NOOP`、`FAILED`、`COMMITTED_SYNC_FAILED` 分别表示已修改、无需修改、单项失败、已提交但同步失败。已提交项保留显示，重试只处理未完成项；丢失响应或版本冲突时先刷新当前保存配置并重新预览。改变选择、patch、版本或绑定会使旧预览失效。

模型、场景配置、Logical Model 和 Request Patch 的真实业务事务独立于操作记录；结果形成后仅尽力写入一条类型化记录，记录失败不会回滚或改变响应。普通无变化不记录，批量一条包含所有项目和 Applied/Noop/Failed/Unknown；没有父子或开始/结束阶段。准确版本、场景与实际变化保留，Patch 值、全文、URL、Secret 和自由错误不入记录。预览及入口权限/解析拒绝不记录。

导入和批量命令逐项执行业务事务。已经开始的 writer 在请求断开后继续完成提交和运行时同步，尚未开始的项停止。操作记录只在结果形成后独立尽力写一条，记录实际已应用、无需修改、失败和未知项目，不形成父子操作或补写队列。

收到已提交但同步失败的回执时，创建界面保留保存后的身份并停止创建流程；编辑及计费界面读取当前保存状态。管理操作记录页可按动作、结果、时间和精确目标筛选，见[操作记录](operation-audit.md)。

## 本人钱包与敏感防护交叉行为

个人目录的免费标签只说明主调用不扣钱包，免费行也有价格说明；独立工具按其自己的策略计费，不保证可用或每次必收。钱包启用但缺价保持不可用/未知。个人历史详情只展开冻结的 `wallet_pricing_components`，包括钱包参与组件原币、调整和已记录 FX/结算证据；不返回内部估值或 cost-only 行。只有实际消费字段代表账本扣款。当前策略、改名、价卡或 Logical 改绑不改写旧记录，跨 User 请求返回 404。

敏感防护 Provider 排除绑定实际稳定 Provider ID。通过 Logical 可见的 Provider 同样可选择；改绑 A→B 不把 A 的排除复制给 B。已存不可见或删除 Provider ID 仍可移除。上游成功后恢复失败仍按已观察 Usage 和冻结钱包策略计费；不会因本地失败抹去真实上游事实。详见 [敏感内容防护](sensitive-content.md) 与 [本人 API](openapi/self-account.openapi.yaml)。

当前价格分档支持 NONE 或 INPUT_TOTAL_TOKENS；详情使用真实版本 ID 与 effective_from，无发布序号。新安装输入与存储要求见[部署说明](deployment.md)。
