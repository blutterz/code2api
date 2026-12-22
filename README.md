# code2api

改完接口不必把服务跑起来、也不必手写文档：code2api 把 Spring 与 JAX-RS（Java/Kotlin）源码直接读成
OpenAPI 3 接口文档——列进 IDE 的 Endpoints 面板，右键一键上传 Apifox，也能只导出 openapi.json
给任何工具。常量路径、`${...}` 占位符、模块前缀、泛型嵌套、继承链上的字段，全按源码里的写法算。

近千接口规模的业务工程实测：951 个接口、870 个数据模型全部从源码展开。

## 截图

日常打交道的是四处：Endpoints 面板看扫出来的接口，设置页定识别规则，右键菜单跑上传与导出，
底部两张表管对应关系和导入结果。

- Endpoints 面板（扫描结果，用面板顶部的 **框架** 筛掉 IDE 自带的那一份）：
  [endpoints-panel.png](docs/screenshots/endpoints-panel.png)
- 内置规则页（框架开关）：[builtin-settings.png](docs/screenshots/builtin-settings.png)；同页往下是类型层数与重新扫描：
  [builtin-settings-deep.png](docs/screenshots/builtin-settings-deep.png)
- 自定义规则页（全局规则文本、密钥）：[custom-settings.png](docs/screenshots/custom-settings.png)
- 上传时的问答（右键包 › code2api › 上传接口文档到 Apifox）：[upload-questions.png](docs/screenshots/upload-questions.png)
- Apifox 对应关系表（底部面板，直接改表就是改文件）：[targets-table.png](docs/screenshots/targets-table.png)
- 导入结果表（同一面板的另一个页签，每批一行，留着最近一次上传）：
  [results-table.png](docs/screenshots/results-table.png)
- 导出 OpenAPI 文档的结果（通知里写明写到哪、有多少接口与数据模型）：
  [export-openapi.png](docs/screenshots/export-openapi.png)

## 解决的是哪几件麻烦事

- 改完接口要跑起服务、打开 `/v3/api-docs`、再在 Apifox 里贴一次；服务起不来或者依赖内网配置就卡住。
- 常量路径算不对：`@RequestMapping(ApiPaths.USER)`、`@GetMapping("${admin.path}/list")` 这类写法在
  多数工具里只剩一个占位符。
- 模块前缀丢：多模块项目里每个模块自己的 `server.servlet.context-path`，工具只认根配置。
- Kotlin 的 `val name: String get() = ...` 拿不到类型，字段说明也读不出来。
- 已有的 Apifox Helper 插件会在 `@ignore` 和 `.apifox-helper.properties` 上报错，一条写坏的规则
  让整份文件失效。这里一条规则解析失败只记成一条提示，其余规则照常生效。

## 现在能做什么

**扫描**

- `@RestController` / `@Controller` 加 `@GetMapping`、`@PostMapping`、`@RequestMapping` 等；
  路径里的常量引用和 `${...}` 占位符按源码解析。
- JAX-RS（Quarkus、Jersey、RESTEasy，`javax.ws.rs` 与 `jakarta.ws.rs` 都认）：类上的 `@Path`
  加方法上的 `@GET`/`@POST`/…；`@PathParam`/`@QueryParam`/`@HeaderParam`/`@CookieParam`/
  `@FormParam`/`@BeanParam` 按注解说的是哪一处入参写入，`@MatrixParam` 写进 query（OpenAPI 没有
  matrix 位置），`@Context` 入参不进文档；`@Produces`/`@Consumes` 方法上的覆盖类上的，
  `MediaType.APPLICATION_JSON` 这类 API 常量按名字认出来。类上没写 `@Path` 的方法不当接口
  （那是子资源定位器）。和 Spring 一起出现在同一个方法上时只列一次，留 Spring 那条。
- 模块前缀读每个模块自己的 `application*.yml|yaml|properties`、`bootstrap*`。
- 改完**没保存也能扫、能传**：读的是编辑器里的当前内容。只有从没存过盘的新文件不在其列——先保存一次。
- 结果进 IDE 的 Endpoints 面板，按 `plugin.toml` 里声明的文件变更重扫。面板里 IDE 自带的粗略扫描
  与这里的行**并存**（同一路径会出现两次：一条 `${...}` 原样、一条已折叠），我们的行标成
  `code2api · Spring` / `code2api · JAX-RS`，用面板顶部的 **框架** 筛一下就只看得到这一份。
