# 任务 5：性能文件状态与 gzip 导出

新增 GET `/api/admin/performance-logs/status`、POST `/api/admin/performance-logs/export`，固定权限矩阵明确归入 SystemGovernance，仅 admin。manager／user 直接调用均拒绝；不新增持久化审计类型、业务表或导出任务队列。生成完成输出普通数值操作日志，内容来源只为固定性能目录。

输入只有 UTC 毫秒 `from_ms`／`to_ms`，采用半开区间；拒绝未知字段、路径和 query。单实例一个导出许可覆盖捕获、后台压缩和响应体发送，调用者取消不会在已接受后台工作完成前提前释放许可。固定打开文件句柄和长度：最多 256 个源句柄、每次仅一个 64 KiB 读取缓冲、完整行不超过原有 16 KiB。超出源句柄限制明确拒绝，不截断清单；这是独立于压缩大小的有限资源限制。

原始完整事件按 utc_ms 筛选并原样输出，新增 EXPORT_BEGIN／SOURCE／BOOT／GAP／COMPLETE 说明请求范围、截取时刻、原文件／长度、boot 设置、未知缺口与实际首末事件／SERVER／CLIENT／尾行计数。捕获后解除 retention 锁，继续正常采集；打开的句柄即使随后 unlink 仍可读取原边界。未完成尾行忽略并计数；完整行损坏或源长度不足则整个导出失败。状态接口明确报告文件创建时间范围，事件覆盖由导出完成记录给出；不把文件名时间伪装成事件首末时间。

压缩在 request-owned 的后台工作中写到本服务 exports 子目录：目录 0700、文件 0600；包含 gzip trailer 的压缩数据硬上限 128 MiB。只有完成完整压缩才发布响应。下载 Content-Type=application/gzip，真实 Content-Length、.jsonl.gz 文件名及 no-store，不使用 Content-Encoding 让浏览器解压后仍保存 gzip 后缀。生成错误、取消、下载完成或未轮询响应体直接丢弃均通过 NamedTempFile 所有权删除文件。重启仅清理严格 UUID 前缀的本模块临时文件，保留无关文件；不跟随 symlink 根目录或源文件。禁用新采集仍能读取已有日志和导出空区间说明。

最终 performance 29 passed、6 ignored（8.99s），包含新服务 7 项与真实三身份 HTTP 1 项，验证上述所有权、gzip、限制及清理场景；权限及全部管理 OpenAPI 2 passed（0.08s）。最终生产 check 通过（3.41s）；cargo run log_lint 通过（1m30s），最后仅 root 边界小修正后通过已构建同一 lint 对当前源码的扫描；fmt／git diff --check 通过。未重复无影响的其他宽目标，完整 workspace／release／Docker 留 C4。

没有进行百万数据或全仓 ignored sweep，没有上线生产。所有构建及测试使用仓库原生 Cargo，AI 执行采用外层 rtk。
