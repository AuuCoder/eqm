# EQM Miner Toolkit

这个仓库现在定位为一个**可直接运行的 Equium Rust 挖矿工具包**，重点是把官方 `clients/cli-miner` 包装成更适合真实使用的版本。

当前已经补好的能力：

- 支持 `.env` 配置
- 支持私钥文件
- 支持私钥字符串导入
- 支持 `base58` 和 `hex` 私钥
- 支持前台运行
- 支持后台运行
- 支持异步结果输出到 `status.json` / `events.jsonl`
- 支持主网预检查，避免在主网状态异常时盲目启动

## 快速开始

1. 构建 miner

```bash
cargo build -p equium-cli-miner --release
```

2. 复制配置模板

```bash
cp .env.example .env
```

3. 编辑 `.env`

最小示例：

```env
EQUIUM_PRIVATE_KEY=你的私钥字符串
EQUIUM_PRIVATE_KEY_ENCODING=auto
EQUIUM_RPC_URL=https://mainnet.helius-rpc.com/?api-key=YOUR_KEY
```

4. 运行

```bash
./scripts/run-cli-miner.sh
```

## 常用方式

### 前台运行

直接在终端输出日志：

```bash
./scripts/run-cli-miner.sh
```

### 后台运行

`.env` 里加入：

```env
EQUIUM_BACKGROUND=1
EQUIUM_STATE_DIR=/tmp/equium-miner
```

然后运行：

```bash
./scripts/run-cli-miner.sh
```

### 异步获取结果

后台模式下推荐读这几个文件：

```bash
cat /tmp/equium-miner/status.json
tail -f /tmp/equium-miner/events.jsonl
tail -f /tmp/equium-miner/stdout.log
```

## 主网预检查

脚本在主网默认会先检查 Equium 配置账户是否可用。

如果主网当前仍未恢复，你会看到：

```text
Equium mainnet probe: NOT READY
...
Preflight check failed. Miner will not start until the Equium mainnet config is ready.
```

如果你希望它自动等待恢复后再启动，在 `.env` 里设置：

```env
EQUIUM_WAIT_FOR_READY=1
EQUIUM_READY_POLL_SEC=60
```

## 中文文档

详细中文说明见：

- [README_ZH.md](./README_ZH.md)

内容包括：

- `.env` 配置
- 私钥导入
- 前台/后台运行
- 异步结果读取
- 主网预检查
- 常见问题

## 主要文件

- `clients/cli-miner/src/main.rs`：Rust miner 主程序
- `scripts/run-cli-miner.sh`：统一启动脚本
- `scripts/check-equium-ready.mjs`：主网 readiness 探测
- `.env.example`：配置模板
- `README_ZH.md`：中文使用文档

## 安全提醒

- `.env` 可能包含真实私钥，绝对不要提交
- 私钥字符串不要粘贴到公开聊天、issue 或截图里
- 主网运行需要少量 SOL 作为手续费