- 认哪些注解、类型展开到第几层、全局忽略规则写在哪儿：设置 › 插件 › Code2Api › **内置规则** 与
  **自定义规则**。设置每次扫描现读，但面板不会自己动——改完按那页的「重新扫描接口」。
- 文档注释（Java 的 `/** */`、Kotlin 的 `///`）进接口摘要与参数说明；没有 `@Tag` 时，
  类自己的文档注释就是分组名——控制器写成中文注释的工程不用再补注解。
- `@Operation(hidden = true)` 和 `@ignore` 一样把接口挡在文档外，私有方法不参与；
  `@Deprecated("该接口已废弃")` 的原因写进描述，不只是打一个废弃标记。

**数据模型**

- 请求体和响应类型展开成 `components/schemas`，接口里以 `$ref` 引用。
- 泛型按实参展开：`R<IPage<AssetVO>>` 生成 `RIPageAssetVO`，其中 `data.records` 指向 `AssetVO`，
  分页形状（`records`/`total`/`size`/`current`/`pages`）来自 MyBatis-Plus 的真实字段；写成实现类
  `R<Page<AssetVO>>` 同样展开，不会留一个读不到源码的名字。
- 继承链上的字段一起进模型，父类的必填约束不会被子类抹掉。
- 序列化库决定字段名与去留：Jackson 的 `@JsonProperty`、`@JsonIgnore`、`@JsonIgnoreProperties`、
  `@JsonValue`、`@JsonFormat(shape = STRING)`；GSON 的 `@SerializedName`、`@Expose`（类里出现
  `@Expose` 就只展开标了的字段）；Fastjson 1 与 2 的 `@JSONField(name/serialize/deserialize/format)`、
  `@JSONType(ignores)`。
- 校验注解变成约束：`@NotNull` / `@NotBlank` → `required`，`@Size` / `@Min` / `@Max` /
  `@Pattern` → `maxLength`、`minimum`、`pattern` 等。
- Swagger / OpenAPI 注解优先于源码：`@Schema`、`@Parameter(description, example, hidden)`、
  `@ParameterObject`、`@Operation`、`@Tag`、`@ApiResponse`、`@Hidden`。
- Kotlin 的写法都认：data class 构造参数上的 KDoc 进字段说明；`fun a() = b.a()` 这类只写
  「调用谁」的函数，返回类型从它调用的 service 里读，并按那个文件的 import 解析；
  `val x: T get() = …`、伴生对象、接口里没有方法体的成员都不丢。
- 读不到源码的类型不编：原样保留写下的名字，并列出未解析项，不会凭空生成一个结构。

**忽略规则**

- `.apifox-helper.properties`（沿用 IDEA 版 Apifox Helper 的写法）和 `.code2api.properties`。
- 设置页 › **自定义规则** 那页写的文本是同一台引擎读的，相当于工程根多放一份兼容方言的
  文件：先读它，再读工程里的文件，所以同名的键以工程里的为准。最多读 500 行，整份文件误贴进来时
  只多一条提示，不拖住扫描。那框的默认值是官方规则文件的抬头（`#configs`、`#dev`、
  `#auto.format.url`、`#max.elements`）——四行都不改变扫描结果，删掉也行；`#max.deep` 没进默认值，
  因为规则文本的优先级高于「内置规则」页的层数框，写了就会把那个框顶掉。
- 官方那份规则里的 `#max.deep=20` 这类写法也认：`#` 后面跟一个键名和一个 `=` 就是设置，其余的
  `#` 行还是注释。有消费者的只有 `#max.deep`，`#dev`、`#auto.format.url`、`#max.elements` 会留在
  提示里说明「读到但暂不生效」。它覆盖设置页的层数，只认根作用域——设置页与工程根的规则文件；
  某个模块自己写的那个数不改别的模块，也不改这里。
- 认这些键：`ignore.field` / `field.ignore`、`ignore.class`、`ignore.param`、`ignore.method`、
  `ignore.path`、`ignore.annotation`、`allow.field`、`field.name`、`class.prefix.path`、
  `properties.additional`、`json.rule.convert[...]`。
- `[模块路径/**]` 小节只作用于它下面的行。
- 成员文档里的 `@ignore`（可带原因）直接把它挡在文档外。

**导出 OpenAPI**

- 右键控制器、整个包或目录 › code2api › 导出 OpenAPI 文档：选一个工程内的位置，写出
  `openapi.json`（OpenAPI 3.0.1，含展开的数据模型）。
