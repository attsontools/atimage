# AT.Image Code Review Profile

## 业务域

- 项目名称：AT.Image（`com.attson.image`）。
- 项目定位：跨平台图片处理、截图、钉图、OCR 和录屏应用，同时提供 ATTool 插件与 Tauri 独立应用。
- 主要调用方：ATTool Host 通过固定插件 SDK/权限调用；独立应用通过 Tauri command 调用；两种分发共享后台 `atimage-service`。
- 核心业务对象：不透明资源、文件选择授权、截图背景、钉图窗口、录屏会话、快捷键状态、打包运行时描述符和服务 generation。
- 关键状态流转：服务连接/恢复/停止；截图准备/提交/释放；录屏 prepare/record/pause/resume/stop/cancel/complete；资源注册/过期/撤销。

## 关键约定

- 公共响应、事件和错误不得暴露绝对路径、捕获内容、令牌、签名私钥或原生可执行文件位置；前端只消费不透明 token、resource ID 和受控 resource URL。
- 外部文件读写必须经过选择授权或服务登记资源；禁止让调用方直接提交任意路径，禁止绕过根目录、MIME、长度、维度、generation 和生命周期校验。
- 只允许一个后台服务/数据 owner；服务替换、断连、禁用、卸载、升级和回滚必须撤销旧 generation 的窗口令牌、资源和快捷键，不得留下第二 owner。
- 禁止发现、读取、迁移、修改或删除历史 Image 工具的配置、截图、钉图和录屏缓存；缺失能力必须显式失败，不得回退到 Host、PATH、环境变量或旧运行时。
- 插件方法、权限、窗口入口和辅助窗口策略是固定公共契约；新增或删除时必须同步协议 allowlist、Host 适配、manifest、测试和发布证据。
- 生产运行时、SDK、OCR 模型、GStreamer payload、版本和签名身份必须保持固定来源与摘要校验；禁止从 PATH、相邻 workspace 或未固定下载源静默替代。
- 截图/录屏浮层只有在当前资源已加载并可操作时才可见；不得捕获自身控制、恢复已释放资源或在失败后留下可交互透明窗口。

## 高风险路径

- `src/service.rs`, `src/protocol.rs`, `src/transport.rs`：公共方法集合、状态分派和 IPC 契约。
- `src/server.rs`, `src/client.rs`, `src/supervisor.rs`, `src/endpoint.rs`：单 owner、身份握手、恢复和旧 generation 隔离。
- `src/resources.rs`, `src/blob.rs`, `src/selections.rs`, `src/standalone_data.rs`：路径隔离、不透明授权、资源生命周期和清理。
- `src/imaging/**`：捕获内容、解码尺寸、剪贴板、OCR 运行时和系统窗口边界。
- `src/recording/**`：录制状态机、并发会话、分块顺序、媒体校验和中断清理。
- `src/frontend/host.ts`, `src/frontend/pluginHost.ts`, `src/frontend/standaloneHost.ts`, `src/components/image/CaptureOverlay.vue`：Host 契约、资源 URL、浮层可见性及竞态。
- `src-tauri/src/**`, `src-tauri/tauri.conf.json`：command 权限、辅助窗口、URI scheme、CSP、快捷键和 sidecar 生命周期。
- `scripts/package-plugin.mjs`, `scripts/prepare-runtime.mjs`, `scripts/verify-release.mjs`, `scripts/tauri-build.mjs`：签名、固定 payload、目标识别和发行物边界。

## 忽略路径

- `node_modules/`, `target/`, `src-tauri/target/`, `dist/`, `dist-plugin/`：依赖或构建产物。
- `runtimes/`, `.runtime-build/`, `artifacts/`, `src-tauri/binaries/*`, `src-tauri/gen/`：生成的运行时、发行物、sidecar 和 Tauri schema；保留文件及生成规则变更仍需审查。
- `docs/tasks/`：本地工作流过程稿，不作为长期项目规则。

## 独立发布范围

无独立发布范围。插件包和独立安装包是同一版本的两种发行物，发布验证必须同时保持一致。

## 领域术语

