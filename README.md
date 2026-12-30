# code2api

[![CI](https://github.com/blutterz/code2api/actions/workflows/ci.yml/badge.svg)](https://github.com/blutterz/code2api/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/blutterz/code2api)](https://github.com/blutterz/code2api/releases/latest)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

写完接口，不用把服务跑起来，也不用手写文档：code2api 直接读 Spring 和 JAX-RS 的 Java / Kotlin
源码，生成 OpenAPI 3 文档。结果列在 IDE 的 Endpoints 面板里，可以一键传到 Apifox，也可以只导出一个
`openapi.json` 给别的工具用。改完接口的那轮 AI 对话，收尾也能自己把契约传上去——插件对外开了两条
MCP 工具，`list_endpoints` 和 `upload_apifox`。

值得用它的几件事：

- **AI 收官时自己传**：agent 先调 `list_endpoints` 把源码里的真实 `METHOD /path` 抄准，再调
  `upload_apifox` 只传它点名的那几条。不想让模型报路径也行：给它 `files`（这一轮改了哪些文件）或
  `changed`（按 git 未提交和上次提交之后的文件时间圈），接口就从源码里读出来，抄错的机会没有了。
  两条工具都不弹问题：路径对不上、圈到的与点名的没有交集，就整批不发并说清为什么；
  没答过的去处整批停下并说出缺哪一行，绝不替你编 Apifox 项目 ID 或目录名。上传那条标了
  destructive，IDE 会先在自己的窗口里问一次；问的那一屏复述的是工具说明，不是这一批的路径，
  所以按仓库圈的那一批必须先有一次同样的 `list_endpoints` 摊开给人看，没摊过的一条都不发。工程文件里
  新写的落点也不算同意：要去的项目这台机器上没人确认过，无头调用整批不发，让您先在 IDE 里手动传一次
  或用 `code2api: 选择上传到哪个 Apifox 项目` 认下它。IDE 里的 agent 装好就认得，IDE 外面的连
  `openidea --mcp-stdio` 也能用（前提：OpenIDEA 开着、工程开在窗口里、Settings › Agents ›
  MCP Server 打开）；贴给 AI 的规则模板在 [docs/agent-rules.md](docs/agent-rules.md)。
- **改完就能传**：读的是编辑器里的当前内容，不保存也能扫、能传；整个过程不起进程、不发请求，服务起不来
  的工程照常出文档。
- **路径拼得对**：常量引用按源码折成真实路径（`"/api" + VERSION` 出 `/api/v1`），`${...}` 占位符查的是
  **每个模块自己的** `application*` 配置，多模块工程不会全按根配置糊成同一个前缀。
- **模型是展开出来的，不是套出来的**：泛型按实参展开（`R<IPage<AssetVO>>` 生成 `RIPageAssetVO`，分页
  字段取自 MyBatis-Plus 的真实定义），继承链上的字段一起进；Jackson、GSON、Fastjson 各家注解按各自规则
  决定字段名和去留。读不到源码的类型保留你写下的名字，另外列出未解析项——宁可缺一层，也不编一个结构。
- **不碰你已有的东西**：`deleteUnmatchedResources` 写死成 `false`，任何设置都改不了它；结果一批一行留在
  表里，有失败就绝不说「成功」。
- **答一次就够**：上传问过的去处写进工程的 `.openidea/code2api.toml`，能直接打开改，底部那张对应关系表
  改的就是它；同一个仓库换个克隆、换个 worktree，首传直接沿用旧答案。一行一个模块，那一行的 `project`
  留空就跟着文件顶部的 Apifox 项目走，写了另一个项目就把这个模块（连同它下面的子模块）单独传去那里
  ——目录、模块、分支都从**那个项目**的列表里挑。

近千接口规模的业务工程实测：扫出 951 个接口、870 个数据模型，全部从源码展开。

## 30 秒看看它在做什么

工程里常见的写法是这样的：路径折在常量里，前缀写成占位符放在配置里，一个方法同时挂多个路径和动词。

```java
public interface ApiPaths {
    String VERSION = "/v1";
    String BASE = "/api" + VERSION;
}

@RestController
@RequestMapping(ApiPaths.BASE + "/users")
public class UserController {

    @GetMapping
    public String list() { … }

    @GetMapping("/{id:\\d+}")
    public String get(@PathVariable Long id) { … }

    /**
     * What the load balancer asks.
     *
     * @ignore a probe, not an endpoint anyone documents
     */
    @GetMapping("/probe")
    public String probe() { … }
}

@RestController
@RequestMapping("${api.prefix}/orders")
public class OrderController {

    @RequestMapping(value = {"/search", "/list"}, method = {RequestMethod.GET, RequestMethod.POST})
    public String search() { … }
}
```

这个模块自己的 `application.yml`：

```yaml
server:
  servlet:
    context-path: /demo
api:
  prefix: shop/v1
```

扫出来的结果（18 条里摘 4 条）：

```text
GET /demo/api/v1/users  src/main/java/com/demo/UserController.java:19  com.demo.UserController#list  () -> String
GET /demo/api/v1/users/{id:\d+}  src/main/java/com/demo/UserController.java:24  com.demo.UserController#get  (path id: Long) -> String
GET /demo/shop/v1/orders/list  src/main/java/com/demo/OrderController.java:17  com.demo.OrderController#search  () -> String
POST /demo/shop/v1/orders/search  src/main/java/com/demo/OrderController.java:17  com.demo.OrderController#search  () -> String
```

常量折成了真实路径，`${api.prefix}` 按本模块的配置补上了，`context-path` 拼在最前面，路径变量里的正则
原样留着，两个路径乘两个动词出四条接口。类里那个注释写了 `@ignore` 的 `/probe`，还有没有路由注解的
`notAnEndpoint()`，都没混进结果。

这些行不是示意图——仓库里 `samples/demo-api` 就是这个例子，装上 Rust 当场能跑：

```sh
cargo run --example routes -- samples/demo-api
```

## 界面长什么样

日常打交道的地方有四处：Endpoints 面板看扫出来的接口，设置页定识别规则，右键菜单跑上传和导出，底部
两张表管对应关系和导入结果。

- Endpoints 面板（扫描结果。IDE 自带一份粗略扫描，两者并存，用面板顶部的 **框架** 筛掉那一份）：
  [endpoints-panel.png](docs/screenshots/endpoints-panel.png)
- 内置规则页（各框架的开关）：[builtin-settings.png](docs/screenshots/builtin-settings.png)，同页往下是
  类型展开层数和重新扫描按钮：[builtin-settings-deep.png](docs/screenshots/builtin-settings-deep.png)
- 自定义规则页（全局规则文本、按服务器保存的 Apifox 令牌）：[custom-settings.png](docs/screenshots/custom-settings.png)
- 上传时的那几问（右键包 › **code2api: 上传到 Apifox**）：
  [upload-questions.png](docs/screenshots/upload-questions.png)
- Apifox 对应关系表（底部面板，直接在表里改就是改文件）：[targets-table.png](docs/screenshots/targets-table.png)
- 导入结果表（同一个面板的另一个页签，每批一行，留的是最近一次上传）：
  [results-table.png](docs/screenshots/results-table.png)
- 导出结果（通知里写明写到哪、有多少接口和数据模型）：
  [export-openapi.png](docs/screenshots/export-openapi.png)

## 现在能做什么

- **扫描**：读 Spring MVC 与 JAX-RS 的控制器，结果进 IDE 的 Endpoints 面板，保存文件后自动重扫；
  也可以随时手动跑「扫描接口」这条命令。未保存的修改算数。
- **展开数据模型**：请求体和响应类型写成 `components/schemas`，接口用 `$ref` 指过去。泛型按实参展开，
  继承链上的字段一起进，Jackson / GSON / Fastjson 的注解按各家规则决定字段名和去留。
- **忽略规则**：认 `.apifox-helper.properties`（IDEA 版 Apifox Helper 的老项目直接能用）和
  `.code2api.properties`，也认成员注释里的 `@ignore`；一条规则写坏只留一条提示，整份文件不会失效。
- **导出文档**：右键导出 `openapi.json`（OpenAPI 3.0.1，含展开的模型，不带 Apifox 私有字段），
  不联网、不要令牌。
- **上传到 Apifox**：右键上传，依次问项目、模块、接口目录、数据模型目录、分支；多模块工程拆成几批，
  每批只带自己用到的模型；某几个模块绑的是别的 Apifox 项目时，按目的地再拆开，各批发往各自的项目。
  不会删除 Apifox 里没匹配上的接口和模型。
- **两张表**：底部的 **Apifox 对应关系** 表，在表里改就是改那个文件；**导入结果** 表每批一行，
  新增 / 更新 / 跳过 / 失败和 Apifox 回过来的错都留着，气泡消失后还能查。
- **设置三页**：上传到 Apifox、内置规则、自定义规则。同样的项也都做成命令，命令面板搜 `code2api`
  或从工具菜单进，任何窗口都有效。
- **让 AI 收官时自己传**：两条 MCP 工具——`list_endpoints` 把源码里的真实 `METHOD /path` 抄给模型，
  `upload_apifox` 只传这一轮的。这一轮是哪几条，可以由模型点名（`paths`），也可以让它报文件名
  （`files`）或干脆交给仓库圈（`changed`），接口由插件从源码里读。工具不会弹问题，路径对不上、
  圈到的与点名的没有交集、没答过的去处、没在这台机器上确认过的落点，都是整批停下并说出缺哪一行，绝不替你
  编 Apifox 项目 ID。按仓库或文件名圈的那一批，还要求先有一次同样入参的 `list_endpoints` 把行摊出来。
  IDE 里的 agent 装好就认得，IDE 外面的连 `openidea --mcp-stdio` 也能用
  （要 OpenIDEA 开着、工程开在窗口里、MCP Server 开关打开）；贴给 AI 的规则在 [docs/agent-rules.md](docs/agent-rules.md)。

## 怎么用

1. 装好插件，打开你的后端工程。
2. 想看接口清单：运行命令 **code2api: 扫描接口**（命令面板搜 `code2api`，工具菜单里
   也有），结果进 IDE 的 Endpoints 面板。之后保存文件会自动重扫；上传和导出读的是编辑器里的当前内容，
   没保存的修改也算数。
3. 想拿文档：右键同一个位置选 **code2api: 导出 OpenAPI**，挑一个工程里的位置，写出
   `openapi.json`。这一步不联网、不要令牌。
4. 想传到 Apifox：先在插件详情页为当前服务器保存访问令牌（每台服务器各存一把），然后右键选 **code2api: 上传到 Apifox**。插件会依次问你项目、
   模块、接口目录、数据模型目录、分支，每一项都从 Apifox 现拉的列表里挑，不用记 ID。回答写进工程的
   `.openidea/code2api.toml`，下次同一个模块直接进确认，不再问第二遍。
5. 想让某个模块传到另一个 Apifox 项目：在底部的 **Apifox 对应关系** 表里选中那一行点「编辑这一行」，
   第一问就是可点的 **上传到哪个 Apifox 项目**（列出这个令牌能连到的全部项目，当前那个写在标题里；
   列表拉不出来才退化成手填 ID，那一问回车沿用）。换过项目后，这一行的模块、接口目录、数据模型目录、
   分支都从**那个项目**的列表里重新挑。

想改识别规则，去 设置 › 插件 › Code2Api 的 **内置规则** 和 **自定义规则** 两页；改完按页底的
「重新扫描接口」看效果。

## 认哪些写法与注解

| 方向 | 认的东西 |
| --- | --- |
| Spring MVC | `@RestController` / `@Controller` 配 `@GetMapping`、`@PostMapping`、`@PutMapping`、`@DeleteMapping`、`@PatchMapping`、`@RequestMapping`；一个方法写多个路径乘多个动词就出多个接口 |
| WebFlux | 用的注解和 Spring MVC 是同一套，控制器直接认得；`Mono<T>` 出的是 `T`，`Flux<T>` 出 `T` 的数组，`@RequestBody Mono<T>` 按 `T` 算请求体；`ServerWebExchange`、`ServerHttpRequest` 这些容器给的参数不进文档 |
| JAX-RS | `javax.ws.rs` 与 `jakarta.ws.rs` 都认（Quarkus、Jersey、RESTEasy）：类上的 `@Path` 配方法上的 `@GET` / `@POST` / `@PUT` / `@DELETE` / `@PATCH` / `@HEAD` / `@OPTIONS`；参数按 `@PathParam` / `@QueryParam` / `@HeaderParam` / `@CookieParam` / `@FormParam` / `@BeanParam` 放进对应位置；`@Produces` / `@Consumes` 定请求体和响应类型 |
| 路径怎么算 | 常量引用按源码折叠，`${...}` 从本模块的 `application*` / `bootstrap*` 里查，路径变量里的正则原样保留 |
| 数据模型 | 泛型按实参展开：`R<IPage<AssetVO>>` 生成 `RIPageAssetVO`，分页字段取自 MyBatis-Plus 的真实定义；继承链上的字段一起进，模型之间以 `$ref` 互相引用 |
| 序列化注解 | Jackson 的 `@JsonProperty` / `@JsonIgnore` / `@JsonValue` / `@JsonFormat`；GSON 的 `@SerializedName` / `@Expose`；Fastjson 1 和 2 的 `@JSONField` / `@JSONType` |
| 校验注解 | `@NotNull` / `@NotBlank` 进 `required`，`@Size` / `@Min` / `@Max` / `@Pattern` 变成对应约束 |
| Swagger 注解 | `@Schema`、`@Parameter`、`@Operation`、`@Tag`、`@ApiResponse`、`@Hidden`，写过的优先于源码推断 |
| 注释 | Java 的 `/** */`、Kotlin 的 `///` 进摘要和参数说明；类上没写 `@Tag` 时，类注释就是分组名 |
| Kotlin | data class 构造参数的 KDoc、`fun a() = b.a()` 的返回类型、`val x: T get() = …`、伴生对象、接口里没方法体的成员 |
| 不想上传的东西 | 注释里写 `@ignore`、`.apifox-helper.properties` 或 `.code2api.properties` 里的忽略规则、`@Operation(hidden = true)` |

细节都在这两页里：

- [代码是怎么被认成接口的](docs/recognize.md)——每种写法的处理规则、忽略规则的键、设置里那两页各管什么。
- [上传到 Apifox 与导出文档](docs/apifox-upload.md)——上传时的问答顺序、答案存在哪、多模块怎么分批、
  冲突怎么处理、结果表怎么看。

## 暂时还不能做的事

- 不认 WebFlux 的函数式路由（`RouterFunction` / `route()` 那套写法），注解写的才列出来。
- 不认 Feign 客户端接口：那是「我要调谁」，不是「我提供什么」，列进来会和被调方自己那份重复。
- 编辑器里每行代码旁边不会出现那个可点击的小图标。
- Endpoints 面板里的列表要等你保存 `src/main` 下的文件才刷新；改测试代码、跑构建都不会动它，放在别处的
  控制器要按一次「重新扫描接口」。上传和导出没有这个问题——它们读的是编辑器里的当前内容，没保存也算数。
- 不能直接发请求调试接口，只负责出文档和传文档。
- 只展开你项目里有源码的类。只在 jar 包里、没有源码的类，文档保留那个类名，字段列不出来——这是故意的，
  编出来的字段比空着更坑人。把那个模块一起打开就能展开。
- 一个模型最多往下展开 10 层，超了会告诉你停在哪一层。

## 常见问题

**我不用 Apifox，只想要一份 openapi.json。**
可以。右键控制器或包，选 **code2api: 导出 OpenAPI**。写出来的就是普通 OpenAPI 3.0.1，不带 Apifox 的私有字段。

**扫描结果有多可信？**
在一个近千接口规模的业务工程实测：951 个接口、870 个数据模型全部从源码展开，包括常量路径、`${...}`
占位符、嵌套泛型和继承链上的字段。读不到源码的类型不编：保留写下的名字，另外列出未解析项。

**改了控制器还没保存，传上去的是新代码吗？**
是，未保存的修改直接生效。唯一的例外是从没存过盘的新文件——先保存一次。

**换个目录重新 clone，上传要重头答一遍吗？**
同一台机器不用。插件按 Git 远端认出是同一个仓库，首次上传直接沿用之前的答案，确认框里会写明；您在这个
仓库上确认过的 Apifox 落点也跟着走，所以新克隆的无头上传照样能发。换机器、
或者用过「清除全部重来」，才会重新问。

**删错了一行，或者点错「清除全部重来」，还能回去吗？**
能。表格工具条上的 **撤销上一次改动** 把上一次写进 `.openidea/code2api.toml` 的答案原样放回去——删掉的行、
改过的格子、整个清空都算，一步一次，按钮只在有东西可退时亮着；撤销本身不再算一步，再往前是 IDE 自己的
本地历史（右键那个文件 → Local History）。「清除全部重来」顺手清掉的那份**按 Git 远端记住的**机器记忆（答过的去处，和您确认过的落点）
回不来，撤销那句会写明。
表格和上传读的都是**磁盘上的那个文件**（`read_bytes` 那条路径），不是编辑器里未保存的缓冲区：把
`.openidea/code2api.toml` 开着不改没事，改了**先保存**再按 **重新读取**，否则表格里看到的还是磁盘上的旧内容。
反过来，编辑器里正有未保存改动时插件写不进去，表格会直说「先保存它，或关掉那个标签页，再点一次」——
这时按钮点了没反应不是撤销坏了，是文件被编辑器的缓冲区挡住了。

**会不会动我在 Apifox 里已有的东西？**
不会删。请求里的 `deleteUnmatchedResources` 写死成 `false`，任何设置都改不了它。已存在的接口怎么处理，
只按你选的导入方式来；接口位置变了默认**不移动**。

## 权限与令牌

| 权限 | 用来做什么 | 不给会怎样 |
| --- | --- | --- |
| `project.read` | 读控制器源码 | 必需 |
| `secrets` | 把 Apifox 令牌存进系统钥匙串 | 没法上传 |
| `storage` | 记住这台机器上人工确认过的 Apifox 落点；把旧版本记住的上传去处搬进工程文件，「清除全部重来」时一起清掉 | 无头上传没有落点可对，整批不发；旧答案也不迁移，照常重新问 |
| `project.write` | 只写这个工程里的两个文件：记录上传去处的 `.openidea/code2api.toml`，和你选定位置的 `openapi.json` | 去处每次上传重新问；文档导不出来 |
| `vcs.read` | 读一次 Git 远端地址，用来认出同一个仓库的另一个克隆，让答过的去处和确认过的落点跟着仓库走；地址不出本机 | 新克隆认不出旧答案，照常重新问 |
| `net:api.apifox.com` | 拉项目列表、导入文档 | 只能扫描和导出，不能上传 |
| `net:setting:baseUrl` | 访问你填的私有化部署地址 | 私有化地址用不了 |

令牌存在系统钥匙串里，只在请求发出的那一瞬间由 IDE 替换进 `Authorization` 头：插件自己读不到它，也不会
把它显示到界面、写进文件或配置。令牌按规范化后的服务地址分开存在 `apifox_servers` 里，请求头只写当前服务器
那一条的名字：切换私有化部署与公网 SaaS 不会把旧服务器的令牌发给新服务器，当前服务器没存过令牌时上传根本不
发出请求。另外，源码注释和示例值里如果出现 `{{secret:…}}` 这种字样，IDE 同样会
换成真实令牌发出去，所以上传前会检查文档内容，遇到就停下说明，改掉那段文字再传。

## 安装

插件市场里搜 **code2api**（发布者 `blutterz`，插件 id `blutterz.code2api`）。

想自己构建一份：

```sh
rustup target add wasm32-wasip2
cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin
openidea-plugin build .
```

然后 设置 › 插件 › 齿轮 › **从磁盘安装插件…**，选这个仓库的文件夹，或者选 `openidea-plugin pack .`
产出的 `.oiplugin`。想边改边看效果：`openidea-plugin link .`，改完重新 `build`。

设置页上的几个按钮要求 IDE 能在独立设置窗口里渲染插件的提问和通知，这个能力从 OpenIDEA 0.1.62 起才有；
更早的版本请用命令面板（搜 `code2api`）或工具菜单。

## 开发

要改代码看 [CONTRIBUTING.md](CONTRIBUTING.md)：怎么备好环境、提交前要跑哪四条检查、往哪儿补测试、
提交信息怎么写。各版本改了什么见 [CHANGELOG.md](CHANGELOG.md)。

## 问题反馈与贡献

扫错了、漏了、传不上去，请到 [Issues](https://github.com/blutterz/code2api/issues) 开一条。带上这几样，
能省下来回追问的几轮：

- 插件版本和 OpenIDEA 版本（设置 › 插件里能看到）。
- 一小段能复现的代码：这个接口期望扫出什么、实际扫出什么。贴控制器类就够，不用贴整个工程；也请别把
  公司真实的接口名、域名、字段贴上来。
- 上传出问题时，把底部 **导入结果** 表里的报错原样抄上——那是 Apifox 回说的话，看得出错在哪一边。

想改代码：先看 [CONTRIBUTING.md](CONTRIBUTING.md)（环境、四条检查、往哪儿补测试、提交信息怎么写）。
不想改代码只提个想法，也欢迎开 issue。安全问题请不要公开提，走 [SECURITY.md](SECURITY.md) 里那条私密通道。

## 许可与致谢

Apache-2.0，见 [LICENSE](LICENSE)。

- 功能参照 JetBrains 市场上的 [Apifox Helper](https://plugins.jetbrains.com/plugin/20549-apifoxhelper)
  设计，代码独立写成，没有复制官方插件的源码，也不分发它的安装包。`.apifox-helper.properties` 那套忽略
  规则的写法沿用它的叫法，为的是老工程的配置文件不用改就能用。
- 插件 SDK 来自 [OpenIDEA](https://github.com/l0ng-ai/openidea)（`openidea-plugin`），除此之外只用了
  `serde` 和 `serde_json` 两个 crate。
- 截图里的样例工程是本仓库自己编的（`samples/demo-api/`），里面没有任何真实业务代码。
