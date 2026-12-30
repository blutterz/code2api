# 代码是怎么被认成接口的

README 里那张表说了"认什么"，这一页说"怎么认"和"为什么这样认"。你要改设置，先看最后两节
（**忽略规则** 和 **设置里的两页**），那是最容易踩坑的地方。

## 扫描认哪些写法

### Spring

- 类上有 `@RestController` 或 `@Controller`，方法上有 `@GetMapping`、`@PostMapping`、`@PutMapping`、
  `@DeleteMapping`、`@PatchMapping`、`@RequestMapping`，就算一个接口。
- WebFlux 的控制器用的就是上面那批注解，所以直接认得：`Mono<T>` 出的是 `T`，`Flux<T>` 出 `T` 的数组，
  `@RequestBody Mono<T>` 的请求体按 `T` 算。`ServerWebExchange`、`ServerHttpRequest`、
  `ServerHttpResponse` 和 `HttpServletRequest` 一样是容器递进来的，不进文档。函数式路由
  （`RouterFunction`、`route().GET(...)`）不认，那种写法没有注解可读。
- 路径写成常量引用时，插件按源码把它算出来。比如 `ApiPaths.BASE = "/api" + VERSION`、
  `VERSION = "/v1"`，最后折成 `/api/v1`，不会留下一个看不懂的常量名。
- 路径里的 `${...}` 占位符，从**这个模块自己的**配置文件里找答案：`application*.yml`、
  `application*.yaml`、`application*.properties`、`bootstrap*`。
- 一个方法里写了多个路径、又写了多个动词，就是多个接口。`@RequestMapping(value = {"/search",
  "/list"}, method = {GET, POST})` 出四条。
- 你自己写的注解，只要里面套了 `@RequestMapping(method = GET)`（比如 `@GetPage` 这类），动词跟着
  算出来。
- 正则原样保留在路径变量里：`@GetMapping("/{id:\\d+}")` 写成 `{id:\d+}`。
- `params = "force=true"` 这种条件不影响路由本身，接口照样列出来。

### JAX-RS

- `javax.ws.rs` 和 `jakarta.ws.rs` 都认，所以 Quarkus、Jersey、RESTEasy 的项目都能扫。
- 类上写 `@Path`，方法上写 `@GET` / `@POST` / `@PUT` / `@DELETE` / `@PATCH` / `@HEAD` /
  `@OPTIONS`。
- 方法参数按注解说的位置放：`@PathParam` 进路径、`@QueryParam` 进查询、还有 `@HeaderParam`、
  `@CookieParam`、`@FormParam`、`@BeanParam`。`@MatrixParam` 只能放进 query，因为 OpenAPI 没有
  matrix 这个位置。`@Context` 注入的参数不进文档。
- `@Produces` / `@Consumes` 以方法上的为准，方法没写才看类上的。写成
  `MediaType.APPLICATION_JSON` 这种 API 常量的，按名字认得出来。
- 类上没写 `@Path` 的方法不当接口处理——那是 JAX-RS 的子资源定位器，不是路由。
- 一个方法上 Spring 和 JAX-RS 的注解同时出现时，只列一次，留 Spring 那条。

### 什么时候扫、配置文件读哪份

- 每个模块的前缀读**它自己**的 `application*.yml|yaml|properties` 和 `bootstrap*`，不是只认根目录那份。
- 改完代码**没保存也能扫、也能传**：读的是编辑器里的当前内容。只有那种从没存过盘的新文件不在其列，
  先保存一次就行。
- 扫出来的结果进 IDE 的 Endpoints 面板，按 `plugin.toml` 里声明的文件变更自动重扫。
- 面板里 IDE 自带的粗略扫描和我们的行**会同时出现**（同一条路径两次：一条 `${...}` 原样、一条已经
  折叠好）。我们的行标成 `code2api · Spring` 或 `code2api · JAX-RS`，用面板顶部的 **框架** 筛一下就
  只看得到我们这份。
- 注释也算文档的一部分：Java 的 `/** */`、Kotlin 的 `///` 会进接口摘要和参数说明。类上没写 `@Tag`
  时，类自己的文档注释就当分组名——控制器写成中文注释的工程，不用再补一遍注解。
- `@Operation(hidden = true)` 和注释里的 `@ignore` 一样，把这个接口挡在文档之外；私有方法本来也不参与。
- `@Deprecated("该接口已废弃")` 里写的原因会一并放进描述，不只是打个废弃标记。

## 数据模型怎么展开

请求体和响应的类型会展开成 `components/schemas`，接口里用 `$ref` 指过去。

- 泛型按实参展开。`R<IPage<AssetVO>>` 会生成一个叫 `RIPageAssetVO` 的模型，其中 `data.records`
  指向 `AssetVO`；分页那几个字段（`records` / `total` / `size` / `current` / `pages`）取自 MyBatis-Plus
  的真实字段。写成实现类 `R<Page<AssetVO>>` 同样能展开，不会留一个读不到源码的空名字。
- 只装一个东西的外壳按里面那个算：`Optional<User>`、`Future<User>`、`CompletableFuture<User>`、
  `kotlin.Result<User>`、`Mono<User>` 都出 `User` 的形状；`Flux<User>` 和 `List<User>` 一样出数组。
  `ResponseEntity<User>` 这类传输外壳在认路由那一步就已经剥掉了，留在这里的是序列化真正要写的东西。
