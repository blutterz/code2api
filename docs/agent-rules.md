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

1. 先说清这一轮动了哪些文件，两条路选你有的那条。用 `blutterz_code2api__list_endpoints` 看一圈：
   - 带 `{"changed": true}`：仓库说得准就用它。git 未提交的改动，加上上次提交之后写过时间的源文件，
     都算这一轮；每行会带一个 `why` 说它是谁圈进来的。
   - 带 `{"files": ["core/src/main/java/com/shop/OperatorController.java"]}`：新建还没 `git add` 的文件
     只有点名这一路认得，只动了几个模块时点名也比让仓库猜准。目录表示它下面全部，绝对路径也认。
   - 要把接口落进清单时再用 `{"filter": "<路径里的一段>"}`，抄成源码里的真实形状：`METHOD /path`，
     连路径变量里的正则一起照抄。
   清单里凡是写「同上」「某 Controller」代替路径的地方，这一步要落成具体路径。
2. 调 `blutterz_code2api__upload_apifox`，说清是哪几条：`changed`、`files`、`paths` 给一样就够。
   `{"changed": true}`、`{"files": ["…Controller.java"]}`，
   或 `{"paths": ["POST /api/orders", "GET /api/orders/{id:\\d+}"]}`。
   只带你这一轮真的改过的接口，不要顺手传整包；`paths` 与 `files`/`changed` 同给时，只发两边都认的那些。
   走 `changed` 或 `files` 之前，先用同样入参调一次 `list_endpoints`，把圈到的行贴进你的回答：IDE 那次确认只复述
   工具说明，看不见这一批圈到的是哪几条，我得先看见才点允许。没摊出来过的批次，工具一条都不发（回包的
   `hint` 会让你去预览），这一步不是建议。
3. 停下就照停下规则办，然后照报回来的 `sent` 与 `batches` 写清单，别写你没传过的东西。
   `sent[].why` 说的是这一条被谁圈进来的，可以照它写清单里的「本轮改动」。

停下规则（工具绝不替你猜，也不弹问题问你）：

- `unmatched` 非空：你写的路径在源码里不存在。**本轮一条都不传**。照每条附的 `near` 候选改正再调一次。
- `hint` 说没有交集：你点的 `paths` 不在这一轮动过的文件里。要么那些路径属于别的轮次，要么文件名写错了。
- `hint` 说超过 60 条：仓库里攒着的不止这一轮（分支开了一整天的样子）。改用 `paths` 或 `files` 点名。
- `circle.said` 非空：圈选的凭据缺了一块（工程不在 git 下、仓库还没有提交能对时间、源文件太多没查完）。
  原样报给我，别把它读成「这一轮什么都没动」。
- `silent` 是你点的文件里根本没有接口（DTO、service 很常见），`unknown` 是工程里没这个路径。
  两样都不算错，但别照着它们以为东西传过了。
- `missing` 非空：`.openidea/code2api.toml` 没答完这一批要用的去处，一条都没发。每一样都会点名：
  Apifox 访问令牌、`project`、`overwrite` / `schema-overwrite` / `moved`，以及还没有属于自己一行的模块
  （行里的接口目录、数据模型目录、模块、分支）。**别自己编
  Apifox 项目 ID 或目录名**，把这段原样报给我，让我在 IDE 里手动传一次或直接改那个文件。行里写了数字 ID
  但这台机器上没人确认过那个项目，也停在这里：工程文件不能替我点同意。
- `hint` 说这一批是仓库圈的、要先摊出来：我没见过这些路径，所以一条都没发。用同样的入参再调一次
  `list_endpoints`，把 `endpoints` 与 `missing` 贴进你的回答，然后重调本工具。中途动过
  `.openidea/code2api.toml` 也算没摊过。
- `stopped` 说落点没确认过：这条是 `changed`/`files` 摊开之后、或落点写成名字又解析出数字时才发现的。
  照原话报给我，要我在 IDE 里手动传一次或用 `code2api: 选择上传到哪个 Apifox 项目` 认下那个项目。
- `stopped` 非空：令牌没设、权限被拒、网络、`{{secret:` 拦下、某批导入失败……先看 `batches` 里的
  `counts.errors`——那是 Apifox 自己回的话。前面已经传成的批次不会回滚，照实说哪几批成了、哪批没成。
- 硬停（`stopped` 说令牌或权限）就停下，把原因报给我，不要重试。

红线：

