# Translating doc entries into Simplified Chinese (`zh-CN`)

How an agent writes an entry of a docs directory's `zh-CN.docs.toml`. Where the table sits, its keys and what `check_docs` checks: `docs/design/luna-files.md` §8.7.1–§8.7.5. This file is the wording: every translation of the engine's docs follows it, and a group that needs a term this list lacks adds it here in the same change.

The reader is a game programmer in China reading luna's docs through MCP or the docs browser. Write as a careful Chinese technical writer would write the text from scratch: Chinese word order, short sentences, one term for one thing. Translate the meaning whole, adding and dropping nothing. Where the English is wrong or unclear, translate what it says and report the entry; the English is fixed in its own change.

## Never translated

These stay exactly as the English has them, byte for byte:

- **Code spans**: every `` `…` `` of the English, as many times as the English has it. `check_docs` compares a key's code spans with its English's as sets with counts, so dropping a repeated `` `count` `` or adding one fails the entry. Do not put a Chinese word in backticks, and do not turn an English word that is not in backticks into a code span.
- **Link targets** (`(…)` of a Markdown link). The link text is translated.
- **Ids and names**: entry ids, module names (`luna.logic`), crate names, component, field, param and status names, capability ids (`docs.search`), file paths and extensions, stage names (`Fixed`, `Update`), key names, TOML and JSON keys, even where the English writes them without backticks.
- **Numbers and units**: `60 Hz`, `4 x 2 x 4`, `16 ms`, `0.5`. A unit written as a word is translated (seconds 秒, pixels 像素, bytes 字节).
- **Names of things outside luna**: Vulkan, WebGPU, TypeScript, JavaScript, TOML, JSON, Markdown, MCP, HTTP, WebSocket, BM25, Ogg Theora, Jolt.

## Terms

One Chinese term per luna term, in every entry. Luna's terms are defined in `GLOSSARY.md`.

**Kept in English** (written as the English writes them, with spaces around them): Registry, blob, ECS, API, ABI, GPU, CPU, POD, LRU, VRAM in prose (keywords may add 显存), agent, id, UTF-8, wasm, schema (输入 schema), front matter.

**Fixed Chinese terms:**

| English | 中文 | English | 中文 |
|---|---|---|---|
| entity | 实体 | component | 组件 |
| component descriptor | 组件描述符 | field | 字段 |
| singleton | 单例 | symbol | 符号 |
| tag (a Symbol on an entity) | 标签 | label (an order point) | 排序标签 |
| event channel, channel | 事件通道，通道 | event, record | 事件，记录 |
| cursor | 游标 | intent | 意图 |
| system | 系统 | stage | 阶段 |
| schedule | 调度 | frame | 帧 |
| fixed step | 固定步 | hierarchy | 层级 |
| parent, child, subtree | 父实体，子实体，子树 | snapshot | 快照 |
| change log, change feed | 变更日志，变更流 | chunk | 块 |
| core | 核心 | module | 模块 |
| static / hot / script / linked module | 静态 / 热 / 脚本 / 链接模块 | hot reload | 热重载 |
| manifest | 清单 | data contract | 数据契约 |
| contract file | 契约文件 | plugin | 插件 |
| library | 库 | host, host function | 宿主，宿主函数 |
| C function | C 函数 | API table, API entry | API 表，API 条目 |
| capability | 能力 | invoke | 调用 |
| grant | 授权 | fault | 故障 |
| doc entry, docs | 文档条目，文档 | operation (a doc entry) | 操作 |
| goal, steps | 目标，步骤 | example | 示例 |
| param, returns | 参数，返回值 | status | 状态码 |
| translation, translation table | 译文，翻译表 | stale | 过时 |
| scene | 场景 | prefab, instance | 预制体，实例 |
| asset | 资产 | resource (`luna.resource`'s cache) | 资源 |
| importer, import | 导入器，导入 | project, package, pack | 项目，包配置，包 |
| rigid body | 刚体 | state machine | 状态机 |
| timer | 计时器 | action (input) | 动作 |
| pointer | 指针 | gamepad | 手柄 |
| text input, IME | 文本输入，输入法 | window | 窗口 |
| spawn, despawn | 生成，销毁 | insert, remove | 添加，移除 |
| enable, disable | 启用，禁用 | load, unload, reload | 加载，卸载，重载 |
| search, query | 搜索，查询 | descriptor | 描述符 |
| budget | 预算 | evict | 逐出 |
| stream | 流 | sandbox | 沙箱 |
| suspended (a module) | 挂起 | headless | 无头 |
| intern (a name) | 驻留 | capability catalog | 能力目录 |
| capability area | 能力领域 | contract module | 契约模块 |
| marker component ("tag" on a singleton) | 标记组件 | consumer (of a cache) | 使用方 |
| pin, sweep (a cache) | 固定，清扫 | gameplay | 游戏玩法 |
| transition, evaluation (a state machine) | 转换，求值 | app state | 应用状态 |
| mouse cursor | 光标 | caret (in text) | 文本光标 |
| label (text, not an order point) | 文本标签 | an entity's bits | 实体的位表示 |
| screen reader, accessibility | 屏幕阅读器，无障碍 | MCP bridge | MCP 桥接器 |

A word with a common Chinese rendering that the table lacks takes that rendering (着色器, 纹理, 网格, 碰撞体); add it here when a second entry needs it.

## Writing

- **Sentences.** Declarative, present tense. Leave the subject out where Chinese does; when one is needed, 你, never 您. Prefer active verbs to 被, and split an English sentence with several clauses into two Chinese ones. Write 读取 `x`, not 对 `x` 进行读取.
- **Punctuation.** Full-width in Chinese text: ，。：；？！、（）“”. An enumeration takes 、 between short items and ， between clauses. Parentheses and quotes around Chinese text are full-width; a code span is never quoted.
- **Spacing.** One space between Chinese and Latin letters, digits or a code span (`生成一个 Timer`, `每 5 秒`, `读取它的 `TimerFired` 事件`); none next to full-width punctuation.
- **Markdown.** Keep the English's structure: paragraphs, lists, emphasis, links. A Chinese line is never wrapped: a paragraph is one line.

## Keys

- **`summary`**: one sentence or two, at most 160 characters; about half the English's length is usual. It ends with 。.
- **`keywords`**: two to five Chinese words a reader would type to find the entry, chosen for Chinese rather than translated from the English keywords (`刚体`, `射线检测`). Search splits Chinese into two-character pieces, so a short exact word ranks well, and a keyword shared with a nearby entry can outrank it: an operation's keywords name the task, a capability's or component's name the thing.
- **`details`, `goal`**: multi-line literal strings between `'''` lines, the English's paragraphs as Chinese paragraphs, a blank line between them.
- **`steps`**: as many strings as the English has steps, in its order; one that holds `"` is a literal string `'…'`.
- **`fields.<name>`, `params.<name>`, `errors.<STATUS>`, `returns`, `examples.<n>.title`, `title`, `deprecated`**: each written where its English has text, and only there.
- **`source`**: the value the docs report gives for the entry.
