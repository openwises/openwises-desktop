# OpenWises Desktop

Cross-platform desktop client for OpenWises (macOS / Windows / Linux), built with Tauri + Rust.

OpenWises 跨平台桌面客户端（macOS / Windows / Linux），基于 Tauri + Rust 构建。

## Features / 核心特性
- Connect to self-hosted or community OpenWises nodes / 连接自部署或社区节点
- Local-first folder sync with temporary cloud workspace / 本机文件夹优先与临时云端工作区同步
- Built-in Claude & Codex terminal sessions with model/effort/permission controls / 内置 Claude 与 Codex 终端会话，支持模型、速度与权限控制
- One-click self-hosted node deployment / 一键自部署节点

## Build from Source / 本地构建
```bash
cd tauri
npm ci
npm test
npx tauri build
```

## License
Apache-2.0 — see [LICENSE](./LICENSE).