- 父类继承下来的字段一起进模型，父类写的必填约束不会被子类抹掉。
- 字段叫什么名、留不留，由你用的序列化库决定：
  - **Jackson**：`@JsonProperty`、`@JsonIgnore`、`@JsonIgnoreProperties`、`@JsonValue`、
    `@JsonFormat(shape = STRING)`；
  - **GSON**：`@SerializedName`（`alternate` 里那些别名也算）、`@Expose`。类里只要出现了 `@Expose`，
    就只展开标了的字段；`serialize = false` / `deserialize = false` 决定这个字段是只读还是只写。
  - **Fastjson 1 和 2**：`@JSONField` 的 `name` / `serialize` / `deserialize` / `format`、
    `@JSONType(ignores)`。
- 校验注解变成 OpenAPI 的约束：`@NotNull`、`@NotBlank` 进 `required`；`@Size`、`@Min`、`@Max`、
  `@Pattern` 变成 `maxLength`、`minimum`、`pattern` 这些。
- Swagger / OpenAPI 注解写过的内容优先于源码推断：`@Schema`、`@Parameter`（description、example、
  hidden）、`@ParameterObject`、`@Operation`、`@Tag`、`@ApiResponse`、`@Hidden`。
- Kotlin 的几种写法也都跟得上：data class 构造参数上的 KDoc 进字段说明；`fun a() = b.a()` 这种只写
  「调用谁」的函数，返回类型从它调用的那个 service 里读，并按那个文件的 import 解析；`val x: T
  get() = …`、伴生对象、接口里没有方法体的成员都不会丢。
- **读不到源码的类型不编**：保留你代码上写的那个名字，另外把未解析的项列出来告诉你，不会凭空生成
  一个结构。

## 忽略规则

想让某些字段、某些类、某些接口不进文档，写配置文件。

- 插件认两个文件：`.apifox-helper.properties`（沿用 IDEA 版 Apifox Helper 的写法，老项目直接能用）和
  `.code2api.properties`。
- 认这些键：`ignore.field` / `field.ignore`、`ignore.class`、`ignore.param`、`ignore.method`、
  `ignore.path`、`ignore.annotation`、`allow.field`、`field.name`、`class.prefix.path`、
  `properties.additional`、`json.rule.convert[...]`。
- 写 `[模块路径/**]` 这样的小节标题，下面的规则就只作用于那个模块。
- 不想让某个成员进文档，直接在它的文档注释里写 `@ignore`，后面还能带一句原因。
- 某一条规则写坏了，只记成一条提示，其余规则照常生效——整份文件不会因为一行写错而全部失效。

设置页 **自定义规则** 那个文本框是同一套引擎在读的，效果相当于在工程根多放一份这个文件：先读文本框
里的内容，再读工程里的文件，所以同名的键以工程里的为准。最多读 500 行，整份大文件误粘进去也只是多
一条提示，不会拖慢扫描。

那个框的默认值是官方规则文件的抬头四行（`#configs`、`#dev`、`#auto.format.url`、`#max.elements`）——
这四行都不改变扫描结果，删掉也没关系。默认值里没放 `#max.deep`，因为规则文本的优先级比「内置规则」
页里那个层数输入框高，写了就会把那个框顶掉。

官方规则文件里 `#max.deep=20` 这种写法我们也认：`#` 后面跟一个键名和一个 `=` 就是设置，其余以 `#`
开头的还是注释。真正有人读的只有 `#max.deep`；`#dev`、`#auto.format.url`、`#max.elements` 会留在
提示里告诉你"读到了，但暂时不生效"。`#max.deep` 会盖掉设置页里那个层数，但只算写在两处的：设置页那个
文本框，和工程根目录下的规则文件。某个模块自己目录里写的那个数，只管那个模块自己，不会改动上面这两处。

## 设置里的两页

官方设置里这两项挂在「代码识别」下面，是个三级树。宿主给插件的设置树只有两级（page id 里不许含点），
所以这里拆成两页平级摆着，名字还是沿用官方那两个子页。

### 内置规则

- 那 8 个开关管的是**读不读**，不是准不准。关掉一家，它那些注解里的名字、说明、`hidden` 标记就一律
  不进文档，接口退回用注释和源码。默认全开。
- `@Deprecated` 和注释里的 `@ignore` 不属于任何库，任何开关都影响不到它们。
- Spring 恒开、不给开关（官方也是这样）。剩下的：JAX-RS、Jackson、GSON、Fastjson、Swagger 3、
  Swagger 2、Bean Validation、MyBatis-Plus / PageHelper 分页，各一项。
- 关掉 Swagger 2 那项，被 `@ApiIgnore` 藏起来的接口会重新出现在文档里。这是"完全不读"的一致语义，
  不是漏判。`@ApiResponse` 两代同名，只要另一项还开着就仍会读。
- **类型展开最大层数**：默认 10，跟 IDEA 版 Apifox Helper 的 `#max.deep` 一致。超出层数时会在结果里
  告诉你停在哪一层。规则文本里写了 `#max.deep` 的话，以它为准。

### 自定义规则

- 一个文本框，内容是全局生效的 `.apifox-helper.properties` 文本，详见上面「忽略规则」。
- Apifox 令牌也在同一个页上，按服务器一条：切到另一台 Apifox 服务器时用的是那台自己的令牌，旧服务器的
  那一条不会跟着过去。

### 页底的「重新扫描接口」按钮

两页底部都有这个按钮。设置本身是每次扫描现读的，但面板不会自己动——SDK 1.25 没给插件刷新接口列表的
通道，所以改完设置要按这个按钮才看得到结果。
