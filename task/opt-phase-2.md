# 阶段二：拆分 cyder-transform 与 cyder-object-store 执行任务文档

## 0. 执行控制台

| 字段 | 值 |
| --- | --- |
| 生成时间 | 2026-08-28 |
| 最后更新 | 2026-08-29 |
| 证据基线 | 2026-08-28 |
| 分支或提交 | `dev/request-evidence-payload-analysis` / `444ecdbfcbd92afaf9eded065b818871697d8f2c`（`refactor: split domain and database crates`） |
| 核心证据范围 | `Cargo.toml`、`server/Cargo.toml`、`server/src/transform`、`server/src/service/artifact`、`server/src/service/reported_cost.rs`、`server/src/service/request_evidence`、`server/src/utils/sse.rs`、`server/src/config`、`server/src/bin/{transform_quality_gate,compatibility_matrix}.rs`、`server/benches/transform_benchmark.rs`、`crates/domain/src/{id,request_evidence}`、`Dockerfile`、`docs/backend-architecture.md`、`task/opt.md`、`task/opt-phase-1.md` 及阶段二对齐决定 |
| 计划过期触发 | 任务 1 开始前 HEAD、分支或 tracked worktree 不再匹配本基线；transform/artifact/SSE/reported-cost/config/bootstrap/domain key/Docker 所有权发生外部变更；标准能力组合、后端选择语义、公开 API、提交或 OOM 规则被改变 |
| 文档模式 | redesign-plan（重设计实施计划） |
| 模式选择原因 | 当前 transform 与对象传输均与应用服务形成反向引用或业务耦合，必须先重定所有权和接口，再建立真实 Cargo 边界；不能把现有目录整体搬迁 |
| 执行权限 | 可执行 |
| 待确认事项 | 已决定不持久化 `vm.max_map_count`；Task 16 的四个后续 build 均以自动回滚 guard 临时设为 `1048576`，结束后恢复 `65530`。唯一 commit 仍须在 Task 18 最终审计展示后取得用户明确确认 |
| 当前状态 | 进行中 |
| 状态说明 | 任务 1—17、C1—C4 已完成，Task 18 提交前全局审计已通过；五 package/source/gates/evidence/Docker/host/scope均无违规。当前停在用户明确commit确认门禁，暂存区为空，未清理证据 |
| 总体进度 | 99% |
| 当前检查点 | C5（等待用户明确 commit 确认） |
| 下一检查点 | C5（确认后精确 stage、唯一提交、资源清理与 clean-tree 验证） |
| 任务量汇总 | S 0 / M 3 / L 15 |
| 上下文风险 | 高 |
| 下一步任务 | 向用户展示 Task 18 完整审计、精确 staged scope 与待清理资源并请求确认；确认前不 stage、不 commit、不清理证据 |

## 0.1 状态口径

| 类别 | 口径 |
| --- | --- |
| 状态 | 未开始 / 进行中 / 部分完成 / 阻塞 / 已完成 / 不再执行；解释写入状态说明或后续备注 |
| 进度 | 按任务量加权：S=1、M=2、L=3；总体进度为 `round(sum(任务权重 × 任务进度) / sum(任务权重))`；不再执行的任务记录原因后移出分母 |
| 任务量 | S：局部小改；M：单模块或相邻模块；L：跨模块、核心路径、发布边界或迁移类任务 |
| 上下文风险 | 低：局部即可；中：需多文件或历史决定；高：核心路径、跨 crate、排障或大量证据 |
| 检查点 | C1 为基线与 transform；C2 为 object-store 合同与 local；C3 为 S3 与应用集成；C4 为全量验证、性能和 Docker；C5 为文档、审计和原子提交 |

## 0.2 全局执行规则

- 本文是阶段二的独立执行控制面。后续执行默认只需读取本文、仓库 `AGENTS.md` 和当前工作区，不依赖生成本文的 skill 或前序对话。
- 按任务编号顺序执行。用户要求“完成任务 X”“完成 Cx”“完成到 Cx”或“全部完成”时，分别执行指定范围；遇到未解除阻塞、必跑验证失败或计划过期触发时停止，并先记录已经完成的部分。
- 每个任务结束时必须保持其声明的 package 和 workspace 检查为绿色。临时路径、桥接、旧模块兼容导出和编译红态只能存在于同一任务执行过程中，不能作为任务完成状态遗留。
- 任务完成后更新任务状态、进度、实际完成、验证记录、后续备注、检查点、执行控制台、最终结论和文档更新记录。验证记录只写实际运行过的命令与结果。
- 任务编号不得重排。新增任务只能在完成情况检查并获得用户确认后追加到末尾；不再执行的任务保留编号和原因。
- 执行中出现本文未裁定的实现、兼容、清理、能力或验证选择时，把当前任务标记为阻塞并请求用户裁定，不自行扩大范围。
- 全阶段不创建 WIP 或中间提交。唯一提交只能由任务 18 在完成全量验证、最终审计并获得用户明确确认后创建；不得 amend 阶段一提交，不得 push。
- 使用原生 Cargo、npm 和 Docker 入口；AI 执行时遵循仓库 `AGENTS.md` 使用外层命令运行器，但不得把运行器名称写入项目文件。
- 不运行 `cargo clean`。资源测量一律使用 `mktemp -d` 返回的隔离 `CARGO_TARGET_DIR`、默认 Cargo 并发和默认 release profile，并以 200 ms 周期采样。
- 临时数据库、MinIO 容器、Buildx builder、镜像、上下文和测量目录使用 `cyder-stage2-` 前缀或记录下来的准确临时路径；只清理本阶段确实创建并已登记的对象。
- 工作区出现用户或其他任务的改动时必须保留。若改动与本文入口重叠，停止并请求重新对齐，禁止覆盖、reset 或 checkout。

完成目标口径：

| 用户请求 | 执行范围 | 停止条件 |
| --- | --- | --- |
| 完成任务 X | 只执行任务 X | 前置任务、阻塞条件或证据不满足 |
| 完成 C1 | 任务 1—5 | 任一 transform 边界、正确性或中测验证失败 |
| 完成到 C2 | 任务 1—9 | C1 未完成，或 object-store/local 任一必跑检查失败 |
| 完成到 C3 | 任务 1—13 | C2 未完成，或 S3/app 集成、双层测试或边界审计失败 |
| 完成到 C4 | 任务 1—16 | C3 未完成，或宿主、性能、标准 Docker 任一硬门槛失败 |
| 全部完成 | 任务 1—18 | 未解除阻塞、必跑失败、Docker 未成功，或任务 18 等待用户确认 |

## 0.3 全局验证规则

- Rust 代码任务默认运行 `cargo fmt --all -- --check` 和任务中写明的准确 package check/test；完成一个 crate cutover 后必须运行 `cargo check --locked --workspace --all-targets`。
- 正确性、公开行为、数据格式和发布能力是硬门槛。阶段二没有 Docker OOM 例外：标准 `linux/amd64` 冷构建若在默认条件下 OOM，则阶段二阻塞并重新对齐。
- 构建性能不设置百分比门槛，但必须记录 fresh workspace、各新 crate、三次 application-only 的 elapsed、每个 rustc 最大 RSS/VmHWM、Cargo 与直接 rustc 合计 RSS 峰值、样本数、原始 KiB/bytes、中位数、关键 artifacts 和 ELF sections。
- transform benchmark 只验证工具迁移后可运行，不作为吞吐或延迟门槛；结果不得表述为产品性能保证。
- SQLite/PostgreSQL、local/S3 均必须由同一个标准 binary/image 编译拥有；不得通过 feature 裁剪使构建通过。
- 固定 MinIO 使用 `linux/amd64` 镜像 `minio/minio@sha256:a1a8bd4ac40ad7881a245bab97323e18f971e4d4cba2c2007ec1bedd21cbaba2`、随机 loopback 端口、随机凭据和临时数据；验证后精确清理。
- PostgreSQL 17 专项使用受保护的专用数据库 `cyder_r1_migration_smoke` 与 `cyder_r76_migration_test`，分别设置既有 `CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL` 和 `CYDER_R76_POSTGRES_MIGRATION_TEST_URL`，ignored tests 串行运行。
- 禁止项扫描、Cargo tree/metadata、文档链接和 feature 图属于验收，不得因测试通过而省略。

## 0.4 全局禁止项

- 不得改变公开 HTTP API、路由、配置字段、YAML 表达、数据库 schema、迁移、持久化记录、对象 key、对象 bytes、artifact manifest 或运行语义。
- 不得更名 `cyder-domain` 为 `base`，不得新增第五个基础 crate、SSE crate、artifact crate、persistence crate、provider 插件层或空架子。
- 不得把 `IdGenerator` 实例做成全局变量；不得在 transform 生产路径自行构造或默认构造生成器。
- 不得保留 `cyder_api::transform`、旧 quality binary、旧 benchmark 或对象传输旧路径的兼容 re-export/wrapper。
- 不得让 `cyder-transform` 依赖 `cyder-api`、database、应用 config/service，或让其测试通过 dev-dependency 反向依赖应用。
- 不得让 `cyder-object-store` 依赖 `cyder-domain`、`cyder-database`、`cyder-api`、数据库、YAML/env 加载、artifact codec/枚举、应用日志或全局 runtime。
- 不得在对象存储 crate 内压缩、解压、计算 artifact digest、推导业务 key、判断 DB 匹配、运行 reconcile loop 或实现 artifact admission/lifecycle 指标。
- 不得用动态 production trait object 表示后端；生产 facade 必须是精确包含 local/S3 的具体 `ObjectStore` enum。
- 不得同时启用两个后端实例。启动配置仍精确选择 local 或 S3；数据库中存在不同 backend 的 artifact 时继续拒绝启动/切换。
- 不得以 `std::fs` 路径遍历替换 local 的 dirfd/openat/`NOREPLACE`/fsync 安全语义，不得弱化 symlink、绝对路径、protected root 或 namespace marker 校验。
- 不得更改 local staging/final 布局、S3 prefix、multipart/probe/scan 语义或 `.cyder-request-artifact-root-v1` 的名称与内容，不得迁移数据库或重写已存对象。
- 不得把 Alibaba OSS、Azure、GCS 或其他 provider 解释为本阶段范围；“OSS”仅指现有 S3-compatible 实现、AWS SDK、自定义 endpoint 与 MinIO。
- 不得加入新三方依赖。若现有依赖无法支持设计，视为计划过期并请求重新对齐。
- 不得修改 `.github/workflows/**`，不得恢复已退役的路由/重试/回放/告警/System Config/旧成本域，不得引入多租户、RBAC、team/workspace 或终端用户门户。
- 不得调整 swap、sysctl、overcommit、Cargo jobs、release profile、LTO、panic 策略或 production incremental；不得伪造验证、绕过阻塞或在用户确认前提交。

## 1. 背景、目标与范围

- 背景：阶段一已经建立 `cyder-domain` 与 `cyder-database` 的真实编译边界，使 fresh workspace 最大单 rustc RSS 从 `13,205,060 KiB` 降至 `8,346,136 KiB`，但标准 Docker 冷构建仍在 `cyder-api` application rustc 发生 LLVM OOM。
- 起点：干净提交 `444ecdbfcbd92afaf9eded065b818871697d8f2c`。阶段一 OOM 被接受仅用于阶段一收口，不是阶段二退出条件。
- 最终目标：再建立 `cyder-transform` 与 `cyder-object-store` 两个真实 Cargo 边界，在保持所有产品和存储合同不变的前提下，使标准 Docker 镜像完整通过冷构建、缓存失效验证和运行 smoke。
- 架构目标：transform 持有纯协议转换与诊断事实；object-store 持有字节透明的 local/S3 transport；应用继续持有组合、策略、artifact 语义、持久化和运维协调。
- 成功标准：C1—C5 全部完成；目标依赖图无环；旧所有权消失且无兼容层；宿主正确性与双数据库/双存储验证通过；标准 Docker 全部通过；唯一原子提交创建且工作区干净。
- 影响范围：根 workspace、`server`、两个新 crate、transform/quality/bench、artifact/object transport、配置装配、跨边界测试、Docker 构建、架构与操作文档、兼容矩阵和总优化计划。
- 非目标：新业务能力、公开 API/配置/schema 变化、对象数据迁移、CI 重建、吞吐/延迟保证、新云存储 provider、可选能力编译、系统或 Cargo profile 调优。

## 2. 决策摘要

- 已确认需求：
  - package 名为 `cyder-transform`、`cyder-object-store`；目录为 `crates/transform`、`crates/object-store`；均 `publish = false`。
  - 阶段二只有一个最终提交，主题精确为 `refactor: split transform and object store crates`。
  - 标准 binary/image 同时编译 SQLite、PostgreSQL、local 与 S3，但运行时只选择一个对象后端。
- `cyder-domain` 与 ID：
  - 保持 `cyder-domain` 名称；`IdGenerator` 的类型、算法与共享 ID 合同继续位于 `cyder-domain::id`。
  - 应用组合根继续持有唯一 `Arc<IdGenerator>`；transform 通过 `TransformContext` 显式接收同一实例。
- transform 所有权：
  - 迁入四种 wire family 的模型/adapter/policy/capability/media/structured/unified/stream/tool/reasoning/multimodal、audit/diagnostic facts、quality contract 与直接测试。
  - root facade 只公开 context/entrypoints、`SseEvent`、诊断事实与受控 builder、response outcome、usage projection、protocols、reported-cost observation 和 quality 入口；provider payload 等实现细节保持私有。
  - `SseEvent` 与 `to_bytes()` 迁入 transform；应用 `utils::sse` 保留 parser、raw records、body/frame limits 和依赖配置的 transport 行为。
  - 纯 wire reported-cost observation，包括非流式 observation、stream reducer、数字与 canonical parsing，迁入 transform；应用保留 profile 选择、启用决策、evidence 应用/持久化、成本分析和日志。
  - transform 只产出诊断 facts/summaries/failure；`project_transform_segment`、稀疏策略、`DiagnosticDetail` 投影与持久化继续归应用。
  - quality gate 与 benchmark 迁到 transform package；`compatibility_matrix` 继续归应用，只更新引用与所有权检查。
- object-store 所有权：
  - `ArtifactObjectKeyV1`、`ArtifactKindV4`、backend 业务 enum、local final/staging 业务 key 与 nonce 规则留在 domain/应用。应用把它们转换为通用 `ObjectKey`/`StagingObjectKey` 与 `ObjectWriteSpec`。
  - `cyder-object-store` 是字节透明传输层：写入调用方给定的准确 bytes，支持 raw read、conditional write、local staging、S3 multipart、scan、transport health 与结构化错误。
  - artifact gzip、content/object SHA-256、大小、manifest、AlreadyExists 后的复用校验、DB/evidence/reconcile/admission/lifecycle 都留在应用。
  - production facade 为 `ObjectStore::{Local,S3}`。构造与启动探测可异步，日常 reader/writer 方法是显式命名和文档化的 blocking API，并只从 artifact 专用 worker 调用。
  - crate 不持有全局 runtime、thread pool 或 `spawn_blocking`；S3 backend 使用应用注入的 Tokio `Handle` 延续当前阻塞桥接，worker/queue/deadline/shutdown 归应用。
  - transport error 是结构化且脱敏的 operation/kind/class/status/service-code/attempt/retryable；其 `Debug`/`Display` 不暴露 endpoint、bucket、prefix、key、request ID、path、payload、hash 或 secret。应用映射为 `ArtifactFailureCode` 并使用 `cyder_tools::log`。
  - local 继续使用 rustix dirfd/openat/rename `NOREPLACE`/fsync；应用解析 root/protected roots 并传入选项，crate 执行绝对路径、保护关系、marker、symlink 和 traversal 校验。
  - `.cyder-request-artifact-root-v1` 的名称与内容由应用作为 namespace 初始化参数传入，generic crate 不硬编码 artifact 语义。
  - `test-support` 为非默认 feature，只提供 deterministic in-memory store 与 fault scripting；release/production feature graph 不启用。
- 测试与执行：
  - object-store 测 transport 合同；应用测 artifact codec/key/manifest/evidence/DB/reconcile，并各保留一个固定 MinIO transport conformance 与 Artifact+S3 E2E。
  - 顺序固定为：新鲜基线；transform 全量 cutover；中间宿主测量；object-store 合同；应用 codec 解耦；local；S3；应用集成；全量测试；最终宿主测量；标准 Docker；文档、审计、确认、提交。
- 待确认事项：16H 已证明宿主 `vm.max_map_count=65530` 才是 musl rustc/LLVM 分配失败根因，并以 `1048576` 完成真实 cold；用户决定本阶段不持久化该 host 配置。16S 建议因根因修正撤销，不新增 application crate；仅剩 Task 18 展示后的唯一 commit 确认。

## 3. 证据摘要

| 证据来源 | 当前事实 | 支撑决定或任务 |
| --- | --- | --- |
| `Cargo.toml`、Cargo metadata | workspace 当前只有 `server`、`crates/domain`、`crates/database` 三个 package | 任务 2、6 |
| `server/Cargo.toml` | AWS SDK、rustix、flate2、transform quality binary 与 benchmark 仍由 `cyder-api` 直接拥有 | 任务 2、4、6、12 |
| `server/src/transform` | 完整协议转换树仍在 application crate，约 30 处直接调用应用 ID service，并引用应用 SSE 和 reported-cost | 任务 2—4 |
| transform 反向测试引用 | transform 测试直接使用 `service::request_evidence::project_transform_segment` | 任务 3、4 |
| `server/src/utils/sse.rs` | `SseEvent` 与解析器、frame/body limit、config-dependent transport 混在一起 | 任务 2、4 |
| `server/src/service/reported_cost.rs` | wire 数字解析与 reducer 混在应用的 profile/evidence/persistence 责任中 | 任务 2、4 |
| `server/src/bin/transform_quality_gate.rs`、`server/benches/transform_benchmark.rs` | transform 工具仍作为 `cyder-api` target 编译 | 任务 4 |
| `server/src/service/artifact` | 业务 key/codec/manifest/reconcile 与 local/S3 transport、Tokio bridge、probe/scan 混合 | 任务 6—13 |
| `crates/domain/src/request_evidence/artifact.rs` | `ArtifactObjectKeyV1` 当前已属于 domain，而不是待迁入 object-store 的通用 key | 任务 7、12、17 |
| artifact 配置与 bootstrap | tagged enum 精确选择 Local/S3；启动时构造一个 backend；数据库检查拒绝持久化 backend mismatch | 任务 6、12 |
| local 实现与测试 | final key 为 `objects/v1/{shard}/{shard}/{uuid}/{kind}.body.gz`，staging key 为 `staging/v1/{uuid}/{kind}.{nonce}.tmp`，依赖 dirfd/openat/NOREPLACE/fsync 与 marker | 任务 7—9 |
| S3 实现与固定 MinIO 测试 | 已有 custom endpoint、conditional/multipart/probe/scan/reconcile 路径，但 conformance 夹具同时覆盖 artifact 语义 | 任务 10—13 |
| `docs/backend-architecture.md` 与兼容矩阵工具 | 仍把 transform/artifact transport 记为应用所有，并引用旧 quality/测试路径 | 任务 4、17 |
| `Dockerfile` | 已支持 workspace crates、Cargo-chef/cache 和精确权限；标准命令仍构建一个包含全部能力的 `cyder-api` | 任务 16 |
| `task/opt-phase-1.md` | 阶段一宿主收益已通过，但 Docker 在 application rustc LLVM OOM；无最终镜像、热缓存和 runtime smoke 证据 | 任务 1、5、15、16 |

- 事实：阶段一 fresh workspace 为 `214.321 s / 8,346,136 KiB` 最大 rustc RSS；application-only 三样本中位数为 `86.040 s / 8,398,140 KiB`，app rlib/rmeta 为 `232,269,984 / 50,962,194 B`，ELF 为 `104,652,304 B`。
- 事实：阶段一 Docker 失败前 `memory.peak=12,606,967,808 B` 是下界；没有生成可运行镜像，因此阶段二必须补齐完整 Docker 证据。
- 推断：transform 是剩余 application 单编译单元的最大纯计算边界；object-store 只有先从 artifact 业务语义解耦，才能成为无反向依赖的稳定 crate。
- 设计决定：先完成 transform 并做中间测量，明确其独立收益与回归；对象存储按“通用 bytes transport + 应用 artifact adapter”重构，而不是移动目录。

## 4. 目标方案与实施边界

### 4.1 最终依赖图

```text
cyder-api
├── cyder-domain
├── cyder-database ───────> cyder-domain
├── cyder-transform ──────> cyder-domain
└── cyder-object-store
```

- root workspace 最终 members 精确为 `crates/domain`、`crates/database`、`crates/transform`、`crates/object-store`、`server`。
- `cyder-transform` 与 `cyder-object-store` 均不能反向依赖 `cyder-api`；`cyder-object-store` 也不能依赖 domain/database。
- `cyder-api` 保留 controller、proxy、service、config composition、runtime state、evidence、artifact codec/adapter/reconcile 和跨 crate 协调。

### 4.2 transform 边界

- 公开 facade：`TransformContext`、稳定 entrypoints、`SseEvent`、diagnostic fact/summary/failure、受控 builder、response outcome、usage projection、protocol family、reported-cost observation/reducer 与 quality 入口。
- 私有实现：provider payload、adapter、policy、capability、media、structured、unified internals、session 和 audit 实现细节；只在业务调用需要的最小类型上提升 visibility。
- ID：应用构造唯一共享 `Arc<IdGenerator>` 并注入 `TransformContext`；不存在 transform local generator、默认生产 generator 或进程全局 generator。
- SSE：transform 输出唯一 `SseEvent` 并负责 bytes 序列化；应用 parser 将 transport/raw frame 转成该类型并继续执行配置限制。
- reported cost：transform 只观察 wire；应用决定是否启用、采用哪个 profile、如何投影/持久化/计费/记录。
- diagnostics：transform 只给事实；应用拥有证据稀疏策略和 `DiagnosticDetail` 持久化投影。跨边界测试迁到应用测试，不建立反向 dev-dependency。
- 工具：新入口为 `cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick` 与 `cargo bench --locked -p cyder-transform --bench transform_benchmark`；旧 application targets 删除且不保留 wrapper。

### 4.3 object-store 边界

