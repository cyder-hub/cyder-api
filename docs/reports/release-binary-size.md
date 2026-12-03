# cyder-api 发布二进制体积分析

2026-12-03，源码 `9fca7531`，Rust 1.99.1，linux/amd64。镜像打包已采用剥离符号、按 Build ID 独立归档的方案。本机 117.39 MB 的 release 程序可用同样的方法导出为 77.45 MB。Alpine 运行镜像实测从 131.16 MB 降到 96.13 MB，首次加入这个打包步骤就命中了已有的全部 Cargo 编译层。

## 117 MB 的组成

表内 MB 均为十进制。宿主机列取自 `target/release/cyder-api`，Docker 列取自本地生产 Dockerfile 构建的 `cyder-api:1.0.0-beta.59` 中的 `/opt/cyder/bin/cyder-api`。用当前源码和原 Dockerfile 重建，得到相同的基线镜像 ID。

| 文件或 ELF 区段 | 本机 GNU | Docker musl |
| --- | ---: | ---: |
| 原始可执行文件 | 117.39 MB | 112.58 MB |
| 普通符号的名字 `.strtab` | 34.82 MB | 30.11 MB |
| 普通符号表 `.symtab` | 5.12 MB | 4.92 MB |
| 机器码 `.text` | 55.24 MB | 55.78 MB |
| 栈展开与异常处理表¹ | 11.07 MB | 10.56 MB |
| `.rodata`、`.data.rel.ro`、`.rela.dyn` 合计 | 11.00 MB | 11.08 MB |
| 仅执行 `strip --strip-debug` 后的文件 | 112.55 MB | 112.48 MB |
| 执行 `strip --strip-all` 后的文件 | **77.45 MB** | **77.55 MB** |

¹ 包括 `.eh_frame`、`.eh_frame_hdr`、`.gcc_except_table`。表中列出的是主要区段。两个原件均没有 `.debug_*` 区段。Rust 的长符号名保存在普通字符串表里，单独关闭调试信息收不回这部分空间。前端由独立阶段生成，镜像中 `/opt/cyder/public` 的 COPY 层约 3.64 MB，计入镜像大小。构建时的 Cargo registry、rlib 和测试工具留在 builder。[Dockerfile](../../Dockerfile)

对 GNU 版本重新链接并输出 LLD map，得到的 ELF 与原件 SHA-256 相同。按**链接器输入对象**对进入最终 `.text` 的字节求和，结果如下。泛型实例和内联代码计在生成机器码的对象名下，单项数值不能直接用作删除依赖后的节省量。

| 机器码的输入来源 | MB |
| --- | ---: |
| `cyder-api` 的库 / 可执行目标 | 27.56 / 4.53 |
| `cyder-transform` / `cyder-domain` | 3.53 / 2.38 |
| `cyder-database` / `cyder-object-store` | 0.87 / 0.50 |
| `openssl-sys` / `aws-lc-sys` / `ring` | 3.18 / 2.04 / 0.37 |
| `aws-sdk-s3` / `libsqlite3-sys` | 1.67 / 1.56 |

工作区对象合计 39.38 MB，占机器码的 71.3%。仅服务端包就有 32.10 MB，因此第二轮实验优先调整这个包。依赖图中，捆绑的 libpq 使用 OpenSSL，S3 客户端和 JWT 等路径涉及 rustls、AWS-LC 或 ring。S3、SQLite、PostgreSQL 和 TLS 都有实际产品用途，修改这组依赖需要独立验证。[服务端依赖](../../server/Cargo.toml) · [数据库依赖](../../crates/database/Cargo.toml) · [对象存储依赖](../../crates/object-store/Cargo.toml)

## 在 builder 打包副本上执行 strip

