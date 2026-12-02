# 新基线基准契约

本文件定义开发基准的工作负载、采样和结果解释，由统一runner读取并记录SHA-256。全部测量使用当前全新安装base和领域类型。运行时索引为 `.tmp/benchmark-runs/manifest.json`，仓库保留的最终核心报告为 `benchmarks/baseline/report.md` 和 `report.json`。基准不是产品CLI，不访问生产数据或付费上游。

## 1. 入口、场景标识和结果

唯一开发入口为 `scripts/benchmark/run.mjs`，不新增产品CLI。命令如下：

```sh
node scripts/benchmark/run.mjs --group all --check --output .tmp/benchmark-check
node scripts/benchmark/run.mjs --group all --output .tmp/benchmark-runs
```

group闭集为all、transform、pricing-evidence、records-statistics、wallet-admission、gateway-artifact、frontend。单组命令把all替换为该组名。Rust测量程序使用release，前端使用production构建。不同全局CONFIG、DB、存储和全局分配计数器采用独立进程；允许复用纯计时／分配观察工具，不新增Criterion、Playwright、Vitest或nightly要求。

GitHub 的检查模式共用一个 release 程序、一次运行标识和一个时间锚点。两个独立 runner 分别执行 PostgreSQL 5 万条记录的 10 个场景和其余 305 个场景。源码树、工具链、runner 镜像与构建参数匹配时复用可执行文件，每次检查重新准备数据并采样。两路原始结果和运行清单随任务保留，`benchmark-check` 验证全部 315 个 ID、制品摘要和原始样本，汇总六组结果。手工正式采样保持串行。

场景ID按下表固定字段顺序组合，只包含该组适用的维度；每组recipe取并集，重复ID合并为同一场景。只在明确列出的子集展开乘积，禁止对所有维度做全组合。

| 组 | ID格式 |
| --- | --- |
| transform | `transform/bytes-{1024或65536或1048576}/{from}-{to}/{request或response或stream}`；敏感策略为`transform/bytes-{n}/sensitive-{off或miss或hit}/request` |
| pricing-evidence | `pricing-evidence/{rating或write}/[db-{backend}/]mode-{mode}/card-{currency}/wallet-{currency}/tools-{n}`；方括号表示write才包含DB段，实际ID不含方括号 |
| records-statistics | `records-statistics/db-{sqlite或postgres}/n-{1000或10000或50000}/{case}` |
| wallet-admission | `wallet-admission/{wallet或admission或adjustment或plan}/{backend}/{hot或spread}/c-{1或8或32}/{case}` |
| gateway-artifact | `gateway-artifact/{protocol}/db-{backend}/store-{local或s3}/admission-{memory或redis}/c-{n}/{case}` |
| frontend | `frontend/viewport-{1440x1000或390x844}/{page}.{action}` |

mode使用valuation-only、wallet-only、cost-only、wallet-and-cost；currency使用usd／cny；protocol使用openai／responses／anthropic／gemini。case闭集由以下各组定义。anchor、实际业务ID、run ID、重复轮次和check模式不进入场景ID，均写入运行manifest。同一ID的参数或输入改变时更新当前契约与输入清单，不添加预留格式版本。

每个组输出manifest、原始样本和汇总；顶层manifest列出全部预期ID、实际完成／失败／超时／取消／未完成状态及结果文件。检查模式与正式采样共享场景和真实参数，但每选中场景只执行一次、无正式预热和重复采样。检查结果写入`.tmp/benchmark-check`，标识`run_kind=check`；正式结果写入`.tmp/benchmark-runs`，标识`run_kind=baseline`。两种输出目录互斥，不能互相填充样本数量；`benchmarks/baseline`只保留最终核心报告。

采集及核验期间必须保留完整原始样本。仓库只长期保留最终核心报告：完整场景清单、参数、原汇总值、按轮结果、成功／Busy／失败计数、正确性结果、源码身份和运行环境。核对报告与原始结果一致后，可以清理历史运行、原始样本、日志和中间文件；报告须明确原始证据是否仍保留，不得继续链接已删除文件，也不得将采集完成解释为全部正确性检查通过。运行目录和中间产物由 Git 忽略，清理不改变 runner 的采样与完整性校验。

## 2. 固定数据与准备边界

- 32 User：1 admin、1 manager、30普通User；每人2 Key，共64。16个USD钱包、16个CNY钱包。
- 4 Provider；每个4主模型、8工具模型，共16主模型、32工具模型；每Provider 2 Logical，共8。当前四计费模式、USD/CNY价格和钱包币种组合全部覆盖。固定合成FX为1 USD=7 CNY，不读取市场报价。
- 请求规模只取1000／10000／50000。每100条重复下面的分类矩阵；工具行总数恰好等于请求数。8工具使用同Provider下8个不同model_version，避免无损合并降低工具数。

