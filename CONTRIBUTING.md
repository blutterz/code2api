# 怎么参与

想加一种认法、改一处行为，先在 [Issues](https://github.com/blutterz/code2api/issues) 里说一句要做什么，
免得白写。小修（错字、说明不清、看得过去的边界情况）直接发 PR 就行。

## 先把环境备好

需要 Rust（`Cargo.toml` 里写的是 edition 2024，用当前稳定版即可）、wasm 目标，以及 IDE 仓库自带的
`openidea-plugin` 命令：

```sh
rustup target add wasm32-wasip2
cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin
```

## 提交前跑这四条

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
openidea-plugin check .
```

四条都绿了才好 review —— CI 跑的就是同样这四条，[Actions](https://github.com/blutterz/code2api/actions/workflows/ci.yml)
页上能看到每次的结果。测试全部离线：它们对着一个 mock host 发出请求，再断言真正发出去的字节长什么样，
所以不需要 Apifox 令牌，也不会联网。

## 改动识别行为的时候

`samples/demo-api/` 是仓库自己编的演示工程，README 里的截图和例子都以它为准。加一种认法，就顺手在那里
补一段对应的写法，再补一条断言把它钉住——`tests/samples.rs` 钉住这个工程该出哪些路由，`tests/golden.rs`
钉住真实项目里那些写法（常量拼路径、路径数组、Kotlin 模板写法等），路由带的签名在 `tests/signature.rs`，
各家注解展开成什么模型在 `tests/schema.rs` 和 `tests/jaxrs.rs`，导出那一条链路在 `tests/export.rs`，
AI 那两条工具怎么停在没人答过的地方在 `tests/agent.rs`。
不钉住的行为，以后会被人改回去。

还有一条容易撞：`tests/arch.rs` 按目录检查分层，底层不许 import 上层，也只有最外面那层能直接跟宿主说话。
新增模块时注意它落在哪一层。

想当场看看扫出什么：

```sh
cargo run --example routes -- samples/demo-api
```

## 提交信息怎么写

跟着仓库现有的格式：`feat(scope): 一句英文说清行为变了什么`，比如
`feat(recognize): read GSON and Fastjson beside Jackson when expanding a model`。scope 用现有那批：
`route` / `schema` / `resolve` / `recognize` / `apifox` / `agent` / `settings` / `view` / `export` /
`docs` / `test` / `chore`。一个提交只做一件事，改行为和改文案分开。

## 装到自己的 IDE 里试

```sh
openidea-plugin build .
openidea-plugin link .        # 边改边看，改完重新 build
```

然后 设置 › 插件 › 齿轮 › **从磁盘安装插件…**，选这个仓库的文件夹。

有一件事要当心：别把测试用的工程放进链接插件的目录里。宿主对链接插件目录是递归监听的，只跳过 `.git`、
`target`、`node_modules`，那个工程一写文件（比如上传时写 `.openidea/code2api.toml`）就会把插件重载一遍，
正在等的提问跟着被撤回。截图也在这张网里：往仓库里落一张 png，Endpoints 面板刚列出的那批接口就整批消失——
重载把插件打回未激活，宿主判它不够格供 endpoints，回的是空表，日志一行都不留。拍图请写到仓库外面去。

## 发布

发版由维护者做：bump `plugin.toml` 与 `Cargo.toml`、重写 change-notes、跑上面四条、`openidea-plugin pack`
签名、打 tag、开 release，最后往 [社区注册表](https://github.com/l0ng-ai/openidea-plugins) 提一个 PR。
贡献者不用碰这一套。

### 文案住在哪儿

市场页的 概览 与 新功能 两屏渲染 Markdown，读的是 manifest 的 `description-file` 与
`change-notes-file`（API 1.18 起）：`description.md` 一句开场，下面三个小标题各带两三条；
`change-notes.md` 一个版本一节，`## 0.7.2` 一行版本号、一句加粗主题、每条一句话说完，历史版本一并带上。
manifest 里的 `description` 只用于市场列表那一行摘要，写一句就好。链接一律写成绝对地址：那一屏只放行
`https:` 与 `mailto:`，仓库相对路径点不动。

GitHub release 的正文是另一处，保持长文：`## 本版本改动` 下按主题分几段加粗小标题，末尾 `## 安装`
写明从磁盘安装的路径、包名的 sha256 与签名发布者。替换过 release 资产记得把那行 sha256 跟着改；
版本号与 tag 不动时，重打 tag 要把 `main` 和 tag 一起强推上去。