- 不透明资源：服务内部文件的受控引用，不等于文件路径；公开面只有 ID、元数据和受窗口/代际约束的 URL。
- selection grant：由本机文件选择器签发的一次性/受控文件或目录授权，不是调用方自填路径。
- generation：一次后台服务身份代际；旧代资源和令牌不得跨服务替换继续生效。
- overlay：截图或录屏的无边框全屏辅助窗口；隐藏内容、隐藏窗口和销毁窗口是不同生命周期动作。
- packaged runtime：与包目标、版本和摘要绑定的 OCR/GStreamer payload，不等于系统 PATH 中同名程序。

## 重点检查项

### 业务约束

- 截图、钉图、OCR 和录屏成功、取消、失败及中断都必须有终态清理；新会话不能复活旧资源或覆盖较新的完成结果。
- 快捷键更新必须成对校验并支持原子回滚；失败结果不得谎报已安装状态。
- 禁用、卸载、升级、回滚、Host 退出与服务崩溃必须停止恢复循环并清理窗口、资源、会话和注册。

### 架构边界

- Vue 组件只通过 `ImageHost` 使用能力；插件和独立应用差异收敛在 host adapter/Tauri shell，不把原生路径或窗口对象泄漏到业务组件。
- 图片服务拥有资源文件和状态；Tauri 只签发窗口级资源 URL 并执行 shell policy，前端不得绕过服务直接访问私有目录。
- 辅助窗口 ID、payload、尺寸、输入区域和控制操作必须经过 `src-tauri/src/policy.rs` 校验；CSP 和 URI scheme 只能暴露已登记资源。
- 本项目没有 HTTP 业务入口或可控出站 URL；若新增，必须先补充明确的身份、目标范围及 SSRF/重定向边界。

### 数据与兼容性

- 协议字段、事件名、序列化名称、方法集合及 version/target metadata 变化视为兼容性变更；必须同步 Rust/TypeScript 契约测试和两种分发。
- 资源必须限制类型、长度、维度、根目录、generation、过期时间和窗口归属；大视频读取必须继续使用有界 Range。
- 项目当前无数据库；新增持久化、迁移或历史扫描必须单独设计并证明不会触碰旧工具数据。

### 外部依赖

- Rust 原生依赖、Node 包、SDK commit、Tesseract/vcpkg/tessdata/GStreamer 版本及摘要均为发布输入；升级需同时验证五个目标和 notices/payload allowlist。
- macOS 屏幕权限、Windows 原生能力、Linux X11/Wayland Portal/PipeWire/GStreamer 行为不能用其他平台的单元测试替代。

### 测试重点

- 协议 allowlist、未知字段、边界尺寸、解压炸弹、路径穿越/符号链接、错误信息脱敏、资源撤销和跨窗口/代际拒绝。
- 截图背景加载门禁、坐标缩放、权限拒绝恢复、旧资源释放竞态、浮层隐藏/销毁和剪贴板失败。
- 录屏真实状态转换、并发互斥、分块顺序、依赖异常、来源结束、服务中断、迟到完成和输出清理。
- 打包测试必须覆盖 target/版本匹配、固定 payload、签名身份、缺失/额外/重复/隐藏/不安全 ZIP 项及生产构建。

## 触发关键词检查

- `resourceId`, `resourceUrl`, `path`, `token`, `grant`：检查不透明边界、窗口/generation 归属、撤销与路径泄露。
- `capture`, `overlay`, `show`, `hide`, `close`：检查自身入镜、透明窗口拦截输入、旧背景闪现和复用竞态。
- `recording`, `sessionId`, `sequence`, `cancel`, `discard`：检查状态机、重复终态、迟到事件和临时文件清理。
- `shortcut`, `register`, `rollback`：检查冲突验证、原子替换、失败回滚及真实安装状态。
- `runtime`, `PATH`, `env`, `download`, `hash`, `signature`：检查固定来源、摘要、目标/版本绑定和静默 fallback。
- `windowId`, `payload`, `invoke`, `command`, `uri_scheme`：检查 policy allowlist、权限、CSP、输入边界和资源隔离。

