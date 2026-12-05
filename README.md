<div align="center">

# cc-switch-headless

### CC Switch 的无头 Web 服务端

**在浏览器里管理 Claude Code / Codex / Gemini CLI 等 16 个 AI CLI 的供应商、本地路由与会话。复用桌面版前端，通过 HTTP 访问，按 Web 能力显示功能。**

[![基于 cc-switch v4.0.48](https://img.shields.io/badge/%E5%9F%BA%E4%BA%8E-cc--switch%20v4.0.48-blue)](https://github.com/farion1231/cc-switch)
[![License: MIT](https://img.shields.io/badge/license-MIT-lightgrey.svg)](LICENSE)

中文 | [English](README_EN.md) | [上游完整文档](README_ZH.md) | [Web 模式详解](docs/web-mode-zh.md)

</div>

## 为什么有这个 fork

上游 [cc-switch](https://github.com/farion1231/cc-switch) 是 Tauri 桌面应用，要求 **glibc 2.35+ /
WebKitGTK 4.1**（Ubuntu 22.04 起）——在 Ubuntu 20.04 这类系统上跑不起来，甚至**编译不过**。

本 fork 加了一个无头服务端 `cc-switch-server`：

- 用 HTTP 提供**同一套前端**（桌面版与 Web 版来自同一份源码，Web 构建只把 Tauri 的 IPC 层换成 HTTP）
- 二进制**不依赖 Tauri / WebKit**，能在 Ubuntu 20.04 上编译
- 前端**编进二进制**，部署就是拷一个文件
- 本地路由是真跑的：代理在服务端做协议转换与故障转移

保留桌面构建能力；共享代码通过 `desktop` / `server` feature 区分运行时。

## 快速开始

### 装预编译包

Release 里有三份产物，不用装 Rust：`linux-x86_64`、`linux-aarch64`、
`windows-x86_64.exe`。Linux 两份在 Ubuntu 20.04 容器里构建、**动态链接 glibc，
要求 glibc ≥ 2.31**（即 Ubuntu 20.04 及以上），已断言不会链到 OpenSSL。

**Linux（x86_64 / aarch64）**——脚本按 `uname -m` 自动选架构、强制校验 sha256、
装到 `~/.local/bin`：

```bash
curl -fsSL https://raw.githubusercontent.com/zhangzhiwei-zzw/cc-switch-headless/main/scripts/install-server.sh | bash
~/.local/bin/cc-switch-server          # 前台启动服务端
```

安装并启动 systemd 用户服务，将 `--service` 传给安装脚本：

```bash
curl -fsSL https://raw.githubusercontent.com/zhangzhiwei-zzw/cc-switch-headless/main/scripts/install-server.sh | bash -s -- --service
```

不想用管道的话手动装（aarch64 把名字里的 `x86_64` 换成 `aarch64`）：

```bash
base=https://github.com/zhangzhiwei-zzw/cc-switch-headless/releases/latest/download
curl -fLO $base/cc-switch-server-linux-x86_64
curl -fLO $base/cc-switch-server-linux-x86_64.sha256
sha256sum -c cc-switch-server-linux-x86_64.sha256      # 必须显示 OK
chmod +x cc-switch-server-linux-x86_64                 # curl 下来的文件没有可执行位
./cc-switch-server-linux-x86_64
```

**Windows（x86_64）**——下 `.exe` 直接运行，没有安装器也没有服务：

```powershell
certutil -hashfile .\cc-switch-server-windows-x86_64.exe SHA256   # 与 .sha256 文件比对
.\cc-switch-server-windows-x86_64.exe
```

- 未签名，SmartScreen 会拦一次：**更多信息 → 仍要运行**
- 关掉终端进程就结束；想常驻可以用任务计划程序

### 启动之后

启动日志里会打印一条带令牌的地址，用浏览器打开它即可：

```
http://127.0.0.1:15800/auth?token=<64 位令牌>
```

打开一次后会种下 cookie，之后直接访问 `http://127.0.0.1:15800/` 就行。令牌也保存在
配置目录下的 `web-token`（Linux `~/.cc-switch/web-token`、Windows
`%USERPROFILE%\.cc-switch\web-token`）。完整参数见 `--help` 或
[docs/web-mode-zh.md](docs/web-mode-zh.md)。

### 从源码构建

```bash
# 1. 前端（需要 Node 22+ 与 pnpm）
pnpm install && pnpm build:web

# 2. 服务端（机器上不需要任何 webkit / gtk 开发包）
cd src-tauri
cargo build --release --no-default-features --features server --bin cc-switch-server

# 3. 启动，默认监听 127.0.0.1:15800
./target/release/cc-switch-server
```

## 换个地方用

**远程服务器** —— 服务端默认只监听回环，走 SSH 端口转发最省事：

```bash
ssh -L 15800:127.0.0.1:15800 user@your-server
```

**Docker**：

```bash
docker compose up -d                      # 配置见 docker-compose.yml
docker logs cc-switch-web | grep token    # 取令牌
```

**常驻** —— 仓库自带 systemd 单元：

```bash
mkdir -p ~/.config/systemd/user
cp scripts/systemd/cc-switch-server.service ~/.config/systemd/user/
systemctl --user enable --now cc-switch-server
loginctl enable-linger "$USER"            # 未登录也保持运行
```

## 能做什么

Web 复用桌面版前端，并按能力隐藏未接入入口。下面这些可以在浏览器里完成：

- **供应商**：新增 / 编辑 / 删除 / 切换 / 排序；编辑器会预览「切过去之后配置文件长什么样」
- **本地路由**：启动代理（默认 `127.0.0.1:15721`）、把 CLI 配置指向它、在直连与路由之间切换、配置故障转移队列
- **数据**：导出 SQL 备份（浏览器直接下载）、上传 SQL 恢复、备份的创建 / 恢复 / 重命名 / 删除
- **会话**：浏览**服务端这台机器**上各 CLI 留下的会话，支持搜索、查看和受支持应用的会话删除；Kimi、MiniMax Code 和 Antigravity 桌面会话需要在各自 CLI 中删除
- **MCP**：增删改、按应用开关、从各应用导入、一键重新同步回各应用
- **Skills**：安装 / 更新 / 卸载、仓库管理、从未托管目录导入、存储位置迁移、
  从 ZIP 安装（浏览器选文件 → 上传 → 服务端解压）、备份恢复、skills.sh 搜索
- **Prompts**：提示词库增删改与启用、从现有文件导入、Pi 原生提示词文件与模板
- **用量**：汇总 / 每日趋势 / 供应商与模型维度 / 请求日志、模型定价维护与 models.dev 同步、
  会话日志手动同步与 Codex 用量重建、供应商余额与额度查询

## 还没有的

托管账号登录（Copilot / Codex / xAI）及其用量查询、Stack 聚合模式、熔断器面板、
CLI 工具版本管理，以及目录选择、终端拉起、「在文件管理器里打开」这类桌面专属操作。

界面会通过 `GET /api/capabilities` 拿到支持矩阵，**没接入的入口直接隐藏**——不会让你点进去看报错。

## 安全

服务端能读写 `~/.claude`、`~/.codex` 等配置，持有各家 API Key，还能执行外部命令，所以：

- 默认**只监听 `127.0.0.1`**，并校验 `Host` / `Origin`（防 DNS rebinding）
- `/api/*` 需要令牌；`--no-token` 只允许配合回环地址（配非回环会被拒绝启动）
- 带 `nosniff` / `X-Frame-Options: DENY` / `Referrer-Policy: no-referrer` 等安全响应头
- 令牌可以**不重启轮换**（旧令牌当场失效）：

  ```bash
  curl -X POST http://127.0.0.1:15800/api/rotate-token \
    -H "Authorization: Bearer $(cat ~/.cc-switch/web-token)" \
    -H 'Content-Type: application/json' -d '{}'
  ```

  也可以在 `-d` 里带上 `{"token":"你自己的够长的令牌"}` 指定新值。
- 远程访问用 SSH 转发；容器里用 `--bind 0.0.0.0`，但端口只映射到宿主机回环
- 放在 TLS 反代后面时加 `--hsts`

参数、systemd、Docker 与实现原理见 **[docs/web-mode-zh.md](docs/web-mode-zh.md)**。

## 致谢

Fork 自 [farion1231/cc-switch](https://github.com/farion1231/cc-switch)（作者 Jason Young），MIT 许可。
**上游功能及其问题请反馈给上游仓库**；上游应用的完整中文文档见 [README_ZH.md](README_ZH.md)。


Web 文档导航：[部署与开发](docs/README.md) · [应用支持表](docs/web-app-support.md) · [排错指南](docs/web-troubleshooting.md) · [安全策略](SECURITY.md) · [问题反馈](https://github.com/zhangzhiwei-zzw/cc-switch-headless/issues)。Antigravity 当前支持本地路由、卡片编辑与模型发现，Web 会话启动尚未提供。