- 与上传同一套扫描和模型展开，但文档里不带 Apifox 私有字段；不填令牌、不联网，
  读不到源码的类型照样保留写下的名字，不凭空生成结构。

**上传到 Apifox**

- 编辑器或项目树里右键单个控制器、整个包或整个目录 › code2api › 上传接口文档到 Apifox。
- 生成 OpenAPI 3.0.1 文档，每个控制器一个 Apifox 目录，挂在你选的那级目录下面。
- **去处在上传时选**：依次问 项目 → Apifox 模块 → 接口目录 → 数据模型目录 → 分支，每个问题都从
  Apifox 自己的列表里挑（IDE 原生快捷列表，可搜名称和 ID）。模块和分支只有一条时不问。
- **接口目录**默认先给 **新建一层目录**：问目录名和上级目录，然后把每个控制器各建在它下面一层。
  **数据模型目录是可选项**，默认第一项就是（数据模型根目录）——不分目录；也可以选已有的一级，同样
  能 **新建一层**（这批模型全都放进去）。目录名写在文档每个模型自己的 `x-apifox-folder` 上：官方
  只给接口文档了这个键，实测模型上也认——接口树里没有这个名字时，Apifox 会建出这个模型目录并把模型放进去。
- 答完就写进工程的 **`.openidea/code2api.toml`**：全工程一份（项目 ID、三种导入方式、接口位置改变
  时），每个代码模块一个 `[[module]]` 块（Apifox 项目 / Apifox 模块 / 接口目录 / 数据模型目录 / 分支）。
  下一次上传同一个模块直接进确认，不再问。这份文件是**唯一的一份数据**：能直接打开改，改完下次就按
  改后的走；删掉它等于清除全部重来。`.openidea/` 是 IDE 自己的目录，IDE 不把它当工程改动，所以它不会
  出现在版本控制里。问过的答案一给出就写，停在确认框上取消也不会白问。
- **同一个仓库换个克隆/工作树，不用重答**：这台机器答过这个 Git 远端的仓库，新克隆的首次上传直接沿用
  那份答案，确认框里会写明「沿用」；工程里一旦有了 `.openidea/code2api.toml`，就只认文件，记忆只是
  起点。「清除全部重来」把文件和这份记忆一起删掉。
- **同名目录不猜**：文件里写的目录名在 Apifox 树里遇到多个同名，不取第一个——这次上传改为手选，
  选好的 ID 写回文件，确认摘要里会说明。
- **多模块工程按模块分开传**：一次上传会拆成几批，每批只带自己那批接口的数据模型。
  一个块会连它下面的子模块一起管（`common` 管着 `common/common-all`），留空的格子跟着上传时选的那个走。
- 认控制器类注释里的 `@module 项目名`：文件里没有这一块时，上传会停下来问你是**在文件里各加一行**
  （插件补上空的对应关系行并打开这个文件，本次上传停下），还是这次和其它接口一起传。
- 上传到哪个项目**从 Apifox 的列表里选**（可搜名称、团队、ID），选一次之后记在这个文件里；
  读不到列表时退回手填 ID，并说明为什么。
- 最后只弹一次确认，逐批写清去哪个项目、哪个目录、多少接口，再加冲突处理方式和未上传的数量；
  目录列表没读到时会说明上面的目录是按设置页或工程文件写的名字算的。
- **不会删除** Apifox 里没匹配上的接口和数据模型：`deleteUnmatchedResources` 写死为 `false`，
  不接受任何设置覆盖。
- 结果按接口、数据模型分开报数，新建的目录也按**接口目录 / 数据模型目录**分开说；有失败就不说成功，
  失败的批次和已导入的份数都写出来。
- **导入结果表**：底部面板 **Apifox 对应关系** 旁边的另一个页签，每批一行——批次名、接口四项计数、
  数据模型的四格、目录、以及 Apifox 说回的错。摘要那一行会把几批拍平成一句总话，表是它留下来的一半：
  哪一批只更新了三个接口、哪个模型没导进去，气球消失后还能查。只读，不写文件；行是最近一次上传的，
  下次上传换掉。没上传过时它是空的，命令 `code2api: 显示导入结果表`（工具菜单里也有）打开它。

**设置面板**（设置 › 插件 › Code2Api，三页：上传到 Apifox、内置规则、自定义规则）

*内置规则 / 自定义规则*

- 官方设置里这两项挂在「代码识别」下面，是三级树；宿主给插件的设置树只有两级（page id 不许含点），
  所以这里拆成两页平级摆着，名字沿用官方那两个子页：**内置规则**是开关与展开层数，**自定义规则**是
  那框全局规则文本。
