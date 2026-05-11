# Equium Rust Miner 中文使用说明

这份文档面向想直接使用 `clients/cli-miner` 的用户，重点说明：

- 如何使用 `.env` 配置
- 如何导入私钥字符串
- 如何前台或后台运行 miner
- 如何理解主网预检查
- 如何查看运行结果

## 1. 这个项目是什么

这个仓库里自带了官方 Rust CLI 矿工：

- 二进制入口：`clients/cli-miner`
- 启动脚本：`scripts/run-cli-miner.sh`

它的工作流程是：

1. 从 Solana RPC 读取当前挖矿轮次和 challenge
2. 在本地 CPU 上计算 Equihash
3. 用你的钱包签名并提交 `mine` 交易
4. 成功后把 EQM 奖励打到你的钱包 ATA

## 2. 准备条件

你至少需要：

- Rust 环境
- 一个可用的 Solana RPC
- 一个用于签名的私钥
- 少量 SOL 用于主网手续费

建议优先使用私有 RPC，例如 Helius，而不是公共主网 RPC。

## 3. 构建 miner

在仓库根目录执行：

```bash
cargo build -p equium-cli-miner --release
```

构建完成后，二进制位于：

```bash
./target/release/equium-miner
```

## 4. 推荐用法：`.env`

脚本会自动读取仓库根目录的 `.env` 文件。

先复制模板：

```bash
cp .env.example .env
```

然后编辑 `.env`。

## 5. `.env` 示例

最常用的主网配置如下：

```env
EQUIUM_PRIVATE_KEY=你的私钥字符串
EQUIUM_PRIVATE_KEY_ENCODING=auto
EQUIUM_RPC_URL=https://mainnet.helius-rpc.com/?api-key=YOUR_KEY
```

如果你的私钥是 Solana 常见的“一串字母数字”，通常就是 `base58`，你可以直接写：

```env
EQUIUM_PRIVATE_KEY_ENCODING=base58
```

如果你的私钥是十六进制：

```env
EQUIUM_PRIVATE_KEY_ENCODING=hex
```

支持的编码有：

- `auto`
- `base58`
- `hex`

## 6. 支持的钱包输入方式

目前支持两类：

### 方式 A：私钥文件

```env
EQUIUM_KEYPAIR=/path/to/id.json
```

也可以使用别名：

```env
EQUIUM_WALLET=/path/to/id.json
```

### 方式 B：私钥字符串

```env
EQUIUM_PRIVATE_KEY=你的私钥字符串
EQUIUM_PRIVATE_KEY_ENCODING=auto
```

如果同时提供 `EQUIUM_KEYPAIR` 和 `EQUIUM_PRIVATE_KEY`，miner 会报错，要求二选一。

## 7. 前台运行

如果你希望直接在终端看输出，不要开启后台模式。

确保 `.env` 里没有下面这行，或者把它设为 `0`：

```env
EQUIUM_BACKGROUND=0
```

然后直接运行：

```bash
./scripts/run-cli-miner.sh
```

前台模式下，日志会直接打印在当前终端。

## 8. 后台运行

如果你希望 miner 不阻塞当前终端，可以在 `.env` 里设置：

```env
EQUIUM_BACKGROUND=1
EQUIUM_STATE_DIR=/tmp/equium-miner
EQUIUM_STATUS_JSON=/tmp/equium-miner/status.json
EQUIUM_EVENTS_JSONL=/tmp/equium-miner/events.jsonl
EQUIUM_LOG_PATH=/tmp/equium-miner/stdout.log
```

然后运行：

```bash
./scripts/run-cli-miner.sh
```

它会输出：

- `pid`
- 日志文件位置
- `pid_file`

## 9. 异步结果读取

如果你希望上层程序异步读取结果，推荐读取这两个文件：

### 状态快照

```bash
cat /tmp/equium-miner/status.json
```

它会包含：

- 当前状态
- 当前轮次
- 最近一次签名
- 最近一次算力
- 已挖块数
- 累计奖励

### 事件流

```bash
tail -f /tmp/equium-miner/events.jsonl
```

