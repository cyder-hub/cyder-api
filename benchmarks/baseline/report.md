# 基准核心报告

本报告保留原总索引选定的六组最终运行，共 315 个场景；逐场景参数、采样配方、原始汇总指标、按轮结果、正确性计数及运行环境见 [report.json](report.json)。

采集时间（UTC）：2026-11-08T15:44:39.552Z 至 2026-11-08T19:16:14.761Z。
源提交：`b68bfc92654d3a0a2d6602a882d252a85ffd8286`；采集时工作树 dirty：`true`。
工作树代码 SHA-256：`2ca8a1c755df25a9c1ce50e4382da6e8026c04f66c620dc7821bdda8e8f42b9a`。
采样契约 SHA-256：`457a9df9d3f7a013b32e3622f8dde28214dbe98f8cbc13d4e7b2d91bc8bad510`。

原始索引将全部场景标为 `completed`，表示采集完成；下列 Busy 和持久化缺口仍然存在，不能据此宣称全部正确性验收通过。

## 采样概况

| 组 | 场景数 | 正式采样记录数 | success | Busy |
| --- | ---: | ---: | ---: | ---: |
| transform | 45 | 1350 | 1350 | 0 |
| pricing-evidence | 60 | 37440 | 37440 | 0 |
| records-statistics | 132 | 3960 | 3960 | 0 |
| wallet-admission | 30 | 90000 | 89959 | 41 |
| gateway-artifact | 20 | 60000 | 60000 | 0 |
| frontend | 28 | 840 | 840 | 0 |

`success` 是采样执行状态。网关受控上游错误和客户端取消场景也可按预期完成采样，并不表示每个请求均成功生成或持久化。批次记录数不等于批内操作数；预热和首读不计入上表，完整计数保存在 JSON 中。

## 保留的异常

- `gateway-artifact/openai/db-sqlite/store-s3/admission-memory/c-8/success-nonstream`：持久化缺口 1804 条（含预热，三轮合计）。
- `gateway-artifact/openai/db-sqlite/store-s3/admission-memory/c-8/success-stream`：持久化缺口 468 条（含预热，三轮合计）。
- `wallet-admission/wallet/sqlite/hot/c-32/request-debit`：正式样本状态：busy=22。
- `wallet-admission/wallet/sqlite/hot/c-8/request-debit`：正式样本状态：busy=7。
- `wallet-admission/wallet/sqlite/spread/c-32/request-debit`：正式样本状态：busy=5。
- `wallet-admission/wallet/sqlite/spread/c-8/request-debit`：正式样本状态：busy=7。

S3 两个场景合计 2,272 条持久化缺口。逐轮 attempted_requests、request_count、request_debits、persistence_failures、未持久化数量及运行时快照均保留，未将缺口改写为成功。

## 环境与解释边界

- linux 6.1.0-44-amd64；AMD Ryzen 9 7950X 16-Core Processor；32 个逻辑 CPU；内存 134122385408 bytes。
- Release 构建；rustc 1.99.1 (58cf8f9c3 2026-10-13)；cargo 1.99.1 (5f94df478 2026-08-27)；Node v26.13.0；时区 Asia/Shanghai。
- 各组保存原 run_id、时间、anchor、构建摘要、容器镜像、数据库配置和资源限制。缺测项保持 null，零容器限制不代表零资源使用。
- 纯转换和计价按批均值报告；单操作分位数按原汇总保留。前端只测稳定 DOM，不代表屏幕绘制完成。
- 不进行历史比较、不设性能阈值、不代表生产容量或 SLA；百万级场景为 SKIPPED_NOT_REQUIRED。

## 保留范围

仓库只保留本报告及 report.json。历史运行、原始样本、逐请求证据、测试实体映射、合成正文、日志和中间输入已清理。原有汇总值未重算，状态与计数在清理前核对。原索引、组 manifest 及结果文件的 SHA-256 保留在 JSON 中作为来源标识；原始文件已不再随报告保存。

本报告不是新的基准运行，也无法再从原始样本独立复算分位数或检查单条请求。后续采集仍须遵守[采样契约](../contract.md)，保留完整样本完成核验后，再更新核心报告并清理本地运行目录。
