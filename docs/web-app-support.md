# Web 应用支持表

此表描述本 fork 的 Web 功能，由 `app-support.json` 与能力契约生成。实际可用性以 `/api/capabilities` 为准。

浏览器管理的是服务器上的 CLI 配置与会话。每个应用出现于侧栏，不代表它拥有桌面版的全部能力；需要先在服务器安装和运行对应 CLI 才会有会话数据。

## 供应商与配置

| 应用 | 供应商管理方式 | 本地路由 | MCP | Skills | 提示词 |
| --- | --- | --- | --- | --- | --- |
| Claude Code | 单供应商切换 | 支持 | 支持 | 支持 | 支持 |
| Claude Desktop | 直连 / 模型映射 | 支持 | 不提供 | 不提供 | 不提供 |
| Codex | 单供应商切换 | 支持 | 支持 | 支持 | 支持 |
| Gemini CLI | 单供应商切换 | 支持 | 支持 | 支持 | 支持 |
| Grok Build | 单供应商切换 | 支持 | 支持 | 支持 | 支持 |
| OpenCode | 多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| OpenClaw | 多供应商共存 | 不提供 | 不提供 | 支持 | 支持 |
| Hermes Agent | 多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| Pi | 多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| MiniMax Code | 多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| Kimi Code | 多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| Antigravity（agy） | 网关配置、卡片编辑与模型发现 | 支持 | 支持 | 支持 | 支持 |
| Oh My Pi | 多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| DeepSeek Harness | 多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| GitHub Copilot CLI | 官方模型配置、BYOK 多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| WorkBuddy | 自定义模型多供应商共存 | 不提供 | 支持 | 支持 | 支持 |
| CodeBuddy CLI | 自定义供应商；累加管理 | 不提供 | 支持 | 支持 | 支持 |
| Qoder CLI | 自定义供应商；累加管理，可设置默认模型 | 不提供 | 支持 | 支持 | 支持 |
| ZCode | 累加管理；支持从现有配置导入 | 不提供 | 支持 | 支持 | 支持 |

本地路由可用于 Claude Code、Claude Desktop、Codex、Gemini CLI 与 Grok Build。Claude Desktop 采用模型映射，不提供完整路由/故障转移设置。Web 暂不提供 Stack 聚合。

MCP 与 Skills 的勾选会写入服务器上对应 CLI 的原生配置或目录。多供应商共存表示多个配置可以同时保留，实际模型仍由 CLI 选择。

## 会话与用量

| 应用 | 会话阅读 | Web 删除会话 | 用量数据来源 |
| --- | --- | --- | --- |
| Claude Code | 支持 | 支持 | 会话日志、代理请求 |
| Claude Desktop | 不提供 | 不提供 | 代理请求 |
| Codex | 支持 | 支持 | 会话日志、代理请求 |
| Gemini CLI | 支持 | 支持 | 会话日志、代理请求 |
| Grok Build | 支持 | 支持 | 会话日志、代理请求 |
| OpenCode | 支持 | 支持 | 会话日志 |
| OpenClaw | 支持 | 支持 | 未接入会话日志导入 |
| Hermes Agent | 支持 | 支持 | 未接入会话日志导入 |
| Pi | 支持 | 支持 | 会话日志 |
| MiniMax Code | 支持 | 不提供 | 会话日志 |
| Kimi Code | 支持 | 不提供 | 会话日志 |
| Antigravity（agy） | 支持 | 支持 | 会话日志 |
| Oh My Pi | 支持 | 支持 | 会话日志 |
| DeepSeek Harness | 支持 | 不提供 | 会话日志 |
| GitHub Copilot CLI | 支持 | 不提供 | 会话日志 |
| WorkBuddy | 支持 | 不提供 | 会话日志 |
| CodeBuddy CLI | 支持 | 不提供 | 导入 CLI 会话用量 |
| Qoder CLI | 支持 | 不提供 | 导入 CLI 会话用量 |
| ZCode | 支持 | 不提供 | 导入 CLI 会话用量 |