- 通用合同：`ObjectKey`、`StagingObjectKey`、`ObjectWriteSpec`、opaque reader/writer、metadata、conditional outcome、multipart、scan cursor/result、namespace initialization、transport health 和结构化错误。
- 后端：production `ObjectStore` enum 精确包含 Local/S3；创建和 startup probe 可 async，日常 API 明确为 blocking，并在类型/方法文档中声明调用约束。
- local：使用调用方提供的解析后 root/protected roots/marker；验证 key 语法与命名空间；保持当前物理 final/staging 路径、原子 rename、权限和 durability 行为。
- S3：持有 `S3Options` 及 endpoint/bucket/region/prefix/timeout/credential 的已校验和脱敏值、AWS client、conditional/multipart/raw read、probe/scan/abort；不读取 YAML/env。
- health：transport crate 只报告 backend kind、capacity/startup/bucket/versioning/object-lock/lifecycle probes、错误、scan cursor、unknown count 与 head/delete/abort 结果；应用组合运行状态和业务策略。
- bytes：store 对输入输出 bytes 透明。应用 artifact codec 负责 gzip、digest、size、manifest 和 AlreadyExists 后的完整性校验。
- key 映射：domain `ArtifactObjectKeyV1` 与应用 `LocalFinalObjectKeyV1`/`LocalStagingKeyV1`/nonce 规则留在原所有者；应用映射成 generic keys。local 使用 staging；S3 使用 final key 与 multipart upload ID，不持久化 local staging key。
- 错误与日志：store 错误只包含脱敏结构字段，不自行记录业务日志；应用映射错误、更新指标并使用 `cyder_tools::log`，避免上下两层重复日志。

### 4.4 保持不变的外部合同

- 配置字段和 tagged enum 保持原样；应用把解析后的配置映射到 `LocalStoreOptions`/`S3Options`，store 不接触 YAML/env/global config。
- local/S3 二选一运行语义和数据库 backend mismatch 保护保持不变；不支持一次请求双写、主备或两个 backend 同时激活。
- 现存 local directory/staging 布局、S3 physical key/prefix、namespace marker 名称/内容、object bytes、manifest、digest、probe、multipart、scan/reconcile 行为均保持不变。
- 不新增 schema/migration，不重写或搬迁任何已存对象。

## 5. 风险与验证

- 主要风险：transform 隐式依赖应用服务；公开 facade 膨胀；ID 实例分裂；流式 SSE/reported-cost 回归；对象层仍泄漏 artifact 语义；blocking/async 桥接死锁；local 路径安全弱化；S3 multipart 取消或条件写改变；错误脱敏遗漏；test-support 泄漏 release；最终 Docker 仍 OOM。
- 阻塞条件：无法建立目标无环依赖；需要改变外部 API/config/schema/object bytes/key/layout；需要新增三方依赖或第五个 crate；必须同时启用两个 object backend；任何必跑 host 验证失败；标准 Docker 冷构建 OOM 或失败。
- 回归风险：四协议非流式/流式/tool/reasoning/multimodal；诊断 evidence；reported-cost canonical parsing；local symlink/traversal/durability；S3 custom endpoint/conditional/multipart/cancellation/pagination；artifact corruption/missing/reconcile；双数据库与标准镜像能力。
- 不验证的内容：CI 因既定 pre-1.0 重建决定不在本阶段修改；前端因无 UI/API 行为变更不运行；真实生产 bucket/数据库/上游因超出安全范围；吞吐和请求延迟因不属于验收目标。

| 验证项 | 命令或方法 | 必跑 | 当前结果 |
| --- | --- | --- | --- |
| 格式 | `cargo fmt --all -- --check` | 是 | 任务 14 独立重跑通过；`git diff --check` 同时通过 |
| workspace 编译 | `cargo check --locked --workspace --all-targets` | 是 | 任务 14 重跑通过：0 errors、27 个既有 database/transform warnings，无新增 warning |
| workspace 测试 | `cargo test --locked --workspace` | 是 | 任务 14 独立串行运行通过：2165 passed、59 ignored（20 suites，696.32s） |
| transform package | `cargo test --locked -p cyder-transform` | 是 | 任务 14 通过：377 passed（3 suites，0.08s） |
| transform quality | `cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick` | 是 | 任务 14 通过：replay passed、11/11 contract cases、accounting closed、7/7 benchmark checks |
| transform benchmark | `cargo bench --locked -p cyder-transform --bench transform_benchmark --no-run`，并至少运行一次 benchmark | 是 | 任务 14 通过：`--no-run` 16.70s，独立 `-- --quick` 实跑生成 7 rows；只验证工具可用性，不作产品性能保证 |
| transform 边界 | Cargo metadata/tree、公开 API/旧路径/反向依赖/禁止依赖扫描 | 是 | C1 最终通过：rustdoc 仅公开 quality module 与显式 root facade；provider/payload/unified 等模块私有；SSE/reported-cost 唯一；诊断投影归应用；依赖方向仅 `cyder-api -> cyder-transform` |
| object-store package | `cargo test --locked -p cyder-object-store` | 是 | 任务 14 默认 feature 重跑：41 passed、1 ignored（2 suites，0.37s）；固定 MinIO ignored test另行通过 |
| object-store production graph | metadata/tree 与 feature 扫描，确认无 app/domain/database/test-support 泄漏 | 是 | C3 最终通过：normal tree 仅启用 object-store `default`，dev tree 才启用 `test-support`；aws-sdk-s3/rustix 仅由 object-store 持有；无 app/domain/database 反向依赖、dynamic production trait object、global runtime 或 background task |
| blocking 调用边界 | 源码/lint 扫描与 app worker 专项测试，确认无 Tokio task 直接调用 blocking store API | 是 | C3 最终通过：fixed Artifact E2E 发现 timeout future 在 plain worker 预先构造的缺陷；改为进入注入 Handle 后构造/await，并以 plain `std::thread` regression 固化。所有调用方仍经专用 executor/permit + blocking task |
| 日志与脱敏 | `cargo run --locked -p cyder-api --bin log_lint` 加错误 Debug/Display 专项测试 | 是 | 任务 14 lint 退出 0；应用对全部 18 个 store error kind 穷举映射稳定 class，只记录结构化 backend/operation/class/status/code/attempt/retryable，store 不记录业务日志 |
| 持久化边界 | `cargo run --locked -p cyder-api --bin persistence_boundary_lint` | 是 | 任务 14 退出 0；旧 `ArtifactS3KeyPrefix` 唯一源码命中是禁止其重新出现的 lint 规则字面量 |
| 兼容矩阵 | `cargo run --locked -p cyder-api --bin compatibility_matrix -- --check` | 是 | 任务 14 check 通过，YAML valid 且生成 Markdown current |
| SQLite migration | database package clean/upgrade 与 R7.2—R7.6 tests | 是 | 任务 14 clean/empty chain 1 passed、261 filtered（6 suites，3.15s）；R7.2—R7.6 15 passed、5 ignored（5 suites，100.69s） |
| PostgreSQL 17 migration | 两个受保护专库下既有 ignored tests，`--test-threads=1` | 是 | 任务 14 使用单个 PostgreSQL 17 container 和两个受保护专库串行通过：R1 25/25、R7.6 5/5；container 已由 trap 精确删除 |
| local transport | object-store conformance + 应用 artifact local integration/corruption/reconcile | 是 | 任务 12 全量 Artifact suite 再验证：Local/S3 共用 adapter 下 finite/stream、reader、missing/corrupt、DB/evidence 与 reconcile 通过；Local 仍保持 object-store conformance 的路径安全与 durability 合同 |
| S3 transport | 固定 digest MinIO `fixed_minio_object_store_conformance` | 是 | 任务 14 再通过：1 passed、41 filtered（1 suite，1.08s）；空/嵌套 prefix 下完整 generic transport 合同继续成立 |
| Artifact+S3 | 同一固定 MinIO 下 `fixed_minio_artifact_end_to_end` | 是 | 任务 14 再通过：1 passed、1312 filtered（1 suite，6.06s）；完整 Artifact lifecycle/DB/evidence/reconcile 合同继续成立，container/buckets 已清理 |
| 中间宿主资源 | transform release、三次 application-only、artifacts/ELF | 是 | 任务 5 通过：transform release 与三次 app 均成功；原始 200 ms 样本、artifacts、ELF/sections 完整，证据目录 `/tmp/cyder-stage2-transform-AtbnJ3` |
| 最终宿主资源 | fresh workspace、两个新 crate、三次 application-only、artifacts/ELF/sections | 是 | 任务 15 通过：fresh workspace `215.328s / 7,352,124 KiB RSS`；transform `17.934s / 1,165,388 KiB`；object-store `22.501s / 2,285,392 KiB`；app median `82.689s / 7,404,100 KiB`，原始 200ms TSV/JSON、五 package artifacts、ELF/sections 与归因审计位于 `/tmp/cyder-stage2-final-host-d6ca6A` |
| Docker | fresh `linux/amd64` cold build、hot build、三类失效探针、history/权限/non-root/data/health/UI smoke | 是 | 通过：16H以独立0B builder和临时`vm.max_map_count=1048576`完成标准cold，`2610.144s / 11,263,860,736 bytes (10.490288 GiB)`，VMA峰值85,588证明原65,530上限为根因；image/history/permissions/non-root/data/health/UI/asset通过。随后 unchanged hot `6.413s`、22 steps `CACHED`且image ID不变；transform/object-store/application探针分别`550.296/547.460/543.888s`，精确重编集合为`{transform,api}/{object-store,api}/{api}`。四次guard均exit0并恢复host，continuation audit通过 |
| 文档与范围 | 链接、命令、owner、旧路径、禁止项、CI diff、commit scope 审计 | 是 | Task 17文档gate与Task 18全局scope/禁止项审计均通过；CI/Dockerfile/front/domain/database/migrations无diff。当前397个status文件加唯一force-add的phase2文档，共398文件为计划提交范围；真实index仍为空 |
| CI、前端、吞吐/延迟 | 不修改或运行 | 否 | 不适用：明确排除 |

## 6. 最终结论

C1—C4 和任务 1—17 已完成；`cyder-transform` 与 `cyder-object-store` 均形成真实、无环且可独立测试的 Cargo 边界，完整 host/SQLite/PostgreSQL/Local/固定 MinIO gate 全绿。最终同线测量中 fresh workspace 最大 rustc RSS 为 `7,352,124 KiB`，三次纯 application 中位数为 `82.689s / 7,404,100 KiB RSS`，相对任务 1 为 `-5.213% / -10.757%`；相对任务 5 的 sub-1% RSS 波动已经归因为无 feature/owner 泄漏。Task 16 首次Rust1.93 musl cold与16R Rust1.97.1 proof都在约11.3GB builder cgroup占用时由LLVM主动报OOM，但cgroup events、宿主MemAvailable和无限limits始终排除真实内存耗尽。16H证明根因是原`vm.max_map_count=65530`低于rustc约85.6k VMA需求；第二个独立0B builder在临时1048576下以相同源码/Dockerfile/default jobs/profile/features完成正式cold，`2610.144s / 11,364 samples / 11,263,860,736 bytes (10.490288 GiB)`，swap/OOM为0。完整image、history、uid1000、数据写入、health/UI/asset均通过；unchanged hot `6.413s`全部缓存命中，三个独立探针只重编准确自身与下游application。host已恢复65,530且不持久化，16S建议撤销；单run容量基线为10.49GiB，20%余量向上取整为13GiB。现行架构、操作命令、owner、兼容矩阵与总计划已同步并通过Task 17 gate；Task 18提交前全局审计也已通过。当前仅剩用户明确确认、精确stage、唯一提交和提交后的stage2资源清理；确认前index保持为空。

## 7. 文档维护记录

### 7.1 更新历史

| 日期 | 变更 | 原因 | 验证证据 |
| --- | --- | --- | --- |
| 2026-08-28 | 创建阶段二独立执行文档，固化 5 个检查点、18 个任务、transform/object-store 所有权、验证矩阵与提交门禁 | 用户完成 `$grilling` 对齐并明确确认生成任务文档 | 基于提交 `444ecdbfcbd92afaf9eded065b818871697d8f2c` 的只读源码、Cargo、Docker、架构文档和阶段一证据 |
| 2026-08-28 | 任务 1 完成：冻结起点并采集 fresh workspace、三次 application-only、工具/系统和产物基线 | 满足阶段二任何实现修改前的可比基线要求 | `/tmp/cyder-stage2-baseline-AFCQqU` 中的环境、Cargo JSON、200 ms 原始 TSV、汇总、rlib/rmeta、ELF 与 sections；四次 release 构建退出 0 |
| 2026-08-28 | 任务 2 完成：建立 `cyder-transform` package、显式 `TransformContext`、唯一 `SseEvent` 与 reported-cost wire observation/reducer 接缝 | 在完整迁移前先解除 SSE/reported-cost/ID 的应用反向引用，并保持应用组合职责 | package 8 tests、application all-targets、3 组应用专项共 4 tests、fmt、metadata/tree、唯一实现与禁止依赖扫描均通过 |
| 2026-08-28 | 任务 3 完成：迁移四 wire family 的 transform 实现、fixtures、quality contracts 与全部直接测试，所有 ID 创建点改用显式 context，并收窄 crate root facade | 建立真实、无环且可独立验证的纯协议转换编译边界，为任务 4 的工具与应用诊断 cutover 提供稳定入口 | package 375 tests、workspace all-targets、fmt、metadata/tree/inverse tree、应用深层调用/反向依赖/应用投影/ID 构造扫描与 `git diff --check` 均通过 |
| 2026-08-28 | 任务 4 完成：应用全面切到 root facade；quality gate/threshold/benchmark targets 归 `cyder-transform`；新增真实 transform failure 到应用诊断投影测试并验证持久化；兼容矩阵命令更新 | 清除最后的 application transform 工具所有权与跨边界测试缺口，不保留旧 target 或 wrapper | workspace 2200 tests、transform 377 tests、all-targets/fmt、quality 11/11 与 7/7、benchmark no-run/实跑、应用 6+2 专项、compatibility write/check、metadata/tree/旧路径扫描均通过 |
| 2026-08-28 | 任务 5 完成并关闭 C1：最终审计 transform 依赖/API/ID/SSE/reported-cost/诊断所有权，在新隔离 target 采集 transform release、warm build、三次 app-only、artifacts 与 ELF | 证明 transform cutover 是真实编译边界，并用任务 1 同线口径量化 application 编译边界变化 | `/tmp/cyder-stage2-transform-AtbnJ3` 的 5 组 Cargo JSON/200 ms TSV/meta、metrics、rlib/rmeta、ELF/sections；rustdoc/tree/scans、app generator identity、workspace check 与独立 2200 tests 全部通过 |
| 2026-08-28 | 任务 6 完成：新增 `cyder-object-store` workspace package，建立 byte-transparent keys/spec、opaque I/O、conditional/multipart/scan/health、async startup/blocking daily facade、validated/redacted Local/S3 options、structured errors 与非默认 deterministic test-support | 在真实 local/S3 transport 搬迁前冻结无业务语义、无反向依赖且可独立验证的通用合同 | 默认/显式 feature 各 13 tests、package 与 workspace all-targets、fmt、rustdoc、metadata/tree/features、脱敏穷举测试及业务词汇/log/runtime/pool/task/trait-object 扫描全部通过 |
| 2026-08-28 | 任务 7 完成：应用新增 artifact-to-generic adapter，统一生成 final/staging key 与 `IfAbsent` write spec；现有 local/S3 writer 接入该 spec，同时保留应用 codec、业务 key/nonce、manifest/digest 与 AlreadyExists 校验所有权 | 在搬迁真实 transport 前先建立单一业务到通用合同映射，并用固定向量证明物理 key、marker 与对象 bytes 不变 | adapter 4、local key 3、local writer 7、S3 writer 19/client 18/conformance 3、app writer 串行 30/reader 13、domain artifact 11、object-store 13 tests 全过；workspace all-targets/fmt、metadata/tree/features、所有权/duplicate/test-support 扫描通过 |
| 2026-08-28 | 任务 8 完成：把真实 Local root/file/reader/writer/capacity/scan 迁入 `cyder-object-store`，以 concrete fd-backed opaque I/O 保留 nofollow、权限、same-filesystem、fsync 与 `NOREPLACE` 语义，并将 scan 优化为有界活动 dirfd 游标 | 在应用 cutover 前独立证明通用 Local transport 的安全、durability、故障恢复和分页合同，不把 UUID/kind/nonce 等业务解析移入基础 crate | object-store 默认/显式 feature 各 23 tests，其中 Local 10；既有应用 local root/file/scanner/writer 8+4+2+7 tests；package/workspace checks、fmt、normal/inverse tree、syscall/业务/runtime/`std::fs`/锁文件扫描均通过 |
| 2026-08-28 | 任务 9 完成并关闭 C2：bootstrap 构造唯一 `ObjectStore::Local`，应用 writer/reader/reconcile 全面切到 generic facade；删除旧 Local transport 与 application `rustix`，新增 feature-gated InMemory 应用集成层并更新兼容矩阵证据 | 证明 Local transport 的唯一生产所有权已经落在 object-store，同时保留应用 worker、codec、business key、DB/evidence/reconcile、错误与运维状态所有权 | object-store 默认/显式 feature 各 23、local codec 3、app writer 30、reader 14、reconciler 7、app-state 12 tests；workspace/package checks、fmt/diff、normal/dev feature tree、blocking/旧路径/duplicate/runtime 扫描与 compatibility matrix write/check 均通过 |
| 2026-08-28 | 任务 10 完成：把 S3 options、AWS client、custom endpoint/path-style、raw head/read、conditional put 与 multipart create/upload/complete/abort 迁入 object-store concrete S3 backend，并注入应用 Tokio Handle | 在迁移 probe/scan 和应用 lifecycle 前先冻结无业务语义的 S3 核心 bytes transport、条件竞争和结构化错误合同 | object-store 默认/显式 feature 各 31 tests，S3 store/error 专项 3+3；package/workspace checks、Cargo tree、error redaction、runtime/log/config/artifact/dependency 扫描与 fmt/diff 均通过 |
| 2026-08-28 | 任务 11 完成：迁移 S3 bucket/versioning/object-lock/lifecycle/namespace/ordinary/multipart startup gate、object/multipart scan、delete/abort，并完成 Local/S3 concrete facade capability dispatch | 在应用唯一切换前闭合无 artifact/DB/reconcile 策略的 transport 运维合同，明确 multipart upload handle 与 Local staging key 的类型边界 | object-store 默认/显式 feature 各 40 tests，startup/S3 store/facade+Local/contract 专项 6+3+16+2；package all-targets/all-features、workspace all-targets、fmt/diff、normal feature tree、production source-audit 与 trait-object/runtime/task/business-owner 扫描均通过 |
| 2026-08-28 | 任务 12 完成：Artifact bootstrap/writer/reader/reconciler/error/logging 全量切到唯一 object-store adapter，并删除应用旧 Local/S3 transport 与 direct AWS/rustix production dependency | 在固定 MinIO 最终 gate 前闭合应用生命周期所有权和 transport 错误映射，保证业务 key/codec/DB/evidence/reconcile/metrics/logging 不下沉 | Artifact 73、workspace 2164 passed/57 ignored、object-store 默认与 test-support 各 40、config/backend guard 各 1；workspace/package checks、fmt/diff、log/persistence lint、dependency/旧路径/错误映射扫描全部通过 |
| 2026-08-28 | 任务 13 完成并关闭 C3：新增 feature-gated 固定 MinIO fixture，分别运行 generic transport conformance 与 Artifact E2E；修复 live gate 暴露的 S3 reader runtime-entry 时序并完成最终边界审计 | 用职责不重叠的真实网络测试证明 bytes transport 与应用 lifecycle 组合，同时验证 production feature/dependency/blocking/secret/旧路径边界 | 固定 MinIO 两层各 1 passed；object-store 默认/test-support 各 41 passed、1 ignored，Artifact 73 passed、1 ignored；workspace all-targets 27 既有 warnings，matrix/log/persistence/fmt/diff 与 graph/source scans 全过，container/buckets 已清理 |
| 2026-08-28 | 任务 14 完成：重跑完整宿主、tooling、SQLite、PostgreSQL 17 两专库与固定 MinIO 双层正确性矩阵 | 在资源测量和标准 Docker 前建立发布级 host correctness gate，禁止用过滤或 mock 缩小失败面 | workspace 2165 passed/59 ignored；SQLite clean 1 与 R7.2—R7.6 15 passed/5 ignored；PostgreSQL R1 25/25、R7.6 5/5；MinIO 两层各 1 passed；fmt/check/quality/bench/log/persistence/matrix/diff 全绿，临时 containers 已清理 |
| 2026-08-28 | 任务 15 完成：新隔离 target 采集 fresh workspace、transform/object-store 单 crate、依赖 warmup 与三次 application-only，记录五 package/ELF 并完成小幅中测回升归因 | 用任务 1/5 与阶段一完全同线的 200 ms 原始数据验证最终编译边界，区分 application 编译工作集和最终链接产物 | 7 个计入/辅助 build 均 raw JSON success；app median `82.689s / 7,404,100 KiB`，相对任务 1 `-5.213% / -10.757%`；normal graph/test-support/direct dependency/rlib/rmeta 审计无泄漏，证据目录 `/tmp/cyder-stage2-final-host-d6ca6A` |
| 2026-08-28 | 任务 16 阻塞：有效 fresh Buildx cold gate 再次在 musl release application rustc 发生 LLVM OOM；没有 image，后续 Docker gates未运行 | 阶段二验收明确禁止继承阶段一 OOM 例外；标准 cold build失败必须停止并请求重新对齐，不能用 warm cache、能力裁剪或伪造 runtime替代 | `/tmp/cyder-stage2-docker-u03O12`：911.141s/4021 samples，cgroup peak `11,267,878,912 bytes`、rustc RSS `6,922,212 KiB`，events oom/kill=0；failure audit pass、image absent、builder/cache保留 |
| 2026-08-28 | 用户确认在任务 16 内新增 16R Docker compiler-host remediation；恢复 C4 执行但不把首次 OOM 改写为通过 | 原 1—18 编号与顺序保持不变；用最窄 compiler-host proof 验证 Rust 1.97.1 musl，并禁止 jobs/profile/features/系统/能力降级。若 proof 仍 OOM，必须再次请求是否放宽额外 application crate 禁止项 | 用户在已展示当前结论、16R 五步范围和后续顺序后回复“确定”；仓库 `base.Dockerfile`、固定旧 base digest与官方 Rust 1.97.1 Alpine amd64 manifest已完成只读定位 |
| 2026-08-28 | 任务16R完成但proof失败：project-equivalent Rust1.97.1 musl仍在application rustc LLVM OOM；形成只读16S边界建议并再次阻塞 | compiler-host假设已经用零缓存、无降级proof证伪，不能继续替换base或伪造后续gate；按已授权失败分支，任何额外crate必须再次取得用户明确确认 | `/tmp/cyder-stage2-remediation-cbOXvf`：base合同与preflight audit通过；proof 800.510s/3511 samples，cgroup peak `11,299,897,344 bytes`、rustc RSS `7,018,628 KiB`、events oom/kill=0、image absent，`task16r_evidence_audit=pass`；`post-proof-boundary-diagnosis.txt`仅只读建议 |
| 2026-08-28 | 用户授权保持现有修改不变、修改host完成真实Docker cold并监测上限；任务16H完成并解除cold阻塞 | `overcommit_memory=1`的首个0B cold仍失败且已恢复；`max_map_count=1048576` warm probe成功并捕获85,629 VMA，随后第二个0B builder完整cold、image与runtime通过。根因是原`max_map_count=65530`，16S不再需要 | `/tmp/cyder-stage2-host-overcommit-G2tTSy`：正式cold exit0、2610.144s/11,364 samples、kernel peak `11,263,860,736 bytes (10.490288 GiB)`、rustc RSS/HWM `6,904,592/6,904,844 KiB`、VMA `85,588`、swap/OOM=0；13GiB为20%余量向上取整；image `sha256:48fafed...b2ae`、health/UI/asset 200、uid1000/write通过，host已恢复，`task16h_final_audit=pass` |
| 2026-08-29 | Task 16 完成并关闭 C4：在三个彼此独立的原始缓存 builder/context 状态下补齐 unchanged hot 与 transform/object-store/application 三类失效探针 | 避免复用上一个探针修改后的 mutable Cargo target cache造成伪失效；所有 build 保持默认jobs/profile/features和完整image合同，只临时提高VMA上限并逐次自动恢复 | `/tmp/cyder-stage2-task16-continuation-JpBJI9`：hot `6.413s`、22 steps CACHED、image ID与cold相同；三探针`550.296/547.460/543.888s`，重编集合精确为`{cyder-transform,cyder-api}`、`{cyder-object-store,cyder-api}`、`{cyder-api}`；四个guard exit0、host恢复、contexts各仅一处注释diff、`task16_continuation_audit=pass` |
| 2026-08-29 | Task 17 完成：同步五 package 架构/owner、transform quality/benchmark入口、object-store/application边界、Docker build-host事实、兼容矩阵和总计划 | 让现行操作与生成文档匹配最终实现，同时保留阶段一OOM及阶段二低-map失败的历史语义，不把临时host前置写成默认成功 | matrix `--write/--check` current；Task17文档链接/路径/旧命令脚本`task17_doc_audit=pass`；`cargo fmt --all -- --check`与`git diff --check`通过；host仍为`65530/overcommit=0` |
| 2026-08-29 | Task 18提交前审计完成并停在用户确认门禁：复核全scope、依赖/owner/禁止项、第5节结果、原始证据SHA、Docker/host资源与计划stage/cleanup | 先证明唯一提交可以原子包含终态实现和文档，并确保确认前index、证据和资源不发生变化 | `/tmp/cyder-stage2-task18-precommit-audit.sh` exit0；新crate tests `377`与`41 passed/1 ignored`、workspace all-targets 0 error/27既有warnings、quality 11/11+7/7、log/persistence lint、matrix/docs/fmt/diff全绿；四组Docker core SHA全部OK，七个证据目录约8.9GiB均在，index为空 |