## Verification Evidence

```bash
pnpm test
pnpm build
cargo test --locked
xvfb-run -a -s "-maxbigreqsize 1" sh -c 'ATIMAGE_TEST_X11_DISPLAY="$DISPLAY" cargo test --locked --test x11_clipboard -- --ignored'
pnpm build:plugin
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

- 打包/发行变更追加：`pnpm verify:release versions v<version>`，并按 `docs/packaging.md` 在真实目标运行 runtime、package 和 installer 验证。
- 运行条件：Node 22、pnpm 10.29.3、锁定 Rust 工具链/依赖；Tauri 测试前需有对应 target 的 staged sidecar。
- 常见环境失败：桌面能力测试受 OS/session/已安装 GStreamer 影响；截图、权限、快捷键和窗口清理必须在对应真实桌面 session 验证，不能把无 GUI 或错误平台失败判成产品回归。
- 无法本地验证时需要：目标/会话、不可变 commit、包摘要、操作步骤、窗口/进程/资源清理观察和结果截图或日志；本地单元测试不能替代发布清单中的真实设备门禁。

## Risk & Compatibility

- Breaking change：方法/事件/字段/权限/窗口入口/资源 URL 语义、sidecar protocol、runtime descriptor、签名清单或双分发版本不一致。
- 迁移要求：默认不允许历史数据迁移；任何新持久化需有 owner、范围、回滚和旧数据隔离方案。
- 发布影响：涉及原生、运行时、权限或打包时需要五目标构建及插件/安装包共同验证；回滚必须保留单 owner 并撤销旧 generation。
- 安全/权限：重点关注任意文件 I/O、路径/内容/令牌泄露、跨窗口资源访问、伪造辅助窗口 payload、运行时替换和签名绕过。
- 性能/容量：关注解码像素上限、blob/录屏分块上限、Range 有界读取、资源 token 上限/过期，以及截图/录屏热路径中的同步 I/O 和重复编码。

## 跨仓库联动

- Host 插件权限、窗口 manifest、公开方法或 SDK 合约变化：同步核验固定 SDK commit、ATTool Host 适配和 Catalog 发布元数据；仓库路径/owner 无已知证据。
- Publisher 身份或发行物格式变化：同步核验生产签名配置和 Catalog 验证链；不得在本仓保存私钥。

## Review Routing

- 默认 owner：无已知 CODEOWNERS 或默认 owner。
- 需要额外评审：公共协议/权限、数据生命周期、签名/发布链、原生平台能力、跨仓 SDK/Host/Catalog 变化。
- 升级路径：无已知固定升级路径；上述变化需由对应模块或发布负责人确认。
- 应 request changes：违反关键约定、缺少目标平台证据却声称生产可用、或无法证明资源/服务/签名边界安全。
- 可接受残余风险：仅限明确记录的目标平台未执行项或非阻塞环境差异；不得把未验证行为标记为已通过。

## Verdict 调整

默认规则：有 Critical/High blocker 则 Block；只有 Medium/Low 则 Needs attention；没有 finding 则 OK。涉及多个分发或平台的同一契约漂移，按最大共同影响定级，不因单个平台测试通过降级。

## Code Pointers

- `src/protocol.rs`, `src/frontend/host.ts`：Rust/TypeScript 公共方法集合。
- `src/service.rs`, `src/recording/state.rs`：服务分派与录屏状态机。
- `src/resources.rs`, `src-tauri/src/policy.rs`：服务资源和窗口级资源安全边界。
- `src/frontend/pluginHost.ts`, `src/frontend/standaloneHost.ts`：两种宿主适配。
- `runtime-manifest.json`, `docs/packaging.md`, `docs/release-checklist.md`：运行时固定输入、发行规则与真实环境门禁。

## 维护规则

- 单次 finding 不直接升级为长期规则；需要项目文档、重复事故或 owner 决策支持。
- 验证命令、目录、公共协议、核心状态流转、owner 或跨仓联动变化时同步更新本 profile。
- 通用代码风格和泛化最佳实践不写入本文件。
