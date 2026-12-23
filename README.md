# 双号台（DualDesk）— 个人精简版

> 本项目是基于开源项目 [ldjx7/multi-agent-account-manager](https://github.com/ldjx7/multi-agent-account-manager)（Apache-2.0）修改的个人精简版，仅供 minor 个人在 Windows 上管理自己的两个 Muse 账号。已移除：闭源 Pro、作者服务器/遥测/自动与热更新、赞助福利、桌面控制、本地 MCP、浏览器扩展、微信/QQ 机器人、代理池与分 IP、非 Muse 平台。保留上游 LICENSE 与版权声明；与上游作者无从属关系。以下为上游原始 README，仅作参考，其中功能与下载说明不适用于本精简版。


## 双号台构建、安装与数据说明

- **构建方式**：本仓库不发布现成安装包。构建走 GitHub Actions 手动触发：在 fork 仓库的 Actions 页选择 “Build Windows installer (双号台)” 工作流并手动运行（`workflow_dispatch`，不会自动触发）；产物为 Windows x64 NSIS 安装包及同名 `.sha256` 校验文件（artifact 名 `dualdesk-windows-x64-nsis`）。构建前请确认 fork 的 Actions 已按精简说明启用，且工作流文件为本仓库版本。
- **安装注意**：安装包未做代码签名，Windows SmartScreen 可能提示“未知发布者”，请先核对安装包 SHA-256 与 Actions 构建产物附带的 `.sha256` 一致，再选择“仍要运行”。运行依赖 Microsoft Edge WebView2 Runtime（Windows 10/11 多数已预装；缺失时安装程序/系统会提示安装）。
- **数据位置**：账号、群聊、笔记与设置保存在本机应用数据目录（`%APPDATA%\com.minor.dualdesk`）下的 `accounts.db`（SQLite，payload 经 Windows DPAPI 按当前用户加密）及各账号 WebView profile（Cookie 登录态）中；首次启动会把该目录 ACL 收紧为仅当前用户。数据不上传任何服务器。
- **备份说明**：用应用内“多端加密同步 → 加密备份文件”导出 `.maam` 加密备份（AES-256-GCM，口令至少 12 位，含所选账号全部 Cookie 登录态，文件与口令切勿外泄）。口令不保存在本机，遗忘后备份无法恢复。局域网同步口令同样至少 12 位（留空自动生成 16 位临时口令）。
- **删除账号**：删除账号会清除其 WebView profile/Cookie 与直聊记录，并对数据库做 WAL checkpoint；群聊历史保留（仅移除成员）。

---

# 叠号（Multi-Agent Account Manager）

**简体中文** | [English](README.en.md)

[![Website](https://img.shields.io/badge/Website-diehao.ldjx7.qzz.io-1556e8?style=flat-square)](https://diehao.ldjx7.qzz.io)
[![Guide](https://img.shields.io/badge/Guide-图文教程-0ea5e9?style=flat-square)](https://diehao.ldjx7.qzz.io/guide)
[![Release](https://img.shields.io/github/v/release/ldjx7/multi-agent-account-manager?style=flat-square&label=Release)](https://github.com/ldjx7/multi-agent-account-manager/releases)
[![Platforms](https://img.shields.io/badge/Platforms-macOS%20%7C%20Windows%20%7C%20Android%20%7C%20iOS-2ea44f?style=flat-square)](#下载与安装)
[![X](https://img.shields.io/badge/X-@ldjx__7-000000?style=flat-square&logo=x&logoColor=white)](https://x.com/ldjx_7)
[![License](https://img.shields.io/badge/License-Apache--2.0-blue?style=flat-square)](LICENSE)
[![LINUX DO](https://img.shields.io/badge/Community-LINUX%20DO-0064e0?style=flat-square)](https://linux.do/)

> **官网**：[diehao.ldjx7.qzz.io](https://diehao.ldjx7.qzz.io) ｜ **小白图文教程**：[diehao.ldjx7.qzz.io/guide](https://diehao.ldjx7.qzz.io/guide) ｜ **Telegram**：[加入群聊](https://t.me/+MvesIGdQFGxiODk9) ｜ **QQ 3群**：**`1138663613`**

[快速开始](#3-分钟快速开始) · [核心功能](#核心功能) · [界面预览](#界面预览) · [下载与安装](#下载与安装) · [本地开发](#本地开发)


## 加入交流群

<table>
  <tr>
    <td align="center"><img src="public/community-qr-2.jpg" alt="叠号 QQ 交流 3群二维码" width="170" /><br/><sub><b>QQ 交流 3群</b><br/><code>1138663613</code></sub></td>
    <td align="center"><img src="public/community-wechat-qr-2.jpg" alt="叠号微信交流 4群二维码" width="170" /><br/><sub><b>微信交流 4群</b><br/>扫码入群</sub></td>
    <td align="center"><img src="public/community-qr.jpg" alt="作者 QQ 二维码" width="170" /><br/><sub><b>作者 QQ</b><br/><code>550964438</code></sub></td>
    <td align="center"><img src="public/community-wechat-qr.jpg" alt="作者个人微信二维码" width="170" /><br/><sub><b>作者个人微信</b><br/>扫码添加</sub></td>
  </tr>
</table>

> 问题反馈 · 许愿新平台 · 交流玩法｜[Telegram](https://t.me/+MvesIGdQFGxiODk9) · [X (`@ldjx_7`)](https://x.com/ldjx_7)

## Token 赞助

如果「叠号」帮你省下了时间，欢迎赞助一点 AI Token 续命 ☕（开源免费、纯属自愿，感谢支持！）

<p>
  <img src="public/sponsor-wechat.jpg" alt="微信支付二维码" width="170" />
  <img src="public/sponsor-alipay.jpg" alt="支付宝二维码" width="170" />
  <img src="public/sponsor-binance.png" alt="币安支付二维码" width="170" />
</p>

---

**叠号**是一款基于 Tauri 2 构建的跨平台 AI 多账号工作台（macOS / Windows / Android / iOS）。把多个平台的 AI 账号装进同一个应用，各自独立登录、互不串号，还能拉群协作、独立分 IP、同步到手机。

## 3 分钟快速开始

1. **装好打开**：从 [Releases](https://github.com/ldjx7/multi-agent-account-manager/releases) 下载对应安装包。macOS 若提示“已损坏”，拖进「应用程序」后执行 `xattr -rd com.apple.quarantine /Applications/叠号.app`；Windows 弹窗点「更多信息 → 仍要运行」。
2. **添加第一个号**：左侧选平台 → 点右上角 **「+ 新增」** 登录。若 Google 登录被拦，在 Chrome 登录好后导出 Cookie 粘贴导入即可。
3. **按需再开进阶**：号多怕串 IP → 用内置 **代理池**；想在手机上用 → **扫码同步**；想让几个 AI 一起干活 → **拉群**。

> 完整图文步骤（含 Cookie 导入、代理池、Clash Verge 脚本、自建同步、控电脑与 MCP）见 **[官网教程](https://diehao.ldjx7.qzz.io/guide)**。

## 支持平台

| 平台 | 说明 |
| --- | --- |
| **Muse · Meta** | 独立隔离、原生协议直连、富媒体回传、额度与邮箱同步 |
| **Hark** | 独立隔离、原生协议直连、浏览器 OAuth 登录、每日/每月额度同步 |
| **Cue · Manus** | 原生流式协议、多角色（官方 Agent 同步 + 自定义角色不串聊）、积分同步 |
| **小豆 · 豆包** | 纯协议直连（手机号验证码 / 扫码 / Cookie） |
| **ChatGPT · Dot** | 官方 OAuth 登录、原生通道、5 小时 / 周限额与 Credits 同步 |
| **Gemini · Google** | 支持 Cookie 导入接入 |
| **自定义站点 / API / CLI** | 内置 ChatGPT、Claude、Gemini、DeepSeek、Kimi、Grok 预设，也支持任意 AI 网站与 OpenAI 兼容 API |

## 核心功能

- **多账号隔离 & 实时额度**：系统原生隔离容器，升级保留登录态（`v0.8+` SQLite 本地存储）；紧凑展示剩余额度与重置时间（桌面端悬浮 2 秒展开详情），支持轻量聊天 ↔ 网页窗口一键切换。
- **多 AI 群聊 & 媒体解析**：支持 **并行讨论 / 评审流 / A2A 接力 / 指挥官派活** 4 种模式与 `@渠道` 自动切号；支持大视频拖拽上传（500MB 分片）、PDF / Word / Excel 文本提取与内联预览、跨端视频一键下载（移动端直存系统相册）。
- **创作工作台 / 无限画布（Pro）**：支持多参考图生视频、自定义视频时长（最高 30s+），也可在单聊/群聊中直接让 AI 生成并驱动画布工作流。
- **一键群发（桌面 + 移动端）**：设置页独立「一键群发」Tab（移动端「我」页直达），自动隐藏未登录渠道，支持预置/自定义提示词向所选渠道全部已登录账号并发发送。
- **四端代理池（内置 sing-box）**：macOS / Windows / iOS / Android 均支持订阅解析、按 Muse / Hark / Cue 等目标平台连通性直测与热连接真实 RTT、绕过系统 TUN、Resin 动态换 IP 与二级中转；桌面端兼容 Clash Verge 多端口。
- **端到端加密同步**：支持局域网扫码直传（3 分钟失效）、可选 Cloudflare 加密中转、Docker / CF Workers 自建 WebSocket 实时同步、WebDAV 与 `.maam` 加密备份，完整同步 Meta 子域 Cookie（只增不删合并）。
- **本地 MCP 服务 & 控电脑**：桌面端内置 `127.0.0.1` Bearer 鉴权 MCP 服务（不暴露 Cookie），外部 Agent 可查询/调用各登录账号及画布工作流；支持 10 项桌面工具、高危审批、`Cmd/Ctrl+Shift+Esc` 急停与手机远程控电脑。
- **扩展 · 消息通道 · 跨端体验**：Chrome / Edge 侧栏伴侣扩展（自动热更新）、微信 iLink / QQ 机器人、Markdown 全局笔记本；四端暗色主题与 Liquid Glass 外观、免费翻译、Android 16KB 页对齐与 iOS 中文系统弹窗。

## 界面预览

<p align="center">
  <img src="docs/screenshots/desktop-v05-overview.png" alt="桌面端主界面" width="90%" />
</p>

<p align="center">
  <img src="docs/screenshots/desktop-group-chat.png" alt="多 AI 群聊" width="49%" />
  <img src="docs/screenshots/desktop-v05-proxy-pool.png" alt="内置路由器代理池" width="49%" />
</p>

<p align="center">
  <img src="docs/screenshots/android-muse-accounts.png" alt="移动端账号与额度" width="210" />
  <img src="docs/screenshots/android-muse-chat.png" alt="移动端独立对话" width="210" />
  <img src="docs/screenshots/desktop-v05-cue-roles.png" alt="Cue 多角色" width="380" />
</p>

## 下载与安装

前往 [GitHub Releases](https://github.com/ldjx7/multi-agent-account-manager/releases) 下载（覆盖安装保留所有账号）：

| 平台 | 文件 | 说明 |
| --- | --- | --- |
| macOS | `account-manager-macos-universal.dmg` | Apple Silicon & Intel（macOS 14+）；先拖进 `/Applications`，遇拦截执行 `xattr -rd com.apple.quarantine /Applications/叠号.app` |
| Windows | `account-manager-windows-x64-setup.exe` | x64（Win 10 / 11）；遇 SmartScreen 点「更多信息 → 仍要运行」，Win10 精简版需装 WebView2 |
| Android | `account-manager-android-universal-release.apk` | Android 7.0+（16KB 页对齐，兼容 Android 15/16）；允许未知来源安装，支持应用内校验更新 |
| iOS | `account-manager-ios-unsigned.ipa` | iOS 17.0+ 未签名包（简体中文系统弹窗），需用 Sideloadly / SideStore / AltStore 自签 |
| 浏览器扩展 | `account-manager-browser-extension.zip` | Chrome / Edge 开启开发者模式解压拖入 |

> 自建实时同步镜像：`ghcr.io/ldjx7/diehao-sync-server:latest`（[`sync-server/`](sync-server)）｜[![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/ldjx7/multi-agent-account-manager/tree/main/sync-server-cf)

## 本地开发

环境：Node.js 22+、Rust 1.85+、Go 1.25+（移动端 sing-box）、Android SDK/NDK 26+（Android）、macOS + Xcode（iOS）。

```bash
npm ci
npm run tauri -- dev
npm run tauri -- build
bash scripts/build-ios-ipa.sh
cd sync-server && docker compose up -d
cd sync-server-cf && npx wrangler deploy
```

## 参考与许可

- 参考项目：[qybaihe/botark](https://github.com/qybaihe/botark)（原生协议思路）、[Resinat/Resin](https://github.com/Resinat/Resin)（粘性代理路由）。
- 基于 [Apache-2.0](LICENSE) 开源，感谢 [LINUX DO](https://linux.do/) 社区。本仓库为可独立构建的开源社区版；官方 Releases 可能额外包含闭源 Pro 扩展模块。