### 7.2 完成情况检查记录

| 日期 | 关键检查证据范围 | 检查结论 | 用户确认 | 追加任务 |
| --- | --- | --- | --- | --- |
| 2026-08-28 | 仅完成实施前设计对齐，尚未执行代码或验证 | 不适用：等待任务 1 | 不适用 | 无 |
| 2026-08-28 | 任务 1 的 HEAD/clean、环境、fresh release、三次应用样本、Cargo JSON、产物和仓库无内容改动证据 | 通过：任务 1 全部验收项有直接证据，允许进入任务 2 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 2 的 manifest/root facade、context 注入、SSE/reported-cost 唯一实现、package/app tests 与 Cargo graph | 通过：任务 2 全部验收项有直接证据，允许进入任务 3 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 3 的四协议实现与 fixtures 所有权、root facade、显式 ID context、transform facts tests、375 个 package tests、workspace all-targets 与依赖/禁止项扫描 | 通过：任务 3 全部验收项有直接证据；仅剩任务 4 明确拥有的旧 quality/benchmark target 与阈值路径，允许进入任务 4 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 4 的应用 root facade 调用、真实跨 crate 诊断投影、SQLite evidence persistence、新 quality/bench targets、compatibility matrix、workspace 全量测试和旧 target/path 扫描 | 通过：任务 4 全部验收项有直接证据；application 旧 transform module/bin/bench 均为零，允许进入任务 5 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 5 的 Cargo graph/features、rustdoc root、私有模块、SSE/reported-cost 唯一性、诊断投影、共享 ID、隔离 release/app 三样本、artifacts/ELF 和独立 workspace gates | 通过：任务 5 全部验收项有直接证据，C1 完成，允许进入任务 6/C2 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 6 的 workspace manifest、公开 generic contract、Local/S3 concrete facade、validated/redacted options、structured errors、deterministic test-support、默认/测试 feature graph、rustdoc 与禁止依赖/业务/runtime/log/trait-object 扫描 | 通过：任务 6 全部验收项有直接证据；没有迁移真实后端、artifact key/codec 或 config，允许进入任务 7 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 7 的 domain/business key 与 codec 所有权、generic adapter、local/S3 精确物理 key、namespace marker、gzip/digest/size 固定向量、finite/stream/AlreadyExists 测试、production feature graph 与 config/schema/duplicate 扫描 | 通过：任务 7 全部验收项有直接证据；一次既有 Tokio 关停时序测试在并行套件中抖动，独立复跑及完整 writer 串行 30 tests 均通过且未忽略；真实 transport 未提前迁移，允许进入任务 8 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 8 的 public Local facade、dynamic marker/layout/modes、dirfd/openat nofollow、same-filesystem、finite/stream/head/read/delete/capacity、IfAbsent/NOREPLACE、abort/partial failure、symlink/type/permission 负例、200 unknown 有界 pagination、Cargo graph 与所有权扫描 | 通过：任务 8 全部验收项有直接证据；store 真实 Local I/O 已迁移且无业务解析/`std::fs` fallback，旧应用 transport 按任务边界保留到任务 9 唯一切换，允许进入任务 9 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 9 的 bootstrap/marker/options、唯一 Local store、writer/reader/reconcile facade、真实 Local 与 InMemory 应用矩阵、DB/evidence、blocking call 分类、生产/dev feature tree、旧 transport/dependency/duplicate 扫描与兼容矩阵 | 通过：任务 9 全部验收项有直接证据；production 仅经统一 Local facade，旧 root/file/reader/scanner/fd transport 和 application rustix 均消失，store 无 runtime/pool/spawn，C2 完成并允许进入任务 10/C3 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 10 的 generic S3 options/client/config、注入 runtime、prefix/raw reader、conditional put、multipart ordering/size/abort、SDK status/service/retry mapping、fault scripting、Cargo graph 与禁止 owner/runtime/log 扫描 | 通过：任务 10 全部验收项有直接证据；S3 core transport 已在 object-store concrete enum 中实现且不含 artifact/config/log/runtime ownership，probe/scan 与应用切换严格留给任务 11—12，允许进入任务 11 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 11 的 startup probe 顺序/fail-closed/清理、namespace marker/unknown facts、lifecycle policy、object/multipart pagination cursor、opaque upload abort、Local/S3 capability dispatch、workspace/package gates、Cargo graph 与 production owner/runtime/task/trait-object 扫描 | 通过：任务 11 全部验收项有直接证据；统一 facade 的 transport 能力已闭合，generic crate 不解析 Artifact UUID/kind、不做 DB/grace/orphan/reconcile，旧应用 S3 transport 仅按任务边界保留到任务 12 唯一切换，允许进入任务 12 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 12 的唯一 backend 构造、DB mismatch guard、finite/stream/reader/integrity/evidence/reconcile/runtime/error/logging、blocking worker、production dependency/旧路径/duplicate transport 扫描，以及完整 workspace/package/lint gate | 通过：任务 12 全部验收项有直接证据；所有 Artifact I/O 仅经统一 facade，应用仍拥有业务策略，旧应用 S3/Local transport 和 direct AWS/rustix 已消失，允许进入任务 13 固定 MinIO 双层验证 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 13 的 fixed MinIO transport/application 双层 gate、plain worker reader regression、Local/test-support S3/full Artifact suites、normal/dev feature graph、inverse SDK tree、secret/error/log/persistence、blocking/source/旧 path/reference 和资源清理审计 | 通过：两层真实网络职责分离且均通过；发现的 runtime-entry 缺陷已修复并有独立回归，production graph/owners 零违规，C3 完成并允许进入任务 14/C4 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 14 的 fmt/workspace/package/quality/benchmark/lint/matrix、SQLite clean 与 R7.2—R7.6、PostgreSQL 17 两专库 30 个 ignored tests、固定 MinIO 两层和资源清理 | 通过：全部 host correctness 硬门槛退出 0，双数据库与双存储证据完整，无新增 warning 被隐去；允许进入任务 15 最终资源测量 | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 15 的 fresh workspace、两个新 crate、app warmup/三样本、Cargo JSON/TSV、五 package artifacts、ELF/sections、三条基线对比和 application RSS 归因审计 | 通过：全部 measured builds 成功且原始值可复算；相对任务 5 的 sub-1% RSS 回升有重叠样本且 rlib/rmeta 下降，normal/dev feature 与 inverse SDK graph 证明无边界错误；允许进入任务 16 Docker gate | 不适用：本次检查不涉及提交或新增任务 | 无 |
| 2026-08-28 | 任务 16 的 builder/image/context 前置状态、排除的 registry timeout、fresh proxy-enabled builder、cold plain log、200ms cgroup/process samples、events/limits/context/image/CI/resource audit | 未通过并阻塞：有效 cold build唯一根因是 application rustc LLVM OOM；无 hard-limit/cgroup OOM或其他 compile/link error，但无 image且阶段二无例外，不能进入 hot/probes/runtime 或任务 17—18 | 待用户确认是否新增前置优化/重设计任务并重新对齐 | 待确认；不得直接追加 |
| 2026-08-28 | 首次 Task 16 failure package、阻塞诊断、仓库 `base.Dockerfile`、旧 project base合同与 Rust 1.97.1 Alpine amd64 manifest | 通过重新对齐：选择最窄 compiler-host proof；不修改 Cargo jobs/profile/features/能力，不引入额外 crate，不推送 registry。16R 仅为任务 16 的授权前置子任务，不创建 Task 19 或改变 1—18 顺序 | 用户回复“确定” | 在任务 16 内新增 16R；若 proof仍 OOM，重新请求第二层裁定 |
| 2026-08-28 | 16R base provenance/package/env/linkage、fresh proof builder/cache/context、cold plain log、3511组200ms samples、events/limits/image/CI/source/resource audit，以及application模块依赖方向 | 未通过并再次阻塞：Rust1.97.1/LLVM22.1.6仍在同一application lib rustc allocation abort，RSS未下降且无image；compiler-host路线停止。只读审计推荐恰好一个`cyder-application`作为16S，不允许未授权实施 | 待用户第二次确认是否放宽额外application internal crate禁止项 | 待确认；建议在任务16内新增16S，不改变1—18编号 |
| 2026-08-28 | 16H overcommit失败对照、max-map warm/VMA proof、第二个0B builder正式cold、image/history/runtime/host回滚/context/status/evidence SHA审计 | 部分通过并解除cold阻塞：原`vm.max_map_count=65530`低于rustc实测85,588 VMA；临时1048576下标准cold exit0，kernel peak10.490288GiB、swap/OOM为0，image与runtime通过，host/source均恢复/不变。任务16尚余hot与三类失效探针 | 用户明确要求保持修改不变、修改host让构建通过并测量；未授权持久化 | 在任务16内新增16H记录；撤销16S建议，不改变1—18编号 |
| 2026-08-29 | Task 16 unchanged hot、三个独立无语义注释context、三份原始cache provenance、plain logs、精确workspace crate编译集合、image、guard/host/source/context/CI与SHA审计 | 通过：hot全缓存且image identity不变；三个探针均成功并只失效准确crate与必要下游application；无OOM/失败签名，host与仓库源码恢复/不变。Task 16/C4完成，允许进入Task 17/C5 | 用户明确要求继续完成Task 16剩余项、17和18提交前审计；唯一commit仍须最终展示后再次确认 | 无；沿用任务1—18与16H授权边界 |
| 2026-08-29 | Task 17 的五 package docs/owner/commands、`ArtifactObjectKeyV1`归属、阶段二实测与Docker偏差、compatibility matrix write/check、链接/路径/旧命令/fmt/diff/host恢复状态 | 通过：现行文档与实现一致，生成矩阵current，阶段一历史未改写，Task17全部验收完成；允许进入Task18最终审计 | 不适用：尚未展示Task18完整commit scope，不能复用此前“继续完成”作为提交确认 | 无；保持唯一提交门禁 |
| 2026-08-29 | Task 18的HEAD/branch/commit-count/index、397个status文件与phase2文档、五package graph、transform/object-store/application owners、Cargo.lock第三方变化、Task14/15/16/17 gates、四组SHA、七目录与全部stage2 Docker资源 | 通过提交前审计：无scope/禁止项/证据缺口，计划398文件；host为65530/0且无活动Cargo/rustc。Task18保持进行中，必须先展示结果并取得本次明确commit确认 | 待用户确认；此前“继续完成”只授权审计，不作为创建提交授权 | 无；确认后按既定唯一提交和精确清理执行 |

## 8. 任务清单

### 8.1 检查点规划

| 检查点 | 目标阶段 | 覆盖任务 | 前置要求 | 完成条件 | 必跑验证 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| C1 | 冻结基线并完成 transform 全量 cutover | 1—5 | HEAD/工作区符合基线 | transform、SSE event、wire reported-cost、quality/bench 归新 crate；应用显式注入 ID/context；旧模块和 targets 消失；中间性能证据完成 | fresh 基线、workspace check/test、transform tests/quality/bench、边界审计、中测 | 已完成（任务 1—5/5） |
| C2 | 建立 object-store 合同并完成 local cutover | 6—9 | C1 已完成 | generic byte contract、错误/options/test-support 稳定；artifact codec/key 解耦；local 安全语义与物理布局不变；应用只经 facade 使用 local | package/app tests、local conformance、安全与 blocking 边界、Cargo tree | 已完成（任务 6—9/4） |
| C3 | 完成 S3 与 Artifact 全量集成 | 10—13 | C2 已完成 | S3 conditional/multipart/probe/scan 迁移；统一 enum 完成；应用 adapter/reconcile/error/logging 完成；两层 MinIO 测试通过；旧 transport 消失 | object-store/app tests、固定 MinIO 两层验证、边界/脱敏/feature 审计 | 已完成（任务 10—13/4） |
| C4 | 完成全量正确性、最终资源与标准 Docker | 14—16（含16R与16H；16S撤销） | C3 已完成 | 全部 host gate 通过；最终同线数据完整；标准 Docker cold/hot/invalidation/runtime 全通过 | workspace/双数据库/双存储/tooling、资源采样、Buildx/runtime smoke | 已完成（任务14—16/3；包含失败对照与host根因修正） |
| C5 | 文档、最终审计和唯一提交 | 17—18 | C4 已完成 | 现行文档一致；scope/禁止项/资源审计通过；用户确认；唯一提交创建；工作区干净 | 文档扫描、git diff/status/log、完成情况检查 | 进行中（Task 18；Task 17已完成） |

### 8.2 任务概览

| 任务 | 检查点 | 标题 | 优先级 | 任务量 | 风险 | 阶段 | 主要验证 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | C1 | 验证起点并采集阶段二新鲜宿主基线 | P0 | L | 高 | 基线 | HEAD/clean、fresh workspace、应用三样本、工具与系统快照 |
| 2 | C1 | 建立 cyder-transform 骨架与无环接口接缝 | P0 | M | 高 | 共享基础 | metadata、package check、context/SSE/reported-cost seam tests |
| 3 | C1 | 完整迁移 transform 实现与内部测试 | P0 | L | 高 | 核心实现 | transform tests、workspace all-targets |
| 4 | C1 | 切换应用调用方、工具和跨边界诊断测试 | P0 | L | 高 | 核心实现 | app/workspace tests、quality/bench、matrix、旧路径扫描 |
| 5 | C1 | 审计 transform 边界并采集中间构建资源 | P0 | L | 高 | 验证测量 | tree/API/ID 审计、transform release、应用三样本 |
| 6 | C2 | 建立字节透明 object-store 合同与测试支持 | P0 | L | 高 | 共享基础 | package tests、error redaction、feature/tree 审计 |
| 7 | C2 | 在应用内解耦 artifact codec、业务 key 与 transport | P0 | L | 高 | 核心实现 | codec/key/manifest/AlreadyExists tests |
| 8 | C2 | 迁移 local transport 与路径安全合同 | P0 | L | 高 | 核心实现 | local conformance、安全/durability/cancellation tests |
| 9 | C2 | 完成 local 应用切换与 C2 边界审计 | P0 | M | 高 | 集成验证 | local artifact integration、blocking/旧路径/tree 审计 |
| 10 | C3 | 迁移 S3 options、client、条件写和 multipart | P0 | L | 高 | 核心实现 | mocked/fault tests、conditional/multipart/cancellation |
| 11 | C3 | 迁移 S3 probe/scan 并完成统一 blocking facade | P0 | L | 高 | 核心实现 | probe/pagination/unknown/head/delete/abort tests |
| 12 | C3 | 完成 Artifact adapter、reconcile、错误和日志切换 | P0 | L | 高 | 应用集成 | finite/stream/DB/evidence/reconcile/error mapping tests |
| 13 | C3 | 执行双层对象存储验证与最终边界审计 | P0 | L | 高 | 集成验证 | local/test-support/MinIO 两层测试、feature/secret/旧路径扫描 |
| 14 | C4 | 执行完整宿主正确性矩阵 | P0 | L | 高 | 测试验证 | workspace、tooling、SQLite、PostgreSQL、MinIO |
| 15 | C4 | 采集阶段二最终宿主构建资源与产物 | P0 | L | 高 | 测试验证 | fresh workspace、两个新 crate、应用三样本、artifacts/ELF |
| 16 | C4 | 验证标准 Docker 冷热构建、缓存失效和运行时 | P0 | L | 高 | 发布边界 | fresh Buildx、三类 probe、permissions/non-root/health/UI |
| 17 | C5 | 同步架构、操作、兼容矩阵与总计划文档 | P1 | M | 中 | 文档审计 | matrix write/check、owner/command/link/历史语义扫描 |
| 18 | C5 | 最终审计、用户确认、唯一提交与资源清理 | P0 | L | 高 | 用户/发布 | scope/gates/resources audit、confirmation、commit、clean tree |

### 8.3 任务详情

#### 1. 验证起点并采集阶段二新鲜宿主基线

- 状态：已完成；进度：100%；检查点：C1；优先级：P0；任务量：L；上下文风险：高。
- 目标：在任何实现改动前冻结可比起点，不能直接复用阶段一历史数据代替阶段二基线。
- 前置与阻塞：HEAD 必须精确为 `444ecdbfcbd92afaf9eded065b818871697d8f2c`，分支为 `dev/request-evidence-payload-analysis`，tracked worktree 无修改；若不满足，停止并进行计划过期审计。
- 实施入口：根 workspace、`server`、隔离 `CARGO_TARGET_DIR`、系统 `/proc`/cgroup/Docker 只读信息。
- 实施内容：
  - 记录 Git、Rust/Cargo/rustc、Docker/Buildx、kernel、CPU、内存、swap、overcommit、cgroup 版本与 limit。
  - 在单一新临时 target 中运行一次 `cargo build --locked --workspace --release`，随后以同线方法强制仅重建 `cyder-api` 三次；不得 `cargo clean` 或改 jobs/profile。
  - 200 ms 采样 Cargo 进程树，记录 elapsed、各 rustc RSS/VmHWM、合计峰值、样本数；记录 domain/database/app rlib/rmeta、最终 ELF 大小与 sections。
  - 将原始证据目录、命令、环境和汇总写入本任务实际完成记录，不把临时测量文件加入仓库。
- 不纳入：Docker 构建、吞吐/transform benchmark、任何代码或 manifest 修改。
- 验收标准：所有基线构建成功；三样本完整且计算中位数；记录值可由原始采样复算；阶段一数据仅作历史对照。
- 必跑验证：`git status --short`、`git rev-parse HEAD`、`cargo metadata --locked --no-deps`、fresh workspace release、三次 application-only release、artifact/ELF 检查。
- 实际完成：
  1. 在任何实现改动前确认分支为 `dev/request-evidence-payload-analysis`、HEAD 精确为 `444ecdbfcbd92afaf9eded065b818871697d8f2c`，tracked worktree 为空；测量结束后 `git status --short`、`git diff --check` 和 `git diff -- server/src/lib.rs` 仍为空。
  2. 环境为 `rustc 1.97.1 (8bab26f4f 2026-07-14)`、`cargo 1.97.1`、Docker Engine `29.4.1`、Buildx `0.33.0`、Linux `6.1.0-44-amd64`、Ryzen 9 7950X/32 CPU、`130,978,892 KiB` 内存、无 swap、`vm.overcommit_memory=0`、cgroup v2 且当前 session 的 memory/pids/cpu 均无额外硬限制；开始前 load average 为 `0.31/0.52/0.58`，`MemAvailable=110,243,580 KiB`，无其他 Cargo/rustc 构建。
  3. 创建准确目录 `/tmp/cyder-stage2-baseline-AFCQqU` 与隔离 target `/tmp/cyder-stage2-baseline-AFCQqU/target`，使用默认 Cargo 并发、默认 release profile 和 200 ms 休眠周期采样；未运行 `cargo clean`，未调整 swap、sysctl、overcommit、jobs 或 profile。
  4. fresh locked workspace release 成功：elapsed `226.095 s`、最大单 rustc 当前 RSS `8,253,384 KiB`、最大观测 VmHWM `8,285,176 KiB`、Cargo+rustc 合计 RSS 峰值 `8,369,496 KiB`、857 个样本。
  5. 同一热依赖 target 中仅更新 `server/src/lib.rs` mtime 后完成三次 application-only release。原始样本依次为：`87.412 s / 8,296,536 KiB RSS / 8,320,256 KiB VmHWM / 8,400,108 KiB 合计峰值 / 339 样本`；`87.237 s / 8,372,580 / 8,398,752 / 8,475,932 KiB / 338 样本`；`86.662 s / 8,227,040 / 8,360,120 / 8,330,684 KiB / 335 样本`。逐字段中位数为 `87.237 s / 8,296,536 KiB RSS / 8,360,120 KiB VmHWM / 8,400,108 KiB 合计峰值`；阶段一最终宿主数据只作为历史对照，当前波动未被解释为实现收益。
  6. package 产物为：domain rlib/rmeta `12,183,924 / 9,676,235 bytes`，database `128,376,494 / 114,559,425 bytes`，application `232,269,984 / 50,962,194 bytes`。未 strip 最终 ELF 为 `104,652,304 bytes`，Build ID 为 `5f5d3f1ade7f9b2f07f12febe51db469ee441966`。
  7. ELF section total 为 `61,028,086 bytes`，其中 `.text=41,737,934`、`.rodata=4,501,008`、`.eh_frame=4,981,344`、`.data.rel.ro=3,192,128 bytes`；完整 `size -A` 与 `readelf -S -W` 输出已保存。