- 8 个开关管的是**读不读**，不是准不准：关掉一家，它那些注解里的名字、说明、`hidden` 标记一律不进
  文档，接口退回注释与源码。默认全开。`@Deprecated` 和注释里的 `@ignore` 不属于任何库，任何开关都
  不影响它们。
- Spring 恒开，不给开关（官方亦然）。JAX-RS、Jackson、GSON、Fastjson、Swagger 3、Swagger 2、
  Bean Validation、MyBatis-Plus / PageHelper 分页各一项。
- 关掉 Swagger 2 那项，被 `@ApiIgnore` 藏起来的接口会重新出现——这是「完全不读」的一致语义，
  不是漏判。`@ApiResponse` 两代同名，另一项还开着就仍会读。
- **类型展开最大层数**：默认 10，与 IDEA 版 Apifox Helper 的 `#max.deep` 一致；超出会在结果里说明
  停在哪一层。规则文本写了 `#max.deep` 时以它为准。
- **自定义规则**：一框全局生效的 `.apifox-helper.properties` 文本，见上面「忽略规则」。
- 按钮：**重新扫描接口**，两页底部都有。设置是每次扫描现读的，但面板不会自己动——SDK 1.25 没给插件
  刷新接口列表的通道，改完按这个按钮看结果。

*上传到 Apifox*

- 身份认证：公网 SaaS 或私有化部署地址。
- 导入：接口上级目录（所有模块共用的兜底目录）、匹配到相同接口时、匹配到相同数据模型时（各是独立
  下拉：每次问我 / 智能合并 / 覆盖所有字段 / 不导入 / 保留两者）、接口位置改变时（不移动 / 移动到对应
  目录 / 每次问我）。
- 这几项都是**兜底**：填了就按填的走，留空就交给上传时问、问完记在 `.openidea/code2api.toml` 里。
  选「每次问我」= 第一次问，答案写进那个文件；要重新问就用下面的「清除全部重来」。
  设置项按**项目作用域**填（设置页右上角 全局 / 项目 切换）：项目级只影响当前工程，没填时退回全局值。
  什么都不填也能上传——全部接口走上传时问出来的那一处。
- 文件里的格子**名字和 ID 都收**：写 `后端/erp`、`开发分支`，插件会去 Apifox 的列表里对出它的 ID 再发；
  对不上的纯数字照你写的 ID 发。接口目录填了树里没有的名字，就是这次要新建那层目录。
  数据模型目录也认名字（旧版「只能填 ID」的说法是错的，开放接口有列目录的接口）。
  ID 后面那个注释是 Apifox 给它的名字，写进去时一并存着，看得见也不用去查。
- Apifox 项目 ID **不在设置项里**：设置项只有一份作用域，全局填了会让另一个工程的接口传进错项目。
  它只属于当前打开的工程，写在这个工程的 `.openidea/code2api.toml` 里。
- 按钮：**选择 Apifox 项目**（列表来自 Apifox，记在本工程的文件里）、**测试令牌**（连账号和项目一起验，
  并显示本工程当前选的是哪个项目）、**打开上传对应关系文件**（还没写过就先放一份带说明的空文件再打开）、
  **清除全部重来**（把本工程的文件清成空表，旧版本存在插件存储里的答案和本仓库的远端记忆一起删）。

同样的几项也是命令：查找操作搜 `code2api`，或工具菜单，在任何窗口都有效。设置页的按钮要求 IDE
会在独立设置窗口里渲染插件的提问和通知 —— 这个修复从 0.1.62 起带上（#11688），更早的正式版请用
命令面板或工具菜单。

## 还不做

- WebFlux、Feign，编辑器行内 gutter 标记。
- Endpoints 面板实时跟着未保存的编辑器走：面板按保存触发的重扫更新（上传和扫描命令读的是
  编辑器当前内容，不受此限）。
- 直接发 HTTP 调试。
- 只看得到项目里的源码：纯 jar 依赖的类保留写下的全限定名，字段要源码里有才会展开；
  只打开单个模块时，别的模块的类型同样读不到，文档会写明而不是留空。

## 常见问题

**要跑起服务才能生成文档吗？**
不用。整个链路只读源码和配置文件，不起进程、不调接口。服务起不来、依赖内网配置的工程照常能传。