| 请求类别 | 0工具 | 1工具 | 8工具 |
| --- | ---: | ---: | ---: |
| SUCCESS | 60 | 15 | 5 |
| 已分派ERROR | 5 | 3 | 2 |
| CANCELLED | 0 | 2 | 3 |
| 未分派ERROR | 5 | 0 | 0 |

每次采集取一个合法、非未来、整秒的as_of_ms并固定在manifest。以`{kind:"PRESET",preset:"LAST_SEVEN_DAYS"}`及该anchor调用时间解析器，在current和previous各生成一半请求；真实时区、起止和分布写入manifest。管理和个人接受as_of_ms的统计读取使用同一anchor／预设；不接受该参数的入口按真实合同发送并记录服务端当次范围。不同User作用域及页面默认范围记录实际命中数，不假定都命中总数的一半。

所有实体通过新领域／仓储构造器创建，不经过历史迁移或转换器，不关闭约束。实体按生成顺序分配稳定的fixture序号；筛选对象选满足所需归属和命中条件的最小序号，真实ID写入manifest。例如user-key必须属于同一User、provider-model必须同Provider、tool-model必须实际出现在工具行；不能随机选取或使用生产ID。

0／1／8工具详情从相应分类中选择最小序号的合法已分派请求。未分派请求无工具、用量、费用；按实际钱包参与和结算结果，parent及其tools整请求最多扣款一次。不参与钱包的模式无请求扣款和流水；已知零与未结算保持不同状态。未知／零／无价／溢出／权限等边界另用小型正确性夹具验证，不修改上述主体比例；合成8工具不宣称真实四协议均会执行8个独立上游工具。

转换夹具使用新IR及四协议当前编码器生成，固定文本、一个工具调用、推理内容和图像元数据的合法示例；各阶段的固定fixture在运行前完成正确性校验。使用固定ASCII填充，使该场景送入被测入口的UTF-8字节数准确为1024／65536／1048576；所用文件及实际输入大小纳入manifest。不能用历史golden或随机内容，无法表达某类内容时采用当前合法投影并记录实际输出，不扩大协议能力。

敏感策略采用OpenAI请求文本、一个固定exact规则；off禁用策略，miss使用无命中输入，hit在固定位置放置合成标识`BENCH_SECRET_MARKER`，使用当前HASH默认长度16。其余内容保持同样大小和位置规则。合成标识不是用户Secret。

准备、造数、启动、登录、重置和正确性预检时间单列，不计入操作耗时。每轮写入从相同初始夹具开始，执行真实commit；不以最终rollback代替持久化。并发夹具记录固定分派顺序，不把初始化成本隐藏进首个样本。

## 3. 有限场景recipe

### 3.1 transform

1. 65536字节：四个同协议方向，以及openai→anthropic、anthropic→gemini、gemini→responses、responses→openai四个交叉方向；每方向分别request／response／stream，共24个。
2. 1024和1048576字节：openai→anthropic及anthropic→openai；每方向三阶段，共12个。
3. 三种大小分别sensitive-off／miss／hit的request路径，共9个。

转换本组共45个ID。流场景按固定分块序列输入，分块清单及实际wire大小保存在fixture清单；测量完整一次转换，不把chunk数充当请求样本数。

### 3.2 pricing-evidence

- rating：四模式×四价格／钱包币种组合（usd-usd、usd-cny、cny-usd、cny-cny）×0／1／8工具，共48个；测量纯计价，不混入DB写。
- write：SQLite／PG分别测四模式且单工具，再补wallet-and-cost的0及8工具，共12个；价格USD、账户币种CNY。按模式和实际owner参与保存原币、USD及钱包事实，覆盖请求／工具及实际存在的钱包扣款／流水的原子事务；valuation-only和cost-only明确断言无钱包参与、无扣款流水，不为测量伪造钱包金额。

使用固定合法单价、用量和factor_permille=1000；具体pico单价及输入字段写入fixture清单。准备阶段独立计算并断言预期金额，计时阶段不重复构造价格卡或生成测试预期。

### 3.3 records-statistics

三规模×两库均运行以下10个核心case：

```text
records.page.first
records.detail.tools-0
records.detail.tools-1
records.detail.tools-8
admin.current.request
admin.current.component
admin.models.provider-requests-desc
admin.analysis.request
self.current
self.models.physical-requests
```