- 验证记录：
  1. `git status --short`、`git rev-parse HEAD`、`cargo metadata --locked --no-deps --format-version 1`：通过；metadata 精确显示实施前 workspace 只有 domain/database/application 三个 package。
  2. `cargo build --locked --workspace --release --message-format=json-render-diagnostics` 与 `cargo build --locked -p cyder-api --release --message-format=json-render-diagnostics` ×3：全部退出 0，四份 Cargo JSON 均以 `build-finished.success=true` 收口，样本 TSV 均非空。release stderr 保留既有 database dead-code 和 application unreachable-pattern warnings，没有编译错误。
  3. `stat`、`file`、`readelf -n`、`readelf -S -W`、`size -A`：通过；证明三个 package 的 rlib/rmeta 及 application ELF 存在且非空，并记录未 strip、Build ID 和完整 sections。
  4. 原始证据完整性检查：Cargo metadata `26,705 bytes`，四份 samples TSV 分别为 `40,121 / 15,937 / 15,896 / 15,731 bytes`；汇总可由逐样本 rustc/samples TSV 复算。
  5. 测量后 load average 为 `1.68/3.54/2.57`、`MemAvailable=110,147,900 KiB`、仍无 swap和活动 Cargo/rustc；临时目录约 `2.0 GiB`。仓库内容未变化。
- 后续备注：原始证据位于 `/tmp/cyder-stage2-baseline-AFCQqU/{environment.txt,environment-supplement.txt,cargo-metadata.json,workspace-cold*,app-1*,app-2*,app-3*,metrics-summary.txt,artifact-sizes.txt,cyder-api-*}`；目录登记为任务 1 专用资源，保留到任务 18 审计后精确清理。

#### 2. 建立 cyder-transform 骨架与无环接口接缝

- 状态：已完成；进度：100%；检查点：C1；优先级：P0；任务量：M；上下文风险：高。
- 目标：先建立可编译的新 package 和解除反向依赖所需的最小接口，不复制完整实现或保留长期桥接。
- 前置与阻塞：任务 1 已完成；若接缝需要 transform 依赖应用、额外 crate 或新三方依赖，阻塞。
- 实施入口：根 `Cargo.toml`、`server/Cargo.toml`、`crates/transform`（新增）、应用组合根、`server/src/utils/sse.rs`、`server/src/service/reported_cost.rs`。
- 实施内容：
  - 新增 `cyder-transform`（`publish = false`）及 workspace member/dependency，只依赖 `cyder-domain` 和 transform 本身实际需要的现有三方依赖。
  - 定义窄 root facade 与 `TransformContext`；组合根把既有唯一 `Arc<IdGenerator>` 显式注入，禁止 production default/local/global generator。
  - 把唯一 `SseEvent`/`to_bytes()` 和纯 wire reported-cost observation/reducer/parsing 先迁入新 crate；应用 parser/config/profile/evidence 保留并切换到新类型。
  - 用最小测试锁定 SSE bytes、canonical cost parsing、reducer 和 ID 注入；任何过渡引用必须在本任务结束前形成无环绿色状态。
- 不纳入：完整 provider adapter 迁移、quality/bench 迁移、诊断投影重写。
- 验收标准：新 crate 独立编译测试；应用编译；SSE/cost 只有一个生产类型/实现；依赖图无 transform -> app。
- 必跑验证：`cargo fmt --all -- --check`、`cargo test --locked -p cyder-transform`、`cargo check --locked -p cyder-api --all-targets`、metadata/tree 与 duplicate type 扫描。
- 实际完成：
  1. 新增 workspace member/dependency `cyder-transform`（`crates/transform`、`0.1.0`、edition 2024、`publish = false`），root facade 只公开 `TransformContext`、`SseEvent`、`observe_non_stream_body` 与 `ReportedCostStreamReducer`。direct dependencies 精确为 `bytes`、`cyder-domain`、`serde`、`serde_json`、`sha2`，均为仓库既有依赖。
  2. `TransformContext` 只允许显式接收 `Arc<IdGenerator>`，无 `Default`、local/global fallback 或静态 generator；`AppStateBuilder` 用其已持有的同一 `Arc` 构造 context，`AppState` 保存并以 pointer identity 专项断言它与 database/application generator 相同。
  3. 将唯一 `SseEvent` 与 `to_bytes()` 迁入新 crate；应用 `utils::sse` 只保留 parser、raw records、body/frame limits 和 `SseResponseConfig` 行为。所有 transform、proxy、测试和 benchmark 调用方均改为直接引用新 crate 类型，没有旧路径 re-export。
  4. 将 non-stream observation、stream reducer、exact decimal parser、canonical details/hash/bounds 迁入新 crate；应用继续选择 `ReportedCostProfile`、决定启用时机，并负责 evidence apply/persistence/logging。旧 `server/src/service/reported_cost` 生产模块与实现已删除。
  5. 新 crate 保留并扩充 SSE bytes、canonical numeric/details、stream reducer 和显式 ID 注入测试；原 reported-cost “观察不改变同 wire/cross-wire 输出”断言迁到应用 transform stream tests，request evidence 单次应用测试继续留在应用。
- 验证记录：
  1. `cargo fmt --all -- --check`：退出 0。
  2. `cargo test --locked -p cyder-transform`：退出 0，8 tests passed（context 1、SSE 2、reported-cost/decimal 5）。
  3. 首次 `cargo check --locked -p cyder-api --all-targets` 发现旧 benchmark 仍导入私有的 application SSE 路径（`E0603`）；改为 `cyder_transform::SseEvent` 后完整重跑退出 0。最终结果为 0 errors、6 个任务 1 已存在的 database dead-code warnings。
  4. `cargo test --locked -p cyder-api reported_cost_observation -- --nocapture`：2 passed；分别覆盖 reducer 不改变输出和 evidence profile/single-assignment。`app_state_exposes_target_module_handles`：1 passed，执行同一 generator 注入断言。`test_event_to_bytes`：1 passed，确认应用 parser 侧继续使用同一 bytes 合同。
  5. `cargo metadata --locked --no-deps --format-version 1` 与 `cargo tree --locked -p cyder-transform --edges normal`：新 package 存在，只有已裁定 direct deps；`cargo tree --locked -p cyder-api -i cyder-transform --edges normal` 精确为 `cyder-api -> cyder-transform`，无反向 application/database/config 依赖。
  6. 源码扫描：`SseEvent`、`observe_non_stream_body`、`ReportedCostStreamReducer` 各只有新 crate 一份定义；旧 `crate::utils::sse::SseEvent`、`cyder_api::utils::sse::SseEvent`、`service::reported_cost` 调用为零；新 crate 中 `cyder_api`、`cyder_database`、`crate::service`、`crate::config`、`OnceLock`、静态 `IdGenerator` 为零。`git diff --check` 通过。
- 后续备注：任务 2 只建立并切换已裁定接缝；provider adapter、diagnostics、quality/bench 的完整所有权迁移严格留给任务 3—4。任务内唯一临时编译红态已修复且未遗留。

#### 3. 完整迁移 transform 实现与内部测试

- 状态：已完成；进度：100%；检查点：C1；优先级：P0；任务量：L；上下文风险：高。
- 目标：把四 wire family 的完整纯转换编译单元和直接测试迁入新 crate，保持所有协议行为。
- 前置与阻塞：任务 2 完成；无法通过显式 context/纯合同解除应用引用时阻塞，不得扩大公开 facade 规避设计。
- 实施入口：`server/src/transform/**`、`crates/transform/src/**`、transform fixtures/snapshots/tests。
- 实施内容：
  - 迁移协议模型、转换、流式、tool/reasoning/multimodal、adapter/policy/capability/media/structured/unified/session/audit/quality contracts 及直接单元测试。
  - 将应用 ID service 调用改为 `TransformContext` 的共享生成器；审计所有 ID 创建点和并发/确定性测试。
  - 私有化 provider payload 等内部模块，只从 root 暴露已确认 facade；应用深层调用改用受控 entrypoint，不创建 prelude。
  - 把原来依赖 `project_transform_segment` 的测试拆成 transform facts 测试；应用投影断言留待任务 4。
- 不纳入：应用 request evidence sparse policy、provider/model selection、上游执行、路由或持久化。
- 验收标准：transform 全部内部测试归新 package；四协议关键路径通过；没有应用/database/config 反向依赖；应用 workspace all-targets 为绿。
- 必跑验证：`cargo test --locked -p cyder-transform`、`cargo check --locked --workspace --all-targets`、transform source 中 `crate::service`/`crate::config`/应用路径扫描。
- 实际完成：
  1. 将原 `server/src/transform/**` 的 adapter、audit、capability、diagnostics、facade、media、policy、四 provider payload/转换、request/response、stream/session、structured、unified、wire、quality contracts、fixtures 与全部直接测试迁入 `crates/transform/src/transform/**`；应用旧 module declaration 和生产源码目录已删除，direct-execution 应用 fixture 单独归回 `server/src/proxy/testdata/direct_execution`。
  2. 所有会合成 Responses/Gemini/Anthropic/OpenAI ID 的 request、response 与 stream 路径均显式接收 `TransformContext`，`StreamTransformer` 持有同一 context clone；应用 `AppState` 注入其唯一 `Arc<IdGenerator>`。新 crate 的 production 路径没有 local/global/default generator，测试 helper 是唯一测试构造入口。
  3. 新增 cloned `TransformContext` 的 8 线程、2,048 ID 并发唯一性测试；保留现有 provider/facade 的重复转换确定性与前缀/shape 断言。四协议 non-stream、stream、tool、reasoning、multimodal、structured、usage、terminal/error 与 audit facts 测试全部由新 package 直接运行。
  4. crate root 使用显式 re-export 列表公开 context、受控 transform/validation/stream/usage/quality/diagnostic/reported-cost 入口；`providers`、payload、adapter、policy、media、structured、unified 等模块均为私有。应用生产调用已改用 root facade，未建立 prelude、兼容 re-export 或深层模块调用。
  5. transform 测试不再引用 `project_transform_segment` 或 `DiagnosticDetail`，只断言 transform facts/summaries/failures；应用侧 sparse policy、投影和持久化覆盖保留给任务 4。provider/model selection、runtime execution、request evidence 与 persistence 所有权未移入新 crate。
- 验证记录：
  1. `cargo test --locked -p cyder-transform`：最终退出 0，375 tests passed（2 suites）；首次编译发现 2 个测试仍使用旧模块级 `transform_result_with_usage` 路径，切到正式 root entrypoint 后完整重跑通过。
  2. `cargo check --locked --workspace --all-targets`：最终退出 0，0 errors；首次检查发现 stream 子测试通过父模块通配符继承 2 类内部 re-export（20 个编译错误），改为测试模块显式导入 root 类型后完整重跑通过。最终只报告既有 database 与当前 crate 私有 unified helper 的 dead-code warnings。
  3. `cargo fmt --all -- --check`：最终退出 0；首次检查识别批量签名迁移的格式差异，`cargo fmt --all` 在 15 处行尾空格上中止，精确清理 6 个命中文件后格式化并完整重跑通过。
  4. `cargo metadata --locked --no-deps --format-version 1`、normal/dev `cargo tree` 与 inverse tree：`cyder-transform` 为独立 workspace package；dev dependency 仅 `tempfile`；反向依赖精确为 `cyder-api -> cyder-transform`，没有 application/database/config 依赖环。
  5. 源码扫描：新 crate 中 `crate::service`、`crate::config`、`cyder_api`、`cyder_database`、应用诊断投影、global/static ID 为零；`IdGenerator::new` 的 3 个命中全部位于 `cfg(test)` context/helper；应用 `cyder_transform::{providers,adapter,policy,capability,media,structured,unified,stream,diagnostics,facade,request,response}` 深层调用为零。旧路径唯一命中是任务 4 所有的旧 quality-gate 阈值字符串。
  6. `git diff --check`：退出 0。
- 后续备注：任务 4 继续迁移 quality gate、thresholds 与 benchmark targets，运行应用跨边界诊断投影/持久化验证，并清零最后一个旧 quality 路径字符串；本任务不提前保留或创建 wrapper。

#### 4. 切换应用调用方、工具和跨边界诊断测试

- 状态：已完成；进度：100%；检查点：C1；优先级：P0；任务量：L；上下文风险：高。
- 目标：完成 transform 全量 cutover，删除旧应用模块与 targets，并在应用侧恢复跨边界行为覆盖。
- 前置与阻塞：任务 3 完成；任一旧调用只能靠 re-export/wrapper 保持时阻塞。
- 实施入口：`server/src/{lib,controller,proxy,service,bin}/**`、`server/benches/transform_benchmark.rs`、`crates/transform/{src/bin,benches,tests}`、兼容矩阵工具。
- 实施内容：
  - 将应用调用全部改为窄 root facade；应用继续负责 provider/model selection、runtime、request log/evidence 和 reported-cost policy/persistence。
  - 在应用测试中覆盖 `project_transform_segment`、稀疏策略、`DiagnosticDetail`、失败与证据持久化；不让 transform dev-depend 应用。
  - 移动 quality gate/fixtures/thresholds 与 benchmark 到 transform package，启用新命令；删除旧 cyder-api bin/bench target，不保留 wrapper。
  - 保留 `compatibility_matrix` 在 `cyder-api`，更新测试路径、命令和 owner checks；删除 `server/src/transform` 及旧 module declaration。
- 不纳入：改变 quality threshold、benchmark 成为性能门槛、transform diagnostic 产品化扩展。
- 验收标准：所有应用调用编译；新 quality/bench 入口可运行；旧 target/目录/路径为零；协议兼容矩阵 current。
- 必跑验证：workspace fmt/check/test；新 quality quick；新 benchmark `--no-run` 并运行一次；compatibility matrix write/check；旧 `cyder_api::transform`、旧 bin/bench 和反向 dev-dependency 扫描。
- 实际完成：
  1. 应用 proxy/controller/service/direct-execution tests 全部改用 `cyder_transform` root facade；provider/model selection、runtime materialization/execution、request logging/evidence、reported-cost profile/persistence 继续由应用持有。应用没有 provider payload 或其他内部 transform 模块的深层调用。
  2. 新增 application-side `transform_failure_from_package_projects_to_application_details`，从真实 `transform_request_data` failure facts 投影到 `DiagnosticDetailV3`；既有 sparse same-wire/cross-wire、issue grouping/omission/failure enrichment 测试与 SQLite fatal/non-stream loss 持久化测试继续覆盖投影顺序、去重和终态冻结。
  3. 将 `transform_quality_gate` binary 移至 `crates/transform/src/bin`，将 `transform_benchmark` 移至 `crates/transform/benches`，在新 manifest 声明 harness-free bench，并从 `server/Cargo.toml` 删除旧 bench target。quality gate 只调用 `cyder-transform` benchmark，不再依赖 `cyder_api::config` 或创建应用 secret config。
  4. thresholds 和全部 replay fixtures 使用新 crate 路径；quality gate 默认 thresholds、benchmark `include_str!` 与 workspace-root 解析均更新。旧 `server/src/bin/transform_quality_gate.rs`、`server/benches/transform_benchmark.rs` 和 application target metadata 已消失，无 wrapper/re-export。
  5. compatibility matrix 继续位于 `cyder-api`；`docs/protocol-compatibility.yaml` 的 executable reference 更新为新 quality command，并由工具重新生成 `docs/protocol-compatibility.md` 后校验 current。
- 验证记录：
  1. `cargo test --locked -p cyder-api service::request_evidence::transform::tests -- --nocapture`：6 passed，含新增真实跨 crate failure projection、sparse policy、`DiagnosticDetailV3` 分组与 failure enrichment。
  2. `request_fatal_is_persisted_once_and_terminal_or_duplicate_mutation_is_ignored` 与 `non_stream_loss_segment_is_persisted_once_and_frozen_at_terminal`：各 1 passed，SQLite 重建后的 Issue/Summary、failure origin、去重和终态冻结断言通过。
  3. `cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick`：退出 0；replay passed，contract cases 11/11，accounting closed，benchmark checks 7/7，并实际运行新 benchmark。
  4. `cargo bench --locked -p cyder-transform --bench transform_benchmark --no-run` 与 `-- --quick`：均退出 0；7 个 request/response/stream scenarios 完整执行，本数据只证明工具可运行，不作为产品性能保证。
  5. compatibility matrix `--write` 后 `--check`：均退出 0，生成文档 current；quality executable reference 精确为新 package 命令。
  6. `cargo test --locked -p cyder-transform`：377 passed（3 suites，含 quality-gate bin tests）；`cargo check --locked --workspace --all-targets`：退出 0；`cargo test --locked --workspace`：2200 passed、58 ignored（18 suites，670.97s）；`cargo fmt --all -- --check` 通过。
  7. Cargo metadata 显示 `transform_quality_gate` bin 与 `transform_benchmark` bench 只属于 `cyder-transform`，`cyder-api` 只保留 compatibility matrix 等应用 targets；transform dev tree 仅 `tempfile`。旧 application transform/bin/bench 文件、manifest target、路径、`cyder_api::transform` 与应用深层模块调用扫描均为零，`git diff --check` 通过。
- 后续备注：任务 5 进行 C1 最终公开面、依赖、ID/SSE/reported-cost/诊断所有权审计并采集中间构建资源；任务 4 不调整 thresholds，也不把 benchmark 结果解释为吞吐保证。

#### 5. 审计 transform 边界并采集中间构建资源

- 状态：已完成；进度：100%；检查点：C1；优先级：P0；任务量：L；上下文风险：高。
- 目标：在开始 object-store 前证明 transform cutover 独立完成，并量化其对 application 编译边界的影响。
- 前置与阻塞：任务 1—4 完成且绿色；发现兼容导出、双 ID generator 或过宽公开面时返回对应任务修复。
- 实施入口：Cargo metadata/tree/rustdoc/source、任务 1 保留的测量口径、新隔离 target。
- 实施内容：
  - 审计依赖方向、生产 feature、公开 root、私有模块、SSE/reported-cost 唯一性、诊断投影所有权和共享 ID 注入。
  - 在新隔离 target 中构建 `cyder-transform --release`，warm 依赖后强制 application-only 三次；记录同任务 1 指标、transform/app artifacts 和最终 ELF。
  - 与任务 1 同线对比，明确事实与推断；不设置下降百分比门槛。
- 不纳入：Docker、object-store 或吞吐保证。
- 验收标准：C1 边界审计无遗留；所有中间构建成功；三样本和产物数据完整可复算。
- 必跑验证：`cargo tree -p cyder-transform`、`cargo metadata --locked --no-deps`、禁止依赖/旧路径/ID 构造扫描、transform release、三次 application-only release、workspace all-targets/test。
- 实际完成：
  1. Cargo normal/dev/feature tree、metadata、inverse tree、rustdoc 与源码联合审计确认：依赖方向精确为 `cyder-api -> cyder-transform -> cyder-domain/既有三方依赖`；无 database/application/config/service 反向依赖，dev dependency 仅 `tempfile`，无 production/test-support feature 泄漏。
  2. rustdoc 外部根只出现 `quality` module 和已裁定的显式 types/functions；`lib.rs` 没有 `pub mod` 或 glob prelude，provider/payload/adapter/policy/media/structured/unified/stream/diagnostics/facade/request/response 模块路径均不可从应用深层调用。旧 application module/bin/bench/path 和兼容 re-export 为零。
  3. `SseEvent`、`ReportedCostStreamReducer` 和 non-stream observation 各只有新 crate 一份生产定义；应用继续拥有 SSE parser/config/profile/evidence。`project_transform_segment` 与 `DiagnosticDetailV3` 只在应用，transform 只输出 facts/summaries/failure。
  4. application main 创建唯一 process `Arc<IdGenerator>`，bootstrap clone 同一 Arc 到 database/AppState/`TransformContext`，pointer-identity test 通过；转换库路径无 `IdGenerator::new`、global/default/fallback。quality-gate binary 与 benchmark 是独立工具进程的组合根，各显式建立其自身单一 context，不进入 gateway production runtime。
  5. 创建 `/tmp/cyder-stage2-transform-AtbnJ3` 与隔离 target，复用任务 1 的默认 Cargo 并发/default release/200 ms 采样脚本，未运行 `cargo clean` 或调整系统/Cargo 参数。fresh `cyder-transform --release` 成功：`18.415 s / 1,192,524 KiB` 最大单 rustc 当前 RSS / `1,212,492 KiB` HWM / `2,469,288 KiB` Cargo+rustc 合计峰值 / 70 样本。
  6. 同一 target 完成一次不计入三样本的 application warm build，然后仅更新 `server/src/lib.rs` mtime，三次 application-only 样本为：`81.430 s / 7,287,812 KiB RSS / 7,435,788 KiB HWM / 7,391,160 KiB 合计 / 316 样本`；`81.741 s / 7,346,128 / 7,428,648 / 7,449,044 KiB / 317`；`81.407 s / 7,397,768 / 7,440,368 / 7,501,104 KiB / 316`。
  7. 三样本逐字段中位数为 `81.430 s / 7,346,128 KiB RSS / 7,435,788 KiB HWM / 7,449,044 KiB 合计峰值 / 316 样本`。相对任务 1 同线中位数，观测差值为 `-5.807 s (-6.657%) / -950,408 KiB (-11.455%) / -924,332 KiB (-11.056%) / -951,064 KiB (-11.322%)`。这是同机同口径事实；拆 crate 很可能贡献了 application rustc 边界下降，但单次阶段样本不能证明因果或未来构建保证。
  8. final application graph artifacts：domain rlib/rmeta `12,183,924 / 9,676,235 bytes`、database `128,376,494 / 114,559,425`（两者与任务 1 相同）、transform `28,759,174 / 15,084,916`、application `207,954,240 / 34,103,899`。未 strip ELF 为 `105,025,848 bytes`，Build ID `e3742aa257c392c145658d03dbc518826f308a02`；section total `61,242,998`，其中 `.text=41,846,990`、`.rodata=4,517,392`、`.eh_frame=5,024,664`、`.data.rel.ro=3,199,008 bytes`。
