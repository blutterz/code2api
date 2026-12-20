# code2api

不用启动服务、不用手写文档：把 Spring 控制器的 Java/Kotlin 源码直接读成接口列表和它们的
请求/响应数据模型，列进 IDE 的 Endpoints 面板；右键控制器或整个包，一键上传到 Apifox。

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
- 模块前缀读每个模块自己的 `application*.yml|yaml|properties`、`bootstrap*`。
- 结果进 IDE 的 Endpoints 面板，按 `plugin.toml` 里声明的文件变更重扫。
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
- Jackson 决定字段：`@JsonProperty`、`@JsonIgnore`、`@JsonInclude`、`@JsonAlias`、
  `@JsonIgnoreProperties`。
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
- 认这些键：`ignore.field` / `field.ignore`、`ignore.class`、`ignore.param`、`ignore.method`、
  `ignore.path`、`ignore.annotation`、`allow.field`、`field.name`、`class.prefix.path`、
  `properties.additional`、`json.rule.convert[...]`。
- `[模块路径/**]` 小节只作用于它下面的行。
- 成员文档里的 `@ignore`（可带原因）直接把它挡在文档外。

**上传到 Apifox**

- 编辑器或项目树里右键单个控制器、整个包或整个目录 › code2api › 上传到 Apifox。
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

**设置面板**（设置 › 插件 › Code2Api › 上传到 Apifox）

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
  **清除全部重来**（把本工程的文件清成空表，旧版本存在插件存储里的答案一起删）。

同样的几项也是命令：查找操作搜 `code2api`，或工具菜单，在任何窗口都有效。设置页的按钮要求 IDE
会在独立设置窗口里渲染插件的提问和通知 —— 这个修复从 0.1.62 起带上（#11688），更早的正式版请用
命令面板或工具菜单。

## 还不做

- WebFlux、Feign、JAX-RS，编辑器行内 gutter 标记。
- 直接发 HTTP 调试。
- 只看得到项目里的源码：纯 jar 依赖的类保留写下的全限定名，字段要源码里有才会展开；
  只打开单个模块时，别的模块的类型同样读不到，文档会写明而不是留空。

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
| `project.write` | 只写 `.openidea/code2api.toml` 这一个文件：把上传问过一遍的去处记在工程里 | 每次上传都重新问，末尾说明没写进去 |
| `net:api.apifox.com` | 调用 Apifox 开放接口（拉项目列表、导入文档） | 只能扫描，不能上传 |
| `net:setting:baseUrl` | 访问你填写的私有化部署地址 | 私有化地址不可用 |

令牌只以占位符 `{{secret:apifox_token}}` 出现在请求里，由 IDE 在发出的瞬间替换：插件读不到它，
也不会把它显示到界面、写进文件或配置。`Authorization` 头只会带往清单里授权的主机。

## 许可

Apache-2.0。功能参照 Apifox Helper（IDEA 插件）设计，代码独立编写。
