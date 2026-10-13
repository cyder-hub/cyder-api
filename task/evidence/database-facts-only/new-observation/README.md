# 有限新旧观察

每库8根固定输入，2个时间簇、REQUEST／COMPONENT，各6次交替开启／关闭观察，共24次读；第一调用仅代表当前进程首次仓储读取，不是清空OS缓存的冷态。读取按独立事实领域oracle断言、前后85表事实图不变。终态单次真实V20提交及同事务USD另外计量。保留原baseline与old-observation，当前输出另存。

comparison.json逐项验证除预期USD覆盖变化外全部领域字段相同（仅统一debug结构名）：新的V19 3001／V20 4200提交现在各原子创建两类USD，USD事实9→13；全量／exclude_last窗口的已知估值和归属成本各+80、已知USD组件各+1，缺FX与待投影标志各1→0。实际钱包USD、原币、Token、请求／组件、质量、未分类policy和其他字段保持；last_only／empty四case完全相同。不声称完整debug输出完全相等，也不把原先未采集状态当数据真值。

| 引擎 | 旧读median μs | 新读median μs | 旧观察SQL集合 | 新观察SQL集合 | 旧终态SQL | 新终态SQL |
| --- | ---: | ---: | --- | --- | ---: | ---: |
| SQLite | 6400 | 6323.5 | 6／16／35／47 | 15／34 | 28 | 40 |
| PG17 | 19932 | 37466.5 | 7／17／36／42 | 16／35 | 29 | 40 |

旧reader分支／缓存与新无缓存实现不同，旧终态计数不含其后置USD／projection任务；新计数包含原子USD，不能据此声称总写入减少或百分比生产收益。测量是driver墙钟，不是CPU；RSS/HWM是整个进程，包括fixture／bootstrap，不是query heap。该证据仅证明有限夹具的正确性和观察可读；百万和旧容量矩阵 SKIPPED_NOT_REQUIRED。