- 验证记录：
  1. `cargo tree --locked -p cyder-transform` 的 normal/dev/features、inverse tree、`cargo metadata --locked --no-deps`：均通过；没有反向环或 application/database dev-dependency。
  2. `cargo doc --locked -p cyder-transform --no-deps`：退出 0；root index 仅列出 `quality` module 与显式 facade symbols，不列 provider/unified/payload 等模块。公开 root、旧路径、深层调用、禁止依赖、ID 构造、SSE/reported-cost duplicate、diagnostic projection owner 扫描全部符合裁定。
  3. `cargo test --locked -p cyder-api app_state_exposes_target_module_handles -- --nocapture`：1 passed，确认 transform context 与 application/database 的 process generator pointer identity。
  4. 5 个 measured builds（transform release、app warm、app-1/2/3）均退出 0 且 Cargo JSON `build-finished.success=true`；所有 TSV/meta/JSON 非空。原始证据、复算脚本/汇总、artifact sizes、`file`、`readelf -n/-S -W`、`size -A` 完整位于 `/tmp/cyder-stage2-transform-AtbnJ3`。
  5. `cargo fmt --all -- --check`、`cargo check --locked --workspace --all-targets`：退出 0；`cargo test --locked --workspace`：2200 passed、58 ignored（18 suites，668.70s）。`git diff --check` 通过，无活动 Cargo/rustc、无 swap，测量目录约 `2.3 GiB`。
- 后续备注：C1 已完成；任务 1 基线 `/tmp/cyder-stage2-baseline-AFCQqU` 与任务 5 中测 `/tmp/cyder-stage2-transform-AtbnJ3` 均登记保留到任务 18 审计后精确清理。后续最终宿主测量仍按相同口径重新采样，不能直接复用本次数据。

#### 6. 建立字节透明 object-store 合同与测试支持

- 状态：已完成；进度：100%；检查点：C2；优先级：P0；任务量：L；上下文风险：高。
- 目标：在迁移后端前定义不含 artifact 业务语义的稳定 transport API、选项、错误和测试设施。
- 前置与阻塞：C1 完成；若合同需要 domain/database/app 或新三方依赖，阻塞。
- 实施入口：根/应用 manifests、`crates/object-store`（新增）、现有 artifact object backend/error/health/test support。
- 实施内容：
  - 新增 `cyder-object-store`（`publish = false`）及 workspace 依赖；生产同时编译 local/S3，不用 optional backend feature。
  - 定义 `ObjectKey`、`StagingObjectKey`、`ObjectWriteSpec`、metadata/conditional/multipart/scan/health、opaque reader/writer 和 `ObjectStore::{Local,S3}` facade。
  - 定义构造/startup async 与日常 blocking API 的命名、文档和调用约束；不创建 runtime、pool、background task 或内部业务日志。
  - 定义 local/S3 已校验 options 与 redacted secret wrapper；定义结构化脱敏错误，并以测试穷举 `Debug`/`Display` 禁止字段。
  - 新增非默认 `test-support`：确定性 in-memory bytes store、conditional/multipart/scan 行为和 fault scripting；production graph 不启用。
- 不纳入：真实 local/S3 实现、artifact codec/key、配置 YAML/env 解析、reconcile。
- 验收标准：contract 单独编译测试；test-support 仅测试启用；错误/secret 输出脱敏；API 不出现 Artifact/Request/DB 语义。
- 必跑验证：package tests、workspace all-targets check、metadata/tree/features、公开 API/业务词汇/日志/global runtime 扫描。
- 实际完成：
  1. 新增 `crates/object-store` / `cyder-object-store`（`publish=false`）并加入 root members/workspace dependencies；feature 精确为 `default=[]` 与非默认 `test-support=[]`。未新增三方包，normal dependencies 仅复用 workspace 已有 `bytes`、`thiserror`、`url`、`zeroize`。
  2. root 显式公开 generic `ObjectKey`、`StagingObjectKey`、`ObjectWriteSpec`、conditional/entity-tag、metadata/outcome/capacity、opaque `ObjectReader`/`ObjectWriter`、multipart upload/parts、scan cursor/page/unknown、namespace marker 与 transport health facts；key/marker/prefix/limit/tag 均有通用 canonical validation，不含 UUID/kind/nonce/manifest/digest 等业务判断。
  3. 建立 production `ObjectStore::{Local,S3}` 精确 concrete enum、backend kind 和完整方法分派形状。构造与 startup 明确 async；日常 capacity/head/read/write/delete/scan/multipart 方法以 `_blocking` 命名，并在 crate/facade 文档声明只能由调用方专用 blocking worker 调用。任务 6 的后端 shell 对真实 I/O 返回结构化 `BackendUnavailable`，没有提前迁移 local/S3 实现。
  4. `LocalStoreOptions` 验证 absolute/non-ambiguous/protected roots，`S3StoreOptions` 验证 endpoint（HTTPS 或 literal loopback HTTP）、region、bucket、prefix、credentials 与四类 timeout。paths、endpoint、region、bucket、prefix 和 credentials 的 Debug 均脱敏；`RedactedSecret` 使用 `Zeroizing<String>` 且 Debug/Display 固定 redacted。
  5. `ObjectStoreError` 只携带 backend/operation/kind/status/service-code/attempt/retryable 低基数字段，手写 Debug/Display；测试穷举 2 backend × 15 operation × 18 kind 并检查 endpoint/bucket/prefix/key/request/path/payload/hash/credentials 禁止值。crate 不保存或输出原始 SDK/config/error 字符串，也不记录日志。
  6. `test_support` 仅在 `cfg(test)` 或显式非默认 feature 下公开，提供 concrete deterministic `InMemoryObjectStore`、exact bytes reader/writer、IfAbsent/IfMatch、multipart create/upload/ordered complete/abort、object/staging pagination、unknown entries、capacity/health 和有序 repeat fault scripting；production enum 未增加 Memory 变体。
- 验证记录：
  1. `cargo test --locked -p cyder-object-store`：13 passed（2 suites）；`cargo test --locked -p cyder-object-store --features test-support`：13 passed；覆盖 key/path/options/secret/error redaction、finite bytes、conditional collision、multipart ordering、scan pagination/unknown/staging 与 fault consumption。
  2. `cargo check --locked -p cyder-object-store --all-targets`：退出 0 且新 package 无 warning；`cargo fmt --all -- --check`：退出 0。
  3. `cargo check --locked --workspace --all-targets`：退出 0；只报告任务 6 前已经记录的 database/transform dead-code warnings，没有 object-store warning。
  4. `cargo metadata --locked --no-deps --format-version 1`：package 为 non-publish lib，features 精确为 default/test-support，依赖仅 4 个既有三方包；完整默认 resolve node 仅启用 `default`，没有 `test-support`。normal 与显式 test-support tree 均无 app/domain/database 依赖；inverse tree 当前仅 package 自身，应用接线属于任务 7。
  5. `cargo doc --locked -p cyder-object-store --no-deps`：退出 0；normal rustdoc 不含 `test_support`。源码扫描中 Artifact/RequestRecord/RequestId/domain/database/application config/service/manifest/evidence 引用为零，业务日志、YAML/env、Tokio/global runtime、thread pool、spawn/background task 和 production trait object 为零。
  6. `git diff --check`：退出 0；锁文件只新增本 package 及先前 transform workspace package 记录，没有新增 registry package。
- 后续备注：任务 7 在应用内建立 artifact business key/codec 到该 generic spec 的 adapter，并在现有 transport 后接入合同；任务 6 不提前实现真实 local/S3 I/O，也不修改 config、schema、object key/bytes 或 runtime。

#### 7. 在应用内解耦 artifact codec、业务 key 与 transport

- 状态：已完成；进度：100%；检查点：C2；优先级：P0；任务量：L；上下文风险：高。
- 目标：先在现有应用路径中形成“artifact bytes/业务 key -> generic store spec”的明确 adapter，避免整体移动目录。
- 前置与阻塞：任务 6 完成；若保持 bytes/key 兼容需要 schema/migration/对象重写，阻塞。
- 实施入口：`crates/domain/src/request_evidence/artifact.rs`、`server/src/service/artifact/{codec,object_key,writer,reader,backend}/**`。
- 实施内容：
  - 保持 `ArtifactObjectKeyV1` 在 domain；保持 `ArtifactKindV4`/backend enum 与 `LocalFinalObjectKeyV1`、`LocalStagingKeyV1`、nonce 规则在现有业务层。
  - 由应用 adapter 产生通用 final/staging keys 与 `ObjectWriteSpec`；用 fixture 锁定现有 local/S3 物理 key 字符串和 namespace marker bytes。
  - 将 gzip、content/object digest、sizes、manifest、streaming compression、AlreadyExists 后 size/hash 复用验证明确留在应用 codec/reader/writer。
  - 在仍可用的现有 transport 后面接入通用 contract，保持每一步 workspace 绿色，不创建第二套 codec 或业务 enum。
- 不纳入：迁移 local/S3 transport、改变压缩参数、digest 或 manifest 表达。
- 验收标准：object-store 看到的只是 keys/spec/bytes；固定 fixture 的 object bytes、hash、sizes、路径和 marker 不变；artifact 单测绿色。
- 必跑验证：artifact codec/key/manifest/AlreadyExists/finite/stream tests、workspace all-targets check、domain key 所有权与 duplicate codec/enum 扫描。
- 实际完成：
  1. 新增应用内 `ArtifactObjectStoreSpec` 与 `ArtifactLocalObjectStoreSpec`：唯一从 `ArtifactObjectKeyV1` 映射 `ObjectKey`，唯一创建 `ObjectWriteSpec(ObjectWriteCondition::IfAbsent)`，并显式保留 domain key 供 manifest/DB 使用；持久化 key 先通过 domain parser 再进入 generic contract。
  2. `ArtifactObjectKeyV1`、`ArtifactKindV4`、`ArtifactStorageBackendV4` 仍唯一归 `cyder-domain`；`LocalFinalObjectKeyV1`、`LocalStagingKeyV1` 与 nonce 仍归应用 local 层。`cyder-object-store` 中没有 Artifact/Request/UUID/kind/nonce 业务类型或解析。
  3. local finite/stream writer 改为接收 local adapter spec；S3 finite/stream writer 改为接收 generic adapter spec 并由 generic `ObjectKey` 生成带 prefix 的 transport key。现有 reader/reconcile 未在本任务提前迁移，真实 transport 仍位于应用，留给任务 8/10—12。
  4. gzip level 6、stream compression、content/object SHA-256、未压缩/压缩 size、manifest 组装、collision 后 size/hash/bytes 复用校验继续由现有应用 codec/writer 拥有；没有第二套 codec、digest 或 artifact enum。
  5. 固定 fixture 覆盖四类 artifact 的 local final/staging 路径、带 prefix S3 物理 key、`.cyder-request-artifact-root-v1` 名称与精确 marker bytes；空 payload 的 gzip bytes、content digest、object digest `ac73670af3abed54ac6fb4695131f4099be9fbe39d6076c5d0264a6bbdae9d83` 与 sizes 以常量锁定。
  6. `cyder-api` normal dependency 接入 `cyder-object-store` 默认 feature；未启用 `test-support`，未修改 config、domain artifact contract、database/schema/migration、公开 HTTP API 或持久化表达。锁文件只增加 workspace package dependency edge，无新 registry package。
- 验证记录：
  1. adapter 固定向量 4、local key 3、local writer 7、S3 writer 19、S3 client 18、S3 conformance 3、domain artifact 11、object-store package 13 tests 全部通过。
  2. 应用 artifact writer 首次并行运行结果为 29 passed/1 failed：既有 `timed_out_blocking_write_does_not_hold_tokio_runtime_shutdown` 受并行调度时序影响；该测试独立串行复跑 1 passed，随后完整 writer 套件 `--test-threads=1` 为 30 passed，未忽略失败。应用 reader 串行为 13 passed。
  3. `cargo check --locked -p cyder-api --all-targets` 与 `cargo check --locked --workspace --all-targets` 均退出 0；后者仅有既存 database/transform warnings。`cargo fmt --all -- --check` 与 `git diff --check` 通过。
  4. metadata/inverse tree 确认生产 resolve 中 object-store features 仅 `default`，normal deps 仍仅 bytes/thiserror/url/zeroize；应用没有 `cyder_object_store::test_support`/`InMemoryObjectStore` 引用。
  5. 源码扫描确认 `ArtifactObjectKeyV1` 仅定义于 domain，codec/level 仅定义于应用 codec，业务 enums 未复制；`ObjectWriteSpec::new` 在 artifact 路径仅由 adapter 生产。object-store 内 Artifact/codec/business key 匹配为零；config、domain artifact 与 database diff 为零。
- 后续备注：任务 8 将把 local 的 dirfd/openat、staging/fsync/NOREPLACE、raw read/head/delete/scan 与安全负例完整迁入 object-store；本任务只建立并验证 adapter 接缝，没有提前改变 transport 所有权。

#### 8. 迁移 local transport 与路径安全合同

- 状态：已完成；进度：100%；检查点：C2；优先级：P0；任务量：L；上下文风险：高。
- 目标：把 local 的通用 bytes transport 和路径安全完整迁入 object-store，物理布局与 durability 不变。
- 前置与阻塞：任务 7 完成；若只能用字符串路径遍历或弱化安全检查，阻塞。
- 实施入口：现有 local backend/path safety/namespace/reader/writer/scan tests、`crates/object-store/src/local/**`。
- 实施内容：
  - 应用解析并传入 absolute root、protected roots、namespace marker name/content；crate 验证关系、marker、symlink、traversal 与 key namespace。
  - 原样迁移 rustix dirfd/openat、safe create、staging write、fsync、rename `NOREPLACE`、raw read/head/delete/scan 与取消/清理语义。
  - generic store 只验证通用 key/staging syntax；不解析 UUID/artifact kind/nonce 业务含义，不硬编码 marker。
  - 建立 local transport conformance，覆盖 create/read/conditional collision/staging cleanup/partial failure/durability/pagination/unknown key。
- 不纳入：S3、artifact reconcile/DB、改变权限和目录结构。
- 验收标准：现有 local fixture bytes/paths/marker 完全一致；所有安全负例和故障恢复通过；无 `std::fs` traversal fallback。
- 必跑验证：`cargo test --locked -p cyder-object-store` 中 local suites、workspace check、syscall/path/marker fixture 审计。
- 实际完成：
  1. `cyder-object-store` 新增私有 `local/{root,scan,store}`，`ObjectStore::Local` 从 contract shell 变为真实、共享的 Local backend；公开 async construct/startup 与全部 daily `_blocking` facade 已实际分派，S3 shell 不变。opaque `ObjectReader`/`ObjectWriter` 使用私有 concrete enum 承载 Local `OwnedFd` 或 test-support buffer，没有 production backend trait object。
  2. `LocalStoreOptions` 继续在构造前验证 absolute/non-ambiguous/protected root；startup 从 `/` dirfd 逐级 `NOFOLLOW` 打开祖先，安全创建或验证 root。应用传入任意合法 `NamespaceMarker`；store 不硬编码 marker 名称/内容，并保持非空无 marker 拒绝、内容/regular-file/0600/same-filesystem 校验、unknown root 保留与 degraded health。
  3. startup 精确建立 root、`objects/v1`、`staging/v1` 的 0700 layout 与 marker 0600；所有托管目录从 root dirfd 相对 `openat`/`mkdirat`，拒绝 symlink、错误类型/权限和跨文件系统。generic final/staging key 只验证 canonical `objects/v1`/`staging/v1` namespace，不解析 UUID、kind、nonce 或 filename 业务结构。
  4. begin write 使用 `CREATE|EXCL|NOFOLLOW` 建立 staging 并 fsync parent；writer 保留原始 bytes；finish fsync file、验证 expected size、关闭 fd 后用 `renameat_with(NOREPLACE)` 发布，并依次 fsync final/staging parents。collision 返回 `AlreadyExists` 且保留 final/staging；abort 删除 staging 并 fsync，预提交失败不产生 final。
  5. head/read 验证 regular file、0600、same-filesystem 并返回 raw metadata/opaque reader；final/staging delete 经 nofollow parent、`unlinkat` 与 parent fsync；capacity 使用 root fd `fstatvfs` 且 checked arithmetic。错误只映射到既有低基数、脱敏的 operation/kind，不携带 path/key/errno 文本。
  6. scan 使用最多 64 个有界活动 dirfd cursor；每页最多检查 request `limit` 个真实目录项，不再为每页收集整棵树。游标绑定 Objects/Staging 与 prefix，完成/错误即释放 fd；valid generic file、staging、unknown、modified time、prefix 和跨页 continuation 均映射到 generic contract。200 unknown fixture 精确得到 128+72 examined/unknown 两页。
  7. normal dependency 新增仓库既有 `rustix`（fs）；`tempfile` 仅 dev dependency且同样已在锁文件中存在，没有新增 registry package。store 内无 domain/database/app、artifact codec/key/enums、Tokio/runtime/pool/task/log；config、schema、migration、HTTP 和 persisted object 表达未改。
- 验证记录：
  1. `cargo test --locked -p cyder-object-store` 与显式 `--features test-support`：各 23 passed（2 suites）；真实 Local 专项 10 passed，覆盖 public async construct/startup、exact marker/layout/modes、capacity、finite/stream raw bytes、head/read、IfAbsent collision、abort、expected-size partial failure、namespace/condition、object/staging scan、200 unknown pagination/cursor isolation、unowned/wrong marker、symlink/type/permission substitution 和 syscall source audit。
  2. 既有应用 Local 合同独立串行复跑：root 8、file 4、scanner 2、writer 7 passed，证明原 artifact gzip/hash/bytes/path、collision、stage faults、marker 与 scanner fixtures 未被基础 crate 实现改动破坏。
  3. `cargo check --locked -p cyder-object-store --all-targets`：退出 0、无 warning；`cargo check --locked --workspace --all-targets`：退出 0，仅 27 个既有 database/transform warnings；`cargo fmt --all -- --check` 与 `git diff --check` 通过。
  4. normal/inverse tree 确认 `cyder-api -> cyder-object-store(default)`，production 未启用 test-support；normal store deps 为 bytes/rustix/thiserror/url/zeroize，tempfile 仅 dev。锁文件只在本地 package dependency list 增加既有 rustix/tempfile，没有新增带 source 的 registry package。
  5. production `root.rs`/`scan.rs` 的 `std::fs`、`canonicalize`、`unsafe` 扫描为零；源码包含并测试 `NOFOLLOW`、`NOREPLACE`、fsync、fstatvfs、openat/mkdirat/unlinkat。Artifact/Request/UUID/nonce/manifest/digest/gzip/domain/database/app/Tokio/spawn/pool/log 扫描除 crate root 的“无 runtime/thread pool/log”边界文档外为零。
  6. config、domain artifact 与 database/schema diff 为零；应用 old Local transport 仍是生产调用点，严格留给任务 9 一次性切换和删除，没有在任务 8 创建 re-export/wrapper。
- 后续备注：任务 9 将把 bootstrap options/marker 与 artifact worker/reader/reconcile 全面接到统一 `ObjectStore::Local`，映射 transport health/error，并删除旧应用 `local/{root,file,reader,scanner}` 与 writer fd transport；在此之前不能宣称 C2 完成。

#### 9. 完成 local 应用切换与 C2 边界审计

- 状态：已完成；进度：100%；检查点：C2；优先级：P0；任务量：M；上下文风险：高。
- 目标：让应用 local artifact 路径只通过统一 store facade 工作，并验证 blocking worker 边界。
- 前置与阻塞：任务 8 完成；任何 Tokio async task 直接调用 blocking store 方法或旧 local transport 仍被生产使用时阻塞。
- 实施入口：artifact worker/queue/startup/bootstrap/config adapter、local integration tests、Cargo manifests。
- 实施内容：
  - bootstrap 将现有 local config 映射到 `LocalStoreOptions`，构造一个 `ObjectStore::Local`；应用继续拥有 worker/queue/deadline/shutdown/admission。
  - 所有 blocking 调用只从 artifact 专用 worker 进入；local fd I/O 在该 worker 执行，store 不增加 `spawn_blocking`/线程池。
  - 应用映射 transport health/error 到 artifact runtime/failure/log/metrics；删除旧 local production transport 实现且不 re-export。
  - 使用 local 与 in-memory test-support 分别验证 artifact finite/stream、reader、corruption/missing、AlreadyExists、DB/evidence/reconcile。
- 不纳入：S3 cutover、后台策略改变。
- 验收标准：local 完整行为通过统一 facade；production feature 不含 test-support；旧 local transport 和 direct blocking async 调用为零。
- 必跑验证：object-store/app tests、workspace all-targets、Cargo tree/features、blocking call lint/源码扫描、旧路径和 duplicate implementation 扫描。
- 实际完成：
  1. `AppStateBuilder` 将现有 Local root 映射为 `LocalStoreOptions`，在测试/生产分别传入既有隔离保护目录或 data/config/db/repository/home protected roots；启动时 async 构造唯一 `ObjectStore::Local` 并用应用持有的 `.cyder-request-artifact-root-v1` marker 初始化。unknown namespace 数继续映射为 Artifact degraded 初始状态，数据库 backend mismatch 拒绝逻辑保持不变。
  2. `ArtifactObjectBackend::Local` 只持有生产 `ObjectStore` 的 concrete 应用 seam；finite/stream writer、capacity、head/raw reader、final/staging delete 与 scan 全部通过 generic facade。应用继续解析 `LocalFinalObjectKeyV1`/`LocalStagingKeyV1`，持有 gzip/hash/size/manifest、AlreadyExists 后 size/hash 检查和 staging 清理；store 未获得 artifact/DB/evidence/reconcile 语义。
  3. reader 与 reconciler 改用 generic `ObjectKey`、`StagingObjectKey`、`ScanCursor`/`ScanPage`；scan 后才由应用解析业务 key，invalid business key 计入 unknown。已有 grace、active/finalization ownership、DB presence、missing/corrupt 状态、runtime metrics/error mapping 和 operator-facing application logs 未改变。
  4. 删除应用旧 `local/{root,file,reader,scanner}` 以及 writer 中的 rustix fd transport；`server/Cargo.toml` 删除 normal `rustix`。Local 应用目录只剩 business `key`、concrete store seam、codec writer 与 test helper，不存在旧 re-export/wrapper 或第二套生产 transport。
  5. blocking daily API 的直接 production 调用只存在于同步 `artifact/backend.rs`、`local/store.rs` 与 `local/writer.rs` adapter；writer 在既有固定大小 Artifact blocking executor 执行，capacity/reader/reconcile 由应用先取得 Artifact blocking permit 再进入 blocking task。`cyder-object-store` 未新增 Tokio、runtime、thread pool、`spawn_blocking` 或后台 task。
  6. `cyder-object-store/test-support` 只由 `cyder-api` dev dependency 启用。应用使用 cfg(test) concrete `ArtifactLocalStore::InMemory` 分支，不影响 production enum；InMemory staging/abort/collision 语义补齐为 local adapter 可复用的 deterministic seam。新增单一跨层测试同时覆盖 finite、stream、AlreadyExists exact reuse、gzip/identity reader、missing 恢复、corrupt 状态、SQLite evidence persist 与 orphan reconcile。
  7. R4.5 local path safety 可执行证据改指向迁移后的 `local::store::tests::production_local_backend_uses_only_nofollow_dirfd_primitives`，生成的 compatibility Markdown 已从 YAML 重新渲染；没有改变公开 HTTP/config/schema/migration/object key/object bytes/manifest 或 backend 选择语义。
