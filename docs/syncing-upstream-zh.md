# 同步上游（farion1231/cc-switch）

这个仓库是 [farion1231/cc-switch](https://github.com/farion1231/cc-switch) 的 fork，
上游会持续加新供应商预设、新 CLI 支持、修代理和会话解析的 bug。这份文档是怎么把它们
合进来、以及合并时要注意什么。

基线记录在 [`upstream.lock`](upstream.lock)：那个文件里的
`last_merged_commit` 就是「这个 fork 跟到上游哪里」。

## 一次性配置

```bash
git remote add upstream https://github.com/farion1231/cc-switch.git
git fetch upstream --tags
```

`--tags` 是安全的：本 fork 的 tag 叫 `v4.0.0-headless` / `.1` / `.2`，和上游的 `v4.0.0`
不会撞名（这也是当初特意取这个前缀的原因）。

## 每次同步

在干净的本地 `main` 上使用以下命令。脚本不会提交、推送或创建分支。

1. `pnpm upstream:check` 拉取上游 main 和标签，列出未合入的提交和文件统计。工作区不变。
2. `pnpm upstream:sync` 拉取并合并，停在提交前。如有冲突，保留 Web 适配、合入上游版本号，逐个 `git add` 已解决的文件，随后用 `pnpm upstream:sync --continue`。续跑使用 MERGE_HEAD，避免混入之后的上游更新。
3. 检查自动更新的基线、徽章和应用数，补充下方同步记录。运行 `pnpm upstream:verify` 检查历史和元数据、Web 契约、类型、无头编译及桌面测试目标。需安装桌面构建依赖。只核对元数据可用 `node scripts/upstream.mjs metadata`。
4. 用 `git status` 和 `git diff HEAD` 审核，再暂存基线与文档并执行 `git commit`。合并期间可用 `git merge --abort` 放弃合并。

### 手工同步

```bash
git switch main
git status --short                            # 有未提交修改时先保存，保持工作区干净
git fetch origin                             # 如需核对自己的远程，按需执行
git merge --ff-only origin/main               # 远程无新增提交时无需这一步
git fetch upstream --prune --tags
git log --oneline HEAD..upstream/main          # 查看这次上游变化
git diff --stat HEAD...upstream/main -- src-tauri src

git merge --no-commit --no-ff upstream/main
# 解冲突、适配 Web、验证、更新 lock 和本文记录
git add <已检查的修改文件>
git commit                                   # 完成合并，仅保存在本地
# 只有明确需要发布时再 git push origin main
```

日常只维护本地 `main` 与远程跟踪引用 `upstream/main`。后者由 `git fetch upstream`
更新，表示上游的最新内容；不需要另建本地 `upstream` 分支，也不需要每次创建
`sync/upstream-日期`。本 fork 的 Web 适配保留在本地 `main`，所以它不会与上游逐文件相同。
旧的两个 `sync/upstream-*` 分支已合入 `main`，可用 `git branch -d <分支名>` 安全删除；
删除分支名称不删除已合并的提交。`origin` 是我们自己的仓库，`upstream` 是原项目，
同步上游和推送自己的远程是两件独立操作。

**这个 fork 是自己用的，直接合 `main` 即可，不需要 PR。** 注意 `ci.yml` 只在
**push `main`** 或 **PR → `main`** 时触发：推送同步分支本身不会跑 CI，合并到 `main`
之后的 push 才会。CI 里的 `Server Checks (headless)` 会把 server feature 编一遍并跑
完整 e2e，合并后看它的结果即可。

**本机 22 端口不通时**（`kex_exchange_identification: Connection closed`），
把推送地址换成 443：

```bash
git push ssh://git@ssh.github.com:443/zhangzhiwei-zzw/cc-switch-headless.git main
```

也可以写进 `~/.ssh/config`，之后照常 `git push origin`：

```sshconfig
Host github.com
  HostName ssh.github.com
  Port 443
  User git
```

## 为什么用 merge，不用 rebase

- `main` 已经推到公开仓库，rebase 会重写历史、必须 force-push，会打断任何 clone 过它的人；
- 本 fork 改了 **50+ 个上游已有的文件**（要让 crate 在 `server` feature 下编译，很多共享文件
  被加了 `#[cfg(feature = "desktop")]` 门），rebase 意味着**每次都要重新解一遍**这些冲突，
  merge 只解一次；
- 历史本来就是 merge 出来的（`git log --merges`）。

## 实测：一次合并要解多少冲突

| 同步 | 上游范围 | 上游提交 | 上游改动文件 | 冲突 |
| --- | --- | --- | --- | --- |
| 2026-10-11 | v4.0.0 → v4.0.8 | 147 | 479 | 10 个文件 / 15 处 |
| 2026-10-12 | v4.0.8 → v4.0.9 | 41 | 109 | 4 个文件 / 4 处 |
| 2026-10-17 | v4.0.9 → v4.0.14 | 175 | 335 | 5 个文件 / 6 处 |
| 2026-10-18 | v4.0.14 → v4.0.15 + 2 commits | 20 | 93 | 4 个文件 / 5 处 |
| 2026-10-21 | v4.0.15 → v4.0.17 + 上游后续提交 | 89 | 298 | 7 个文件 |
| 2026-10-22 | v4.0.17 后续提交 → v4.0.18 + Kimi Code | 9 | 120 | 11 个文件 |
| 2026-10-25 | v4.0.18 + Kimi Code → v4.0.20 + Codex 路由修复 | 86 | 291 | 9 个文件 |
| 2026-10-28 | v4.0.20 后续提交 → v4.0.21 + DeepSeek Harness | 66 | 234 | 7 个文件 |
| 2026-10-29 | v4.0.21 后续提交 → DSH 多 profile / 用量导入 | 23 | 100 | 4 个文件 |
| 2026-11-01 | v4.0.21 后续提交 → v4.0.23 | 56 | 156 | 7 个文件 |
| 2026-11-05 | v4.0.23 → v4.0.26（保留已有 v4.0.25 同步分支） | 81 | 285 | 26 个文件 |
| 2026-11-07 | v4.0.26 → 会话正文搜索、界面密度与缩放 | 17 | 103 | 2 个文件 |
| 2026-11-13 | v4.0.26 后续提交 → v4.0.31 + 5 commits | 136 | 435 | 17 个文件 |
| 2026-11-15 | v4.0.31 后续提交 → v4.0.32 + 7 commits | 28 | 169 | 16 个文件 |
| 2026-11-19 | v4.0.32 后续提交 → v4.0.35 + 13 commits | 118 | 549 | 24 个文件 |
| 2026-11-22 | v4.0.35 后续提交 → v4.0.38 + 17 commits | 82 | 349 | 14 个文件 |
| 2026-11-29 | v4.0.38 后续提交 → v4.0.44 + 30 commits | 183 | 627 | 24 个文件 |
| 2026-12-05 | v4.0.44 后续提交 → v4.0.48 + 1 commit | 149 | 550 | 24 个文件 |
| 2026-12-12 | v4.0.48 后续提交 → v4.0.52 + 15 commits | 127 | 442 | 27 个文件 |
| 2026-12-13 | v4.0.52 后续提交 → v4.0.53 | 29 | 148 | 4 个文件 |
| 2026-12-13 | v4.0.53 → 标签后 4 个提交 | 4 | 14 | 0 个文件 |
| 2026-12-19 | v4.0.53 后续提交 → v4.0.58 后 1 个提交 | 143 | 543 | 11 个文件 |
| 2026-12-26 | v4.0.58 后续提交 → v4.0.62 后 13 个提交 | 127 | 540 | 12 个文件 |

统计口径：表中「上游提交 / 上游改动文件」都是**相对 merge base** 的上游侧改动，用三点
diff 与 `rev-list` 计算，别用 `git diff A B`（会把 fork 独有的文件也算成删除）：

```bash
BASE=<上次合并进来的上游 commit>
git rev-list --count "$BASE"..upstream/main          # 上游提交数
git diff --name-only "$BASE"...upstream/main | wc -l # 上游改动文件数
```

基线比 tag 多几个提交，用 `git rev-list --count <tag-peel>..<tip>` 算——这次是
`v4.0.32..3630d9de = 7`，不要凭印象写。

第一次（v4.0.8）的冲突：3 处 `.github/workflows/release.yml`；2 处
`src-tauri/src/proxy/forwarder.rs`；2 处 `src-tauri/Cargo.toml`；2 处 `README.md`；
各 1 处 `.github/workflows/ci.yml`、`package.json`、`src-tauri/src/lib.rs`、
`src-tauri/src/commands/import_export.rs`、
`src-tauri/src/services/provider/codex_official_models.rs`、`src/App.tsx`。

第二次（v4.0.9）只有 4 处，都很好判：

| 文件 | 怎么解 |
| --- | --- |
| `package.json`、`src-tauri/Cargo.toml` | 取上游的**版本号**，留 fork 的 `description` |
| `README.md` | 整块取 fork 的——上游同一处加了一大段赞助商表格和桌面版安装说明，fork 的 README 是给无头服务端重写的 |
| `src-tauri/src/commands/settings.rs` | 取 fork 的：fork 把 `merge_settings_for_save` 挪进了 `crate::settings`（web 层也要用）；**但要把上游新加的 `incoming.proxy_client_host = existing...` 搬进 `crate::settings` 那份副本**，否则上游新增的测试会红 |

第三次（v4.0.14）5 个文件 6 处，也都是机械冲突：

| 文件 | 怎么解 |
| --- | --- |
| `package.json`、`src-tauri/Cargo.toml` | 取上游版本 `4.0.14`，留 fork 的 `description`；上游新增的 `tokio/net`、`png` 依赖自动合入 |
| `README.md`（2 处） | 整块取 fork 的，上游只在里面加赞助商和桌面版安装说明 |
| `src-tauri/src/lib.rs` | 取上游的深链接注释与新逻辑，保留 fork 的 `#[cfg(feature = "desktop")]` 门 |
| `src/components/shell/Sidebar.tsx` | 取上游的 `todayTrailing` / `trailingLabel`，再补回 fork 的 `feature: "pageUsage"` |

这次虽然冲突少，但**上游改了 `AppType::has_route_mode`（Claude Desktop 并入直连/路由模式）**，web 层要跟着改，见下一节。

三次都是「两边都改了同一处」的机械冲突，没有需要重新设计的。**想看当前会冲突什么，
自己干跑一次即可**：

```bash
git fetch upstream
git merge --no-commit --no-ff upstream/main   # 在干净的本地 main 上
git diff --name-only --diff-filter=U          # 冲突文件
git merge --abort                             # 看完撤销
```

本次（2026-10-18，v4.0.15）在本地 `main` 上按用户要求直接合并，未推送。
冲突为 `package.json`（版本与描述）、`Cargo.toml`（版本与 Tauri 可选依赖）、
`commands/failover.rs` 和 `proxy/failover_switch.rs`（托盘刷新）。保留 fork 的共享
故障转移服务与 `desktop` 门，托盘刷新改用上游接口；新增的 `tray_panel` 模块及
Vite 面板入口只在桌面构建启用。Web 的 `set_proxy_route` 改为返回上游的切换结果。
端到端覆盖补充 Pi 状态、脚本保存、路由结果和趋势图样式持久化。

本次（2026-10-21，v4.0.17）从 `sync/upstream-2026-10` 合并上游 `main`。
上游新增 Antigravity CLI 与账号管理、OpenCode 默认模型、托盘面板及多项 Codex/代理修复。
保留 fork 的 headless README、server feature 门与 Web 登录能力；Web 增加 Antigravity
本机模型发现和 OpenCode 默认模型读写，托管账号中心仍由 `pageAuth: false` 明确隐藏。
冲突涉及 `README.md`、`package.json`、`Cargo.toml`、Provider 命令、`lib.rs`、MCP 服务和
`App.tsx`。命令覆盖契约补入 11 个应用及新命令，Antigravity 托管账号查询列为 Web 未支持。

本次（2026-10-22）合并至上游 `e4873bc8`（v4.0.18 后 1 个提交）。保留上一轮 Web
安全与部署修复；新增 Kimi Code 的 Web 应用声明和配置目录映射，复用上游供应商、
MCP、Skills、提示词、会话和用量服务。Kimi 使用共存模式，不支持本地路由，
默认模型仍在 CLI 中用 `/model` 选择；Web 不提供 CLI 安装、OAuth 登录或终端启动。
Unix 提升文件描述符软上限的修复同步应用到服务端入口。

本次合并的检查：前端类型与格式、Web 构建、命令覆盖（327 个前端命令、168 个服务端
命令、12 个应用）、能力文档一致性、Rust 格式、server Clippy（`-D warnings`）及
server 二进制构建通过。本次未运行单元测试、HTTP/浏览器回归或跨平台发布构建。

### 2026-10-25：直接在 main 同步 v4.0.20 后续修复

合并至 `de0a235a`，保留前两批接口契约与发布保护，以及第三批的会话限制、预压缩、
CSP 和请求诊断。新增 Oh My Pi（第 13 个应用）的配置目录、启动导入与原生状态桥接；
Kimi 新的供应商添加接口、Pi/omp 用量脚本参数同步到 HTTP 层。用量页新增的最早记录日期
查询已接入，避免热力图出现未实现接口。Antigravity 的后台模型发现同步隐藏 Windows 控制台窗口。

托管 Kimi OAuth 登录、官方模型发现与额度仍未接入 Web，相关入口按能力隐藏；
已有账号和凭据继续由服务端 CLI 管理。桌面版新增的安装、应用排序和浏览器登录能力
仍遵循原有 Web 能力边界。两个旧同步分支均已合入 main，本轮清理后不再按日期创建分支。

本轮验证：前端类型与格式、Web 构建、命令覆盖（337 个前端命令、171 个服务端命令、
13 个应用）、13 项 RPC 契约及能力文档一致性通过；Rust 格式、server `cargo check`
和 Clippy（`-D warnings`）通过。修复 Kimi 共享服务对桌面托盘语言函数的直接依赖；
server 读取设置语言、缺省按系统区域选择。为兼容已有 HTTP 调用，Pi 用量脚本的 `app`
参数缺省仍按 `pi` 处理，新前端显式传入 `pi` 或 `omp`。

本轮未运行单元测试、HTTP/浏览器回归、桌面编译或跨平台发布构建。使用 dev 无调试符号
配置，只做 Rust 检查，结束时 target 约 814 MiB；没有重建测试或 release 产物。

### 2026-10-28：同步 v4.0.21 与 DeepSeek Harness

在本地 `main` 合并至上游 `6d6b7162`（v4.0.21 后 13 个提交），不新建同步分支。
7 个冲突文件为 `README.md`、`CONTRIBUTING.md`、`package.json`、`Cargo.toml`、
`Cargo.lock`、`commands/settings.rs` 和 `lib.rs`。保留 fork 的无头入口、依赖 feature 门、
共享设置合并函数和同步任务入口；共享设置函数补回上游新增的轻量模式状态保护。

Web 接入第 14 个应用 DeepSeek Harness（`dsh`），复用上游原生配置、供应商共存、
MCP、Skills、AGENTS.md 与只读会话能力；配置目录遵循 `$DSH_HOME` / `~/.dsh`。
默认模型与登录仍由原生应用管理，不提供路由、会话删除或用量导入。
DSH 普通与 zstd 会话的实际读取、解压及延迟块读取沿用 Web 的 64 MiB 上限。
详见 [应用支持表](web-app-support.md) 与 [上游集成说明](deepseek-harness-integration-zh.md)。

Claude 订阅多账号服务的 CLI 调用接入 `host` 适配层，服务端阻止托管账号快照切换；
Web 隐藏尚未接入的账号绑定、额度查询和 Skills 打开本机目录入口，保留复制名称能力。
供应商排序接口补齐上游的串行写入与路由堆栈顺序同步。同步 Codex 模型排序、
OAuth 刷新、Claude Desktop 网关校验、MCP 和会话用量解析修复。
新引入的数据库版本号 PR 自动关闭工作流默认停用，仅在维护者设置
`ENABLE_SCHEMA_VERSION_GUARD=true` 后生效。

本轮验证：前端全量测试 265 个文件、3392 项全部通过；类型、格式与 Web 构建通过。
命令覆盖（342 个前端命令、171 个服务端
命令、14 个应用）、13 项 RPC 契约与能力文档一致性通过。Rust 格式、server 编译及
Clippy（`-D warnings`）通过，新增 `dsh_commands` 集成测试的 server 模式编译检查通过
（`cargo check --test dsh_commands`，未执行 Rust 测试）。

额外尝试 `server --tests` 全量编译时，原有的 Provider、路由控制器和 MCP 测试仍直接
引用桌面专用 `tauri` / `commands` 而无法编译；这些依赖在合并前已存在，本轮未改动其
运行环境。未运行桌面编译、HTTP/浏览器回归或跨平台发布构建，没有重建 release 产物。

### 2026-10-29：同步 DSH 多 profile 与 Skills 增量发现

直接在本地 `main` 合并上游 `ebb00da1`，新增 23 个提交、100 个文件；仍以
v4.0.21 为标签基线（标签后 36 个提交）。冲突为 `proxy/forwarder.rs`、
`services/webdav_auto_sync.rs`、`App.tsx`，以及本 fork 已删除的 `wsl2-nightly.yml`。
保留进程级 OAuth 注册表、宿主事件分发与 Web 终端能力开关；不恢复独立 WSL nightly，
现有 CI 内的 WSL 文件系统检查继续保留。保留上一轮 `tests_issue_7271` 两参数构造修复，并适配 `proxy/server.rs` 新增回环测试的同类调用。

DSH 供应商与 MCP 共管 `web`、`desktop` 和已初始化的 `headless` / `acp` profile，
服务端启动接入 profile 初始化，用量页复用上游的 DSH 会话日志导入。
SDK profile、默认模型、账号登录与会话删除继续交给原生应用；Web 的 DSH 账号入口按
`pageAuth` 隐藏，后台服务的异步调用通过 `host`。Codex 的终端专用模块仅桌面编译。

Skills 接通 `discover_repo_skills`，全量发现支持 `forceRefresh`，共用服务实例以复用
上游仓库缓存；新增/启用仓库时只刷新该仓库。HTTP 回归补充不存在仓库、停用仓库和
非法刷新参数，以及 DSH 用量真实入库、输入 token 语义和重复导入保护；
测试进程的 `DSH_HOME` 固定到临时目录。
同步 Copilot Claude 原生消息、Gemini 工具结果、Responses WebSearch 域名过滤、
代理回环防护、OpenCode V2 连通性检查及非当前供应商余额刷新等修复。
WebDAV 清除配置的新命令仍按 Web 云同步能力边界列为未接入，自动上传在锁内重读设置。

本轮验证：相关 18 个前端测试文件、283 项测试通过，类型、格式与 Web 构建通过；
命令覆盖（349 个前端命令、172 个服务端命令、14 个应用）、13 项 RPC 契约和能力文档
一致性通过。Rust 格式、桌面全部测试目标的编译检查、桌面与 server Clippy
（`-D warnings`）及 server 二进制构建通过；未执行完整 Rust 测试或跨平台发布构建。

清除测试进程的代理环境后，180 项 HTTP、安全和安装回归全部通过，包含 Skills 新接口、
DSH 用量入库及去重。首次 HTTP 测试的 Host 请求被本机代理转发为 502，重跑未放宽断言。
本轮浏览器回归未执行：将 Chromium 安装到 `/tmp` 时，官方 CDN 下载多次连接重置或
超时，最终安装失败。使用无调试符号的 dev 构建，未重建 release 产物。

### 2026-11-01：同步 v4.0.23

直接在本地 `main` 合并至上游 `8be84055`，新增 56 个提交、156 个文件；该提交就是
v4.0.23 标签指向的提交。冲突为 `README.md`、`package.json`、`Cargo.toml`、
`commands/usage.rs`、`lib.rs`、`App.tsx` 和 `ProviderList.tsx`。
保留 fork 的无头说明、版本描述、桌面 feature 门和延迟加载；上游定价查询改为异步后，
仍调用 fork 的共享 `model_pricing::list_model_pricing`，不恢复桌面/Web 两份查询逻辑。
第二次启动时恢复主窗口的新辅助函数仅在桌面构建启用。

供应商编辑器同步 Kimi TOML、MiniMax Code YAML、Oh My Pi YAML 原生格式，新增并锁定
前端 `yaml` 依赖；配置目录查询复用现有 Web 接口。DSH 新账号卡片与账号登录预设按
`pageAuth` 隐藏，新增 Web 回归确保供应商页不调用未接入的账号状态接口，同时仍可添加
普通供应商。原生配置读取失败提示、编辑器外部同步保护及 Skills 统一列表同步更新。

Oh My Pi 会话用量导入接入共享同步流程，Web 支持表和功能说明一并更新；HTTP 回归
增加实际 token 与总延迟入库、Pi/OMP 不重复归属和重复同步保护；
OMP 的首字时间沿用上游行为，暂不导入、保持为空。
同步 Claude 到 Gemini 的思考档位、OpenAI reasoning 参数、Gemini thoughtSignature、
非流式模型验证 JSON 响应、Codex 分叉会话、Antigravity 和 MiniMax 延迟统计修复，
以及 DSH / Kimi / MiniMax 余额凭据读取、错误日志长度限制与供应商预设更新。

本轮验证：相关 22 个前端测试文件、351 项测试通过（含 DSH Web 能力负向回归）；
类型、格式与 Web 构建通过。命令覆盖（349 个前端命令、172 个服务端命令、14 个应用）、
13 项 RPC 契约与能力文档一致性通过。桌面全部测试目标编译检查、桌面和 server Clippy
（`-D warnings`）、Rust 格式及 server 二进制构建通过。

184 项 HTTP、安全和安装回归通过（页面接口 78 项，包含新增 OMP 用量和去重检查），
10 项浏览器回归通过。本轮 Chromium 已成功安装到 `/tmp`，补齐上一轮未能执行的浏览器
验证。HTTP 测试进程清除代理和原生配置覆盖变量，使用临时 HOME，不修改实际 CLI 配置。
沿用无调试符号的 dev 构建；未执行完整 Rust 测试或跨平台 release 构建。

### 2026-11-05：保留同步分支并合入 v4.0.26

先将 `origin/sync/upstream-v4.0.25` 的两项提交快进合入本地 `main`，保留其历史，
再合并上游 `f621d421`（v4.0.26 标签）。该分支之前将上游内容压成普通提交，
未记录上游父提交，因此本轮出现 26 个冲突文件，包括重复添加的 MCP 检测模块。
共享业务取最新上游实现，保留 fork 的无头说明、依赖 feature 门、共享导入导出服务、
进程事件出口与 Web 能力门；合并提交重新记录上游 ancestry，后续继续直接同步 main。

同步 Codex 配额保护、Fast 档位、Copilot Responses、代理分类重试与 IPv4 回退修复，
以及 Skills 列表、Pi 用量、会话缓存和后台任务性能更新。DSH 配置目录覆盖同步到设置与
共享目录解析。Web 新增 `fetch_models_dev` 与 `fetch_exchange_rates`，复用共享服务，
自动汇率改按命令能力启用；MCP 连通性检测仍依赖桌面 IPC Channel，Web 隐藏批量及
单项检测入口，保留配置管理。MCP SDK、进程封装和 Windows WebView 依赖仅桌面启用。
Web 维护任务也转入阻塞线程池并跳过积压的定时 tick，避免阻塞异步请求。
新增的浏览器来源拦截与系统代理回环探测测试均适配本 fork 的两参数 `ProxyServer::new`。

本轮验证：相关 48 个前端测试文件、825 项测试通过，覆盖预设快照、Skills 安装、
会话阅读及 MCP / 汇率的 Web 能力门。类型、格式与 Web 构建通过；命令覆盖
（353 个前端命令、174 个服务端命令、14 个应用）、13 项 RPC 契约与能力文档检查通过。
Rust 格式、默认桌面全部测试目标编译检查、桌面及 server Clippy（`-D warnings`）
与 server 二进制构建通过；185 项 HTTP、安全和安装回归、10 项浏览器回归通过。
模型目录与汇率的 HTTP 用例验证命令注册，不依赖实时外部服务；汇率行为由前端 mock
回归覆盖。本轮未执行完整 Rust 测试或跨平台 release 构建，沿用无调试符号的 dev 配置。

### 2026-11-07：同步会话正文搜索与界面偏好

直接在本地 `main` 合并上游 `44e7d3ef`（v4.0.26 后 17 个提交，103 个文件）。
冲突只有 `App.tsx` 与 `main.tsx`：保留 Web 登录前能力检查及连接门、终端能力闸，
合入 Grok Build 桌面终端入口和界面偏好初始化。没有新建同步分支。

Web 接入 `sync_session_index`、`search_session_content`、`clear_session_index`，
正文索引复用共享 FTS5 服务，进度由 `event_sink` 经 SSE 推送；同步服务允许运行时注入
消息读取函数，Web 沿用会话读取的并发与源/结果/单条大小限制，搜索结果最多 200 个会话。
HTTP 回归覆盖默认关闭、启用索引、正文与高亮命中、应用筛选、超限源跳过及关闭后的文件清理。
密度与缩放在登录门渲染前恢复；新增 WebView 缩放桥，浏览器回归覆盖快捷键与刷新后的偏好。
浏览器首次登录前 SSE 的 401 会永久关闭 EventSource；后续订阅重建连接并恢复旧监听器，
保证登录后能继续接收正文索引进度。

同步 Skills 已安装列表、模型定价搜索、Genesis / Mistral 预设、图标主题与 Unicode 首字，
以及连通性检查禁止重定向和深链接 IPv4 兼容地址识别修复。Linux 托盘和 WebView 修复
继续只在桌面启用；不改变无头发布工作流。

验证通过：27 个前端测试文件、515 项测试，196 项 HTTP / 安全 / 安装回归，
12 项浏览器回归（含正文索引、登录后 SSE 重连、密度与缩放恢复）。类型、格式、
Web 命令契约及 Web 构建检查通过；server 与桌面 Clippy（`-D warnings`）、
桌面测试代码编译和 server 构建通过。为控制本地编译资源，本次没有运行完整 Rust
测试二进制或跨平台发布构建；桌面测试编译仍有既有的 `SystemKeychain::named`
未使用警告。

### 2026-11-13：同步 v4.0.31 与后续修复

从 `44e7d3ef` 同步至 `761b4c02`（v4.0.31 后 5 个提交），共 136 个提交、435 个上游文件。
直接在本地 `main` 合并，17 个冲突文件；保留 Web 登录门、能力限制、共享设置保存函数、
无 Tauri 的 server feature、fork README 与 CODEOWNERS。WSL2 nightly 继续不启用，
桌面发布继续手动且受变量控制；CI 同步上游四分片前端测试，汇总门同时检查 server job。

Web 新增 Copilot CLI 和 WorkBuddy，支持服务器上的自定义模型、MCP、Skills、提示词、
会话读取与用量导入，契约覆盖 16 个应用。Copilot 官方模型配置沿用服务器 CLI 登录；
WorkBuddy 官方账号收录、切换和额度依赖桌面应用，Web 隐藏相关入口。新增
`workbuddy_model_owners` 防止模型 ID 冲突，`refresh_local_skill_metadata` 对齐上游
列表查询与元数据扫描分离，保留 Skills 手动重新同步。

接入隐私过滤配置读写，启用时后台预热检测规则；转发器保留上游 PII / secret 检测和
出站过滤，server 根据设置或系统区域选择占位符语言，不引用桌面托盘。HTTP 回归验证
设置开关与真实出站正文脱敏。此开关只作用于经过本地路由的请求，不处理 CLI 直连流量。

Codex 同步新路由格式、官方登录暂停、直连保留登录、历史迁移和工具调用修复；Web 保存
设置时对齐配置重写失败回滚、关闭后的迁移意愿清理与迁移结束事件。保留会话正文索引
的读取限流和大小限制。其他更新包括 TokenPlus、模型定价、八语言本地化、Gemini /
Copilot 协议转换及配置锁和缓存的 panic 恢复。

README 中英主页继续介绍 Web 服务；其余七语言更新上游桌面文档，并在页首链接 Web
指南。上游 README 一致性测试改为分别检查 Web 主页和桌面文档，避免把 fork 首页当成
桌面赞助商表的参照。同步基线改为 `upstream-v4.0.32.lock`。

验证通过：相关前端 65 个测试文件（1315 项用例，含修复后的定向重跑），207 项
HTTP / 安全 / 安装回归、12 项浏览器回归。初次语言一致性检查发现 6 个语言缺少
Web 登录门文案，补齐繁中、日、韩、土、俄、德翻译后，语言覆盖与一致性 55 项通过；
新增的桌面动作隐藏及 Copilot 账号展示回归 46 项通过。

类型、格式、367 个前端命令 / 181 个服务端命令 / 16 个应用的覆盖、13 个类型化 RPC
契约及 Web 构建通过；桌面测试代码编译、桌面和 server Clippy（`-D warnings`）、
server 构建通过。桌面测试编译仍有既有的 `SystemKeychain::named` 未使用警告。
为控制缓存体积，没有执行完整 Rust 测试二进制或跨平台发布构建。本次只提交到本地，
未触发远程 CI 或发布。

### v4.0.18 发布前的 CI 修复

上次提交 `c84be35` 的 [CI #23](https://github.com/zhangzhiwei-zzw/cc-switch-headless/actions/runs/39626013401)
在 Linux、macOS、Windows 的桌面 Clippy 阶段失败，Web/server 检查通过。本地复现了
`services/provider/usage.rs` 中 8 个 `dead_code` 错误：Web 专用的用量分发函数与常量
被无条件编进桌面构建。对应接口改为 `server` feature 编译；凭据解析辅助函数保留
`server` 或 `test` 编译，继续覆盖已有测试。没有放宽 `-D warnings`。

修复后桌面/server Clippy 均通过，Kimi 和供应商相关 67 项单元测试、10 项浏览器回归
以及 172 项 HTTP、安全和安装回归通过。Windows Release 的 `.build.txt` 同时补齐上游提交与标签；发布步骤要求三平台
元数据完整且源码提交、上游提交和上游标签分别一致。

## 冲突高发区

| 类别 | 文件 | 说明 |
| --- | --- | --- |
| feature 门 | `src-tauri/src/lib.rs`、`commands/*`、`services/*`、`proxy/*` | 为 `server` feature 加的 `#[cfg(feature = "desktop")]`；上游一动这些文件就会冲突 |
| 构建配置 | `src-tauri/Cargo.toml`、`build.rs` | `desktop`/`server` feature 声明、`dist-web` 占位逻辑 |
| 文档与流水线 | `README*`、`.github/workflows/*` | fork 的发布面（`release-server.yml` 等） |
| **基本不会冲突** | `src-tauri/src/web/**`、`src/web-shims/**`、`scripts/e2e/**`、`docs/web-mode-zh.md` | fork 自己的新文件，上游不会碰 |

唯一要动脑的情况：**上游改了 `web/` 用到的 service 函数签名或命令语义**。这时改 `web/routes.rs`
那层参数解析即可——业务逻辑在 `services/` 里只有一份，不用重复实现。

### 已固化的适配点（每次同步都要复查）

- Rust 合并后还要运行默认桌面 feature 的 `cargo check --tests`；普通构建与 Clippy
  不覆盖 `#[cfg(test)]` 中新增的构造函数调用。`ProxyServer::new` 在本 fork 中只有
  `config` 和 `db` 两个参数，上游新测试里的第三个 `AppHandle` 参数必须删除。
- 先运行 `pnpm check:web`：新增前端命令不能静默漏过 Web；更新
  `src/web-shims/command-contract.json` 时，未实现命令必须保留明确原因；
- Web 的登录、能力异常、断连和多实例行为由 `pnpm test:web` 的真实浏览器回归覆盖，
  修改入口或桥接层后也要运行。运行准备见 `web-mode-zh.md`。


- v4.0.15 的 `set_proxy_route` 返回 `RouteSwitchResult`（`kind` / `clientConfigChanged`），
  Web 必须序列化真实结果，不能继续返回 `true`，否则路由切换提示会丢失；
- Coding Plan 查询和智谱无套餐时的余额回退统一在 `services/provider/usage.rs::query_coding_plan_usage`；
  同步上游时不要在桌面命令或 Web 桥接层重新实现这段业务；
- Pi 的 `get_pi_current_state` / `get_pi_session_discovery` /
  `update_pi_provider_usage_script` 必须在 Web 注册；只合并上游业务实现不会自动接通 HTTP；
- 新增 `tray_panel` Rust 模块只在 `desktop` feature 下编译；Vite 的托盘面板入口也只在
  桌面构建加入，Web 仅构建主页面，避免引入桌面窗口 API；
- 故障转移托盘刷新采用上游 `refresh_tray_menu`，共享代理模块保留 `desktop` 门。

- `require_proxy_app`（有 `proxy_config` 的四个应用）与 `require_mode_app`
  （`AppType::has_route_mode()`，含 Claude Desktop）在 `web/routes.rs` 里是分开的，
  和 `commands/proxy.rs` 保持一致；
- `stop_proxy_server` 的「仍有应用接管」判断要包含 `takeover.claude_desktop`；
- 桌面新增的命令如果 web 页面会调用，要么在 `web/routes.rs` 里接一层，要么加
  `capabilities` 开关把入口隐藏。v4.0.14 新增的 `get_custom_icons` / `add_custom_icon` /
  `rename_custom_icon` / `delete_custom_icon` 已接入；深链接（`peek_pending_deeplink` 等）
  和「打开终端」在 web 下没有意义，前端已按 `isTauriRuntime()` / `pickDirectory` 能力隐藏；
- 设置保存的副作用要和 `commands/settings.rs` 对齐。v4.0.14 新增的 Codex 聚合设置
  （`codex_stack_classic_tools` 等）在 web 的 `save_settings` 里也会调
  `resync_codex_stack_catalog`，失败时回滚。
- 启动期任务也要跟 `lib.rs` 的 `setup` 对齐。`web/state.rs` 已补上
  `maybe_migrate_codex_legacy_official_history_to_openai_bucket`（排在统一迁移之前），
  会话日志兜底扫描也从 60 秒改成 10 分钟，和桌面版一致。

## 上游新增命令：接不接、怎么接

每次同步先量一下命令面变了多少。下面两个脚本都是只读的，复制即用（把 `<BASE>` 换成
上次合并进来的上游 commit）。

**1. 上游注册了哪些新命令**（对比 `generate_handler!`）：

```bash
python3 - <<'PY'
import re, subprocess
def cmds(rev):
    src = subprocess.run(['git','show',f'{rev}:src-tauri/src/lib.rs'],
                         capture_output=True, text=True).stdout
    block = re.search(r'generate_handler!\s*\[(.*?)\n\s*\]', src, re.S).group(1)
    return {x.strip().rstrip(',').split('::')[-1] for x in block.split(',') if x.strip()}
old, new = cmds('<BASE>'), cmds('upstream/main')
print('新增:', sorted(new - old))
PY
```

**2. 前端新调用了哪些命令**（对比 `src/**` 里的 `invoke("...")` 字面量）：

```bash
python3 - <<'PY'
import re, subprocess
def cmds(rev):
    files = subprocess.run(['git','ls-tree','-r','--name-only',rev,'src'],
                           capture_output=True, text=True).stdout.splitlines()
    out = set()
    for f in files:
        if f.endswith(('.ts','.tsx')):
            src = subprocess.run(['git','show',f'{rev}:{f}'],
                                 capture_output=True, text=True).stdout
            out |= set(re.findall(
                r'invoke(?:<[^>]*>)?\(\s*["\']([a-zA-Z0-9_]+)["\']', src))
    return out
print('新增:', sorted(cmds('upstream/main') - cmds('<BASE>')))
PY
```

**注意**：第 1 个脚本只能发现**新增**命令。上游新页面开始调用一个**旧命令**时（v4.0.14 的
Claude Desktop 三个命令就是这种情况），只能靠第 2 个脚本发现。

判定规则：

| 情况 | 做法 |
| --- | --- |
| 命令属于 web 已支持的页面（`pageProviders` / `pageUsage` / `pageMcp` …） | 在 `web/routes.rs` 接一层，补 e2e |
| 命令属于 `pageApps: false`、`updater: false` 的页面（工具安装/卸载、自动更新） | 不接，靠能力表隐藏入口 |
| 桌面专属（深链、终端、文件对话框、目录选择） | 不接，前端用 `isTauriRuntime()` / `pickDirectory` / `openInFileManager` 隐藏 |
| 新的业务语义（模式、设置保存副作用、启动迁移） | 对齐 `commands/*.rs` 的实现，见上一节 |

接入时**不要**复制业务逻辑：`web/routes.rs` 只做参数解析与 `services/` 调用。

## 上游有、本 fork 删掉的文件

我们删掉的文件在合并时会**自己保持删除**；只有**上游同时也改了它**才会变成 modify/delete
冲突——那时按这张表决定要不要再删一次：

| 文件 | 为什么删 |
| --- | --- |
| `.github/workflows/wsl2-nightly.yml` | 上游每晚在 Windows runner 上把 `HOME`/`TEMP` 指到 WSL 的 9P 共享（`\\wsl.localhost`），验的是「**桌面版 + 家目录在 WSL 里**」的 SQLite 锁与原子写。fork 只发无头服务端（Windows 用普通 home），没有产品覆盖，每天白占一台 Windows runner。想看这个场景可以手动跑上游那份（`workflow_dispatch`）。 |

## 合并后必须验证

**两边都跑，一条都别省**——2026-10-11 那次合并就是因为只跑了 `cargo check` 和前端的部分命令，
漏掉 `cargo test` 与 `pnpm format:check`，推上去才发现三个平台的 `Run tests` 和
`Frontend Checks → Check formatting` 全红（前者是移植改动导致一个上游测试断言失败，
后者是手写的 import 不符合 prettier）。

前端 + 桌面（对应 CI 的 `frontend` / `backend` job）：

```bash
pnpm typecheck && pnpm format:check && pnpm test:unit
cd src-tauri && cargo fmt --check && cargo clippy -- -D warnings && cargo test
```

服务端（对应 CI 的 `server` job）：

```bash
pnpm build:web
cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features server --bin cc-switch-server -- -D warnings
cargo build  --manifest-path src-tauri/Cargo.toml --no-default-features --features server --bin cc-switch-server
bash scripts/e2e/run-all.sh
```

内存有限的本地环境（例如 8–12 GiB 的 WSL2）请用 `cargo test -j 1`，并让
server / desktop 构建串行执行。多个大型测试二进制同时链接会耗尽内存和交换空间，
连前端测试也会被拖慢；这次同步实际遇到了这个问题，停止并发构建后恢复。

Linux / WSL2 上如果剩余配置读写集成测试被磁盘同步拖慢，可单独把它们的临时目录放到
内存文件系统（先确认 `/dev/shm` 空间够用）：

```bash
mkdir -p /dev/shm/cc-switch-test-tmp
TMPDIR=/dev/shm/cc-switch-test-tmp cargo test --manifest-path src-tauri/Cargo.toml -j 1 \
  --test provider_service --test proxy_commands --test skill_sync
```

2026-10-18 本次同步的验证结果：

- 类型检查、前端格式、Rust 格式、桌面 / Web 前端构建、桌面 / server Clippy 与 server 构建均通过；
- Web 完整端到端 7 组、140 项通过。首次安全用例遇到 60 秒启动超时，后续整套重跑全部通过；
- 前端整套 3034 项通过、1 项因自身的 10 秒限制超时；对应 `App.test.tsx` 单独重跑 22 项全部通过；
- Rust 的 17 个测试目标全部覆盖，合计 3967 项通过、9 项忽略、0 项失败。
  单元测试和前面的集成目标（包括 golden）使用默认磁盘临时目录，最后的
  `provider_service` / `proxy_commands` / `skill_sync` 改用上述内存临时目录完成。

三点经验：

- `cargo clippy` / `cargo check` **不编译 `#[cfg(test)]` 代码**。移植改动破坏了测试断言时，
  只有 `cargo test` 会告诉你（还可能连锁：`--lib` 挂了后面的集成测试目标根本不会跑，
  所以看到 "test failed" 要确认每个 target 都出过 `test result:` 行）。
- 手写的 import / 多行表达式过一遍 `pnpm format:check`，别等 CI。
- 本机是 WSL2：完整 `cargo test` 约 25 分钟（`tests/golden` 一个目标就 6 分钟，fsync 慢），
  放后台跑；`pnpm test:unit` 整套会因负载出现大面积 5 秒超时（不是断言失败），复核时
  按文件串行跑 `pnpm exec vitest run --no-file-parallelism <files>`，个别慢文件加
  `--testTimeout=30000`。最终以 CI（原生 runner）的结果为准。

（`CONTRIBUTING.md` 里也列了这些。）

## 合并后的收尾清单

版本号不止 `package.json` / `Cargo.toml` 两处，合并完统一搜一遍旧版本号（把 `v4.0.9`
换成这次的旧基线）：

```bash
git grep -n "v4\.0\.9" -- README* docs/syncing-upstream-zh.md docs/web-mode-zh.md .github scripts
```

必须跟着改的：

| 位置 | 改什么 |
| --- | --- |
| `package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json` | 版本号（`tauri.conf.json` 通常随上游一起变） |
| `README.md`、`README_EN.md` | 徽章里的基线版本 |
| `docs/web-mode-zh.md` | 开头「当前对标基线」与 lock 链接 |
| `docs/syncing-upstream-zh.md` | 补充冲突统计和 Web 适配记录 |
| `.github/workflows/release-server.yml` | 检查产物记录与基线一致，发版正文由元数据生成 |
| `docs/upstream.lock` | 固定文件名，脚本更新内容 |

## 合并完更新基线

`docs/upstream.lock` 由同步脚本根据本次合并提交可达的最新正式版本标签生成。
`upstream_commit` 是标签指向的提交，`last_merged_commit` 是实际合入的上游提交。
Docker、服务端诊断和 Linux / Windows 发布产物共用此文件。手工同步解决冲突后也可使用 `pnpm upstream:sync --continue`。

## 发版

同步上游**不会**自动发版。要让新特性进到下载的产物里，还得打一个新 tag（以 v4.0.14
这次为例，`e55a4d20` 是当天的 `main`）：

```bash
git tag -a v4.0.14-headless e55a4d20 \
  -m "cc-switch-headless v4.0.14: headless server on the upstream v4.0.14 baseline"
git push ssh://git@ssh.github.com:443/zhangzhiwei-zzw/cc-switch-headless.git v4.0.14-headless
```

注意：

- tag 必须用 **`vX.Y.Z-headless`**，不要用上游的 `vX.Y.Z`（会撞名）；
- `release-server.yml` 由 `v*-headless*` 标签推送触发，构建三条腿（Linux x86_64 / aarch64 / Windows）；
  Linux 检查 glibc ≤ 2.31 且不链 OpenSSL，各平台执行 smoke test；
- 产物元数据必须来自同一提交与上游基线，公开发布还要求该提交在 main 的最新 CI 成功；
  排队或运行中最多等待 30 分钟。失败或超时后，先处理 CI，再重新运行 Release server；
- 每个平台有二进制、`.sha256` 与 `.build.txt`，发布后核对 `releases/latest` 及 9 个资产；
- `workflow_dispatch` 填写标签后会检出该标签构建，留空只构建。例外跳过 CI 需要显式填写
  `skip_ci` 和原因，记录见 [发布策略](README.md#发布)。

## 合并错了怎么回滚

已经合进 `main` 的改动出问题时，用 revert 保留历史，不要 force-push：

```bash
git revert -m 1 <merge-commit>   # 撤销这次 merge 引入的改动
```

合并尚未提交时用 `git merge --abort` 撤销，要求开始合并前工作区干净。


### 2026-11-15：同步 v4.0.32 与后续重构

先将已验证的 Codex Web 默认账号加载修复和 Windows 图标资源修复提交为 `df7540a6`，
再直接在本地 main 合并上游 `3630d9de`：28 个提交、169 个文件、16 个冲突文件。
保留无头构建、共享故障转移服务、Pi 类型化命令、Web 能力限制与中英 Web README。
供应商身份同步为 ProviderKind，应用能力同步为 AppSpec，语言表与预设模型列表使用
上游统一定义。WebDAV/S3 共用逻辑继续置于 services，运行时改用 host 门面，供 Web
导入后的同步共用。原生自动更新仅在桌面启用；网络诊断沿用 Network 页面能力限制。
保留黑窗口启动方式，不新增 Windows 独立窗口。

验证：相关前端 25 个文件、463 项测试与语言/README 一致性 78 项通过，13 项浏览器
回归通过。类型、格式、370 个前端命令 / 181 个服务端命令 / 16 个应用的覆盖、
13 个 RPC 契约及 Web 构建通过，server Clippy 与构建通过。
207 项 HTTP / 安全 / 安装回归、桌面 Clippy 和桌面测试代码编译通过。
测试编译仍有既有的 `SystemKeychain::named` 未使用警告；未执行完整 Rust 测试二进制
或跨平台发布构建。本次仅提交本地，不推送或发布。

### 2026-11-19：同步 v4.0.35 与后续功能

直接在本地 main 合并上游 `c29332ef`，共 118 个提交、549 个上游文件、24 个冲突文件。
HTTPS 拉取失败后，通过 SSH 443 获取同一个上游仓库；不新增同步分支、不修改 upstream URL。

数据库 DAO 改为接收 AppType 后，适配共享故障转移和 Web 路由。代理 forwarder 拆分为
子模块后，继续使用 OAuth registry、host 运行时与 SSE 事件出口。WebDAV / S3 的后台同步
复用上游泛型 worker，通过 host 与 event_sink 同时兼容桌面和 server。
保留现有 Web MCP、Skills、用量兼容接口；上游不再使用的桌面封装按需删除。
Claude 切换后的空值清理在 Web 启动恢复和退出时同样执行。

Web 接入私有 Skill 仓库按主机保存的访问令牌，复用上游 GitLab、Gitea / Forgejo
仓库支持；添加时使用完整仓库校验并规范化主机名。令牌不进入云同步，查询只返回主机清单。
新增 HTTP 回归验证令牌生命周期、脱敏、非法主机与子组仓库。新增浏览器回归验证插件入口
隐藏和桌面遗留视图恢复。插件管理依赖桌面 CLI 运行能力，新增 pagePlugins=false 门控，
避免 Web 触发未接入命令。保留已有 Codex 默认账号加载修复、Windows 图标资源与黑窗口。

本地 dev/test 继续保留 debug=0 和增量编译，避免改变既有节省空间策略；集成测试随上游
统一为一个二进制，前后端规则 fixture 与八语言文案校验同步更新。

验证：相关前端 62 个文件、1061 项用例通过（WorkBuddy 的一项在首次整批运行超时，
单独重跑该文件 14 项全部通过），另外 59 项 Web 能力与 README / 语言覆盖检查通过。
类型、格式、341 个前端命令 / 184 个服务端命令 / 16 个应用覆盖、13 个 RPC 契约与
Web 构建通过；server Clippy 与构建通过。新二进制的 217 项 HTTP / 安全 / 安装回归
和 14 项浏览器回归全部通过。本机测试进程需清除代理环境变量，并指定已有的
`PLAYWRIGHT_BROWSERS_PATH=/tmp/cc-switch-playwright`，避免本地请求经代理或重复下载浏览器。

桌面 Clippy 与桌面测试代码编译通过。完整 Rust 测试二进制和跨平台发布构建未在本机执行；
仅合并并提交本地 main，不推送远程、不触发 CI 或 Release。


### 2026-11-22：同步 v4.0.38 与后续修复

本地 main 合并上游 `18a72b84b`。Web 接入供应商和 MCP 无法读取条目的诊断，
会话正文索引失败时将错误传给界面。保留插件页能力门控、共享故障转移服务、
Skill 与用量兼容接口、无头构建和 Windows 服务端图标。
故障转移移除供应商时通过共享代理服务清理熔断状态。

验证：Web 命令覆盖（343 个前端命令、186 个服务端命令）和 13 个 RPC 契约通过。
前端类型、格式、Knip 与 Web 构建通过。相关前端 70 个文件共 1313 项用例，
下拉菜单的一项首次运行受真实计时影响，改为可控计时后该文件 5 项全部通过。
无头服务端 Clippy 与构建通过，217 项 HTTP / 安全 / 安装回归及 14 项浏览器回归通过。
桌面全目标 Clippy 和 Rust 格式检查通过。完整 Rust 测试运行与跨平台发布构建留给 CI。


### 2026-11-29：同步 v4.0.44 与后续修复

本地 main 合并上游 `dc5145dab`。Web 接入 ZCode 供应商配置导入、CodeBuddy 自定义供应商
管理与会话正文搜索取消，并保留现有登录保护、会话读取限制和无头 CI。CodeBuddy 官方账号、
VS Code Copilot 联动仍由桌面版提供。Copilot Fusion Auto 复用桌面与 Web 的认证管理器；
自动故障转移沿用共享锁和路由版本校验，避免旧请求覆盖刚切换的路由。


### 2026-12-05：同步 v4.0.48 与后续更新

本地 main 合入上游 `14507cba3`。Web 接入 Qoder CLI 自定义供应商、默认模型及配置目录，
共用 Antigravity 网关编辑与路由；托管账号和 VS Code 联动继续由桌面版提供。
保留 Web 入口门控、外置主题脚本和无头 CI；沿用上游细分的桌面 CI 范围。


### 2026-12-12：同步 v4.0.52 与后续更新

本地 main 合入上游 `75272b3ff`。Web 复用未收录 MCP 服务器发现、WorkBuddy 版本切换与 Antigravity 系统网关提示。
故障转移使用代理实例关联的弱引用状态，桌面与 Web 继续共用事件出口。

### 2026-12-13：同步 v4.0.53

本地 main 合入上游 `8f0a0e4d0`，包含供应商级流式请求设置、Codex 自定义供应商 ID 保留和 OpenCode v2 MCP 配置兼容。
Web 与桌面共用模型定价查询，按名称忽略大小写排序，名称为空时按模型 ID 排序。

### 2026-12-13：同步 v4.0.53 后的 4 个提交

本地 main 合入上游 `49e07f608`。Claude 代理修复重复拼接端点导致的 404，Codex 代理仅从 input 顶层读取工具声明。
Web 与桌面共用空闲索引连接回收和 Codex 回放缓存限制。Web 在启动费用回填和定时用量同步结束后释放 SQLite 冷页，手动模式不扫描会话文件。
Windows 桌面版的工具发现会忽略 Tern 管理的 OMP。

### 2026-12-19：同步至 v4.0.58 后的 1 个提交

本地 main 合入上游 `0b7e5cba5`，包括 Codex 的 Gemini Native 协议、请求日志推理强度与计价标记、Gemini Helium 定价。
Web 接入 modelinfo.dev，按数据源提交价格同步结果，忽略切换数据源前发起的旧请求。备份恢复接口返回备份 ID 和同步警告。
Antigravity 使用服务器发现的可执行文件，遵守禁用设置和配置目录覆盖。CLI 安装管理与桌面应用检测仍仅在桌面端提供。

### 2026-12-26：同步至 v4.0.62 后的 13 个提交

本地 main 合入上游 `89b4612a5`。Web 保存设置和回滚时保留最新的供应商选择，Antigravity 保存前恢复中断的切换，写入失败时回滚。
新增、更新和删除供应商的返回值与桌面端一致，使用 `clientConfigChanged` 标记客户端配置是否变化。桌面应用检测与重启仍由桌面端提供。
Web 支持列出和清理主副本缺失的 Skill，skills.sh 搜索改用 `query` 和 `limit`。CI 同时保留服务端检查和上游 Windows Clippy 检查。
