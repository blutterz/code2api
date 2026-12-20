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
  分页形状（`records`/`total`/`size`/`current`/`pages`）来自 MyBatis-Plus 的真实字段。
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
- 生成 OpenAPI 3.0.1 文档，每个控制器一个 Apifox 目录，可以统一挂在你填的上级目录下面。
- 上传到哪个项目**从 Apifox 的列表里选**（IDE 原生快捷列表，可搜名称、团队、ID），选一次之后**按打开的工程记住**；
  读不到列表时退回手填 ID，并说明为什么。
- 设置填齐后只弹一次确认，写清项目、接口数量、冲突处理方式和目录；缺的项先问一次再记住。
- **不会删除** Apifox 里没匹配上的接口和数据模型：`deleteUnmatchedResources` 写死为 `false`，
  不接受任何设置覆盖。
- 部分接口导入失败时按失败报告，不会说成成功。

**设置面板**（设置 › 插件 › Code2Api › 上传到 Apifox）

- 身份认证：公网 SaaS 或私有化部署地址。
- 导入：接口上级目录、匹配到相同接口时的处理（每次问我 / 自动合并 / 覆盖所有字段 / 跳过已有 /
  另建新的，下拉选）。
- Apifox 项目 ID **不在设置里**：设置页只有一份作用域，全局填了会让另一个工程的接口传进错项目。
  它现在只属于当前打开的工程，存在插件自己的存储里。

**工具菜单**（也可以用 查找操作 搜 `code2api`）

- **code2api: 选择上传到哪个 Apifox 项目**（列表来自 Apifox，按当前工程记住）、**code2api: 测试 Apifox
  令牌**（连账号和项目一起验，并显示本工程当前选的是哪个项目）、**code2api: 清除记住的 Apifox 答案**（只清本工程）。
- 这三条故意不放设置页：已发布的 IDE 版本里，独立设置窗口不渲染插件的提问和通知（IDE 侧已在修），
  那里的按钮点了没有任何反馈，没回答的提问还会一直占着插件；设置页动作的返回值也会被丢掉。
  命令面板和工具菜单在任何窗口都有效。

## 还不做

- WebFlux、Feign、JAX-RS，编辑器行内 gutter 标记。
- 直接发 HTTP 调试。
- 只看得到项目里的源码：纯 jar 依赖的类保留写下的全限定名，字段要源码里有才会展开；
  只打开单个模块时，别的模块的类型同样读不到，文档会写明而不是留空。
- 上架插件市场：id 仍是 `local.code2api`，正式签名发布时会换成 `<publisher>.code2api`。

## 安装

需要 OpenIDEA（插件 API 1.21 以上，仓库里的 `engines.openidea` 为准）。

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
| `storage` | 按工程记住项目选择和导入方式 | 每次都问 |
| `net:api.apifox.com` | 调用 Apifox 开放接口（拉项目列表、导入文档） | 只能扫描，不能上传 |
| `net:setting:baseUrl` | 访问你填写的私有化部署地址 | 私有化地址不可用 |

令牌只以占位符 `{{secret:apifox_token}}` 出现在请求里，由 IDE 在发出的瞬间替换：插件读不到它，
也不会把它显示到界面、写进文件或配置。`Authorization` 头只会带往清单里授权的主机。

## 许可

Apache-2.0。功能参照 Apifox Helper（IDEA 插件）设计，代码独立编写。