- 不删任何东西。Apifox 里多余的接口（比如这轮删掉的临时端点）由我手动处理，你在清单里列出来就行。
- 一次调用只传你列出的那些路径；不确定就分次传，传完再核对一次。
```

## 两条工具具体长什么样

### `blutterz_code2api__list_endpoints`（只读）

不联网、不要令牌，Restricted Mode 下也能调。入参三样都可省：`filter`（大小写不敏感的子串，匹配路径、
类名或方法名）、`files`（点这一轮改过的文件或目录）、`changed`（`true` 就按仓库圈这一轮）。返回：

```json
{
  "endpoints": [
    { "method": "POST", "path": "/demo/api/v1/orders", "module": "order-service",
      "handler": "com.demo.OrderController#create", "file": "src/main/java/com/demo/OrderController.java",
      "line": 31, "why": "git 未提交",
      "target": { "project": "商城 (1234567)", "folder": "订单", "models": "公共模型 (9009)", "confirmed": true } }
  ],
  "counts": { "matched": 12, "total": 951 },
  "truncated": false,
  "circle": { "endpoints": 12, "files": { "git": 8, "recent": 3, "named": 2 }, "said": null },
  "silent": ["src/main/java/com/demo/OrderVO.java"],
  "unknown": [],
  "missing": ["order-service 在 .openidea/code2api.toml 里还没有自己的一行：接口目录、数据模型目录、模块和分支都没人答过"],
  "note": "给了 filter 才列接口：路径、类名、方法名里的任意一段都算。给了 changed 或 files 就只列这一轮动过的那些。还缺的答案在 missing 里。"
}
```

`method` 为 `ANY` 是源码里那条映射本来就不挑动词。`line` 从 1 数，指处理方法的声明。`target` 是按
`.openidea/code2api.toml` 现成的行**推算**出来的落点，不是已经传过的凭据。只有写了自己那一行的模块才有
`target`：父模块的行决定它下面的模块传到哪个 Apifox 项目（行里没写才是文件顶部那个，所以不同模块可以落到
不同项目），但接口目录还得问，所以这种模块没有落点、只会出现在 `missing` 里。`target.confirmed` 说的是
这台机器上有没有人确认过那个项目：确认记录存在工程之外，`.openidea/code2api.toml` 里新写一个 ID 不等于
我同意过，`false` 的那一批发不出去。`filter` 与圈选都不给就只回
`counts`、`missing` 和 `note`，整份清单 951 条没必要一次抄给 AI。命中超过 200 条会截断，并把
`truncated` 置为 `true`。

带了 `files` 或 `changed` 才有的三样：`circle` 说这一轮凭什么圈的（`endpoints` 是圈到的条数，`files` 是
git、文件时间、你点名各自动了哪些文件，`said` 非空就是仓库答不上来的那块，比如工程不在 git 下）；
`silent` 是点了名却没有接口的文件；`unknown` 是工程里根本不存在的名字。`why` 只写最强的一路证据：
仓库证明的（`git 未提交`、`上次提交之后动过`）排在你自己点的（`你点名的文件`）前面。

### `blutterz_code2api__upload_apifox`（会写远端）

说清是哪几条有三条路，走一条就够：`{"paths": ["POST /api/orders", "GET /api/orders/{id:\\d+}"]}`、
`{"files": ["src/main/java/com/demo/OrderController.java"]}`、`{"changed": true}`。`paths` 与 `files`
各 1 到 200 条；`paths` 只写路径不写动词，就是那条路径下的所有方法；`files` 里的目录表示它下面全部，
绝对路径也认。`changed` 走仓库：git 未提交的改动，加上上次提交之后写过时间的源文件。多写别的键会被拦下来。

三种给法各管各的，同给时按规矩合：`files` 与 `changed` 是并集，`paths` 与它们同给则是交集（你点的
路径不在这一轮动过的文件里，整批不发，`hint` 说没有交集）。仓库圈出来超过 60 条也不发，那说明分支里攒的
不止这一轮，回包让你改用 `paths` 或 `files` 点名。上传要落在哪儿，仍然只认 `.openidea/code2api.toml`
里答过的行，缺答案照 `missing` 停在原地。那个落点还得是这台机器上有人确认过的：确认记录存在工程之外，
按仓库远端（不在 git 下就按工程目录）归键，你手动传一次或在设置页挑过项目时写下它。工程文件里新出现的
项目 ID 没人认过，`missing` 或 `stopped` 会停下并说去哪儿确认。

调用它，IDE 的项目窗口里会先弹一次确认，**你点允许它才发**。但要看清那道确认写的是什么：宿主把插件
声明的工具说明原样贴出来，并不列出这次要发的路径（`crates/ide-host/src/mcp/mod.rs` 里 `confirm` 拿的
就是说明文本）。你给的是 `paths`，人还能从说明下面看到你写的参数；你给的是 `changed` 或 `files`，
那一屏就只剩「这个工具会上传接口」这句话，等于没问。所以走圈选这条路之前，先用同一套入参调一次
`list_endpoints`，把圈到的行贴给我，我在窗口里点了才发。这一条现在由工具自己把住：上传会算一份和预览同一
的指纹（落点、答案文件的大小与时间、这一批的路径集合），对不上就一条都不发。这是有意的：让 agent 能静默
改远端不是省事，是开洞。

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
  "said": "order-service → 商城 (1234567)，目录「订单」：接口 新增 1、更新 0、跳过 0",
  "circle": { "endpoints": 1, "files": { "git": 1, "recent": 0, "named": 0 }, "said": null }
}
```

