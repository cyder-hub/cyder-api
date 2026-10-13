# 审查修复：CI 与显式刷新

前次自检漏掉三项问题。本轮先新增执行实际Vue组件setup、模板刷新处理器与真实reactivity的Node回归，控制HTTP输入和生命周期，不复制生产分页/加载算法。旧代码复现100–1分页后插入101漏掉81、后续页刷新不回第一页、隐藏挂载FX永久loading；旧CI目标守卫亦失败。修复后四项专项通过；扩展CI守卫时按Cargo默认自动发现规则纳入server测试，最终通过。

- P1：删除CI的user_foundation_statistics、pre1_operations_statistics和其无用库准备。六个facts PG目标和精确迁移用例保留。Cargo metadata独立验证24个CI唯一目标及源码；新增常驻Node守卫覆盖直接、target循环和target:database配对，不把actionlint通过冒充测试目标存在或完整线上CI通过。
- P2记录：刷新专属处理器重建第一页/cursor/loadedPages序列，保留现有筛选，同步防重入。实际组件验证刷新后页1=101–82、页2=81–62、页3从61开始；不混用旧页2=80–61。后续页刷新回第一页，重复点击只一次请求。
- P2 FX：初始loading=false，仅实际请求期间true。隐藏挂载0读取且手动按钮可用；恢复可见和65秒本地时间推进均不自动查询，显式双调用只1读取，完成后解除loading。没有新增轮询或visibility业务刷新。

验证：完整front703 passed／0 failed（1.287s）、四项最终专项通过、vue-tsc／Vite build4.01s、i18n5320／0warnings、security、完整actionlint和diff通过。原Backend/Schema/Config不变，复用既有后端3369和双库金融/迁移门禁，不重跑无影响的宽门禁。正常Dockerfile重新构建exit0，当前镜像f164c44c623e包含修复后的前端；原3afa镜像的26→27／admin gzip／换容器来源演练保留为历史有效后端证据。没有运行线上CI或部署生产，百万／旧容量矩阵SKIPPED_NOT_REQUIRED。

实现：SelfRecordPage.vue刷新重置序列；DashboardFxRates.vue加载只代表在途请求；ci.yml不再引用已删除目标。新增review-refresh-regressions.test.mjs和ci-test-targets.test.mjs。对应任务7/16/17/18、V6/V9/V10及最终自检补记本记录；以前的699/旧镜像结果保留为当时记录，不覆盖历史文件。