- 验证记录：
  1. `cargo test --locked -p cyder-object-store` 与显式 `--features test-support` 各 23 passed（2 suites）；`cargo check --locked -p cyder-object-store --all-targets` 退出 0 且无 warning。
  2. 应用真实 Local/组合专项串行结果：local codec writer 3、Artifact writer 30、reader 14（含新增 InMemory 集成 1）、reconciler 7、app-state/bootstrap 12 tests 全部通过。新增 InMemory 用例独立精确运行 1 passed，并实际覆盖 finite/stream/reader/missing/corrupt/AlreadyExists/DB/evidence/reconcile。
  3. `cargo check --locked -p cyder-api --all-targets` 与 `cargo check --locked --workspace --all-targets` 均退出 0；workspace 仍只报告任务 9 前已有的 27 个 database/transform warnings，没有 object-store 或 Local adapter warning。`cargo fmt --all -- --check` 与 `git diff --check` 通过。
  4. inverse feature tree 的 normal edges 精确为 `cyder-api -> cyder-object-store(default)`，不含 `test-support`；完整 dev tree 另显示 `test-support` 只来自 `cyder-api` dev-dependency。锁文件没有新增 registry package。
  5. blocking 源码审计确认 production `_blocking` 入口只在同步 adapter，调用方分别位于 Artifact dedicated executor 或取得 blocking permit 后的 application `spawn_blocking`；object-store 的 `spawn_blocking`/thread/runtime/pool/background-task 扫描为零。
  6. `server/src/service/artifact/local` 文件清单精确为 `mod.rs/key.rs/store.rs/writer.rs`；`LocalArtifactRoot/File/Reader/Scanner`、旧 local module/re-export、application `rustix` 与旧测试证据路径扫描为零。generic store 没有 duplicate artifact codec/business key/DB/reconcile 实现。
  7. compatibility matrix 首次 `--check` 正确报告生成物 stale；按生成物规则执行 `--write` 后再次 `--check` 退出 0，YAML valid 且 Markdown current。
- 后续备注：C2 已完成；任务 10 开始迁移现有 S3 options/client、conditional write 与 multipart，不提前改变应用 Artifact 生命周期策略。

#### 10. 迁移 S3 options、client、条件写和 multipart

- 状态：已完成；进度：100%；检查点：C3；优先级：P0；任务量：L；上下文风险：高。
- 目标：迁移 S3-compatible 核心 transport，不泄漏 config、artifact、secret 或 runtime 所有权。
- 前置与阻塞：C2 完成；若需新增 provider SDK、支持非 S3 provider 或改变现有 object bytes/key，阻塞。
- 实施入口：现有 artifact S3 client/options/writer/multipart/tests、`crates/object-store/src/s3/**`。
- 实施内容：
  - 迁移 endpoint/bucket/region/prefix/timeout/credential validation 与 redacted wrappers；应用只做 config mapping，crate 不读 YAML/env。
  - 迁移 AWS client 构造、custom endpoint/path-style 等现有行为、raw get/head、conditional create、multipart initiate/upload/complete/abort。
  - 使用注入的 Tokio `Handle` 延续现有 blocking bridge；不创建 global runtime/worker/pool，不从 async Tokio task 直接进入 blocking facade。
  - 结构化映射 timeout/service/status/retryability/attempt，测试所有错误输出不含 endpoint/bucket/prefix/key/request/path/payload/hash/secret。
- 不纳入：scan/reconcile、应用 artifact error/logging 或新的 retry/fallback 策略。
- 验收标准：mock/fault 层覆盖条件竞争、multipart 边界、取消/abort、timeout/service error；依赖和日志边界合规。
- 必跑验证：S3 package suites、workspace check、error redaction tests、runtime/log/config/artifact import 扫描。
- 实际完成：
  1. `cyder-object-store` normal dependencies 接入仓库既有且锁定的 `aws-sdk-s3 = 1.122.0` 与 Tokio runtime/time；未新增 registry package。`S3StoreOptions` 继续唯一验证 HTTPS/literal-loopback HTTP endpoint、region、bucket、prefix、credentials 与四类 timeout，并只向 crate-private client builder 暴露值；所有 Debug/Display 继续脱敏。
  2. `ObjectStore::construct_s3` 显式接收应用注入的 `tokio::runtime::Handle` 并构造 concrete `S3StoreBackend`；store 不调用 `Handle::current`、不创建 runtime/thread/pool/task。AWS config 保持 explicit credentials、custom endpoint、force path style、禁用 MRAP/S3 Express、request/response checksum when-required、connect/attempt/operation timeout 与最多 3 attempts。
  3. 迁移现有 retry classifier：3xx、409、412 明确 `RetryForbidden`，避免 SDK 隐藏 redirect 或条件竞争。SDK construction/timeout/dispatch/TLS/response/service 失败映射为 generic backend/operation/kind/status/service-code/attempt/retryable；IfAbsent 的 409/412 映射 `AlreadyExists`，IfMatch 保留 `PreconditionFailed`，不保存或输出 SDK 自由文本。
  4. concrete S3 facade 实现 prefix 后的 raw head 与 opaque streaming reader；reader 在调用方 blocking worker 上用注入 Handle 逐块拉取 ByteStream，并应用现有 stream-idle timeout，不建立后台任务或把整对象读入内存。metadata 只返回 size、可选 ETag/modified time。
  5. S3 finite writer 使用 production buffered `ObjectWriter` 保留调用方 exact bytes；reject local staging key，验证 expected size，并将 Unconditional/IfAbsent/IfMatch 映射到 PutObject headers。abort 只释放未发布 buffer；backend mismatch 返回结构化 invalid-input，不 panic。
  6. multipart 使用 opaque upload 保存 generic `ObjectWriteSpec` 与 redacted upload ID；create/upload 返回 validated ETag 和 exact part size，complete 要求非空、严格递增、1—10000 part、非零 size、checked total 与 expected size 一致，再应用同一 conditional header；abort 对 missing upload 幂等。`CompletedPart` 增加 exact `size_bytes` 以使 generic facade 可在完成前闭合 metadata/size 合同。
  7. deterministic InMemory store 同步闭合 staging/collision/abort 与 multipart part-size 验证；新增 injected upload timeout 后 abort、不发布 final bytes 的 fault test。object-store 不含 artifact codec/key/domain/DB/evidence/config/YAML/env/log，旧应用 S3 transport 暂按任务 12 边界继续作为生产调用方。
- 验证记录：
  1. `cargo test --locked -p cyder-object-store` 与显式 `--features test-support`：各 31 passed（2 suites）；S3 store 专项 3、S3 error 专项 3 passed，覆盖 injected runtime/concrete facade、prefix/redaction、无网络 buffer/abort、multipart order/size/expected total、status/service/retry/conditional mapping 与 synthetic timeout/transport/TLS/cancel classes。
  2. package 其余 deterministic tests 覆盖 exact finite bytes、IfAbsent collision、multipart ordered completion、upload timeout + abort/no publish、fault consumption；真实 AWS 网络 transport 留给任务 13 固定 MinIO，不以 mock 替代该最终 gate。
  3. `cargo check --locked -p cyder-object-store --all-targets` 退出 0 且无 warning；`cargo check --locked -p cyder-api --all-targets` 与 `cargo check --locked --workspace --all-targets` 退出 0，workspace 只保留既有 27 个 database/transform warnings。`cargo fmt --all -- --check` 与 `git diff --check` 通过。
  4. object-store normal depth-1 tree 精确为 aws-sdk-s3/bytes/rustix/thiserror/tokio/url/zeroize；无 cyder-api/domain/database，normal feature 仍仅 `default`。锁文件只把已存在的 AWS/Tokio package 加到 local object-store dependency list，没有新增 source package。
  5. production S3 source 与执行型 source-audit test 确认 `cyder_api/domain/database`、application config/service、YAML/env、artifact/request/codec/digest、`cyder_tools`/logging、runtime creation、spawn/background/thread pool 为零；错误/secret/debug 测试禁止 endpoint/bucket/prefix/key/path/payload/hash/credentials。
- 后续备注：任务 11 迁移 bucket/versioning/object-lock/lifecycle/namespace/ordinary-I/O/multipart startup probes、object/multipart scan、delete/abort，并补齐 Local/S3 同一 facade；应用仍在任务 12 才唯一切换和删除旧 S3 transport。

#### 11. 迁移 S3 probe/scan 并完成统一 blocking facade

- 状态：已完成；进度：100%；检查点：C3；优先级：P0；任务量：L；上下文风险：高。
- 目标：补齐 S3 运维 transport 能力，使 local/S3 在同一具体 enum 下提供完整通用合同。
- 前置与阻塞：任务 10 完成；若 facade 需要 trait object、artifact enum 或后台 reconcile，阻塞。
- 实施入口：现有 startup/bucket/versioning/object-lock/lifecycle probes、pagination/unknown scan、head/delete/abort；object-store facade。
- 实施内容：
  - 迁移 startup 和 bucket/versioning/object-lock/lifecycle probes，输出 transport health facts，不做应用 readiness/admission 决策。
  - 迁移 scan cursor/pagination、unknown count、head/delete/abort 原语；scan 返回 generic key，应用负责业务 key 解析。
  - 完成 `ObjectStore::{Local,S3}` 所有方法分派、backend kind/capacity 与 async startup/blocking daily API 文档。
  - 建立 local/S3 同一 conformance contract；S3 的 local staging 字段不存在，multipart upload ID 不冒充 staging key。
- 不纳入：DB match、grace/orphan policy、reconcile loop、artifact metrics。
- 验收标准：两个后端完整实现统一 concrete facade；pagination/unknown/probes 合同稳定；无动态 production trait/global runtime/background task。
- 必跑验证：object-store 全量 tests、workspace all-targets、facade exhaustiveness、trait object/runtime/task/artifact import 扫描。
- 实际完成：
  1. 新增 S3 async startup gate，并以 private static generic transport seam 验证完整顺序；production 仍由 concrete `S3StoreBackend` 实现且不使用 `dyn`。gate 依次执行 bucket connectivity、versioning、Object Lock、Lifecycle、namespace ownership、ordinary put/head/get/delete 与 multipart create/upload/list/abort；每次显式 startup 调用都重新采集 transport health 以支持应用恢复探测，store 不创建 runtime、worker、pool 或 task。
  2. 保持现有 fail-closed 兼容语义：只接受从未启用的 versioning、Absent/Disabled Object Lock，以及 disabled 或可证明与配置 namespace prefix 分离的纯 prefix Lifecycle rule；SDK unknown enum、复杂 filter、空 prefix 所有权冲突、分页不前进和无 continuation 都结构化失败。NotFound Object Lock/Lifecycle 分别归一为 Absent/无规则。
  3. caller 提供的 `NamespaceMarker` 仍是唯一 ownership contract。S3 在配置 prefix 下分页观察 namespace：精确 marker 为 ownership，canonical `objects/v1/` 为 managed，`staging/v1/` 和 crate 私有临时 probe 为 reserved，其余/无效 key 为 unknown；空 namespace 用 `If-None-Match: *` claim，竞争后重新读取并精确验证 marker bytes，非空缺 marker 拒绝，unknown 只降级 transport health facts。
  4. ordinary probe 使用唯一 generic 临时 key 与固定小 payload，验证 conditional put、head size、idle-timeout streaming get exact bytes 和 delete；multipart probe验证 create、part ETag、分页可见性与 abort。任何 create 后失败都尝试清理，清理失败优先返回 protocol failure，不把 readiness/admission、日志或业务状态放入 crate。
  5. concrete S3 daily facade 补齐 idempotent delete 与 generic scan。`ScanSpace::Objects` 使用 `ListObjectsV2` continuation token 和服务端 prefix；`ScanSpace::Multipart` 因 MinIO 行为按 bucket-wide list 后在 crate namespace/prefix 边界分类，使用 key-marker/upload-id-marker 双游标；两者每页最多 1000、验证 cursor 前进并逐页报告 examined/unknown/modified-or-initiated time。
  6. multipart scan 条目返回独立 `MultipartUpload` opaque handle，可直接交给同一 `abort_multipart_blocking`；它不设置或暴露 `StagingObjectKey`。S3 明确拒绝 local staging scan/delete/write field，Local 明确拒绝 multipart scan/create/upload/complete/abort；S3 capacity 为 `None`，其余共同方法由 `ObjectStore::{Local,S3}` 穷举分派。
  7. continuation token 与 multipart upload ID 改为内存 zeroize wrapper，Debug 继续只输出 opaque/redacted 类型。新增 production source-audit 同时覆盖 S3 core 与 startup，禁止 runtime creation/spawn/background task/dynamic trait object/domain/database/artifact/request/codec/log owner。
- 验证记录：
  1. `cargo test --locked -p cyder-object-store` 与显式 `--features test-support` 各 40 passed（2 suites）；startup 专项 6、S3 store 专项 3、facade+Local store filter 16、contract 专项 2 passed。新增用例覆盖 probe 全顺序、unsafe versioning/Object Lock/Lifecycle、namespace unknown degrade/empty claim、post-create cleanup/cleanup failure、Local/S3 capability、multipart cursor/entry/abort 与 staging 隔离。
  2. `cargo check --locked -p cyder-object-store --all-targets --all-features` 退出 0 且无 warning；`cargo check --locked --workspace --all-targets` 退出 0，workspace 仍只报告任务 11 前已有的 27 个 database/transform warnings，没有 object-store 或 application 新 warning。`cargo fmt --all -- --check` 与 `git diff --check` 通过。
  3. normal depth-1 tree 精确为仓库既有 aws-sdk-s3/bytes/rustix/thiserror/tokio/url/zeroize，tempfile 只在 dev；未新增 registry package。feature tree 未启用 `test-support` production edge，S3 client 继续使用既有锁定 SDK。
  4. production source-audit test 对 `store.rs` 与 `startup.rs` 的 test boundary 以前内容执行，确认 `Runtime::new`、multi-thread builder、spawn、`Box<dyn`、domain/database/application/artifact/request/codec/digest/logging 均不存在；raw 扫描命中仅为该执行型禁止词测试字面量。
  5. facade capability tests 在不触网路径证明 S3 无 staging/capacity、Local 无 multipart；generic InMemory multipart scan 实际返回 opaque upload handle、无 staging key，并以该 handle abort 后确认原 handle 已不存在。真实 SDK pagination/probe/abort 网络合同继续由任务 13 固定 digest MinIO transport gate 验收，不降级为 mock-only 最终结论。
- 后续备注：任务 12 将应用 S3 writer/reader/reconciler/bootstrap/error/logging 一次性切到此 facade，删除旧应用 S3 transport 与直接 AWS dependency；在该唯一切换前不并行混用两个 S3 实现。

#### 12. 完成 Artifact adapter、reconcile、错误和日志切换

- 状态：已完成；进度：100%；检查点：C3；优先级：P0；任务量：L；上下文风险：高。
- 目标：把应用 artifact 生命周期完整切换到 object-store，同时保持业务、数据库与可观测性合同。
- 前置与阻塞：任务 11 完成；若必须改 schema/config/API 或混用两个 backend，阻塞。
- 实施入口：artifact bootstrap/backend/writer/reader/reconciler/runtime/evidence/config、数据库 backend mismatch 检查。
- 实施内容：
  - config mapping 构造精确一个 Local/S3 store；继续在启动时拒绝 DB 中与所选 backend 不匹配的记录。
  - writer/reader 通过 adapter 处理业务 key、codec/digest/manifest/AlreadyExists 验证；保持 finite/stream/cancellation/deadline/shutdown 行为。
  - reconciler 使用 generic scan/head/delete/abort 后在应用解析 artifact key，继续拥有 grace/orphan/DB/evidence/metrics/logging 策略。
  - 将 transport error 映射到既有 `ArtifactFailureCode`；只在应用层使用 `cyder_tools::log`，避免 duplicate low-level logs 并保持 operator diagnostic value。
  - 删除应用旧 S3/local transport 与直接 AWS/rustix 生产依赖；保留 codec 所需 flate2/hash 等应用依赖。
- 不纳入：新重试/告警/路由、诊断产品化或配置 UI。
- 验收标准：所有 artifact 路径只经 object-store facade；后端选择/DB mismatch/metrics/logs/错误码语义不变；旧 transport 实现消失。
- 必跑验证：artifact finite/stream/reader/corruption/missing/DB/evidence/reconcile/runtime/error/log tests、workspace all-targets、dependency/旧路径扫描。
- 实际完成：
  1. 新增 concrete `ArtifactTransportStore` 应用接缝：production 分支精确持有一个 `Arc<ObjectStore>`，测试分支才可持有 feature-gated `InMemoryObjectStore`。Local/S3 backend、capacity、startup、head/read、finite append/finalize、multipart create/upload/complete/abort、generic scan/delete 全部通过该接缝穷举分派，不存在 dynamic production trait object 或双 backend 实例。
  2. `RequestArtifactS3BackendConfig` 映射既有 endpoint/bucket/region/prefix/credentials/timeout 字段到 validated/redacted object-store options；bootstrap 注入当前 Tokio Handle 构造唯一 S3 store并执行 startup。Local 同样构造唯一 store。数据库中存在不同 backend artifact 时的启动拒绝仍紧跟 store 构造执行，配置字段、YAML、schema、key 与 object bytes 未改变。
  3. 应用 writer 继续唯一拥有业务 final/staging key、gzip/hash/manifest、压缩预算、finite/stream、deadline/cancellation/shutdown 与 AlreadyExists exact size/hash 验证。S3 small put 和 multipart 均只调用 generic facade；真实 8 MiB+ compressed multipart、part/complete timeout 后 abort、容量、取消、deadline 与冲突复用均有 deterministic 测试。multipart completion 改为借用 opaque upload，使失败后仍可精确 abort；InMemory 仅在成功 commit 后移除 pending upload。
  4. reader 删除旧 S3 client/body/pump transport 分支。两个后端统一在取得 Artifact blocking permit 后打开 opaque reader，流式解压并验证 size/digest；missing、same-size corruption、transport degradation、DB verification failure、history tail withheld 与生命周期 preflight 语义保持不变，结构化 store error 从 `io::Error` source 保留到应用映射。
  5. reconciler 统一分页扫描 Local staging、两后端 final objects、S3 probe 与 multipart；应用在 scan 后解析业务 key/UUID，继续拥有 grace、active/finalization ownership、DB reference、orphan 判定、missing/corrupt transition、metrics 与 aggregate logs。新增 S3 集成用例证明 stale probe/multipart/final orphan 被清理而 DB 引用对象保留。
  6. 新增稳定 `ArtifactRuntimeErrorClass` 并穷举映射 18 个 `ObjectStoreErrorKind` 到既有 Artifact failure 语义。应用层单一结构化日志事件只包含 backend/operation/class/http_status/service_code/attempt/retryable；writer/reader/reconciler 在应用更新状态与指标，object-store 不输出业务日志或 SDK 自由文本。
  7. 删除应用 `local/store.rs` 与旧 S3 client/conformance/error/key/probe/reader/reconciler/finite/stream transport 实现；S3 应用目录只保留业务 writer 组合与测试。`server/Cargo.toml` 删除 direct `aws-sdk-s3`，application direct `rustix` 已不存在；codec 所需 `flate2`/`sha2` 保留。退休类型唯一源码命中为 persistence lint 的禁止词字面量，不是兼容 wrapper。
- 验证记录：
  1. `cargo test --locked -p cyder-api service::artifact --lib`：73 passed、1239 filtered out（15.15s），覆盖 finite/stream/reader/corruption/missing/DB/evidence/reconcile/runtime/error/logging；S3 writer 专项 4 passed，S3 generic reconcile 专项 1 passed。
  2. `cargo test --locked --workspace`：2164 passed、57 ignored（20 suites，685.30s）；`cargo check --locked --workspace --all-targets` 与 `cargo check --locked -p cyder-api --all-targets` 均退出 0，只保留 27 个既有 database/transform warnings，无 object-store/Artifact 新 warning。
  3. `cargo test --locked -p cyder-object-store` 与显式 `--features test-support` 在应用切换后各 40 passed（2 suites）；`cargo test --locked -p cyder-api request_artifact_rejects_invalid_types_ranges_and_cross_field_values --lib` 与 database backend guard 专项各 1 passed。
  4. `cargo run --locked -p cyder-api --bin log_lint` 与 `cargo run --locked -p cyder-api --bin persistence_boundary_lint` 均退出 0；`cargo fmt --all -- --check`、`git diff --check` 通过。
  5. `cargo tree --locked -p cyder-api --depth 1` 证明 normal application 只直接依赖 `cyder-object-store`，不直接依赖 aws-sdk-s3/rustix；旧 transport/类型/dependency 扫描唯一命中 persistence lint 的 `ArtifactS3KeyPrefix` 禁止规则。production/test-support feature 边界保持为 normal concrete store、dev-only InMemory。
- 后续备注：任务 13 以固定 digest MinIO 分别运行 generic transport conformance 与 application Artifact E2E，再完成 secret/error/blocking/feature/旧路径最终边界审计；在两层网络测试前不关闭 C3。

#### 13. 执行双层对象存储验证与最终边界审计

- 状态：已完成；进度：100%；检查点：C3；优先级：P0；任务量：L；上下文风险：高。
- 目标：分别证明 transport crate 与应用 artifact 组合，而不是用一个混合测试掩盖边界缺陷。
- 前置与阻塞：任务 10—12 完成；固定 MinIO 无法启动时先排查本地资源并记录，不降低为 mock-only 验收。
- 实施入口：object-store conformance、应用 artifact integrations、固定 MinIO fixture、Cargo metadata/tree/source。
- 实施内容：
  - object-store 层覆盖 key/namespace、local/S3 exact bytes、conditional、multipart、cancellation、timeout、pagination、unknown、startup/error 和 fault scripting。
  - 在固定 digest MinIO 运行 `fixed_minio_object_store_conformance`，只验证 generic transport 与固定 bytes/hash。
  - 应用层分别以 local、test-support S3 和固定 MinIO 验证 key mapping、gzip/digests/manifest/errors、finite/stream、reader corruption/missing、DB/orphan/evidence；固定 MinIO E2E 名为 `fixed_minio_artifact_end_to_end`。
  - 审计 production feature、secret/error output、blocking worker、两个后端同时编译、单后端运行、旧目录/deps/re-export 和 object-store 禁止业务词汇。
