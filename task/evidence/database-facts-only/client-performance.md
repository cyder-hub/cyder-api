# 任务 4 客户端性能采集

`POST /api/me/performance-events` 使用当前浏览器会话验证，admin／manager／user 共用自身上报能力。服务端从已验证 subject 派生 User ID 和会话限频键；正文不能选择 owner 或声称 SERVER 测量。操作、kind、outcome、阶段均为枚举，关联仅接受 UUID，其他内容只接受有界数字／布尔值。没有 URL、搜索词、正文、凭据、SQL、原始错误或浏览器指纹字段。上传本身不进入 HTTP 采集。

每批最多 20 条、正文 32 KiB、每会话每分钟 24 批；最多保留 1024 个活动会话窗口，满时拒绝。其他 `/api/me` 路由仍保留 4 KiB：真实 HTTP 测试用同一合法 JSON 加空白至 5 KiB，上传成功而密码路由在解析阶段拒绝（保持原有 400 合同），没有通过放宽公共报文限制实现上传。

前端缓冲最多 100 条／64 KiB、单条最多 4 KiB；每 5 秒或累计 20 条上传，一次只保留一个在途上传。失败批次不重试，也不进入认证恢复循环；未来新样本可以报告先前的丢弃或未确认数。上传失败可能只是响应未收到，`dropped_unconfirmed` 明确表示这一点；计数达到上限以 `dropped_saturated` 标记下界。服务端回执单独确认 loss 记录是否入队，不能因摘要入队失败把已知 loss 报告静默丢弃。

身份或账号代次变更会清空缓冲、取消计时器／在途上传；旧响应不会改变新账号状态。同一身份的 Access 恢复保留当前操作关联，而 HTTP 重发有独立关联及独立计时。没有有效服务端响应 ID 时只保留本地 CLIENT 关联，不制造 SERVER 耗时。程序采集禁用时停止排队、计时和上传。登录／Access／TOTP 后返回 enabled、slow_request_ms 两个必要字段；GET /api/me 同样提供它们，不下发 YAML。

统一 Axios 请求开始于鉴权 gate 完成后，结束于响应拦截器；包括 Axios 处理经过时间，不宣称纯网络或 CPU。取消、真实 transport timeout、HTTP 超时、忙、拒绝和失败均有固定分类。关键页面在数据返回后开始处理计时，并在状态发布后等 Vue nextTick 记录 DOM patch 完成；这包含调度和渲染等待，不是浏览器 paint。管理首页／统计、个人首页／统计、Provider Runtime、管理／个人记录、个人信用摘要及账本读取均使用此定义。后台业务轮询和旧缓存仍保留，按任务 7、8 顺序退休；这份采集没有提前改变它们。

最终专项证据：整个 performance 相关目标 21 passed、6 ignored（8.71s），包含封闭字段、有限窗口、真实三身份 HTTP、loss 标记／回执和禁用无副作用；鉴权 HTTP／OpenAPI 2 passed、1 ignored（7.60s），个人 OpenAPI 2 passed（0.02s）。前端完整 685 passed、0 failed（1.18s），追加 HTTP transport timeout／页面顺序等 targeted 18 passed（81ms），最终 build 通过（1.18s）；i18n:check 0 warnings，security:check 通过；最终生产 lib 编译与 log_lint 通过（57.50s），fmt／git diff --check 通过。未重新运行无影响的宽目标，完整 workspace／release 留 C4；规模 ignored sweep SKIPPED_NOT_REQUIRED。

过程中的测试问题已经修正：使用仓库真实 ClientIdentityResolver 字段／Arc 和 Router.with_state；保持现有普通路由的 400 报文拒绝合同，并用合法 JSON 空白验证真实路由上限；前端在途上传测试先保存 promise，再模拟账号切换／响应，避免错误等待受控阻塞。没有调整生产登录规则、权限矩阵或业务 DB 对象。