**不用 Apifox，只想要一份 openapi.json？**
可以：右键控制器或包 › code2api › 导出 OpenAPI 文档，写到工程里你选的位置。这条链路不需要令牌、
不联网，写出的就是普通 OpenAPI 3.0.1，不带 Apifox 私有字段。

**扫描结果可信到什么程度？**
在一个近千接口规模的业务工程实测：951 个接口、870 个数据模型全部从源码展开，包括常量路径、
`${...}` 占位符、`R<IPage<AssetVO>>` 这类嵌套泛型和继承链上的字段。读不到源码的类型**不编**：
文档保留写下的全限定名并列出未解析项，不会凭空生成结构。

**只有 jar 里的类、没有源码怎么办？**
类型名原样进文档，字段展开不了——这是刻意的：猜出来的字段比缺字段更糟。把那个模块一起打开
（或让源码在同一个工作区里）就能展开。

**改了控制器还没保存，上传的是新代码吗？**
是。读的是编辑器里的当前内容，未保存的修改直接生效。唯一例外是**从没保存过**的新文件：
它不在文件列表里，扫描看不见，先保存一次。

**换了个目录重新 clone，上传要重头答一遍？**
同一台机器不用：答案按 Git 远端认出是同一个仓库，首次上传直接沿用，确认框里会写明。换机器、
或者用了「清除全部重来」，才会重新问。

**会不会动我在 Apifox 里已有的东西？**
不会删：`deleteUnmatchedResources` 写死 `false`，任何设置都改不了它。已存在的接口怎么处理
只按你选的导入方式来；接口位置改变时默认**不移动**。

## 安装

插件市场里搜 **code2api**（发布者 `blutterz`，id `blutterz.code2api`）；设置页的按钮从
OpenIDEA 0.1.62 起可用，更早的正式版请用命令面板或工具菜单。

要自己构建一份：需要 OpenIDEA（插件 API 1.21 以上，仓库里的 `engines.openidea` 为准）。

```sh
rustup target add wasm32-wasip2
cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin
openidea-plugin build .
```

然后 设置 › 插件 › 齿轮 › **从磁盘安装插件…**，选这个仓库的文件夹（或 `openidea-plugin pack .`
产出的 `.oiplugin`）。只想边改边看效果：`openidea-plugin link .`，改完重新 `build`。

## 依赖与本地开发

`openidea-plugin`（插件 SDK）从 GitHub 上的 IDE 仓库取。要用本地 checkout，在仓库里建
`.cargo/config.toml`（已 gitignore，因为路径不存在时 Cargo 每条命令都会失败）：

```toml
paths = ["../../openidea/sdk/rust/openidea-plugin"]
```

检查：

```sh
cargo test                              # 全部离线：对 mock host 发请求，再断言发出去的字节
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
openidea-plugin check .
```

`samples/demo-api/` 是合成夹具，测试和手动验证都以它为准。

## 权限与令牌

| 权限 | 用途 | 不给会怎样 |
| --- | --- | --- |
| `project.read` | 读控制器源码 | 必需 |
| `secrets` | 把 Apifox 访问令牌存进系统钥匙串 | 无法上传 |
| `storage` | 读出旧版本记住的上传去处、搬进工程文件，「清除全部重来」也顺手清掉它 | 旧答案不迁移，照常重新问 |
| `project.write` | 两类文件，都在这个工程里：`.openidea/code2api.toml` 记上传问过一遍的去处；导出时写你选定的 `openapi.json` | 去处每次上传重新问，末尾说明没写进去；文档导不出来 |
| `vcs.read` | 读一次 Git 远端地址，认出「同一个仓库的另一个克隆」以沿用答案；地址不出本机 | 新克隆认不出旧答案，照常重新问 |
| `net:api.apifox.com` | 调用 Apifox 开放接口（拉项目列表、导入文档） | 只能扫描，不能上传 |
| `net:setting:baseUrl` | 访问你填写的私有化部署地址 | 私有化地址不可用 |

令牌只以占位符 `{{secret:apifox_token}}` 出现在请求里，由 IDE 在发出的瞬间替换：插件读不到它，
也不会把它显示到界面、写进文件或配置。`Authorization` 头只会带往清单里授权的主机。反过来说，
源码注释、示例值里若出现 `{{secret:…}}` 这种字样，IDE 也会把它换成真实令牌发出去——所以上传在
发送前检查文档内容，遇到就停下并说明原因，把那段文字改掉再传即可。

## 许可

Apache-2.0。功能参照 Apifox Helper（IDEA 插件）设计，代码独立编写。