生产 Dockerfile 从完成链接的 `rust-builder` 分出两个阶段。`stripped` 处理运行镜像要复制的文件，`symbol-builder` 从原始 ELF 导出压缩符号，`symbols` 目标只包含该归档。这个位置保留了第三方依赖层、工作区 crates 层和最终 Cargo 编译层的缓存键。[归档和离线定位](../../README.md#release-symbols)

```dockerfile
RUN strip --strip-all /opt/cyder/bin/cyder-api
```

本地构建脚本与 GitHub 的 Master Image 共用这份 Dockerfile。Release 从已验证的源码提交镜像按 digest 提升版本。打包改动只需维护一处。GHA 的 `mode=max` 还会缓存新 builder 层，其传输开销需在 runner 上单独观察。宿主机若需要交付独立 ELF，可用下方 `strip -o` 命令导出，在原有 `target/release` 保留可符号化的文件。[本地构建](../../scripts/docker-build.mjs) · [Master Image](../../.github/workflows/master-image.yml) · [Release](../../.github/workflows/release.yml)

| 实测指标 | 原始 | 剥离后 |
| --- | ---: | ---: |
| 本机 GNU 文件，字节 | 117,386,664 | 77,451,832（−34.0%） |
| Alpine musl 文件，字节 | 112,577,568 | 77,546,360（−31.1%） |
| 完整运行镜像，`docker image inspect .Size` | 131,159,850 | 96,128,642（−26.7%） |
| musl 单文件经 `gzip -n -6` 压缩 | 35.05 MB | 28.17 MB（−19.6%） |

gzip 行只衡量单个可执行文件的传输潜力。第一次加 strip 后，本地镜像构建及导出耗时 10.98 秒，其中新 RUN 为 0.7 秒，三个 Cargo 编译步骤全部显示 CACHED。相同输入全热重跑，原版 5.23 秒，候选版 3.77 秒。每项一次，包含元数据解析和本地导出，秒级差异不用于推断提速。宿主机在已有副本上单跑 strip 约 0.11 秒。

对两个平台分别逐节比较，剥离前后所有有文件内容的可加载区段都逐字节相同。镜像候选通过 `scripts/image-smoke.mjs` 的离线帮助、配置示例、配置检查退出码，以及默认启动和显式 `serve` 的 SQLite 43 表 / 386 列、health/ready 和正常关闭检查。磁盘、镜像和下载量是这项优化的收益口径。

代价是现场 backtrace、perf 或 core dump 可直接解析出的函数名减少。建议按 Build ID 保存同一次链接的符号文件，对应源码 SHA 和发布镜像 digest。实测在剥离前执行 `objcopy --only-keep-debug cyder-api cyder-api.symbols`，得到 35.03 MB 的 musl 符号文件，gzip 后只需 6.88 MB，可独立归档。原件、符号文件、剥离后三者 Build ID 均为 `24000cd56afc7034b8d554620b5c289ac731287c`。对 ELF 相对地址 `0x3158130`，用归档文件执行 `addr2line -f -C` 能恢复 S3 endpoint resolver 的完整函数名，直接使用剥离后的 ELF 只得到 `??`。源码行号需要编译时额外生成。[Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) · [GNU strip](https://sourceware.org/binutils/docs/binutils/strip.html)

如果交付要求是每次直接运行 `cargo build --release` 都得到小文件，根 manifest 的 `[profile.release] strip = "symbols"` 是另一个实施位置。它也会改变本地 release 调试方式，且当前 Docker 的 `rust-deps` 在第一组 COPY 中读取根 manifest，切换当次需承担依赖层重建。日常 `cargo run` 使用的 dev profile 可继续独立。

## 只给服务端包设置体积优化

在相同源码、锁文件、工具链和依赖优化级别下，对照默认 `opt-level=3` 与仅 `cyder-api` 使用 `opt-level="s"`。两者最终均执行同一条 strip。宿主机复用依赖和共享 crates，只重编服务端库与 bin。Docker 两组均从相同的已缓存共享 crates 层编译真实 server。这个口径对应后端改动后的等待时间。

| 实测指标 | 默认优化 + strip | 仅服务端 `"s"` + strip |
| --- | ---: | ---: |
| GNU 可执行文件 | 77.45 MB | 69.59 MB |
| musl 可执行文件 | 77.55 MB | 69.20 MB |
| 完整 Alpine 镜像 | 96.13 MB | 87.79 MB |
| GNU 只重编服务端及链接，墙钟 | 84.13 秒 | 72.56 秒 |
| Docker 只重编服务端，含本地镜像导出 | 126.62 秒 | 113.73 秒 |

在 GNU 上，服务端单包优化使 `.text` 从 55.24 MB 降到 45.97 MB。在 musl 上从 55.78 MB 降到 46.51 MB，剥离后的文件再小 8.34 MB。Docker 的 Cargo 步骤自身分别报告 2 分 00 秒和 1 分 46 秒。两种镜像均通过同一组 image smoke 检查。构建时间为每组单次本机样本。GitHub runner 墙钟和缓存上传量仍待实际 workflow 验证。

定向 A/B 使用这两份真实 musl 产物完成了 80,000 次正式请求。十个场景的每请求 CPU 配对中位数均增加，单并发流式首内容延迟四轮都增加。因此当前发布保留默认优化等级 3。[运行性能 A/B 报告](../../benchmarks/release-opt-level.md)

全工作区 `opt-level="s"`、`lto="thin"` 都会扩大重新编译或链接的范围，可作为仍有缺口时的独立实验。`codegen-units=1` 会减少单个 crate 的并行代码生成。生产中 Evidence persister 和 Artifact writer 明确依赖 `catch_unwind`，`panic="abort"` 会把相应 panic 变成整个服务立即退出，破坏既有的故障处理和 drain 语义。栈展开表的大小不能直接当作可删预算。[Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) · [Evidence 写入](../../server/src/service/request_evidence/writer/persistence.rs) · [Artifact 写入](../../server/src/service/artifact/writer/dispatcher.rs)

## 本机复测

从仓库根目录执行。以下命令创建独立输出目录，保留原始 release 文件。

```sh
mkdir -p .tmp
out=$(mktemp -d .tmp/release-size.XXXXXXXX)
cargo build --locked --release -p cyder-api --bin cyder-api
file target/release/cyder-api
readelf -SW target/release/cyder-api
strip --strip-all -o "$out/cyder-api" target/release/cyder-api
stat -c '%s %n' target/release/cyder-api "$out/cyder-api"
"$out/cyder-api" --help
```

生成 GNU 链接图时把参数仅传给最终 bin，可用下列命令。读取 map 的 `.text` 输出段，按输入对象所在的 rlib 汇总 Size（十六进制），单列 bin 自身的 `.rcgu.o`，避免把同一段内的符号再次累计。

```sh
cargo rustc --locked --release -p cyder-api --bin cyder-api -- \
  -C "link-arg=-Wl,-Map=$PWD/$out/cyder-api.map"
```

验证第二步时，可在实验目录内复用本机 release 缓存。以下清理仅作用于实验副本的服务端包。两组都计入服务端实际重新编译的时间。

```sh
mkdir -p "$out/target"
cp -a --reflink=auto target/release "$out/target/"
(
  export CARGO_TARGET_DIR="$PWD/$out/target"
  cargo clean --release -p cyder-api
  time cargo build --locked --release -p cyder-api --bin cyder-api
  strip --strip-all -o "$out/default" "$CARGO_TARGET_DIR/release/cyder-api"
  time cargo build --locked --release -p cyder-api --bin cyder-api \
    --config 'profile.release.package.cyder-api.opt-level="s"'
  strip --strip-all -o "$out/server-s" "$CARGO_TARGET_DIR/release/cyder-api"
)
stat -c '%s %n' "$out/default" "$out/server-s"
```

Docker 对照沿用 `node scripts/docker-build.mjs <本地实验标签>` 的生产构建路径。第二步只在临时 Dockerfile 最后一条真实 server 的 `cargo build` 增加相同的 `--config` 参数。依据 BuildKit 日志确认两组都只编译 `cyder-api`。在新命名的镜像上运行 `node scripts/image-smoke.mjs --image <候选镜像> --output-dir <新结果目录>`。
