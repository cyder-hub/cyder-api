# 任务 6：管理员性能日志设置入口

复用独立 SettingsPage、Vue/reka-ui primitives。仅 admin 的 SYSTEM_GOVERNANCE 条件显示区块；manager 不发起状态／导出请求，普通 User 的管理直达由现有守卫拒绝。状态首次读取后仅手动刷新，显示采集状态、文件创建时间 UTC 范围、磁盘大小、确定丢弃和未确认持久化数；没有文件时明确说明只会导出覆盖报告。

默认最近 7 天，提供 24 小时／7 天／30 天及严格自定义 UTC 半开区间。同步防重入及准备／下载状态覆盖已有数据刷新；选项变更清除旧下载反馈。在途切换账号或卸载取消，晚返回不能保存文件。关闭采集仍可导出历史文件。128 MiB 下载限制、gzip magic／MIME／无 Content-Encoding／真实长度／固定文件名校验拒绝错误 JSON；复用浏览器 Blob 保存工具，成功及异常均撤销 object URL。忙、超限、权限、服务失败均可明确重试，无进度轮询或在线配置修改。

独立最终验证：前端 692 passed、0 failed（1165.33ms，/tmp/cyder-performance-settings-tests-final.log），含状态专项 7 项；build 通过（Vite 1.25s），i18n 覆盖 5318 对应中英文消息且零 warning，security:check 通过，git diff --check 通过。原设置锚点测试已更新新增允许 hash，初始断言失败不作为通过。

真实生产 debug binary、最新前端构建与独立临时 SQLite 的 Chrome/147.0.7727.137 浏览器验证通过：手动刷新、无效 UTC 范围、实际 .jsonl.gz 下载并 gunzip 校验 EXPORT_COMPLETE；1365×900 与 390×844 无横向溢出；ordinary User 守卫与 manager 设置均隐藏入口、manager 无性能 API 请求、零浏览器异常。证据目录 /tmp/cyder-pre1-joint-console-YJZGy6/artifacts（report、两个截图、gzip、server.log），脚本 front/tests/browser/performance-logs-smoke.mjs。已检查移动截图；脚本初次路径及拒绝页预期错误已修正。浏览器之后的局部无文件提示和选项反馈清理通过上述最终状态／构建门禁，未重复整轮浏览器。

未运行无影响的 Rust workspace 宽回归或百万数据验证；C4 统一门禁仍待后续。没有上线生产、修改 Schema 或新增持久化导出状态。
