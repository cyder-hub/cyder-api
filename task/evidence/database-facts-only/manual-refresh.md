# 任务 7：全站业务手动刷新

移除管理首页／统计 5 秒、个人首页／统计／钱包／连接指南及 Dashboard FX 60 秒、通知列表／详情 15 秒和旧 USD 补齐 2 秒轮询。每个原数据区域提供现有 Button 的刷新入口，首次和已有数据都显示 loading，状态方法同步防重入。通知详情等待其两项子读取；保存成功保留必要列表／投递读回。筛选与名称变化继续取消旧请求并忽略晚结果；修正管理统计同步失败后遗留 owner 导致不能重试的边界。

首次读取通过一次性的 eligible-render gate 等待必要身份复核；已经开始的页面在同一身份验证、focus 或恢复可见后不再重取。清理管理统计 auth watch、个人 Key／Model／Record／Sensitive content 复核后的业务联动和 Security 的 token-change 状态重读。身份校验本身、秘密／预览／详情关闭及真实账号变化的取消／清理合同保留。所有旧轮询页面的显式刷新通过状态层防重入，原其他个人页面补充手动入口。

钱包删除历史结果 Map 和 poll；只保留当前行、cutoff 与必要游标。历史页每次按已知游标重新读取；第一页返回依原合同开启新 cutoff，未知页不可猜测；保留精确金额、失败页重试和 User 代次隔离。虚拟时钟／重复刷新／新筛选取消／旧响应／跨账号／22 页游标有限回访等状态场景通过。

最终针对性 95 passed（109.18ms，/tmp/cyder-manual-refresh-targeted.log）；完整前端 697 passed、0 failed（1163.44ms，/tmp/cyder-manual-refresh-all.log）；最终 build 通过（Vite 1.20s），i18n 5318 对／零 warning，security:check 和 git diff --check 通过。旧 source 断言要求 setInterval／setTimeout 的测试已改为手动合同，没有将其初始失败记为通过。

真实 Chrome/147.0.7727.137、生产 debug binary、独立临时 SQLite 与最终前端构建验证通过。六页面（个人首页／统计／钱包、管理首页／统计、通知事件）各推进 65 秒虚拟时间，覆盖原 5／15／60 秒边界；focus／visibility 仍产生实际身份验证 HTTP，但没有业务请求。同步双击刷新仅一次区域读取（首页及钱包两子请求，其他单请求）。另通过原生管理 API 创建 Provider／credential／Model／Group 和 admin membership，连接指南保持可执行文本且 65 秒不轮询，双击只一次明确读取；FX 显式刷新真实请求一次，390×844 钱包无横向溢出、零异常。证据 /tmp/cyder-pre1-joint-console-yJ0rdR/artifacts（report、mobile screenshot、server.log）；脚本 front/tests/browser/manual-refresh-smoke.mjs。

全 front/src timer／focus／visibility 扫描剩余条目已逐项核对：登录／TOTP／审批倒计时、提示与 URL 清理、用户搜索防抖和价格焦点操作、分析耗时与 Worker 有界调度、性能上报；它们不定时读取业务。没有删除性能日志上报。旧补齐仍存在但不轮询，完整功能删除留任务 14。没有 Schema／后端运行修改，不重复 Rust workspace；C4 统一门禁待执行，百万规模 SKIPPED_NOT_REQUIRED。
