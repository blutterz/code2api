# 让 AI 在收官时把 Apifox 传好

这份文件里有两样东西：下面**整段贴给你 AI 的规则**，和规则背后**那两条工具的准确说明**。
规则部分你不用改措辞也能用；改了也不会坏——工具的行为由插件定，规则只负责让 AI 想起来去用。

## 先接上（一次配好）

**IDE 里的 agent**：插件装好就认得，不用配任何东西，也不用打开下面那个 MCP Server 开关——那是给外面
接进来的客户端的。code2api 的两条工具会和 IDE 自带的工具一起出现在
它的工具列表里，名字带插件前缀：`blutterz_code2api__list_endpoints`、`blutterz_code2api__upload_apifox`。

**IDE 外面的 agent**（终端里跑的、别的编辑器的）：连到这台机器上开着的 OpenIDEA，一段 stdio 配置：

```json
{
  "mcpServers": {
    "openidea": {
      "command": "C:/Program Files/OpenIDEA/openidea.exe",
      "args": ["--mcp-stdio", "--project", "e:/你的/工程/绝对路径"]
    }
  }
}
```

`command` 写**你机器上的实际安装位置**。装完 IDE 通常不会把 `openidea` 放进 PATH，裸命令会让 agent
连进程都起不来，而它报回来的话看着像这份 JSON 写错了。

令牌不进这份配置，IDE 重启了它照样能用：令牌始终留在系统钥匙串里，由 IDE 在请求发出的那一瞬间填进
`Authorization` 头。

这条路把 OpenIDEA 变成**硬前置**，三样缺一样都不通：

1. OpenIDEA 进程在跑；
2. `--project` 那个工程开在某个窗口里——桥按工程挑窗口，没打开的工程不服务；
3. **Settings › Agents › MCP Server 打开**。它是设置项 `mcpServer.enabled`，**默认关着**，
   没开就没有 server 在监听。

`openidea --mcp-stdio` 只是个壳：真正的 server 活在 IDE 进程里，壳读 `<app data>/mcp/server.json`
问出它监听在哪，再把请求转发过去。上面三样缺任何一样，那个文件就不在或是旧的，于是**每一个请求**
（`initialize`、`tools/list`、`tools/call` 都是）回同一句话，而壳自己不退出、`stderr` 全空：

```
OpenIDEA's MCP server is not running. Start OpenIDEA, open <你的工程> in it,
and turn on Settings › Agents › MCP Server
```

撞到这句话别去改 JSON——它说的是 IDE 那边没就绪，不是这里写错了。第 3 条在 **Settings 界面里**打开
就当场生效，不用重启 IDE；手改 `settings.toml` 不走那条路，那种改法要重启才认。

至于配 MCP 的那一侧，有的宿主自己也加一道闸。TRAE 的 IDE 要把设置项
`trae.mcp.enableWorkspaceMcp` 打开（默认关）才会读工程里的 `.trae/mcp.json`；TRAE 的 CLI 没有这道，
sidecar 直接生效。

**会弹的东西只剩 IDE 自己的**：插件在这条路上一个问题都不问（宿主也不许它问）。第一次调用时，IDE 会按
它自己的规矩问一次「允许这个插件的工具」——按工程记住，答过一次就不再打扰；`upload_apifox` 标了
destructive，每次上传 IDE 还会确认一遍要发的那几条路径。这两下都不是插件能关掉的，也正是它们让 agent
没法静默改远端。

## 贴给你 AI 的规则

下面整段抄进项目的 `AGENTS.md`、`.cursor/rules`、或你的 agent 的规则文件里。