管理列表首屏page=1／page_size=50；管理排名默认PROVIDER／REQUESTS／DESC、page={limit:50,offset:0}；个人排名默认PHYSICAL／REQUESTS、page={limit:50,offset:0}。analysis只在Request视图执行。个人调用绑定选定的普通User，不接受外加User参数。

仅在10k、两库追加以下case；与核心ID重复的默认排名不重复采样：

| case | 参数 |
| --- | --- |
| records.filter.user-key | 匹配的user_id＋api_key_id |
| records.filter.provider-model | 匹配的provider_id＋model_id |
| records.filter.logical | logical_model_id |
| records.filter.error | status=ERROR |
| records.filter.tool-model | has_tool=true＋tool_model_id |
| records.page.second | page=2、page_size=50、snapshot_at沿用首屏返回值；每次正式样本前在准备阶段取得新首屏快照 |
| admin.models.provider-requests-asc | PROVIDER／REQUESTS／ASC |
| admin.models.physical-tokens | PHYSICAL／TOTAL_TOKENS／DESC |
| admin.models.logical-pricing | LOGICAL／PRICING／DESC |
| admin.models.provider-cost | PROVIDER／COST／DESC |
| admin.models.provider-wallet | PROVIDER／WALLET／DESC |
| self.models.physical-tokens | PHYSICAL／TOTAL_TOKENS |
| self.models.logical-wallet | LOGICAL／WALLET_DEBIT |

其余现行读取入口各运行一个代表点，保持真实参数形状：

- 管理context／overview为GET，不发送time/as_of_ms；resolve-range／previous使用所支持的time与anchor；today／lifetime仅发送{as_of_ms:anchor}。管理options分别USER、KEY、PROVIDER、PHYSICAL、PRIMARY、LOGICAL，search为空、page={limit:50,offset:0}，其余time/view/filter按管理合同。
- 个人context为GET扁平查询串`preset=LAST_SEVEN_DAYS&kind=…&search=&limit=20&offset=0`，kind分别PHYSICAL、LOGICAL、API_KEY、OPERATION，不接收time或as_of_ms。
- 个人resolve只发送`{time:{kind:"PRESET",preset:"LAST_SEVEN_DAYS"}}`；个人today／lifetime无查询参数。context、个人resolve及个人today/lifetime使用服务端当次时间，记录真实返回的anchor／范围，不能声称它们接受固定anchor。
- 个人previous依合同带time和as_of_ms；个人记录第一页／下一页采用limit=50及实际opaque cursor，不套用管理page参数。

这些ID依次为`admin.context`、`admin.overview`、`admin.resolve-range`、`admin.today`、`admin.lifetime`、`admin.previous`、`admin.options.{kind}`，以及`self.context.{kind}`、`self.today`、`self.lifetime`、`self.resolve`、`self.previous`、`self.records.first`、`self.records.next`；kind采用上述枚举小写。个人context默认PHYSICAL与该kind场景合并。

两槽并行固定为`parallel.current-analysis`：同时提交管理current Request及analysis Request，各保持独立读快照；记录每读耗时及组合完成耗时。首读、3次预热和30次正式采样以组合为单位，不把一次组合当成一个普通HTTP请求。不构造超过两槽的性能场景；过载／取消／队列上限由正确性测试覆盖。

管理记录无sort／order／direction；个人排名无direction。不会为了基准向产品加入这些参数。整数精度、已知零、金额不重算及query_complete必须验证；查询失败如实计入结果。

### 3.4 wallet-admission

- wallet：两库分别hot（同User）／spread（32 User固定轮转），并发1／8／32，case为request-debit；每请求使用新唯一ID，验证最终余额和只扣一次。
- admission：memory／redis分别hot／spread、并发1／8／32，case为acquire-release；包含正常获取与释放。RPM设为足以承载本场景的固定合法值、并发限制32，值写入manifest；不以关闭治理替代测量。续租／拒绝／缺revision作为正确性测试。
- adjustment：两库、spread、并发1，case为manual；每次唯一operation_id、固定正额调账，实际回执／流水／余额一致。
- plan：两库、spread、并发1，分别case=fixed-grant／top-up-to。每次预先准备一个按自然周期规则可发放正额的状态，时钟及周期序列固定并记录；准备不入计时，不能关闭周期去重、伪造已提交成功或测量no-op后声称完成发放。

本组的业务时间是可重复的合成输入；耗时使用单调时钟。计划／手调不与普通请求扣款混合统计，不将人民币和美元余额相加。

### 3.5 gateway-artifact

