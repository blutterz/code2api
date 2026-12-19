# code2api

不用启动服务、不用手写文档：把 Spring 控制器的 Java/Kotlin 源码直接读成接口列表，列进 IDE 的
Endpoints 面板；右键控制器或整个包，一键上传到 Apifox。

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
- 文档注释（Java 的 `/** */`、Kotlin 的 `///`）进接口摘要与参数说明。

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
- 设置填齐后只弹一次确认，写清项目、接口数量、冲突处理方式和目录；缺的项先问一次再记住。
- **不会删除** Apifox 里没匹配上的接口和数据模型：`deleteUnmatchedResources` 写死为 `false`，
  不接受任何设置覆盖。
- 部分接口导入失败时按失败报告，不会说成成功。

**设置面板**（设置 › 插件 › Code2Api › 上传到 Apifox）

- 身份认证：公网 SaaS 或私有化部署地址。
- 导入：默认 Apifox 项目 ID、接口上级目录、匹配到相同接口时的处理（每次问我 / 自动合并 /
  覆盖所有字段 / 跳过已有 / 另建新的）。
- 两个动作按钮：测试令牌（连账号和项目一起验，上传前就能发现令牌或权限不对）、清除记住的答案。
- 没填的项回到「问一次，之后记住」，所以面板空着也能用。

## 还不做

- 数据模型：`$ref` 展开、SchemaRegistry、Jackson `@JsonProperty`、校验注解、Swagger 注解的字段
  说明——现在请求/响应类型只按源码类型名生成骨架。
- WebFlux、Feign、JAX-RS，编辑器行内 gutter 标记。
- 直接发 HTTP 调试。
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
| `storage` | 记住项目 ID 和导入方式 | 每次都问 |
| `net:api.apifox.com` | 调用 Apifox 开放接口 | 只能扫描，不能上传 |
| `net:setting:baseUrl` | 访问你填写的私有化部署地址 | 私有化地址不可用 |

令牌只以占位符 `{{secret:apifox_token}}` 出现在请求里，由 IDE 在发出的瞬间替换：插件读不到它，
也不会把它显示到界面、写进文件或配置。`Authorization` 头只会带往清单里授权的主机。

## 许可

Apache-2.0。功能参照 Apifox Helper（IDEA 插件）设计，代码独立编写。
