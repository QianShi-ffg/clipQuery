# ClipQuery

Tauri 2 + Svelte 5 + Fluent-style Web UI 的 Windows 划词助手。

## 当前架构

- `src/`：Svelte 前端，负责划词工具条和右侧 AI 对话面板。
- `src-tauri/`：Rust 后端，负责系统托盘、窗口管理、Windows UI Automation 划词读取、AI 请求。
- `dist/`：前端构建产物，由 `npm run build` 生成。

## 功能目标

- 常驻系统托盘。
- 鼠标划词后，通过 Windows UI Automation 读取选区。
- 在选区附近显示浅色磨砂工具条：`Explain / Query / Summarize`。
- 操作后显示右侧 ClipQuery 风格 AI 对话面板。

## 开发依赖

已验证：

```powershell
node --version
npm --version
```

还需要安装 Rust：

```text
https://rustup.rs/
```

安装 Rust 后，重新打开 PowerShell，并确认：

```powershell
cargo --version
rustc --version
```

## 构建

安装依赖：

```powershell
npm install
```

前端构建：

```powershell
npm run build
```

Tauri 开发运行：

```powershell
npm run tauri:dev
```

Tauri 打包：

```powershell
npm run tauri:build
```