- 不纳入：外部真实 bucket、性能/吞吐门槛。
- 验收标准：两层 MinIO 测试均通过且职责不重叠；所有边界扫描为零违规；标准 application dependency tree 同时含 local/S3 实现但不启用 test-support。
- 必跑验证：`cargo test --locked -p cyder-object-store`、相关 `cyder-api` tests、固定 MinIO 两个 ignored test、metadata/tree/features/source scans、workspace all-targets。
- 实际完成：
  1. 在 `cyder-object-store/test-support` 新增 `FixedMinioFixture`：只从既有三个 conformance env 读取 endpoint/凭据，构造隔离随机 bucket 与调用方选择的 prefix，向测试仅暴露 concrete `Arc<ObjectStore>`；SDK bucket/raw seed/cleanup 留在 feature-gated transport owner。Debug 全脱敏，panic 文本不包含 locator/credential，normal build 不编译该 fixture。
  2. 新增 ignored `fixed_minio_object_store_conformance`，在空和嵌套 prefix 分别只经 generic facade 验证 startup/marker/unknown health、exact bytes 与固定 FNV-1a hash、IfAbsent collision、IfMatch replace、object pagination、真实 5 MiB+ multipart ordered complete、abort/no publish，以及 bucket-wide multipart scan 对 managed opaque handle 和 foreign unknown 的区分/保留；不引用 Artifact/domain/DB/codec。
  3. 新增独立 ignored `fixed_minio_artifact_end_to_end`。应用只拿 fixture 的 generic store，构造 production S3 backend 后验证 business key、finite/exact reuse/conflict、9 MiB 不可压缩 stream 的真实 multipart、gzip/object digest、identity reader、manifest、SQLite evidence、missing/corrupt 状态以及 probe/multipart/final orphan reconcile；测试本身不依赖 AWS SDK 或旧 S3 transport。
  4. 首次 live application gate 在 Artifact 专用 plain OS worker 暴露真实缺陷：`S3ObjectReader` 在进入注入 Tokio Handle 前构造 `tokio::time::timeout`，plain thread 无 reactor 时 panic。实现改为克隆 Handle并在 `block_on(async { ... })` 内构造/await timeout；新增直接从 `std::thread` 读取 SDK ByteStream 的 regression，随后两层 MinIO gate均通过。
  5. compatibility evidence 将旧混合 `fixed_minio_s3_conformance` 拆为 generic transport 与 Artifact E2E 两条，并把已删除 startup/conformance/reconciler 引用切到 object-store/app live tests；生成 Markdown 由 YAML write 后 check current。
  6. C3 最终 Cargo 审计确认：normal application 只启用 object-store `default`，`test-support` 只来自 dev dependency；application depth-1 无 aws-sdk-s3/rustix，inverse tree 精确为 `cyder-api -> cyder-object-store -> aws-sdk-s3`；Local/S3 两个 production variant始终共同编译，startup config仍只激活一个。
  7. 旧 S3 type/path/reference、direct dependency、compat re-export 和 object-store forbidden app/domain/database/log dependency 扫描为零；production source-audit、log lint、persistence lint、format/diff、workspace all-targets全部通过。两个 live run均使用固定 digest、`linux/amd64`、随机 loopback port/credential、tmpfs；每次 trap 精确删除 bucket 与 `cyder-stage2-minio-task13`，最终 inspect 证明容器不存在。
- 验证记录：
  1. 固定 `minio/minio@sha256:a1a8bd4ac40ad7881a245bab97323e18f971e4d4cba2c2007ec1bedd21cbaba2` 下 `fixed_minio_object_store_conformance`：1 passed、41 filtered（1 suite，1.16s）；`fixed_minio_artifact_end_to_end`：1 passed、1312 filtered（1 suite，6.22s）。容器使用 `linux/amd64`、loopback random port、random credentials、1 GiB tmpfs，最终已删除。
  2. `cargo test --locked -p cyder-object-store` 与显式 `--features test-support`：各 41 passed、1 ignored（2 suites，1.78s/0.41s）；plain worker reader regression独立 1 passed。默认 ignored 数精确来自 fixed MinIO gate。
  3. `cargo test --locked -p cyder-api service::artifact --lib -- --test-threads=1`：73 passed、1 ignored、1239 filtered（83.39s）。并行三命令时既有 timeout/shutdown polling 用例曾因 CPU contention 超出 1 秒测试等待窗；该用例串行独立 1 passed（0.13s），随后完整 Artifact suite串行全绿，未忽略或修改该测试。
  4. `cargo check --locked --workspace --all-targets`：0 errors、27 个既有 database/transform warnings，无新增 warning；`cargo fmt --all -- --check`、`git diff --check` 通过。
  5. normal/dev feature tree分别证明 `test-support` 不进入 production、只在 dev edge；inverse normal tree证明 AWS SDK仅为 object-store transitive dependency。object-store production source-audit 1 passed；旧 type/path/reference、forbidden dependency扫描零命中。
  6. `cargo run --locked -p cyder-api --bin compatibility_matrix -- --write` 后 `--check` 通过；`log_lint` 与 `persistence_boundary_lint` 均退出 0；最终 `docker container inspect cyder-stage2-minio-task13` 返回 no such container。
- 后续备注：C3 已完成；任务 14 必须在同一现状上执行完整 host gate、SQLite/PostgreSQL 17 专项并重新运行固定 MinIO 两层测试，任何失败回到对应实现任务处理，不缩小矩阵。

#### 14. 执行完整宿主正确性矩阵

- 状态：已完成；进度：100%；检查点：C4；优先级：P0；任务量：L；上下文风险：高。
- 目标：在性能和 Docker 验证前完成发布级宿主正确性回归。
- 前置与阻塞：C3 完成；任何失败先修复对应实现任务，不得用忽略、过滤或降级缩小矩阵。
- 实施入口：全 workspace、所有 lint/tool、数据库 migrations、固定 MinIO。
- 实施内容：
  - 运行 fmt、workspace all-targets check、workspace 全量 locked tests、transform/object-store package tests。
  - 运行 transform quality quick、benchmark compile/一次运行、log lint、persistence boundary lint、compatibility matrix check。
  - 运行 SQLite clean/upgrade 与 R7.2—R7.6，启动 PostgreSQL 17 并在两个受保护专库串行运行既有 ignored tests。
  - 重新运行固定 MinIO transport conformance 与 Artifact+S3 E2E；记录准确计数、ignored 数和耗时。
- 不纳入：前端、CI、真实生产服务、吞吐/延迟验收。
- 验收标准：所有必跑 host 命令退出 0；无新增 warning 被隐去；双数据库与双存储证据完整。
- 必跑验证：第 5 节除资源/Docker/文档外的全部必跑项。
- 实际完成：
  1. 在无并行 build 干扰下完成完整 workspace/package host gate：format、all-targets check、2165-test workspace、transform/object-store package、quality quick、benchmark compile/quick run 全部退出 0；保留并明确记录 27 个既有 database/transform warnings，未隐去或新增 warning。
  2. SQLite clean-from-empty 与 R7.2—R7.6 migration suites 均通过。首次 R7.2—R7.6 输出因 runner context 截断且无法可靠定位 tee，未推断结果，而是独立重跑获得明确 15 passed/5 ignored 证据。
  3. 从受 env guard 的源码精确枚举 PostgreSQL ignored tests：单个 `postgres:17-alpine`、`linux/amd64`、loopback random port、random credential、1 GiB tmpfs 下创建受保护的 `cyder_r1_migration_smoke` 和 `cyder_r76_migration_test`；前者 25/25、后者 5/5 串行通过，trap 后 container 不存在。
  4. 在固定 digest MinIO、随机 loopback port/credential、1 GiB tmpfs 下再次运行 generic object-store 与 Artifact application 两层 ignored gate，分别 1/1 通过；fixture 清除隔离 bucket，trap 精确删除 `cyder-stage2-minio-task14`，最终 container 查询为空。
  5. 最终 log lint、persistence boundary lint、compatibility matrix check 与 diff hygiene 全部退出 0；测试未修改外部 API/config/schema/object bytes/key/layout，也未降低或过滤矩阵。
- 验证记录：
  1. `cargo fmt --all -- --check` 通过；`cargo check --locked --workspace --all-targets` 0 errors、27 个既有 warnings；`cargo test --locked --workspace` 2165 passed、59 ignored（20 suites，696.32s）。
  2. `cargo test --locked -p cyder-transform` 377 passed（3 suites，0.08s）；`cargo test --locked -p cyder-object-store` 41 passed、1 ignored（2 suites，0.37s）。
  3. transform quality quick replay/11/11/accounting/7/7 全过；benchmark `--no-run` 16.70s，`-- --quick` 实跑生成 7 rows。该结果只证明 benchmark 工具可运行，不是吞吐或延迟保证。
  4. SQLite clean/empty 1 passed、261 filtered（6 suites，3.15s）；R7.2—R7.6 15 passed、5 ignored（5 suites，100.69s）。
  5. PostgreSQL 17 ignored tests以 `--test-threads=1` 串行通过：R1 25/25、R7.6 5/5；`cyder-stage2-postgres-task14` 最终不存在。
  6. 固定 MinIO `fixed_minio_object_store_conformance` 1 passed、41 filtered（1 suite，1.08s）；`fixed_minio_artifact_end_to_end` 1 passed、1312 filtered（1 suite，6.06s）；`cyder-stage2-minio-task14` 最终不存在。
  7. `log_lint`、`persistence_boundary_lint`、`compatibility_matrix --check`、`git diff --check` 均退出 0。
- 后续备注：任务 14 host correctness 硬门槛已关闭；任务 15 必须在新隔离 target 以 200 ms 同线口径采集最终资源，测量目录保留至任务 18 精确清理。

#### 15. 采集阶段二最终宿主构建资源与产物

- 状态：已完成；进度：100%；检查点：C4；优先级：P0；任务量：L；上下文风险：高。
- 目标：用与任务 1/C1 中测相同口径记录最终编译边界收益和产物变化。
- 前置与阻塞：任务 14 全绿；测量期间存在明显其他构建干扰时重跑，不调整系统/Cargo 参数。
- 实施入口：新隔离 target、任务 1 与任务 5 测量记录、五 package workspace。
- 实施内容：
  - 新隔离 target 运行 fresh workspace release；分别记录 `cyder-transform`、`cyder-object-store` release 构建。
  - 依赖 warm 后强制仅重建 `cyder-api` 三次；按 200 ms 记录全部规定指标并计算中位数。
  - 记录五 package rlib/rmeta、最终 ELF、sections/debug/strip 前状态；对比任务 1、任务 5和阶段一历史，分别陈述事实、百分点和限制。
  - 不把下降百分比设为成功门槛，但若最大 application rustc 未下降或显著异常，先完成归因审计再进入 Docker。
- 不纳入：runtime throughput/latency、修改 profile/jobs、用 `cargo clean` 制造冷态。
- 验收标准：所有构建成功；原始采样可复算；三条基线可比；异常已解释且不存在明显错误边界/feature 泄漏。
- 必跑验证：fresh workspace、两个新 crate、三次 application-only release、artifact/ELF/section 与 Cargo tree 对照。
- 实际完成：
  1. 测量前确认无其他 Cargo/rustc，创建 `mktemp -d` 返回的 `/tmp/cyder-stage2-final-host-d6ca6A` 和 fresh target；沿用默认 Cargo 并发/default release profile/200ms sampler，不运行 `cargo clean`，不调整系统、jobs、feature 或 profile。
  2. 首个 fresh workspace build 本身成功并有完整 TSV，但 `rtk cargo` 压缩了 JSON stdout，不能满足 raw Cargo JSONL 复算口径。保留该 `217.023s / 823 samples` run 和 target 为明确 excluded `workspace-cold-compacted`/`target-compacted-json`，另建空 target 并通过 outer `rtk proxy cargo` 完整重跑；未删除或伪装首个样本。
  3. 有效 fresh workspace 为 `215.328s / 7,352,124 KiB` 最大单 rustc RSS / `7,400,660 KiB` HWM / `7,468,120 KiB` Cargo+rustc peak / 815 samples。相对任务 1 为 `-4.762% / -10.920% / -10.676% / -10.770%`；相对阶段一最终为 `+0.470% / -11.910% / -12.503% / -11.760%`。
  4. 在同一热依赖 target 仅更新各 crate root mtime 后，transform release 为 `17.934s / 1,165,388 / 1,231,872 / 2,031,276 KiB / 69 samples`；object-store release 为 `22.501s / 2,285,392 / 2,323,848 / 2,748,732 KiB / 86 samples`。
  5. 两个依赖 package 失效后的 application warmup 为 `88.614s / 7,383,792 / 7,401,488 / 7,487,628 KiB / 341 samples`，明确排除出三样本中位数。随后仅更新 `server/src/lib.rs` mtime的纯 application 样本依次为：`83.815s / 7,309,288 / 7,385,404 / 7,412,116 KiB / 323`；`82.689s / 7,419,224 / 7,448,700 / 7,522,668 / 319`；`82.684s / 7,404,100 / 7,457,236 / 7,507,328 / 318`。
  6. 三样本逐字段中位数为 `82.689s / 7,404,100 KiB RSS / 7,448,700 KiB HWM / 7,507,328 KiB combined / 319 samples`。相对任务 1 为 `-5.213% / -10.757% / -10.902% / -10.628%`，相对阶段一最终为 `-3.895% / -11.836% / -11.535% / -11.717%`；相对任务 5 为 `+1.546% / +0.789% / +0.174% / +0.782%`。
  7. 对任务 5 的小幅正差完成归因审计：两组三样本范围重叠；final application rlib/rmeta 反而下降 `1,003,498 bytes (-0.483%) / 1,471,357 bytes (-4.314%)`；normal graph精确为 `cyder-api -> cyder-object-store -> aws-sdk-s3`，production 只启用 default，test-support 仅 dev edge，application 无 direct AWS/rustix。没有 feature 泄漏、重复 transport 或错误 rebuild，sub-1% RSS 波动不作为回归或收益声明。
  8. 五 package rlib/rmeta bytes 分别为 domain `12,183,924 / 9,676,235`、database `128,376,494 / 114,559,425`、transform `28,756,684 / 15,084,916`、object-store `3,696,820 / 1,010,208`、application `206,950,742 / 32,632,542`。未 strip ELF 为 `106,932,240 bytes`，Build ID `220134024e1fdfe409cda3dd14ca7a0696f487d8`；sections total `62,685,222`，其中 text `42,978,510`、rodata `4,542,816`、eh_frame `5,120,484`、data.rel.ro `3,240,736 bytes`。
  9. ELF 相对任务 5 为 `+1,906,392 bytes (+1.815%)`，section total `+2.355%`，只记录标准 binary 继续链接 Local/S3 全能力的事实；crate 边界不承诺最终 ELF 下降，也不外推 runtime throughput/latency。
- 验证记录：
  1. `workspace-cold`、`transform-release`、`object-store-release`、`app-warm`、`app-1/2/3` 共 7 个 raw Cargo JSONL 均以 `build-finished.success=true` 收口，exit 0、samples >0；TSV/JSON bytes 和完整 stderr/meta 均由 `summarize.sh` fail-fast 校验。
  2. `cargo metadata --locked --no-deps` 精确列出五 workspace packages；normal/development feature tree、object-store/AWS inverse tree、manifest direct-dependency scan 和 compiler-artifact features共同通过归因审计。
  3. 11 个 package rlib/rmeta/ELF artifacts 均存在且非空；`file`、`readelf -n/-S -W`、`size -A` 完整输出可复算 Build ID、strip 状态和 sections。
  4. 原始证据位于 `/tmp/cyder-stage2-final-host-d6ca6A/{environment*,cargo-metadata.json,*-meta.txt,*-samples.tsv,*-rustc.tsv,*-stdout.jsonl,*-stderr.log,artifact-sizes.txt,cyder-api-*,metrics-summary.txt,build-comparison.txt,attribution-audit.txt,*tree*,target,target-compacted-json}`；结束时无活动 Cargo/rustc、无 swap，目录约 4.5 GiB，`git diff --check` 通过。
- 后续备注：任务 15 测量目录（含明确 excluded 的首个 compacted-output target）登记保留到任务 18 精确清理；任务 16 不得把宿主下降等价成 Docker memory结果，必须独立采样标准 Buildx cold gate。

#### 16. 验证标准 Docker 冷热构建、缓存失效和运行时

- 状态：已完成；进度：100%；检查点：C4；优先级：P0；任务量：L；上下文风险：高。
- 目标：证明阶段二在默认系统和标准能力组合下解决发布构建阻塞，并补齐阶段一未能运行的镜像验证。
- 前置与阻塞：任务 15 完成；若 `cyder-stage2-validation` builder 或目标镜像名已被非本阶段占用，停止并换经记录的唯一名称，不删除未知资源。
- 实施入口：`Dockerfile`、fresh Buildx builder、隔离 temporary build context、标准 `linux/amd64` image。
- 实施内容：
  - 创建 fresh builder，执行标准 cold build，200 ms 采样 cgroup/process，记录 elapsed、memory.peak、rustc RSS/VmHWM、image digest/size/history；冷构建必须成功。
  - 不改源码直接 hot build，验证 registry/git/platform target caches 命中；不得把缓存收益描述成冷构建内存收益。
  - 在三个互相独立的临时上下文中分别对 transform、object-store、application 做无语义注释变更，验证失效范围：各 crate 改动必须重编自身与必要下游，不能错误命中旧 application artifact。
  - 审计 image history/层、binary/entrypoint 精确权限、uid 1000、root 初始化后降权、数据目录写入；启动容器验证 `/ai/health`、`/ai/manager/ui` 和静态资源。
  - 静态与运行证据证明标准 binary/image 同时编译 SQLite/PostgreSQL/local/S3 能力；不构建 slim/分型镜像。
- 不纳入：push registry、生产部署；系统内存调整原本不纳入，但用户随后明确授权16H仅临时修改host以完成真实cold和监测，所有值必须自动回滚且不得写入持久化sysctl配置。
- 验收标准：cold/hot/三个失效探针均成功；runtime/permissions/health/UI 全通过；无 OOM 或例外出口。任何 OOM 都将任务和阶段标记为阻塞并请求重新对齐。
- 必跑验证：Buildx cold/hot/probes、image inspect/history、container filesystem/user/write/smoke、最终精确资源清理清单。

##### 16R. Docker compiler-host remediation（授权前置子任务）

- 授权：用户在已展示首次 cold OOM 结论、compiler-host 方案、失败分支和后续顺序后明确回复“确定”。16R 属于任务 16 内部前置子任务，不新增全局任务编号、不重排任务 1—18。
- 状态：阻塞（proof失败）；目标：验证 project-equivalent Rust 1.97.1 musl builder 是否能在不削弱标准发布合同的前提下消除 application rustc/LLVM allocation abort。
- 固定边界：保持 `linux/amd64`、musl、默认 Cargo 并发、default release profile、locked dependencies、完整默认 features、SQLite/PostgreSQL/Local/S3 单 binary能力、cargo-chef/cache结构与最终 runtime合同；不得使用 `jobs=1`、swap/ulimit/system调参、codegen/profile修改、feature裁剪、warm cache冒充cold、slim/分型镜像或新增 crate。
- 实施步骤：
  1. 以仓库 `base.Dockerfile` 与旧固定 project base 为权威，记录 Rust/LLVM/Node/Yarn/Cargo home、Alpine、APK/native tools、环境、架构、layers/history；固定官方 Rust 1.97.1 Alpine `linux/amd64` manifest。
  2. 在独立 `cyder-stage2-remediation-*` 资源中构造 project-equivalent proof base；不 push registry，不修改或清理首次 Task 16 builder/cache/evidence。
  3. 用独立 fresh Buildx builder、零 application cache、原始阶段二上下文执行一次标准 cold proof；200 ms采样 cgroup/process/rustc，保留 plain log、events/limits、context hashes、base provenance与image存在性。
  4. proof成功后固定可复现 base入口，完整重跑原任务 16 cold/hot、transform/object-store/application invalidation、history/permissions/non-root/data/health/UI及全能力审计；proof失败则停止，不自行拆分 application，先请求是否放宽额外 crate禁止项。
- 验收标准：proof cold必须生成完整标准 image，且编译命令/能力不降级；base provenance和二进制 target/runtime parity可直接复核。仅 proof成功不等于任务 16完成，原任务 16全部 gate仍须独立通过。
- 必跑验证：base source/history/package/env/version diff、fresh builder/cache inventory、cold plain log与200ms samples、memory events/limits、image inspect、ELF/target/feature capability、context与CI diff；成功后执行原任务 16全矩阵。
- 实际完成：
  1. 取得用户授权；确认仓库原 project base源码 `base.Dockerfile`。固定官方 Rust1.97.1 Alpine multi-platform digest `sha256:c4a364ddbf684fe038e6fa6a4f25b30c8dc85247423e0e660676ece0d17be4a2`、amd64 manifest `sha256:83b16fd204613a557527e81ef4f87fd513229187c49635e3c7f96b08dfa43c33`。
  2. 以原base源码只替换首个FROM，构造本机loopback registry中的project-equivalent base。新旧APK包名均为96且diff为0，Node24.13.0/npm11.6.2/Yarn1.22.22、Cargo home/paths、musl host与native工具集合不变；Rust/Cargo 1.93.0→1.97.1、LLVM21.1.8→22.1.6、Alpine3.23.3→3.23.5及包补丁版本为记录的允许差异。base audit通过。
  3. 初次完整base layers成功但以builder-local `127.0.0.1` push失败，另一次proxy preflight在任何build前失败；两者均归档到`excluded-registry-address`。随后使用固定digest registry:2、loopback random port、tmpfs、专用network/NO_PROXY，有效base build 130.545s成功且仅推送本机registry，无外部push。
  4. 创建独立`cyder-stage2-remediation-proof` fresh builder并确认0B cache、无限memory/high/swap、无swap、proof image不存在。复制首次Task16 context共815文件，非Dockerfile哈希零差异，Dockerfile仅改为固定本机base index digest `sha256:d17d1e45...8562`；preflight audit通过。
  5. 有效Rust1.97.1 cold proof沿用default jobs/release profile/features、cargo-chef0.1.78与完整能力；800.510s、3511 samples后，step28 application rustc在582.9s再次输出`rustc-LLVM ERROR: out of memory`/`Allocation failed`，以SIGABRT/exit101结束，无linker/SIGKILL/panic/其他Rust错误。
  6. sampled cgroup current/kernel peak为`11,292,491,776 / 11,299,897,344 bytes`；Cargo+rustc `7,120,560 KiB`，单rustc RSS/HWM `7,018,628 / 7,026,224 KiB`。相对首次Task16 run分别为`+0.227%/+0.284%/+1.391%/+1.393%/+1.499%`；elapsed `-12.142%`因base来源/网络不同不作性能收益。所有内存值仍为失败下界。
  7. cgroup events前后完全一致且oom/oom_kill=0，memory.max/high/swap.max=max，HostConfig limits=0，context/source/CI未变；`cyder-stage2-remediation:proof`不存在，original hot/probes/history/runtime仍未运行。独立audit输出`task16r_evidence_audit=pass`。
  8. 只读依赖审计确认proxy41个文件使用service/AppState、controller32个文件依赖application contracts，单搬任一目录不可形成无环单crate边界。形成`post-proof-boundary-diagnosis.txt`，建议16S以恰好一个`cyder-application`接管config/ingress/logging/proxy/service/utils；未修改workspace/source/Dockerfile/profile/jobs/features。