`sent` 是这一轮真的发出去的接口，`batches` 是每批的落点与计数，`said` 是上传自己那句话的原文——清单里
那句「已重导」照这三个写，别写你没传过的东西。每批一行同时进 IDE 底部的 **导入结果** 表，气泡消失后还能查。
`totals` 里没列出的计数（`models_updated` 等）同样存在，照 `batches[].counts` 读。按 `files`/`changed`
圈的那批会有 `circle`，`sent[]` 每行多一个 `why`；只给 `paths` 时两样都没有，因为那批本来就是你写的。

停下有这几种答法，都不会带着半批写入继续（除非部分批次已经发出去了，那种情况 `batches` 里会写明哪批成了）：

```json
{ "sent": [], "unmatched": [ { "given": "post /demo/api/v1/order", "near": ["POST /demo/api/v1/orders"] } ],
  "hint": "1 条路径在源码里没有对上，这一批一条都没发。照 near 里的写法改好再调一次。" }

{ "sent": [], "circle": { "endpoints": 3, "files": { "git": 3, "recent": 0, "named": 0 }, "said": null },
  "silent": [], "unknown": [],
  "hint": "一条都没发：点名的 paths 与这一轮动过的文件没有交集。要么路径来自别的轮次，要么文件写错了。" }

{ "sent": [], "circle": { "endpoints": 74, "files": { "git": 41, "recent": 0, "named": 0 }, "said": null },
  "hint": "按仓库改动圈出 74 条，超过一次能自动传的 60 条：这一轮真的改过的请照 paths 点名。" }

{ "sent": [], "circle": { "endpoints": 2, "files": { "git": 2, "recent": 0, "named": 0 }, "said": null },
  "hint": "一条都没发：这一批是仓库圈的，先用人看得懂的样子摊出来。用同样的入参调一次 list_endpoints，把 endpoints 与 missing 给人看过，再调本工具。" }

{ "sent": [], "circle": { "endpoints": 0, "files": { "git": 0, "recent": 0, "named": 0 },
                          "said": "这个工程不在 git 下，git 这一路圈不出东西" },
  "silent": [], "unknown": ["src/main/java/com/demo/Gone.java"],
  "hint": "一条都没发：这些文件里没有接口，仓库也没说改动落在哪个源文件上。先照 list_endpoints 的 filter 看一圈。" }

{ "sent": [], "missing": ["order-service 在 .openidea/code2api.toml 里还没有自己的一行：…"],
  "hint": "一条都没发：把这些答案先写进 .openidea/code2api.toml，或先在 IDE 里手动传一次。" }

{ "stopped": "本次上传没有导入成功：源码的注释、示例或默认值里写了 {{secret:…}}…",
  "batches": [ { "label": "…", "counts": { "errors": ["…"] } } ],
  "hint": "这一批没有全部发完：batches 里是已经答过的，前面发成的不会回滚。" }
```

`unmatched` 附源码里相近的写法（同路径的其他动词在前，编辑距离 ≤2 或前缀相近的在后，各截到 10 条）；
`missing` 附要改的文件；`circle.said` 非空说明圈选少了一路凭据，那不等于「这一轮没动东西」；
`silent` 与 `unknown` 是 `files` 里那些没接口的名字和工程里没有的名字；`stopped` 是其它一切原因——令牌没设、权限被拒、网络、Apifox 自己回的话。

## 为什么工具不接"清单原文"

你现在让 AI 出的那张表，`接口路径` 一列里混着「同上」、「出参字段零变化」、一格写两条路径、路径带反引号
这些写法。让工具去解析它，会**静默漏掉条目**——漏传一个接口比多跑一轮贵得多。所以工具只认两样硬事实：
你写清的 `METHOD /path` 列表，和源码里真有的文件名。文件名也一样要工程里存在，写错就回在 `unknown` 里，
接口由插件自己从那些文件读出来，绝不在"大概是这样"上继续往下走。

## 这条路覆盖不到的时候

- **上面三样缺任何一样**（没开 OpenIDEA、工程没开在窗口里、MCP Server 没打开）：工具调用只会拿回那句
  `not running`。这不是插件能补的——照旧手动传，或把缺的那样补上。用的是 IntelliJ IDEA 也一样，它没有这个桥。
- **工程不在 git 下**：`changed` 圈不出东西，`circle.said` 会说明。这时候只有 `files` 和 `paths` 可用。
  文件系统不老实记时间的地方（少数网络盘、部分容器）连「上次提交之后动过」这一路也是空的，
  所以空结果要照 `said` 读成「凭据不够」，不是「这一轮没动」。
- **从没手动传过的新工程**：`.openidea/code2api.toml` 里没答案，`missing` 会把缺的模块列出来。第一次
  还是在 IDE 里手动传一遍，把去处答出来。
- **文件里写了一个没确认过的项目**：手动传一次，或用 `code2api: 选择上传到哪个 Apifox 项目` 认下它。
  确认记在本机的存储里（按仓库远端归键，同一个仓库的另一个克隆不用再认），不在工程文件里，所以 agent
  改 `.openidea/code2api.toml` 造不出一条同意。这条停的是无头调用，窗口里手动传照常会弹落点让你确认。
- **接口在 Apifox 里被删了**：工具不会知道，也不会管。`deleteUnmatchedResources` 写死 `false`，任何
  设置都改不了它。
