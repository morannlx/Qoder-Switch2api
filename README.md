# Qoder-Switch2api

Qoder（**国内版 Qoder CN / 国际版 Qoder**）多账号切换 + OpenAI / Anthropic 兼容反代。

界面与架构参考 [WorkBuddy-Switch2api](https://github.com/cv-superding/WorkBuddy-Switch2api)，Qoder 协议参考
[qoder2api](https://github.com/jyao0708/qoder2api)（Go）与 [Qoder-Switch](https://github.com/70548887/Qoder-Switch)（Rust/Tauri），
并针对**国内 / 国际双版本**做了账号池、认证文件、进程与域名的完全隔离。

```
┌──────────────────────────────────────────────────────────────┐
│  WebUI (React + TS + Tailwind，:8787)                         │
│  账号管理 / 积分统计 / Token 统计 / API 反代 / 会话管理 / 设置   │
├──────────────────────────────────────────────────────────────┤
│  Node 服务端 (Express，:8787)                                  │
│  ├─ /api/*            WebUI 后端                              │
│  ├─ 账号池            加密存储 · 轮转 · 冷却 · 续期              │
│  ├─ 切换器            读写 Qoder 客户端登录态 + 重启进程          │
│  └─ 反代网关          国内版 :7891 · 国际版 :7892               │
│      POST /v1/chat/completions   OpenAI Chat（流式/非流式）     │
│      POST /v1/responses          OpenAI Responses（Codex CLI） │
│      POST /v1/messages           Anthropic Messages（Claude Code）│
│      GET  /v1/models · GET /healthz · GET /usage-stats        │
└──────────────────────────────────────────────────────────────┘
```

## 界面预览

> 截图使用演示数据，不代表真实账号信息。

![账号管理](docs/screenshots/accounts-light.png)

![API 反代](docs/screenshots/api-proxy-light.png)

<details>
<summary>暗色模式</summary>

![暗色模式](docs/screenshots/dark-mode.png)

</details>

## 功能

| 模块 | 说明 |
|---|---|
| 双版本账号池 | 国内版（Qoder CN，`*.qoder.com.cn`）与国际版（Qoder，`*.qoder.sh` / `qoder.com`）账号、认证文件、进程、域名完全独立，账号页用标签页分开 |
| 账号添加 | ① OAuth 设备流登录（PKCE S256，自动打开浏览器 + 轮询授权）② 导入本机客户端登录态 ③ 手动添加 PAT / IDE token ④ 备份文件导入 |
| 备份与迁移 | 导出账号 JSON，可选包含完整登录态；导入后可直接用于反代，也可只迁移账号信息 |
| 账号切换 | 把目标账号写入 Qoder 客户端登录态（新版 `auth.v1.dat` / 旧版 `state.vscdb`）并重启客户端；切换前自动备份，四步进度反馈 |
| OpenAI / Anthropic 反代 | 账号池轮转（额度优先 + round-robin）、失败冷却 120s、401/403 自动续期换号、按档位独立监听；流式 usage 与缓存命中完整下发 |
| ZCode 一键接入 | 写 `~/.zcode/v2/provider_config.json`（provider 规则 + 每模型 `contextWindow` + 模型清单），上下文条、缓存命中率与模型菜单一次配好；复用既有 provider 与模型条目，不打断已有选择 |
| 积分与签到 | Credits 额度 / 套餐 / 到期监控；campaigns 每日签到（批量 + 自动定时，幂等） |
| Token 统计 | 今日 / 近 7 日 / 近 15 日 / 近 30 日 / 总消耗窗口，输入输出趋势图（Recharts），按账号 / 模型 / API 分布，落盘可查 |
| 会话管理 | 发现本机工作区与聊天历史（`lingma.chat.localHistory.*`），导出 JSON / Markdown |
| 桌面托盘 | 关闭窗口可收进系统托盘，WebUI / 反代 / 自动签到继续运行；托盘菜单可显示窗口或退出 |
| 安全 | 账号库 AES-256-GCM 加密存储（机器密钥派生）；客户端 OSCrypt 密钥仅在本机经 DPAPI 解出，不出内存 |

## 快速开始

提供两种运行方式，**功能完全一致**（同一套 React 前端 + 同一套业务逻辑）：

### 方式一：Node 服务模式（无需 Rust，开箱即用）

```bash
# 环境要求：Node.js >= 22.5（使用内置 node:sqlite 读取客户端数据库）
npm install
npm run dev        # 开发模式（前端 5173 + 后端 8787）
npm run build      # 生产构建
npm start          # 单端口托管前端 + API + 反代 → http://127.0.0.1:8787
```

也可以直接从 [Releases](https://github.com/cv-superding/Qoder-Switch2api/releases) 下载：

- **安装版（推荐）**：`Qoder-Switch2api_<版本>_x64-setup.exe`，按用户安装、无需管理员权限，带开始菜单快捷方式与卸载程序；卸载不会删除 `~/.qoder-switch/` 数据
- **便携桌面版**：`qoder-switch2api.exe`
- **仅本地服务**：`qoder-server.exe`，浏览器访问 `http://127.0.0.1:8787`

### 方式二：Tauri 桌面模式（Rust 后端，同参考项目 WorkBuddy-Switch2api 形态）

```bash
# 环境要求：Rust 工具链（rustup 安装）+ Node.js >= 22.5
#   Windows 需要 MSVC 链接器（Visual Studio Build Tools 的 C++ 工作负载），
#   或使用 windows-gnu 工具链（rustup toolchain install stable-x86_64-pc-windows-gnu）
npm install
npm run desktop:dev    # 开发模式（Vite 5173 + Tauri 窗口，热重载）
npm run desktop:build  # 产出安装包（src-tauri/target/release/bundle/nsis|msi）
```

Rust 版内置同一 Web 服务（127.0.0.1:8787，/api/* + 嵌入式前端），反代与 Node 版行为一致。

### 使用步骤

1. **账号管理** → 「OAuth 登录」或「导入本机账号」（自动读取本机已安装的 Qoder 客户端登录态）
2. **API 反代** → 打开「启用国内版接口」，监听地址默认 `127.0.0.1:7891`
3. 客户端接入：`http://127.0.0.1:7891/v1`（OpenAI 兼容）；Codex CLI 用 `/v1/responses`；Claude Code CLI 设 `ANTHROPIC_BASE_URL=http://127.0.0.1:7891`
4. **ZCode**：反代页「ZCode 客户端」卡片点「接入 ZCode」（或先退出 ZCode 后执行 `npm run zcode`）。
   它会写入 provider 规则与每个模型的上下文窗口——少了窗口，ZCode 的上下文条会按默认 2e5 显示。
   接入前必须完全退出 ZCode，它运行时会重写 `~/.zcode/v2/provider_config.json`。

反代端口可在页面修改；API Key 可留空（任意 Key 可用）或设置后要求 `Authorization: Bearer <key>`。
监听端口被占用时，反代页会直接显示失败原因，修改端口后保存即可重试。

## 目录结构

```
├── src-tauri/                # Tauri Rust 壳层（桌面模式）
│   ├── src/
│   │   ├── main.rs / lib.rs  # 入口：Web 服务 + 反代调度 + 自动签到
│   │   ├── editions.rs       # 国内/国际档位定义（端点、目录、进程名）
│   │   ├── paths.rs          # 数据目录与客户端路径解析
│   │   ├── crypto.rs         # AES-GCM（账号库）+ OSCrypt/DPAPI（客户端登录态）
│   │   ├── store.rs          # JSON 加密持久化（原子写）
│   │   ├── switcher.rs       # 客户端账号切换（备份→杀进程→写凭证→重启）
│   │   ├── sessions.rs       # 工作区/聊天历史发现与导出
│   │   ├── qoder/            # cosy.rs / chat.rs / oauth.rs / account.rs / info.rs
│   │   ├── proxy/            # gateway.rs（OpenAI/Anthropic 网关）+ usage.rs
│   │   ├── api.rs            # WebUI REST API
│   │   └── state.rs          # 共享状态
│   ├── icons/                # 应用图标（npm run icon 重新生成）
│   └── tauri.conf.json
├── server/                  # Node 后端（ESM，服务模式）
│   ├── index.js             # 入口：Web 服务 + 反代调度 + 自动签到
│   ├── editions.js          # 国内/国际档位定义（端点、目录、进程名）
│   ├── paths.js             # 数据目录与客户端路径解析
│   ├── crypto.js            # AES-GCM（账号库）+ OSCrypt/DPAPI（客户端登录态）
│   ├── store.js             # JSON 加密持久化（原子写）
│   ├── switcher.js          # 客户端账号切换（备份→杀进程→写凭证→重启）
│   ├── sessions.js          # 工作区/聊天历史发现与导出
│   ├── qoder/
│   │   ├── cosy.js          # Cosy 签名协议（AES-128-CBC + RSA + MD5 + 自定义 base64）
│   │   ├── chat.js          # 双后端：legacy SSE 流式 + Cloud Agents PAT
│   │   ├── oauth.js         # OAuth 设备流（登录/轮询/续期）
│   │   ├── account.js       # 账号池（轮转/冷却/分组/续期）
│   │   └── info.js          # 额度/套餐/签到/模型列表
│   ├── proxy/
│   │   ├── gateway.js       # OpenAI/Anthropic 兼容网关（每档位一实例）
│   │   ├── models.js        # 模型别名解析 + /v1/models 目录（与 ZCode 接入同源）
│   │   └── usage.js         # 用量统计
│   ├── zcode.js             # ZCode 接入：provider 规则 + 每模型 contextWindow
│   ├── __tests__/           # ZCode 接入与 usage 契约回归测试（npm test）
│   └── routes/api.js        # WebUI REST API
├── src/                     # React 前端
│   ├── App.tsx              # 布局 + 路由（左侧导航，双版本入口）
│   ├── pages/               # 账号/反代/Token/积分/会话/设置
│   ├── components/          # 账号卡片、OAuth/切换/添加/备份对话框
│   └── lib/                 # API 客户端、类型、主题
├── docs/API-PROXY.md        # Qoder 协议与反代实现细节
├── scripts/
│   ├── smoke-ssr.mjs        # SSR 冒烟测试（npm run smoke）
│   ├── proto-check.mjs      # 反代协议契约自检（npm run test:proxy）
│   └── zcode-apply.mjs      # 命令行接入 ZCode（npm run zcode）
```

## 数据与凭证存放

| 数据 | 位置 |
|---|---|
| 账号库（加密） | `~/.qoder-switch/accounts.json` |
| 反代配置 / 设置 | `~/.qoder-switch/settings.json` |
| 用量统计 / 签到日志 | `~/.qoder-switch/usage.json` / `checkin.jsonl` |
| 会话导出 | `~/.qoder-switch/exports/` |
| Qoder CN 客户端登录态 | `%APPDATA%/com.qodercn.app.stable/auth.v1.dat`（或 `QoderCN` / `Qoder CN`） |
| Qoder 国际版客户端登录态 | `%APPDATA%/com.qoder.app.stable/auth.v1.dat`（兼容旧版 `%APPDATA%/Qoder`） |

> 账号凭证等同密码，请勿分享备份文件。本工具不上传任何数据到第三方服务器。

## 端点说明（已实测验证）

| 用途 | 国内版（Qoder CN） | 国际版（Qoder） |
|---|---|---|
| OAuth 登录页 | `qoder.com.cn/device/selectAccounts` | `qoder.com/device/selectAccounts` |
| OpenAPI（账号/额度/签到） | `openapi.qoder.com.cn` | `openapi.qoder.sh` |
| 流式对话（Cosy SSE） | `gateway.qoder.com.cn/algo/api/v2/service/pro/sse/agent_chat_generation` | `api3.qoder.sh/algo/api/v2/service/pro/sse/agent_chat_generation` |
| Cloud Agents（PAT） | `api.qoder.com.cn/api/v1/cloud` | `api.qoder.com/api/v1/cloud` |
| Token 续期 | `POST /api/v1/deviceToken/refresh` | 同左 |

国内版端点来自阿里云官方防火墙白名单与多个开源项目交叉验证；国际版端点来自 qoder2api 与 Qoder 官方
Cloud Agents 文档。个别未公开字段（如 CN 版 OAuth client_id）标注为推断，可在「设置 → API 端点覆盖」中修改。

## 已知限制

- **客户端切换写路径已做 round-trip 验证，但未做跨账号实测**（会终止用户正在运行的 Qoder 进程，需自行确认后使用）；切换前会自动备份 `auth.v1.dat` / `state.vscdb` 到同目录 `.bak-<时间>`。
- macOS / Linux 的客户端登录态加密密钥在系统钥匙串中，暂不支持自动读写（可 OAuth 登录 / 手动添加账号，反代功能不受影响）。
- `request_set_id` 字段实测会导致国内版网关挂起，已从请求体中移除（见 docs/API-PROXY.md）。
- 国际版 legacy 流式端点（api3.qoder.sh）按 qoder2api 移植，未持国际版账号实测。
- ZCode 的上下文条依赖两个来源：每次请求的 usage（网关已下发）与本地模型配置里的
  `contextWindow`（接入时写入）。**改过反代端口后要重新接入一次**，否则 ZCode 仍指向旧地址。
- 不在上游模型目录里的模型（用户手动添加的额外模型，如 `qoduck`）无法得知真实窗口，
  接入时不会被写入 `contextWindow`；这类模型在 ZCode 里会按默认 2e5 显示上下文条。

## 更新日志

### v1.1.40

修复 ZCode 请求必然失败：上游对独立 `system` 角色做了内容审查。

从 ZCode 抓到的真实请求是 118KB / 9 条消息 / 89 个工具 / `thinking` +
`reasoning_effort=max`。逐项二分后发现**唯一决定成败的是 system 消息的
内容**：

- 同一段 2480 字符内容，作为 `system` 发出 → 稳定 403
  （`code 10605` / `serviceAvailable:false` / `subCode RESOURCE_LIMIT`）
- 同样内容并入首条 `user` 消息 → 稳定 200

字节数、消息数、工具数、思考参数全都相同。所以这不是容量问题，是上游对
system 角色的内容审查，只是它借用了 `RESOURCE_LIMIT` 这个错误码，看起来
像"模型不可用"。

- `legacyMessages` 不再以独立 `system` 角色发送：把 system / developer 内容
  折叠进首条 user 消息的文本前缀（保留图片等其它分片）；只有 system 没有
  user 的极端情况单独补一条 user 承载
- Node / Rust 双后端同步
- 实测：原本 100% 失败的 48KB 请求，修复后连续 3 次全部 200
- 补测试：system 分支必须 continue（不能落到通用 else 被原样透传）

### v1.1.39

容量限制改为网关内部消化，不再让客户端看到 503。

上一版把容量限制归类成「可重试」，对外返回 503——方向对，但粒度太粗：
ZCode 收到 503 后自己重试 3 次就放弃，用户看到的就是「一直失败」。而上游
这类限流（`isQueued:false, serviceAvailable:false, retryAfterSeconds:30`）
往往只持续几秒到十几秒。

- 容量限制时网关内部退避重试：所有账号轮一遍后等 4 秒再轮一遍，共 3 轮
  （最多约 8 秒），把短暂抖动吸收掉；3 轮后仍失败才返回 503
- 每轮重试前重置已试账号集合，允许重新使用所有账号
- 循环上限从 3 提到 `CAPACITY_RETRY_ROUNDS * 3`，保证有重试机会
- Node / Rust 双后端同步（`CAPACITY_RETRY_ROUNDS` / `CAPACITY_RETRY_DELAY_MS`）
- 补测试：两个路径都有等待重试、循环次数覆盖多轮
- 实测：连续 10 次请求全部 200；HungerG 也正常

### v1.1.38

修复容量限制时不会真正换号，导致同一个账号反复撞同一堵墙。

账号池按「额度剩余」分档选号（同级才 round-robin）。当两个账号额度不同时
（实测 5000 vs 4700），每次都会选中额度高的那个，另一个从不参与。于是上游对
该账号限流时，网关连续 10 次都压在同一号上失败——虽然已经在换号重试，但实际
选出来的永远是同一个账号。

- 新增 `pick(edition, { excludeIds })` / `pick_excluding`（Node / Rust 同步）：
  选号时排除本轮已失败的账号
- 反代两条路径（流式 / 非流式）都记录 `triedIds`，容量限制后强制换号
- 实测：真实两个账号下，第 1 次选「墨染_nlx」，第 2 次正确换到「nick8929070079」
- 补测试：额度分档默认选高额度号、排除后必须换到另一个、全部排除返回 null

### v1.1.37

修复上游容量限制被误判为鉴权失败，导致 ZCode 整个 provider 被弃用。

Qoder 用 HTTP 403 表达**两种完全不同的失败**：

- `body.code 10605` / `subCode RESOURCE_LIMIT` —— 模型容量受限（`isQueued` /
  `queueCount` / `serviceAvailable` / `waitTime`），token 完全有效，等一会儿或
  换个账号就好；
- 真正的 403 —— 鉴权/权限问题。

之前网关把所有 403 都当鉴权失败：先续 token（对容量限制无用），再把健康账号打进
冷却，最后**把 403 原样透传**。ZCode 见到 403 判定 `auth_failed` +
`retryable=false`，于是把整个 provider 标记为不可用——连本来正常的
`deepseek-flash` 也跟着报错，这就是「反代一直报错」的原因。

- 新增容量限制识别（`isCapacityLimited` / `capacityDetail`，Node / Rust 同步）：
  命中 `RESOURCE_LIMIT` / `code 10605` / `isQueued` / `serviceAvailable:false` /
  `queueType` 判为容量问题
- 容量限制的处理：**不冷却账号、不续 token**，换号继续轮转；对外报 **503**
  （可重试）而不是 403
- 错误文案带上排队实况：「上游容量不足：模型 X 当前不可用（排队 6684 个请求，
  预计等待 272s，30s 后可重试）」
- 新增 `server/__tests__/capacity.test.mjs`（4 个断言）：排队与服务不可用都识别、
  真鉴权 403 不误判、排队信息解析、无字段时回退
- 实测：`deepseek-flash` 与 `HungerG` 经网关均返回 200

### v1.1.36

上下文窗口改用模型支持的最大档（1M），不再是默认档的输入预算 180K。

上游模型目录里每个模型都带 `context_config`（200K / 400K / 1M 三档可切换，
默认 200K），而 `max_input_tokens`（180000）只是**默认档下的输入预算**。
之前把 180000 当成模型的窗口广播出去，ZCode 的上下文条在 180K 就接近满格，
实际这些模型都支持 1M。

- 新增 `contextMaxTokens`：`context_config` 各档 token_count 的最大值
  （Node / Rust 同步解析）
- `/v1/models` 与 `/api/zcode/models` 的 `context_length` / `max_input_tokens` /
  `limit.context` / `properties.contextWindow` 改为最大档（1M）
- 实测依据：向免费模型发送 280,081 tokens 的输入，上游正常返回
  （`prompt_tokens: 280081`），证明上游并不按请求里声明的
  `max_input_tokens` 硬拦截，1M 档真实可用
- 无 `context_config` 的条目（auto / lite 内置、额外放行模型）回退 180000

### v1.1.35

ZCode 接入的模型清单改为 workbuddy 式表格视图：一行一个模型，列是
模型 ID / 名称 / 消费倍率·优惠 / 模型能力 / 上下文窗口 / 最大输出 / 思考档位，
表头带「全选 / 全不选 / 反选」与已选计数，右上角「刷新模型清单」立即重取上游。

- 新增清单来源横幅：上游拿到过 → 绿色「✓ 当前为通过 API 获取的最新数据（刷新时间
  · 来源 上游 API · /algo/api/v2/model/list）」；只有内置默认 → 黄色警示
  「模型、倍率数据可能不一致」；网关版本太旧没返回来源字段时给中性提示
- 思考档位列：efforts 逐个成芯片（当前默认档高亮），下方标注「默认 high · 可关闭思考」
  ——默认档位与可否关闭来自上游 `thinking_config`（Node / Rust 同步解析）
- 倍率列：免费模型绿色「限时免费 0.00x」；促销期展示原倍率（`1x（原 1.5x）`）
- 模型能力列：视觉 / 工具 / 推理徽标，不具备的能力置灰而不是隐藏
- `modelCatalogForProxy` 返回 `{ models, fetchedAt, upstreamOk, sourcePath }`，
  两个调用点（/zcode/models、/zcode/apply）同步适配
- 默认采样参数列未做：Qoder 上游不按模型下发 temperature / top_p，画一列「—」是噪音；
  等上游有数据再加

### v1.1.34

模型目录补齐上游元数据：消耗倍率与按模型的真实上下文窗口。参考 workbuddy 反代的
credits 字段（`x0.34 credits`）与富模型条目。

上游模型接口实际返回的字段远比之前用的多：`price_factor`（倍率）、`original_price_factor`
（促销原价）、`max_input_tokens`（按模型 96K–1M 各不相同）、`context_config`（200K/400K/1M
可切换档位）、`thinking_config`（推理档位）、`is_free` / `is_lite_plan`。之前只取了
id/名称/两个布尔值，剩下的全部丢弃——于是 `/v1/models` 的上下文窗口写死 180000，
倍率更是完全没有。

- `normalizeModel` 保留上述全部字段（Node / Rust 同步）
- `/v1/models` 新增：`credits`（`x0.10`，促销期 `x0.10（原 x0.50）`）、`price_factor`、
  `is_free` / `is_lite_plan` / `is_default`、`reasoning_efforts`、`context_windows`；
  `context_length` / `max_input_tokens` / `limit.context` 改为该模型的真实窗口
- `/api/zcode/models` 与 ZCode 接入同样带倍率；写入 ZCode 的 `properties.contextWindow`
  改为真实窗口（Qwen4-Max 是 1M，DeepSeek-V4-Pro 是 96K，不再一律 180000）
- 反代页模型勾选列表显示倍率徽标，按折扣分色：免费绿、≤0.3 蓝、≥0.8 琥珀
- 已知限制：`/v1/models` 里 `auto` / `lite` 两个内置条目与「额外放行模型」没有上游
  元数据，无倍率、窗口回退 180000
- Node / Rust 双后端同步，补倍率展示与免费判定测试

### v1.1.33

ZCode 接入增强：支持从上游获取模型清单、勾选后导入，并精简 Token 统计后端。

**ZCode 接入优化**：
- 新增 `/zcode/models` 接口返回可导入的模型清单（来自上游 `/v1/models`），包含 id/名称/上下文窗口/能力标记
- UI 支持勾选模型后导入：默认全选 + 全选/全不选/反选按钮，只写入选中模型的规则与上下文窗口
- 模型清单以「可读」id 展示（优先用 display name，如 `DeepSeek-Flash`；解析不到时退回上游 key）
- 移除已废弃的「消耗窗口」卡片，页面结构更简洁

**Token 统计精简**：
- 移除后端 `windows` 字段（今日/7/15/30 日口径），保留 `totals` / `activity` / `heatmap` / `modelDaily` 等核心数据
- 热力图 tooltip 改为百万单位显示（如 `582.4M tokens`），避免长串数字
- Node / Rust 双后端同步清理，各补 2 个新测试验证行为

### v1.1.32

Token 统计新增时间窗口：今日消耗、近 7 日、近 15 日、近 30 日、总消耗。

这几种口径不能从明细算：明细只保留最近 5000 条，跑满后早期记录会被裁掉。以前「总请求 / 输入 / 输出」
就是拿明细统计的，于是跑得越久、数字反而越小，总消耗永远算不准。

- 新增按天汇总 `rollup`（每档位一份）+ 终身累计 `lifetime`，窗口统计与总消耗只认这两份数据
- 今日 / 近 7 日 / 近 15 日 / 近 30 日按**自然日**计算（今日含此刻为止的全部请求），与「总消耗」并列展示，
  每个窗口带请求数与占比
- 终身累计只增不减：明细被裁剪、按天数据超出保留期后，总消耗都不受影响
- 每日趋势图改为读按天汇总，明细裁剪后不再缺前半段
- 老数据自动迁移：首次读取时用现有明细回填一次 rollup，重复读取不会重复累加
- 按模型 / 按账号分布仍基于明细（只关心近期），卡片副标题标明明细覆盖的起始日期与条数
- Token 数量分级显示到 B（十亿级不再写成 2401.2M）
- Node / Rust 双后端数据结构与口径一致，各补 5 个与 7 个单元测试
  （`npm test` / `cargo test usage::`）：窗口包含关系、裁剪后总量不变、迁移幂等、档位隔离

### v1.1.31

ZCode 适配：把「上下文条不显示」这件事从协议层到客户端配置一次修齐。ZCode 的上下文条由
`contextUsed / contextWindow` 算出，前者只来自每次请求的 usage，后者只来自本地 provider 配置；
两者缺任何一个都不会显示，缺窗口时会按默认 2e5 显示（与实际窗口不符）。

- 修复流式请求丢 usage：`/v1/chat/completions` 之前收集了 usage 却从不发出。现在按 OpenAI 的
  `include_usage` 契约在 finish 帧之后、`[DONE]` 之前补一帧 `choices: []` 的 usage 块 ——
  ZCode / Cherry Studio / LobeChat 都只认这一帧，挂在带 choices 的块上会被直接丢弃
- 修复 `/v1/messages` 假流式：原先等上游整段生成完再一次性吐块，首字延迟等于整段生成时间。
  现在边收边发，thinking → text → tool_use 按序开闭，每个块都有配对的 `content_block_stop`
- 缓存命中数不再丢失：`cachedTokens` 写进 `prompt_tokens_details.cached_tokens` 及
  `cache_read_input_tokens` / `cached_tokens` 别名，上下文条与命中率才有数
- Anthropic usage 语义修正：`input_tokens` 改为**未命中缓存**部分，客户端按
  `input + cache_read + cache_creation` 相加才是整段上下文；照抄上游 OpenAI 口径会让上下文看起来翻倍
- `/v1/responses` 补 `input_tokens_details.cached_tokens` 与 `output_tokens_details.reasoning_tokens`
- `/v1/models` 补上下文窗口与能力元数据：`context_length` / `max_input_tokens` / `limit.context` /
  `capabilities` / `input_modalities` 等多种拼写同时给出，客户端读哪种都能拿到 180000
- 新增 **ZCode 一键接入**（反代页新卡片）：写入 `~/.zcode/v2/provider_config.json` 的 provider 规则
  与**每个模型的 `properties.contextWindow`**；按稳定 providerId 定位，重复写入不堆叠，其他 provider、
  顺序与模型规则逐字保留；同 baseUrl 的既有 provider（如用户手动加的）会被复用而不是新建一条
- ZCode 接入复用用户已有的模型条目（`qwen3.8-flash` 与网关的 `qfmodel` 视为同一模型），
  只补窗口，不改变他的模型选择与历史记录
- ZCode 运行时会重写这份配置，因此写入前检测进程并拒绝（提示先退出 ZCode）
- Node / Rust 双后端同步上述协议修复

### v1.1.30

- 修复手机号不显示：上游 userinfo 的手机号字段是 `security_mobile`，旧版只读 `phone` 导致入库为空；登录解析补回退，账号列表首次加载自动回填缺失手机号（Node / Rust 同步）
- 新增账号重命名：更多菜单「重命名」设置备注名（存 `label`），卡片与积分统计优先显示备注名，留空恢复上游账号名；不影响登录与切换

### v1.1.29

- 修复切换账号 / 更新检查时闪现 cmd 黑窗：`reg` 查询系统代理与 `runtime-info` 原生桥调用未隐藏控制台
- 启动客户端与原生桥调用统一使用 `CREATE_NO_WINDOW`，Windows 下不再弹窗

### v1.1.28

- 修复国际版签不到每日奖励：活动接口要求**真实机器身份**（官方 `runtime-info` 原生桥输出），缺机器头或发派生假头时服务端会把「每日领取 100 Credits」整条过滤，只剩营销活动
- 新增机器身份桥接（Node / Rust 同步）：调用已安装客户端自带的 `resources/umid/runtime-info`，取到真实身份后才发送 `Cosy-Machine*` 头，身份按机器缓存 30 分钟
- 已用真实国际版账号验证：活动列表出现 `CLAIMABLE` 签到行并成功领取 +100 Credits
- 账号卡片「客户端当前」标识改为渐变高亮 + 呼吸点，更醒目

### v1.1.27

- 自动签到默认开启，默认时间改为 10:00（国内版每日刷新时间）
- 升级旧配置时自动把「关闭 + 9:00」迁移为「开启 + 10:00」，只迁移一次；之后手动关闭不会被重置
- 调度器启动后会立即检查一次，10:00 后启动也能当天补签；失败继续按 10 分钟重试
- Node / Rust 同步迁移逻辑，避免新装用户仍需要手动打开自动签到

### v1.1.26

- 对照 cpa-multi-plugins / qoder2api-hub / QoderGateway / Qoder-Daily / Qoder-Switch 复核签到、额度、更新和反代实现
- 修复更新包 SHA-256 丢失导致镜像与校验全部失效；独立服务版更新时改为下载 `qoder-server.exe`，不会把服务版替换成桌面版
- 修复切换时客户端未真正关闭仍写入登录态并提示成功；自定义数据目录不再按全局进程误杀另一个 Qoder
- 修复上游计划受限（code 112）与空流被当作成功：现在会换号/报错，不再返回空完成
- Anthropic `/v1/messages` 的工具定义转换为 OpenAI function 格式，Claude Code 工具调用兼容性提升
- 额度已标记用尽的账号不再优先参与轮转；积分刷新失败会明确提示，不再一律 toast 成功
- 修复 Rust「上次续期」状态永远为空，并补充更新摘要与 Anthropic 工具转换单元测试

### v1.1.25

- 应用内更新不再闪黑窗：旧的 `.cmd` 每 500ms 拉起 `tasklist`/`powershell` 的循环，改为单个隐藏 PowerShell 完成等待、替换和重启
- 更新脚本不会再留下多个临时 cmd 窗口或脚本进程
- 复核 Node / Rust 国内版 `auth.v1.dat`：认证上下文、schema、Token、到期时间均与 Qoder CN 真实登录态逐字一致
- 复核 Qoder CN 自定义目录与启动器解析：可正确定位 `F:\AdobeAll\Qoder CN\.qoder-versions\...\Qoder CN.exe`

### v1.1.24

- 修正国内版新建 `auth.v1.dat` 的 `authenticationContext`：实测值应为 `https://qoder.cn + openapi.qoder.com.cn + 732aef47… + prod`
- OAuth 登录后的国内版账号现在可直接切换，不再需要先在 Qoder CN 手动登录一次
- 保留 v1.1.23 的进度去重、自定义安装目录识别与启动器解析修复
- Node / Rust 生成结果均与 Qoder CN 客户端真实登录态逐字比对通过

### v1.1.23

- 修复切换进度重复显示：同一步骤的 running/done 现在按名称合并，只保留最新状态
- 修复自定义目录安装的 Qoder CN 检测不到：从 Windows 卸载注册表定位安装目录，并解析启动器 `state.ini` 得到实际运行的版本化 exe
- 修复重启失败仍提示「客户端正在启动」：现在会明确提示登录态已写入但需要手动打开
- 国内版新建 `auth.v1.dat` 使用 Qoder CN 自己的 OAuth client_id，减少客户端认证上下文不匹配
- Node 与 Rust 同步实现，进度、手动启动提示和 exe 探测保持一致

### v1.1.22

- 修复 OAuth 登录后切换客户端仍提示「未找到客户端登录态文件」：国内/国际客户端即使从未手动登录过，也会基于 `Local State` 自动创建 `auth.v1.dat` 并写入目标账号
- 新建登录态会补齐官方 `authenticationContext`、用户信息和 Token 到期时间，兼容 Qoder 客户端校验
- 客户端数据目录不存在或尚未生成加密密钥时，错误提示会明确区分「未安装/未打开」与「未登录」
- 已在隔离客户端目录中分别验证 Node 与 Rust 的新建登录态流程

### v1.1.21

- Windows 安装包：新增 NSIS 安装程序（按用户安装，无需管理员权限），自动创建开始菜单/桌面快捷方式，并带卸载程序
- 安装版与便携版并存：Release 同时提供 `setup.exe` 安装包、`qoder-switch2api.exe` 便携桌面版和 `qoder-server.exe` 独立服务
- 安装包内置 WebView2 引导安装，Win10/11 首次安装会自动补齐运行环境
- 安装/卸载不会删除 `~/.qoder-switch/` 中的账号与配置，卸载后重新安装可继续使用

### v1.1.20

- 修复 v1.1.19 把 Qoder SSE 正常结束（无 `[DONE]`）误判为截断，导致真实反代请求返回 502
- OpenAI Chat Completions 改为真流式输出：Node 与 Rust 都按上游 chunk 实时下发，首字延迟从整段生成后降到约 1 秒；支持流中换号、客户端断连即停止上游
- 自动签到在独立服务模式（`qoder-server.exe`）也会启动调度，不再只是设置页开关；默认改为 10:00（活动刷新时间），未成功持续重试，无凭证账号跳过，执行前自动续期
- 设置页新增「上次自动签到」结果与「Token 自动续期」开关及上次续期结果
- 新增 Token 自动续期：每 6 小时检查反代账号，48 小时内过期的 Token 自动续期；跳过客户端当前账号和桌面端专用账号，避免登录态互相覆盖
- 签到成功后积分、签到状态、日志同步刷新；Rust 端补充自动签到/续期状态接口
- 参考项目扩充到 12 个，新增 QoderGateway、Qoder-Daily、qoder-checkin 等签到与网关实现

### v1.1.19

- 修复签到活动列表被 `forceRefresh` 过滤：未打开过活动页的账号不再只返回营销活动，每日签到行可正常出现
- 兼容老活动领取后降级为 `VIEW_DETAILS` 的情况，只要仍带有 Credits 金额就继续算「已签到」
- 领取结果严格校验 `CLAIMED/GRANTED/SUCCESS`；多个活动时一个失败不再中断其余领取
- 自动签到改为活动刷新后持续重试（默认 10:00），无凭证/已失效账号不再反复报错，签到前会先尝试续期
- 额度统计纳入 `dedicatedResourcePackages` 专属资源包与 `orgResourcePackage` 共享池；`cap=-1` 的无限池不虚增余额
- 选号排除已过期额度快照和无法续期的失效账号；额度查询失败后页面可自动重试
- 反代流式超时改为「空闲超时」，长时间生成不再被 5 分钟总时长截断；上游未发送 `[DONE]`/终止事件时按截断报错
- Token 刷新按 `drt-` / `jrt-` / PAT 路由到正确端点，支持 `expires_in`，网络错误不再误标「需重新登录」
- Rust 端同步全部改动，修复 usage.json 并发丢记录、OAuth 数字字段与活动时间/ID 解析兼容问题，并补充单元测试

### v1.1.18

- 修复签到活动列表缺少 Cosy 客户端身份头、上游静默返回空列表，导致手动/自动签到一直显示「无签到活动」
- 签到状态只认 `CLAIM_BENEFIT` 活动，不再把 `VIEW_DETAILS` 营销活动误判为「已签到」
- 领取接口补齐 JSON body 与 `Content-Type`，并识别 `ALREADY_CLAIMED`、同人已领、奖励领完、风控等上游返回，不再一律当作成功
- Free 账号上游用 `9999-12-31` 表示永不过期，现在显示「长期有效」，不再出现「剩余 2912147 天」
- 0 / 0 额度的账号不再显示「剩余 100%」，改为「无可用额度」；积分统计新增「额度用尽」状态
- 额度快照保存 `isQuotaExceeded`，Node / Rust 后端同步修复，并补充 Rust 单元测试

### v1.1.17

- 模型名自动映射：支持客户端发送 `DeepSeek-Flash`、`Qwen3.8-Max`、`qoder/...` 等显示名/别名，自动转换为上游 model key，避免 400
- 支持模型名附带 effort 后缀（如 `DeepSeek-Flash Low`、`Qwen3.8-Max High`），自动拆分模型与推理档位
- 选号策略修复：只在剩余额度最高的同级账号之间轮转，不再让余额低的账号抢走请求
- 反代网关补齐 CORS 预检，浏览器类客户端可直接调用
- 新增 Anthropic `/v1/messages/count_tokens`，兼容 Claude Code 的上下文计数请求
- Node 与 Rust 后端同步实现，并补充 Rust 模型别名单元测试

### v1.1.16

- 修复 npm 11 生成的锁文件与 CI 的 npm 10 不兼容，确保应用内更新版本可以正常发布构建
- 功能与 v1.1.15 一致：内置下载、实时进度条、重启安装、系统代理与 SHA-256 校验

### v1.1.15

- 下载更新改为应用内下载，顶部提醒和设置页都会显示实时进度条、已下载大小与百分比
- 下载完成后直接「重启并安装」：退出当前程序、等待进程结束、替换 exe 并自动重启
- 更新检查与下载支持系统代理 / `HTTPS_PROXY` 环境变量，解决 GitHub 下载域名无法直连的问题
- 下载包使用 GitHub Release 的 SHA-256 校验；直连失败时可用镜像兜底，校验不通过不会安装
- 独立服务模式（`qoder-server.exe` / Node）不支持自替换，会提示已下载文件的路径，手动运行即可

### v1.1.14

- 更新检查更及时：前端每 15 分钟检查一次，切回窗口时也会补查（5 分钟内已查过则跳过）
- 后端更新缓存从 30 分钟缩短到 5 分钟，新版本发布后不再长时间无提示
- GitHub API 限流或不可用时，自动改用 Releases 页面重定向兜底，不依赖 API 配额
- 修复应用启动时恰好早于新版本发布、之后长时间不再提示更新的问题

### v1.1.13

- 修复一个请求错误导致账号被冷却、后续全部报 503「没有可用账号」的连锁问题
- 上游 400 / 404 / 413 / 415 / 422 等请求类错误现在立即返回，不再换号重试，也不会冷却健康账号
- 400 错误信息补充模型名和排查提示（上下文长度、工具/参数兼容性、更换模型）
- 已用模拟 400 上游验证：连续请求都会正常到达上游，账号保持 active，不再被误冷却

### v1.1.12

- 修复反代失败请求在 Token 统计中显示「未知账号」：失败时也会记录最后尝试的账号
- 账号显示名支持多级回退（名称 → 邮箱 → 手机 → 备注 → UID → ID），不再因名称为空丢失归因
- 没有可用账号时单独标记为「无可用账号」，与真实账号失败区分
- Node 与 Rust 后端同步修复

### v1.1.11

- 新增版本更新检查：启动时自动检查 GitHub Releases，发现新版本在顶部提醒并弹出通知
- 设置页「关于」支持手动检查更新，显示当前版本 / 最新版本，并可直接下载新版本
- 更新提醒支持「忽略此版本」；程序运行期间每 6 小时自动检查一次，后端缓存 30 分钟避免 GitHub 限流
- 更新提醒旁新增 GitHub 入口与「求个 Star」按钮

### v1.1.10

- 修复「获取上游模型」失败：模型列表接口需要 Cosy 签名，裸 Bearer 请求会 403 `Signature invalid`
- 按当前上游规则重写模型列表请求：签名路径剥离 `/algo`、`cosy-version=1.0.0`、附带 bodyhash / sigpath 等新头
- 国际版模型列表按 api1 → api2 → api3 自动兜底，解析新版 `chat` 场景并过滤禁用模型
- 已用真实国内版 / 国际版账号实测，分别返回 14 / 15 个模型

### v1.1.9

- 修复签到判据：领取后上游会把 `actionType` 降级为 `VIEW_DETAILS`，现在以 `claimStatus` 为主，避免把已签到误报成未签到
- 支持一次领取全部可领的积分类活动，不再只领第一个；自动签到遇到临时失败会在下一轮重试
- 账号卡片显示真实签到状态：已签到 / 可签到 / 无签到活动 / 签到未知，不再一律显示「未签到」
- 新增 `/api/checkin/status`，进入账号页时实时查询上游签到状态
- 会话管理兼容新版 Qoder 客户端：改为读取 `main.sqlite` 的 `chat_sessions`，旧版 `state.vscdb` 仍保留兜底
- 已用真实账号验证额度合并、签到状态；并用本地模拟上游端到端验证自动签到、反代三种协议与用量统计

### v1.1.8

- 修复额度统计只读取套餐额度、漏掉 `addOnQuota` 的问题：总额 / 剩余 / 进度条现在合并「基础额度 + 赠送/签到额度」
- 账号卡片与积分统计页新增额度明细，可分别查看基础额度与赠送额度
- 修正额度接口仅返回 `percentage` 时的兜底换算（上游该字段是已用比例）
- 参考 qoder-trae-workbuddy-switch、qoder2api-hub、cpa-multi-plugins 等项目的额度口径

### v1.1.7

- 额度进度条改为按剩余额度比例着色（绿色充足 / 橙色偏低 / 红色耗尽），到期紧急程度只由徽标提示
- 桌面版新增系统托盘：关闭窗口默认收进托盘，WebUI、反代与自动签到继续运行
- 设置页新增「关闭窗口时最小化到托盘」开关，托盘菜单支持显示主窗口与退出
- 修复 300/300 额度但临近到期时整条进度条变橙色、容易被误读为额度不足的问题

### v1.1.6

- 账号页明确显示本机检测到的客户端版本（Qoder CN 国内版 / Qoder 国际版）
- 版本标签补充产品名，减少国内版 / 国际版混淆
- API 反代页当前版本没有可用账号时，提示并可直接跳转到已配置的另一版本
- 无可用账号时禁用「获取上游模型」，避免弹出无意义的失败提示

### v1.1.5

- 支持自定义安装目录：从运行中的 Qoder 进程识别真实 `Qoder.exe`，修复切换时无法结束/重启客户端
- 结束进程只匹配当前版本的可执行文件路径，避免误杀另一版本 Qoder
- OAuth 登录复用已检测客户端的 machine_id / machine_token
- 导入本机账号后立即标记为客户端当前账号

### v1.1.4

- 支持新版 Qoder 客户端数据目录 `%APPDATA%/com.qoder.app.stable`，修复误报“未安装”、导入本机账号失败
- 账号页首次进入自动选中本机已安装的版本；选错版本时「导入本机账号」会自动从另一个已安装客户端导入
- 增加“当前版本未检测到客户端 / 另一版本已安装”的提示与版本切换按钮

### v1.1.3

- 桌面窗口默认尺寸从 1280×860 调整为 1100×740，最小尺寸 900×600
- README 增加真实界面预览截图（演示数据）

### v1.1.2

- 修复手动 Token 账号因 Cosy 头缺少 machineId 触发 `randomUUID is not defined`，导致请求全部失败
- 修复反代未使用设置页的 API 端点覆盖、上游 401 被统一吞成 503、SSE 错误帧被当成成功空响应
- **结束 Qoder 进程改为按可执行文件绝对路径精确匹配**，不再按进程名全局结束，避免误关其它 Qoder 窗口
- 无客户端登录 Token 的账号（PAT / 备份占位）拒绝切换，避免写入空登录态；切换不再沿用上一个账号的身份与 refresh token
- Rust 侧补齐上游请求超时、`/v1/responses` 与 `/v1/messages` 流式输出、用量排序与 Token 统计、会话导出路径校验
- 修复会话目录导出路径穿越、设置小时越界、JSON 文件跨进程写入冲突、Token 续期未更新 refresh 到期时间等问题

### v1.1.1

- 修复 GitHub Actions 中 `npm ci` 因可选依赖锁文件不一致导致发布失败的问题
- 其余功能与 v1.1.0 相同

### v1.1.0

- 重做界面：深色侧栏 + 浅色工作区、完整暗色模式、移动端抽屉导航、统一卡片与图表样式
- 修复备份导入导出不包含登录态、OAuth 无法打开系统浏览器、Token 过期状态不显示、套餐信息不显示等问题
- 修复切换账号对话框在父组件刷新时可能重复触发切换任务的问题
- 修复反代端口占用时状态误报、设置保存时反代被无谓重启、签到 `none` 状态被误记为已签到等问题
- 统一 Node / Rust 账号库字段命名为 camelCase，并兼容旧数据迁移
- 修复自动签到使用 UTC 日期、错过整点后不补签的问题

## 致谢

- [WorkBuddy-Switch2api](https://github.com/cv-superding/WorkBuddy-Switch2api) — 界面、托盘与账号切换架构
- [qoder2api](https://github.com/jyao0708/qoder2api) / [Zhengyuuuui/qoder2api](https://github.com/Zhengyuuuui/qoder2api) — Cosy/Cloud 协议与额度桶
- [qoder2api-hub](https://github.com/shuishuipingan/qoder2api-hub) — 额度、活动与桌面身份
- [cpa-multi-plugins](https://github.com/lg996/cpa-multi-plugins) — 签到方言、额度资源包与冷却
- [Qoder-Switch](https://github.com/70548887/Qoder-Switch) — 客户端切换、会话与流量管理
- [qoder-trae-workbuddy-switch](https://github.com/NextAgentX/qoder-trae-workbuddy-switch) — 托盘、保活与多产品账号
- [JIUSHIQINGSHAN/qoder-switch](https://github.com/JIUSHIQINGSHAN/qoder-switch) — 资源包与到期展示
- [QoderGateway](https://github.com/bzym2/QoderGateway) — OpenAI 兼容网关、Token 定时续期
- [Qoder-Daily](https://github.com/L0NE-6/Qoder-Daily) — 每日签到、活动窗口与推送
- [wallechfox/qoder-checkin](https://github.com/wallechfox/qoder-checkin) — 多账号签到与结果判定
- [qinfyy/Qoder2Api](https://github.com/qinfyy/Qoder2Api) — 新版 Cosy 签名与模型目录
- [dsh-qoder-connect](https://github.com/YSwo-fei/dsh-qoder-connect) — Qoder CN 端点交叉验证

## 免责声明

本项目仅供学习与研究使用。多账号切换与反代可能违反 Qoder 服务条款，请自行评估风险；
作者不对账号封禁、数据丢失等后果负责。