事件文件会持续追加 JSON 行，例如：

- `round_started`
- `block_mined`
- `submit_failed`
- `session_complete`

## 10. 主网预检查

脚本在主网默认会先做预检查，确认 Equium 主网配置账户是否真的可用。

如果主网配置未恢复，脚本会直接退出，而不会继续启动 miner。

你会看到类似输出：

```text
Equium mainnet probe: NOT READY
  rpc: ...
  program: ...
  config: ...
  reason: ...
Preflight check failed. Miner will not start until the Equium mainnet config is ready.
```

这不是脚本崩溃，而是故意拦截，避免白跑。

## 11. 自动等待主网恢复

如果你不想每次手动重试，可以在 `.env` 里加：

```env
EQUIUM_WAIT_FOR_READY=1
EQUIUM_READY_POLL_SEC=60
```

然后运行：

```bash
./scripts/run-cli-miner.sh
```

这样脚本会每隔 60 秒检查一次，主网一恢复就自动开始挖矿。

## 12. 手动检查主网状态

你也可以单独执行检查脚本：

```bash
node ./scripts/check-equium-ready.mjs --json
```

如果返回：

```json
{
  "ready": false
}
```

说明当前主网仍不可用。

## 13. 常用环境变量

### 基础配置

- `EQUIUM_PRIVATE_KEY`
- `EQUIUM_PRIVATE_KEY_ENCODING`
- `EQUIUM_KEYPAIR`
- `EQUIUM_WALLET`
- `EQUIUM_RPC_URL`
- `EQUIUM_PROGRAM_ID`

### 运行控制

- `EQUIUM_MAX_BLOCKS`
- `EQUIUM_BACKGROUND`
- `EQUIUM_WAIT_FOR_READY`
- `EQUIUM_READY_POLL_SEC`

### 文件输出

- `EQUIUM_STATE_DIR`
- `EQUIUM_STATUS_JSON`
- `EQUIUM_EVENTS_JSONL`
- `EQUIUM_LOG_PATH`
- `EQUIUM_ENV_FILE`

## 14. 常见问题

### 1. 私钥是一串字母数字，应该选什么编码？

大概率选：

```env
EQUIUM_PRIVATE_KEY_ENCODING=base58
```

如果你不确定，可以先用：

```env
EQUIUM_PRIVATE_KEY_ENCODING=auto
```

### 2. 为什么脚本一启动就退出？

常见原因有：

- 主网 preflight 检查未通过
- 私钥格式不对
- RPC 不可用
- 同时配置了 `EQUIUM_KEYPAIR` 和 `EQUIUM_PRIVATE_KEY`

### 3. 为什么没有开始挖矿？

如果看到 `Equium mainnet probe: NOT READY`，说明不是你本地问题，而是目标主网配置当前不可用。

### 4. 程序会自动创建收款 ATA 吗？

会。首次成功挖矿时，如果目标 ATA 不存在，链上程序会自动创建。

### 5. 会自动创建钱包吗？

如果你用的是 `keypair 文件` 模式，而且文件不存在，脚本会自动生成一个本地钱包文件。

如果你用的是 `EQUIUM_PRIVATE_KEY` 模式，就不会自动生成，因为你已经显式提供了私钥。

## 15. 安全提醒

- `.env` 里可能包含真实私钥，绝对不要提交到 Git
- 不要把私钥截图、粘贴到公开聊天或 issue
- 不要把带私钥的日志文件分享给别人
- 主网模式下每次提交交易都要消耗少量 SOL

## 16. 最简启动示例

`.env`：

```env
EQUIUM_PRIVATE_KEY=你的私钥字符串
EQUIUM_PRIVATE_KEY_ENCODING=base58
EQUIUM_RPC_URL=https://mainnet.helius-rpc.com/?api-key=YOUR_KEY
EQUIUM_WAIT_FOR_READY=1
EQUIUM_READY_POLL_SEC=60
```

运行：

```bash
./scripts/run-cli-miner.sh
```

如果主网还没恢复，它会持续检查；恢复后会自动开始挖矿。
