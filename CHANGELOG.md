# 更新记录

每个版本的包都在 [Releases](https://github.com/blutterz/code2api/releases) 页上，那里连下载链接和
sha256 一起给。这一页只留一句话版的改动，方便回来看。

## 0.6.0 · 2026-12-23

- 开始读 JAX-RS 资源类（Quarkus、Jersey、RESTEasy），和 Spring 用同一套扫描与模型展开。
- Endpoints 面板每行写明是谁读的（`code2api · Spring` / `code2api · JAX-RS`），能和 IDE 自带那份分开筛。
- 展开字段模型时，GSON 的 `@SerializedName` / `@Expose`、Fastjson 的 `@JSONField` 和 Jackson 一样认。
- 代码识别设置按官方那棵树的叫法拆成「内置规则」和「自定义规则」两页。
- 上传多了一张 **导入结果** 表：每批一行，接口与数据模型各自的新增 / 更新 / 跳过 / 失败，还有 Apifox 回说的错。
- 上传中途提问被关掉时不再报失败，日志写明停在哪一问。

## 0.5.2 · 2026-12-22

`@DateTimeFormat`（`pattern` 和 `iso` 两种写法）也把入参和字段标成 `date` / `date-time`；和
`@JsonFormat` 说的是同一件事时只标一次。

## 0.5.1 · 2026-12-22

新增「导出 OpenAPI 文档」命令：右键控制器、包或目录，把扫描结果写成工程里的 `openapi.json`。
不起服务、不填令牌、不联网，文档里不含 Apifox 私有字段。

## 0.5.0 · 2026-12-22

- 同一个仓库的新克隆沿用这台机器答过的上传去处（按 Git 远端认出来，确认框里写明）。
- 上传前拒绝文档里出现 `{{secret:…}}` 字样，免得令牌跟着注释进 Apifox。
- 目录名在 Apifox 树里撞上好几个同名的，改成让你手选，选好的 ID 写回文件。
- 控制器改完没保存也能传，读的是编辑器里的当前内容。

## 0.4.1 · 2026-12-21

修一个解析问题：代码里没写 import 时，嵌套类型 `EnumPattern.List`（`@Repeatable` 的容器注解）不再抢走
裸 `List<T>` 的解析。

## 0.4.0 · 2026-12-21

第一版进市场：扫 Spring 控制器的 Java / Kotlin 源码，展开请求体和响应的数据模型，写进 IDE 的 Endpoints
面板；右键上传到 Apifox，项目、模块、接口目录、数据模型目录、分支在上传时选，答案记在工程的
`.openidea/code2api.toml` 里，那张对应关系表改的就是它。