```markdown
## 收官时必须传的接口（code2api）

本轮改动动过接口的入参、出参、路径或枚举取值域，就在契约变更清单之后把 Apifox 也传好，别只列清单。

顺序：

1. 调 `blutterz_code2api__list_endpoints`，参数 `{"filter": "<路径里的一段>"}`。
   用它把你要写进清单的每条接口抄成真实形状：`METHOD /path`，连路径变量里的正则一起照抄。
   清单里凡是写「同上」「某 Controller」代替路径的地方，这一步要落成具体路径。
2. 调 `blutterz_code2api__upload_apifox`，参数 `{"paths": ["POST /api/orders", "GET /api/orders/{id:\\d+}"]}`。
   只带你这一轮真的改过的接口，不要顺手传整包。
3. 停下就照停下规则办，然后照报回来的 `sent` 与 `batches` 写清单，别写你没传过的东西。

停下规则（工具绝不替你猜，也不弹问题问你）：

- `unmatched` 非空：你写的路径在源码里不存在。**本轮一条都不传**。照每条附的 `near` 候选改正再调一次。
- `missing` 非空：`.openidea/code2api.toml` 没答完这一批要用的去处，一条都没发。每一样都会点名：
  Apifox 访问令牌、`project`、`overwrite` / `schema-overwrite` / `moved`，以及还没有属于自己一行的模块
  （行里的接口目录、数据模型目录、模块、分支）。**别自己编
  Apifox 项目 ID 或目录名**，把这段原样报给我，让我在 IDE 里手动传一次或直接改那个文件。
- `stopped` 非空：令牌没设、权限被拒、网络、`{{secret:` 拦下、某批导入失败……先看 `batches` 里的
  `counts.errors`——那是 Apifox 自己回的话。前面已经传成的批次不会回滚，照实说哪几批成了、哪批没成。
- 硬停（`stopped` 说令牌或权限）就停下，把原因报给我，不要重试。

红线：

- 不删任何东西。Apifox 里多余的接口（比如这轮删掉的临时端点）由我手动处理，你在清单里列出来就行。
- 一次调用只传你列出的那些路径；不确定就分次传，传完再核对一次。
```

## 两条工具具体长什么样

### `blutterz_code2api__list_endpoints`（只读）

不联网、不要令牌，Restricted Mode 下也能调。入参只有 `filter`（可选，大小写不敏感的子串，匹配路径、
类名或方法名）。返回：

```json
{
  "endpoints": [
    { "method": "POST", "path": "/demo/api/v1/orders", "module": "order-service",
      "handler": "com.demo.OrderController#create", "file": "src/main/java/com/demo/OrderController.java",
      "line": 31, "target": { "project": "商城 (1234567)", "folder": "订单", "models": "公共模型 (9009)" } }
  ],
  "counts": { "matched": 12, "total": 951 },
  "truncated": false,
  "missing": ["order-service 在 .openidea/code2api.toml 里还没有自己的一行：接口目录、数据模型目录、模块和分支都没人答过"],
  "note": "给了 filter 才列接口：路径、类名、方法名里的任意一段都算。还缺的答案在 missing 里。"
}
```

`method` 为 `ANY` 是源码里那条映射本来就不挑动词。`line` 从 1 数，指处理方法的声明。`target` 是按
`.openidea/code2api.toml` 现成的行**推算**出来的落点，不是已经传过的凭据。只有写了自己那一行的模块才有
`target`：父模块的行决定它下面的模块传到哪个 Apifox 项目（行里没写才是文件顶部那个，所以不同模块可以落到
不同项目），但接口目录还得问，所以这种模块没有落点、只会出现在 `missing` 里。`filter` 不给就只回
`counts`、`missing` 和 `note`——整份清单 951 条没必要一次抄给 AI。命中超过 200 条会截断，并把
`truncated` 置为 `true`。

### `blutterz_code2api__upload_apifox`（会写远端）

入参 `{"paths": ["POST /api/orders", "GET /api/orders/{id:\\d+}"]}`。`paths` 必填、1 到 200 条；只写路径
不写动词，就是那条路径下的所有方法。多写别的键会被拦下来。

调用它，IDE 的项目窗口里会先弹一次确认，列出这些路径和它们要落到的 Apifox 项目——**你点允许它才发**。
这是有意的：让 agent 能静默改远端不是省事，是开洞。

成功返回：

```json
{
  "sent": [
    { "method": "POST", "path": "/demo/api/v1/orders", "module": "order-service" }
  ],
  "batches": [
    { "label": "order-service → 商城 (1234567)，目录「订单」",
      "counts": { "created": 1, "updated": 0, "ignored": 0, "failed": 0,
                  "models_created": 2, "models_updated": 0, "models_ignored": 0, "models_failed": 0,
                  "folders_created": 1, "folders_failed": 0,
                  "model_folders_created": 0, "model_folders_failed": 0, "errors": [] } }
  ],
  "totals": { "created": 1, "updated": 0, "ignored": 0, "failed": 0, "models_created": 2 },
  "said": "order-service → 商城 (1234567)，目录「订单」：接口 新增 1、更新 0、跳过 0"
}
```

`sent` 是这一轮真的发出去的接口，`batches` 是每批的落点与计数，`said` 是上传自己那句话的原文——清单里
那句「已重导」照这三个写，别写你没传过的东西。每批一行同时进 IDE 底部的 **导入结果** 表，气泡消失后还能查。
`totals` 里没列出的计数（`models_updated` 等）同样存在，照 `batches[].counts` 读。

停下有三种答法，都不会带着半批写入继续（除非部分批次已经发出去了，那种情况 `batches` 里会写明哪批成了）：

```json
{ "sent": [], "unmatched": [ { "given": "post /demo/api/v1/order", "near": ["POST /demo/api/v1/orders"] } ],
  "hint": "1 条路径在源码里没有对上，这一批一条都没发。照 near 里的写法改好再调一次。" }

{ "sent": [], "missing": ["order-service 在 .openidea/code2api.toml 里还没有自己的一行：…"],
  "hint": "一条都没发：把这些答案先写进 .openidea/code2api.toml，或先在 IDE 里手动传一次。" }

{ "stopped": "本次上传没有导入成功：源码的注释、示例或默认值里写了 {{secret:…}}…",
  "batches": [ { "label": "…", "counts": { "errors": ["…"] } } ],
  "hint": "这一批没有全部发完：batches 里是已经答过的，前面发成的不会回滚。" }
```

`unmatched` 附源码里相近的写法（同路径的其他动词在前，编辑距离 ≤2 或前缀相近的在后，各截到 10 条）；
`missing` 附要改的文件；`stopped` 是其它一切原因——令牌没设、权限被拒、网络、Apifox 自己回的话。

## 为什么工具不接"清单原文"

你现在让 AI 出的那张表，`接口路径` 一列里混着「同上」、「出参字段零变化」、一格写两条路径、路径带反引号
这些写法。让工具去解析它，会**静默漏掉条目**——漏传一个接口比多跑一轮贵得多。所以工具只认一个明确的
`METHOD /path` 列表，写不清就报错，绝不在"大概是这样"上继续往下走。

## 这条路覆盖不到的时候

- **上面三样缺任何一样**（没开 OpenIDEA、工程没开在窗口里、MCP Server 没打开）：工具调用只会拿回那句
  `not running`。这不是插件能补的——照旧手动传，或把缺的那样补上。用的是 IntelliJ IDEA 也一样，它没有这个桥。
- **从没手动传过的新工程**：`.openidea/code2api.toml` 里没答案，`missing` 会把缺的模块列出来。第一次
  还是在 IDE 里手动传一遍，把去处答出来。
- **接口在 Apifox 里被删了**：工具不会知道，也不会管。`deleteUnmatchedResources` 写死 `false`，任何
  设置都改不了它。