用量列指自动导入或代理记录的来源，不表示已经接入托管账户额度。供应商余额/Coding Plan 查询取决于供应商接口、凭据和用量脚本。日志缺少模型或定价时，费用可能为 0，不表示服务免费。

Kimi、MiniMax Code 和 Antigravity 的会话须在各自 CLI 中删除，以维护原生索引和状态；Web 仅提供阅读。

## 应用限制

- **Claude Code**：修改服务端的 Claude 配置；托管多账号登录、绑号切换和账号额度未接入 Web，使用服务端 CLI 当前登录。
- **Claude Desktop**：模型映射经路由服务；不提供完整故障转移设置。
- **Codex**：托管 OAuth 账号中心未接入 Web；已有服务端 CLI 登录由 CLI 管理。
- **Gemini CLI**：与 Antigravity 是独立应用。
- **Grok Build**：xAI 托管登录与托管额度查询未接入 Web。
- **OpenCode**：可读写顶层默认模型；OMO 与 OMO Slim 未接入 Web。
- **OpenClaw**：支持供应商、默认模型和模型目录读取；工作区及专用配置入口未接入。
- **Hermes Agent**：默认隐藏，可在设置中启用；记忆管理、Dashboard 启动未接入。
- **Pi**：支持原生启用状态、用量脚本、SYSTEM.md 与提示词模板；会话目录可能需要项目上下文。
- **MiniMax Code**：会话删除交给 MCode，避免破坏原生状态；全局提示词有大小限制。
- **Kimi Code**：支持添加、移除、切换默认供应商和模型编辑；Web 未接入托管 OAuth 登录、官方模型发现与额度，会话删除交给 Kimi Code。
- **Antigravity（agy）**：模型发现需要服务器安装 agy；仅支持删除 CLI 会话。Web 不启动会话或管理官方账号。
- **Oh My Pi**：读写服务端 ~/.omp/agent/models.yml、config.yml；支持供应商原生状态、MCP、Skills、全局提示词和会话阅读。CLI 安装与登录由服务器管理。
- **DeepSeek Harness**：管理服务端 DSH_HOME（默认 ~/.dsh）；供应商与 MCP 同步到 web、desktop 以及已初始化的 headless/acp profile。支持 Skills、AGENTS.md、会话阅读和用量导入；默认模型、登录、sdk profile 和会话删除由 DSH 原生界面管理。
- **GitHub Copilot CLI**：管理服务器 ~/.copilot/providers.json、MCP、Skills 和提示词；官方登录由服务器 Copilot CLI 管理。Web 不提供托管账号登录、账号绑定与额度查询。
- **WorkBuddy**：管理服务器 WorkBuddy 模型配置、MCP、Skills 和提示词，支持会话阅读；官方账号收录、切换、额度与应用启动仅在桌面版提供。
- **CodeBuddy CLI**：官方账号切换与额度查询仅桌面支持。
- **Qoder CLI**：支持国际版和国内版；官方账号管理仅桌面支持。
- **ZCode**：在 ZCode 中删除会话，以保持历史与用量一致。

## 共通限制

- 单个实例的令牌具有管理员权限；不提供多用户、角色或租户隔离。
- 托管账号中心、CLI 安装升级、终端启动、目录选择、桌面自动更新尚未接入。
- OpenClaw/Hermes 的专用配置、记忆及工作区等入口未接入，不影响表中明确支持的功能。
- 会话读取限制两个并发任务，文件预检 64 MiB、输出 32 MiB、单条消息 2 MiB；SQLite 和原生解析器仍可能完整加载内容，不是严格内存沙箱。

[部署说明](web-mode-zh.md) · [排错指南](web-troubleshooting.md) · [开发者能力表](web-capabilities.md) · [安全边界](../SECURITY.md)