- 验证记录：`base_contract_audit=pass`、`proof_preflight_audit=pass`、`task16r_evidence_audit=pass`；plain log、3511-sample memory TSV、17.8MiB process TSV、meta、events、limits、context/source hashes、image absent、base provenance/package/history、资源清单均位于`/tmp/cyder-stage2-remediation-cbOXvf`。proof builder保留4.811GB cache，base builder已停止且缓存保留，本地registry/base image/evidence与首次Task16 builder均保留待裁定。

- 实际完成：
  1. 前置只读 inventory 确认 `cyder-stage2-validation` builder、`cyder-stage2:validation` image 与 `cyder-stage2-runtime-task16` container 均不存在，不触碰现有 builder/image/container。创建 `/tmp/cyder-stage2-docker-u03O12` 与独立 base context，精确复制 Docker 输入并排除 node_modules/dist，逐文件 SHA-256 固定且 build 后复核未变。
  2. 初次 fresh builder 为 0B cache，但缺少宿主既有 Buildx proxy env，61s 内在 Dockerfile syntax image HEAD 请求 timeout，尚未执行 build/cargo。该网络尝试完整移入 `excluded-network-attempt`；只删除本任务创建的 builder，再从既有健康 builder 以内存方式复制四个 proxy 变量（证据只保存名称/`<redacted>`），以同名 fresh builder重建并确认 0B cache、Memory/MemorySwap/NanoCpus 均 0。此网络失败不计为有效 cold gate。
  3. 有效 builder 为 BuildKit `v0.32.2`、`linux/amd64`、default Dockerfile/Cargo并发/release profile，无 capability split或系统调参。cold log 无 `CACHED` step；chef/planner/frontend/dependencies、placeholder 五 packages及真实 domain/transform/object-store/database均完成，最终 step 29 在 `116.6s` 开始 `cyder-api v0.7.1`。
  4. 整体有效 cold build `911.141s`、4021 个 target-200ms samples；step 29 的 application rustc 在 `555.8s` 明确输出 `rustc-LLVM ERROR: out of memory`/`Allocation failed`，最终仅以 `could not compile cyder-api (lib)`、musl toolchain、release `opt-level=3` 与 SIGABRT 收口。无 linker/SIGKILL/panic/其他 Rust错误。
  5. 最大 sampled cgroup `memory.current=11,266,957,312 bytes`，kernel `memory.peak=11,267,878,912 bytes`；Cargo+rustc RSS peak `7,022,900 KiB`，最大单 rustc RSS/HWM `6,922,212 / 6,922,472 KiB`。相对阶段一失败分别为 current `-10.587%`、peak `-10.622%`、rustc RSS `-12.438%`；但全部只是 allocator失败前观测/下界，不是完整内存需求。
  6. builder `memory.max/high/swap.max=max`，Docker HostConfig Memory/MemorySwap=0，前后 events 均 low/high/max/oom/oom_kill/oom_group_kill=0；宿主结束时 MemAvailable `109,310,196 KiB`、无 swap。技术根因是 application rustc/LLVM allocation abort，不是 cgroup hard-limit OOM。
  7. cold build无 image，`docker image inspect cyder-stage2:validation` exit 1。按阶段二无例外和禁止伪造规则，unchanged hot build、transform/object-store/application 三类失效探针、image digest/size/history、binary/entrypoint permissions、uid/data write 与 health/UI smoke均记录为 `not_run_cold_build_failed_no_image`。
  8. 修正 sampler 在短生命周期进程退出时读取 `/proc/*/cmdline` 的无害竞态提示，并将大整数 summary 固定为无科学计数输出；不重写 cold 原始 TSV/log/meta。独立 failure audit复算原始 peaks/counts，验证 cache/context/error/events/image/unrun/CI 条件并输出 `task16_evidence_audit=pass`。
  9. 阻塞后的只读归因确认：固定 project base 中编译器为 Rust `1.93.0`、host `x86_64-unknown-linux-musl`、LLVM `21.1.8`，`rustc/librustc_driver` 直接绑定 musl；成功宿主通道则为 Rust `1.97.1` GNU。builder 的 ulimit data/resident/virtual/process 均 unlimited，排除隐藏 process limit。project-owned `cyder-api-base` 不存在 1.97.1/1.98 对应 tag；官方 Rust 1.97.1 Alpine image虽存在，但不含本项目固定 Rust/Node/native-tool base合同，不能静默替换。
  10. 当前 application 仍有 50 个 normal direct dependencies，controller/proxy/service/config 源码约 `1.1/2.4/3.2/0.224 MiB`。若继续以 crate 边界降低 application rustc，需要新增内部 crate或改变既有 owner，直接触发“不得新增第五个基础 crate/额外拆分 crate”裁定；若改 compiler host/base，则触发阶段 A 固定 musl builder可比合同与 native dependency/output重验。两条路均属于计划外重设计，本轮只形成 `/tmp/cyder-stage2-docker-u03O12/blocked-diagnosis.txt`，没有运行 alternate build。
  11. 用户授权16R后，project-equivalent Rust1.97.1/LLVM22.1.6 musl proof仍在同一application lib rustc LLVM OOM；compiler-host路线已经以直接证据证伪。16R的完整执行/验证记录独立保留在上述子任务，不改写首次run。
  12. 在16H已验证的临时`vm.max_map_count=1048576`前置下，使用正式cold成功builder和冻结上下文完成unchanged hot：`6.413s`、22个Docker步骤全部命中`CACHED`，image ID与cold精确相同。三个互相独立的单文件无语义失效探针均exit 0：transform为`550.296s`且只重编`cyder-transform`与`cyder-api`；object-store为`547.460s`且只重编`cyder-object-store`与`cyder-api`；application为`543.888s`且只重编`cyder-api`。后两者分别使用保留原始依赖缓存状态的`cyder-stage2-host-overcommit`和`cyder-stage2-validation` builder，避免前一探针改变Cargo缓存后污染失效范围判定。四次自动回滚guard均exit 0并恢复宿主`max_map_count=65530`，`overcommit_memory=0`始终不变，未持久化任何sysctl配置。
- 验证记录：
  1. 有效 `docker buildx build --builder cyder-stage2-validation --platform linux/amd64 --progress=plain --load -t cyder-stage2:validation`：exit 1，唯一失败为 release musl `cyder_api` lib rustc LLVM OOM；plain log、4021-sample `cold-memory.tsv`、`cold-process.tsv` 和 meta均非空。
  2. `cold-memory.events-before/after` 完全一致且 oom/oom_kill=0；container limits与cgroup max/high/swap证明无硬限制。raw TSV复算与 kernel `memory.peak` 精确一致。
  3. effective builder cache-before `0B`，cold log零 `CACHED`；base-context 前后逐文件 SHA-256 完全一致；`.github/workflows/**` diff无非空内容，`git diff --check` 通过。
  4. image inspect明确不存在；`unrun-gates.txt` 逐项记录 hot/三个 probes/history/permissions/runtime未运行。没有创建 runtime container。
  5. failure package `/tmp/cyder-stage2-docker-u03O12/{cold-*,cold-summary.txt,audit-task16-failure.sh,core-evidence-sha256.txt,builder-*,base-context*,context-integrity.txt,image-*,unrun-gates.txt,excluded-network-attempt/**}` 审计通过。当前只保留本任务创建的 `cyder-stage2-validation`/`buildx_buildkit_cyder-stage2-validation0` 与 4.653GB cache、evidence/context；`cyder-stage2:validation` image不存在。
  6. 16R failure package独立证明新base合同、0B-cache proof、同类OOM与无image，且`git diff --check`通过；未运行的original gates仍不得以proof或首次失败替代。
  7. continuation package `/tmp/cyder-stage2-task16-continuation-JpBJI9` 保存四次build plain log/meta、三个独立context及前后manifest、image inspect、guard状态/日志、宿主参数快照、仓库哈希与28项core SHA-256；独立脚本输出`task16_continuation_audit=pass`，并确认三个context各自仅改一个目标crate root、仓库原文件未变、所有成功image存在、错误签名为零、CI diff为空且`git diff --check`通过。
- 后续备注：首次cold与16R proof继续保留为低`max_map_count`失败对照，不能改写为真实内存耗尽；16H cold/runtime与后续hot/三个失效探针共同完成原任务16全部gate，任务16和C4现已完成，可进入任务17。所有builder、image、container和`/tmp`证据保留到任务18精确审计；未修改workspace/source/Dockerfile/profile/jobs/features，未持久化host配置。

##### 16H. Docker host VMA boundary remediation（用户授权例外）

- 授权：用户明确要求保持现有修改不变，修改host让Docker构建通过并监测内存上限。16H属于任务16内部诊断/验证，不新增全局任务编号，不授权源码、Dockerfile、Cargo jobs/profile/features或持久化host配置变更。
- 状态：已完成；目标：以可自动回滚的宿主参数实验定位非cgroup LLVM allocation abort，并完成一次全新0B builder的真实标准cold build测量。
- 实际完成：
  1. 只读基线确认宿主约125GiB RAM、约103GiB MemAvailable、无swap，builder cgroup memory/high/swap均无限且oom/kill为0；`vm.overcommit_memory=0`、`vm.max_map_count=65530`，仓库Dockerfile无diff且原Task16 context与当前全部Docker输入一致。
  2. 首个fresh 0B builder仅临时把`overcommit_memory`设为1；Rust1.93 musl标准cold仍在application rustc 569.9s以LLVM OOM/SIGABRT失败。1604.183s/7056 samples，cgroup peak`11,292,987,392 bytes`、rustc RSS/HWM`6,911,436/6,911,692 KiB`，host最低MemAvailable`101,920,396 KiB`，events oom/kill=0；随后自动恢复为0，证明memory commit策略不是根因。
  3. 保留该builder依赖cache，仅作不计入cold结果的warm可行性探针；临时把`max_map_count`设为`1048576`并使用host PID privileged sampler。rustc VMA从约12k突增到`85,629`，明确超过原上限65,530；release在543.0s成功、完整image生成，随后自动恢复原值。
  4. 新建独立`cyder-stage2-host-max-map-cold` builder并确认cache为0B、无`CACHED` step、无memory限制；保持Rust1.93 musl、默认jobs/release profile/features、cargo-chef与完整SQLite/PostgreSQL/Local/S3单binary合同不变。因真实网络下载较慢，守护在`rustc_count=0`的下载阶段完成一次先恢复再续期，两段日志均保留，关键编译阶段始终为`max_map_count=1048576`。
  5. 正式cold build exit0，`2610.144s / 11,364 samples`；最大sampled current/kernel peak为`11,263,311,872 / 11,263,860,736 bytes (10.490288 GiB)`，Cargo+rustc RSS`7,004,980 KiB`，单rustc RSS/HWM`6,904,592 / 6,904,844 KiB`，VmSize/VmPeak`7,640,308 / 7,642,456 KiB`，VMA peak`85,588`。swap为0、cgroup low/high/max/oom/kill全0，host最低MemAvailable`101,884,888 KiB`，安全线未触发。
  6. 成功image为`sha256:48fafed1494b2fc6b2bbb81c8e43cc92215cee83603d2120ebd502ce2c88b2ae`、`102,975,606 bytes`、linux/amd64。一次无配置启动按合同因缺少encryption key fail-fast；使用独立临时data/config后，进程uid/gid1000、binary/entrypoint0755、data/tmp写入、`/ai/health`、`/ai/manager/ui`和静态asset均通过/HTTP200，容器正常停止。
  7. 正式run后`vm.max_map_count`已恢复65530、`overcommit_memory`保持0，没有写`/etc/sysctl*`或仓库配置。观察峰值×1.20=`13,516,632,883 bytes / 12.588345 GiB`，向上取整的单run容量建议为13GiB；该值是本次标准cold的观测上限与容量基线，不宣称跨机器/版本的数学上界。
- 验证记录：`task16h_final_audit=pass`；正式cold的plain log、memory/process TSV、privileged VMA TSV、meta/events、两段回滚guard、0B cache、context hashes、image/history、runtime health/UI/asset/uid/filesystem与SHA-256清单位于`/tmp/cyder-stage2-host-overcommit-G2tTSy`，目录约54MiB。仓库source/Dockerfile/status前后不变，`git diff --check`通过。
- 后续备注：正式标准cold、image和runtime gate已解除；随后原任务16的unchanged hot与transform/object-store/application三类独立失效探针均已完成并通过。若持久化host配置，仍需另行明确授权；本轮只证明`1048576`，基于85,588峰值可推断较低值可能足够，但未把未测值写成已验证配置。

#### 17. 同步架构、操作、兼容矩阵与总计划文档

- 状态：已完成；进度：100%；检查点：C5；优先级：P1；任务量：M；上下文风险：中。
- 目标：让现行文档准确描述五 package 架构、新命令与最终验证结果，同时保持历史证据语义。
- 前置与阻塞：C4 完成；若实现与本文所有权不一致，先修复实现，不用文档掩盖偏差。
- 实施入口：`AGENTS.md`、`README.md`、`docs/backend-architecture.md`、生成的协议兼容矩阵文档/工具、`task/opt.md`、本文；`task/opt-phase-1.md` 只保留历史。
- 实施内容：
  - 更新 project structure、dependency graph、owner map、transform quality/benchmark commands、object-store/application 边界与标准 Docker 结果。
  - 更正总计划中 `ArtifactObjectKeyV1` 的事实：它继续属于 `cyder-domain::request_evidence`，应用映射到 generic store key；不得描述为迁入 object-store。
  - 更新 `task/opt.md` 阶段二状态、实测和最终结论；保持阶段一数据与 OOM 例外为历史，不改写为已通过。
  - 更新 compatibility matrix 生成器中的 owner/测试路径并 write/check；扫描现行文档的旧 `cyder-api` quality/bench/transform/artifact transport 所有权。
- 不纳入：修改历史任务完成记录、CI、产品文案或新增运维能力。
- 验收标准：所有现行命令、路径、owners 和依赖图可执行/可导航；生成文档 current；历史与现行状态无矛盾。
- 必跑验证：compatibility matrix write/check、文档 link/path/旧命令扫描、`cargo fmt --all -- --check`、`git diff --check`。
- 实际完成：
  1. `AGENTS.md`、`README.md`与`docs/backend-architecture.md`已描述五package依赖图、两个新crate owner、应用Artifact adapter/policy边界；`ArtifactObjectKeyV1`明确继续归`cyder-domain::request_evidence`，由应用映射到generic`ObjectKey`。
  2. transform package test、quality gate与development benchmark的原生命令已更新为`cyder-transform`；human `just` shortcut同步到新package，但AI验证仍只运行原生Cargo入口。
  3. README记录标准单binary/image同时含双数据库/双存储、真实cold的10.490288GiB/102,975,606-byte结果、13GiB建议与85,588 VMA事实，并明确global host设置和自动回滚/专用builder边界；首次无配置启动的encryption-key fail-closed合同已纠正。
  4. `task/opt.md`同步阶段二边界、宿主测量、Docker cold/hot/probes/runtime、原计划默认host条件偏差和未提交状态；阶段一数据与OOM例外保持历史原义。
  5. 兼容矩阵现有owner/测试路径和quality命令经当前generator重新write并check，无生成漂移；未修改CI、产品能力或阶段一历史任务文档。
- 验证记录：
  1. `cargo run --locked -p cyder-api --bin compatibility_matrix -- --write`与`--check`：exit 0，YAML valid且Markdown current。
  2. `/tmp/cyder-stage2-task17-doc-audit.sh`：`task17_doc_audit=pass`；六份目标文档Markdown links均可解析，十个current paths存在，六个retired paths不存在，现行文档/justfile没有旧quality/bench/transform/transport owner引用。
  3. `cargo fmt --all -- --check`、`git diff --check`：exit 0；`.github/workflows/**`无diff。宿主`/proc/sys/vm/{max_map_count,overcommit_memory}`仍为`65530/0`。
- 后续备注：`task/opt.md`和`task/opt-phase-2.md`均被`/task/` ignore且不在当前index；Task 18必须审计它们是否都属于精确提交范围，确认后只对最终决定纳入的准确文件逐个force-add，不能扩大到整个`task/`。

#### 18. 最终审计、用户确认、唯一提交与资源清理

- 状态：进行中；进度：75%；检查点：C5；优先级：P0；任务量：L；上下文风险：高。
- 目标：以完整证据收口范围，先向用户展示完成情况并等待确认，再创建唯一原子提交和精确清理本阶段资源。
- 前置与阻塞：任务 1—17 全部完成且所有必跑验证为绿；标准 Docker 必须成功；未获用户明确确认时保持本任务进行中，不提交。
- 实施入口：全仓 diff/status、Cargo graph/API/source、任务验证记录、Docker/数据库/MinIO/测量资源清单。
- 实施内容：
  - 审计五 package/依赖方向、transform facade/ID/SSE/reported-cost/diagnostic、object bytes/key/config/backend/codec/error/blocking/path safety、双数据库/双存储、Docker/CI/scope/禁止项。
  - 核对所有计划任务的实际完成、命令、计数、性能原始值、镜像证据和临时资源；运行最终 `git diff --check`、禁止路径扫描、`git status --short`。
  - 向用户展示完成情况检查：实现摘要、全部 gate、性能事实、Docker 证据、偏差/剩余风险、准确提交范围和待清理资源；请求明确确认。
  - 仅在确认后 stage 精确实现/文档路径，对新忽略文件只用 `git add -f task/opt-phase-2.md`，核对 staged diff，再创建唯一提交 `refactor: split transform and object store crates`；不得 amend/push。
  - 验证相对 `444ecdbfcbd92afaf9eded065b818871697d8f2c` 恰好一个新提交、主题准确、工作区干净；随后只清理已登记的 stage2 临时 container/builder/image/context/target/database，并再次确认状态。
- 不纳入：push、release/tag、删除阶段一或用户资源、开始下一阶段。
- 验收标准：最终审计零违规；用户明确确认；唯一提交存在且 scope/subject 准确；本阶段临时资源精确清理；工作区干净；C5 与总体状态更新为已完成。
- 必跑验证：第 5 节全部必跑项结果审计、`git diff --check`、`git diff --cached --check`、`git log`/merge-base/commit count、`git status --short`、资源存在性检查。
- 实际完成：
  1. 基线仍为分支`dev/request-evidence-payload-analysis`上的`444ecdbfcbd92afaf9eded065b818871697d8f2c`，相对基线新提交数为0；真实index为空，未stage、未commit、未清理证据。
  2. 精确workspace members为`cyder-api/cyder-database/cyder-domain/cyder-object-store/cyder-transform`。metadata/tree与production源码扫描证明transform只依赖domain，object-store不依赖其他workspace crate；旧transform module/bin/bench与应用Local/S3 transport路径不存在，Cargo.lock只新增两个workspace package、无新第三方package。
  3. transform context/ID、唯一SSE、reported-cost observation、应用diagnostic projection，以及object-store concrete Local/S3 facade、无业务语义/日志/runtime、Local nofollow/NOREPLACE/fsync、domain Artifact key到应用generic key映射均通过fail-fast审计；CI、Dockerfile、front、domain、database、migrations无diff。
  4. 第5节所有必跑结果已逐项核对；按`unittest`分层额外复跑两个新package tests、workspace all-targets、quality、log lint与persistence lint，全部通过且warning集合仍为27个既有database/transform/application warning。Task14的2165 passed/59 ignored、PostgreSQL两专库30项和固定MinIO双层结果因源码自Task14后未变且外部资源已清理，只审计既有记录，不重复创建外部状态。
  5. Task16首次失败、16R proof、16H正式cold和后续hot/probes四组core SHA清单逐项OK；七个`/tmp/cyder-stage2-*`证据目录约8.9GiB均存在。cold/hot image identity、102,975,606-byte image、三个probe编译集合和四个guard exit0复核通过；host为`max_map_count=65530/overcommit=0`且无活动Cargo/rustc。
  6. 当前status精确为63个tracked modified、162个tracked deleted和172个untracked files，共397个；确认后的计划提交再唯一force-add`task/opt-phase-2.md`，合计398文件。范围仅含两个新crate、应用cutover/相关测试、workspace manifests、兼容矩阵、架构/操作文档与phase2记录；忽略的本地总计划`task/opt.md`、`/tmp`证据、Docker资源、CI/front/domain/database/migrations/Dockerfile均不纳入。
  7. 确认后计划精确清理五个stage2 Buildx builders及其BuildKit containers/cache、stage2 registry、四个guard与两个runtime containers、六个stage2 image tags和一个loopback proof-base tag、七个证据目录，以及Task17/18审计脚本和本轮quality临时summary；不触碰`cyder-opt-phase-a-*` builders、Harbor containers或其他用户images/resources。
- 验证记录：
  1. `/tmp/cyder-stage2-task18-precommit-audit.sh`初始由runner wrapper未传播nested command exit而被误判为exit0；改为显式检查后，先后发现审计脚本自身对新transform crate内部`crate::transform`、Local `RenameFlags::NOREPLACE`和RTK嵌套输出去重的三处误报，均只修正临时审计规则、未改实现。另一次并行复核按设计因compatibility Cargo仍活动而exit1；待命令结束后脚本隔离重跑真实exit0。最终检查HEAD/branch/commit count/empty index、scope allowlist、五package graph、owner/禁止项、lockfile、fixture identity、证据目录、host、image、guard与ignored task边界。
  2. `cargo test --locked -p cyder-transform`：377 passed；`cargo test --locked -p cyder-object-store`：41 passed、1 ignored；`cargo check --locked --workspace --all-targets`：0 errors、27 known warnings。
  3. `cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick`：replay pass、11/11 contracts、accounting closed、7/7 benchmark checks；log lint与persistence boundary lint均pass。
  4. Task16 failure/proof/cold/continuation的四份SHA-256 manifest全部逐项OK；Task17 doc audit、matrix write/check、`cargo fmt --all -- --check`、tracked与真正new/changed untracked diff-check均pass。
  5. `git diff --check`和空index上的`git diff --cached --check`通过；`.github/workflows/**`diff为空。最终staged diff、commit count/subject、clean tree与资源消失检查只能在用户确认后的stage/commit/cleanup后执行。
- 后续备注：提交前审计没有发现需要返工或追加任务的缺口。当前必须停在用户确认点；未确认不得stage/commit/cleanup。确认后主题精确为`refactor: split transform and object store crates`，不得amend/push。