基准使用受控本地mock上游、固定合法usage和64KiB响应文本；流式按32个固定内容片段返回，真实编码后wire大小另记。调用使用新安装的合法User／Key／模型及wallet-and-cost计费配置，零工具，固定FX和足够余额。真实终态持久化、扣款和Artifact完成纳入正确性核对；不调用付费上游。

| recipe | protocol／DB／存储／准入 | 并发及case |
| --- | --- | --- |
| 基础 | openai／sqlite／local／memory | 1、8、32；success-nonstream和success-stream |
| 其他协议 | responses、anthropic、gemini分别／sqlite／local／memory | 8；两种success |
| PG代表点 | openai／postgres／local／memory | 8；两种success |
| Redis代表点 | openai／sqlite／local／redis | 8；两种success |
| S3代表点 | openai／sqlite／s3／memory | 8；两种success |
| 失败 | openai／sqlite／local／memory | 8；upstream-error（受控500、非流） |
| 取消 | openai／sqlite／local／memory | 8；client-cancel（收到首个内容片段后断开流） |

每个success recipe的具体case名为success-nonstream／success-stream；失败和取消分别独立记录，不能并入成功延迟。S3使用受控MinIO专属bucket；此负载沿当前小对象条件PUT分支，multipart阈值与取消清理由正确性测试覆盖，不伪称本场景已经测量大对象multipart。

### 3.6 frontend

固定SQLite、Local、memory、10k请求数据、一次一个页面操作，视口1440×1000和390×844。登录与导航准备不混入后续动作样本；首次进入单独测从导航开始到当前页面规定数据块和DOM稳定。首次进入保留产品默认时间，后续操作统一最近七天。网络与DB实际耗时、浏览器处理与DOM完成分别记录；不宣称测得屏幕绘制时间。

| page | 路径／身份 | action闭集与准备状态 |
| --- | --- | --- |
| home | /app/admin/dashboard；admin | enter：等待现行独立数据块完成；不增加刷新控件 |
| records | /app/admin/record；admin | enter；filter：选中固定物理模型；page：未筛选首屏进入第二页；detail：打开选定单工具请求详情 |
| admin-statistics | /app/admin/usage-statistics；admin | enter；component：Request切Component；group：Request排名PROVIDER切PHYSICAL；sort：Request／PROVIDER下REQUESTS切TOTAL_TOKENS；analysis：Request下展开尚未加载的分析区 |
| self-statistics | /app/account/statistics；普通User | enter；model：选有记录的固定物理模型；key：选该User的固定Key；reset：清空预置模型与Key筛选 |

每个动作的准备状态独立重建，避免前一个动作造成缓存／视图或筛选残留。重置及懒加载准备不进入动作计时；准备是否产生读请求写入记录，不能把没有触发实际操作的重复点击当样本。

## 4. 采样与判定

| 类型 | 预热 | 正式样本 |
| --- | --- | --- |
| 转换／纯计价 | 5批 | 30批；1024字节每批1000次，65536字节100次，1048576字节10次；纯计价每批1000次 |
| DB读取 | 首读单列、再3次 | 30次独立读取 |
| 写入／网关／钱包／准入 | 每轮100次 | 3轮，每轮1000次；每轮相同初始数据，真实提交 |
| 前端 | 5次 | 30次独立动作 |

30个样本报告原始值及min／median／max；批均值不能标成单请求p95／p99。1000个独立操作按轮报告p50／p95／p99，成功和失败分组，保留实际样本数。并发操作总量仍为每轮1000，不能把1000解释为每worker1000。首读不称OS冷缓存，不清页缓存。

必须记录：提交与dirty状态、编译profile、依赖／工具／镜像版本、OS／CPU／RAM、DB及池配置、并发、时区／anchor／实际范围、所有实体映射与行数／工具数、输入字节及场景参数、样本单位／次数、原始耗时／吞吐、内存和可得的分配／SQL／事务／排队、成功／失败／超时／Busy／取消／正确性结果。应用与DB进程资源分开；缺测为不可用，不填0；不保存密码、令牌、连接Secret或真实业务正文。

不比较历史、不设性能阈值、不要求不退化；超时、Busy、失败或未完成必须如实记录，不自动新建优化任务。错误数据、越权、重复扣款、资源泄漏属于正确性失败，仍阻断相关任务验收。历史性能证据及比较器全部退出，百万级测试明确SKIPPED_NOT_REQUIRED。正式六组全部记录完成状态后才允许宣告基线采集任务完成；失败结果允许作为真实性能证据，但错误数据和缺失必需场景不能被当成完整结果。
