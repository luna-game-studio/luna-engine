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

**Kept in English** (written as the English writes them, with spaces around them): Registry, blob, ECS, API, ABI, GPU, CPU, POD, LRU, VRAM in prose (keywords may add 显存), agent, id, UTF-8, wasm, schema (输入 schema), front matter, null, tick, URI, RGBA8, lambda (a constraint's impulse).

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
| typed tier (scripts compiled in memory) | 类型化层 | source map | 源映射 |
| interpreted, compiled (a function's form) | 解释，编译 | stale (a library, a translation) | 过期 |
| transition, evaluation (a state machine) | 转换，求值 | app state | 应用状态 |
| mouse cursor | 光标 | caret (in text) | 文本光标 |
| label (text, not an order point) | 文本标签 | an entity's bits | 实体的位表示 |
| screen reader, accessibility | 屏幕阅读器，无障碍 | MCP bridge | MCP 桥接器 |
| deferred (a command) | 延迟执行 | commands (of a chunk or call) | 命令 |
| record (a command, verb) | 记录 | apply (commands) | 应用 |
| handle | 句柄 | callback | 回调 |
| buffer | 缓冲区 | pointer (memory) | 指针 |
| sequence number | 序号 | payload | 负载 |
| layout descriptor | 布局描述符 | load context | 加载上下文 |
| provider (of an API table) | 提供方 | query term, read term | 查询项，读取项 |
| row (of a chunk) | 行 | changed tick | 变更 tick |
| declared system (C) | 带声明的系统 | worker thread | 工作线程 |
| reserve (an entity), provisional (an id) | 预留，临时 | resimulate | 重新模拟 |
| compiled script code, interpreted function | 编译后的脚本代码，解释执行的函数 | cell block, capture record | 单元块，捕获记录 |
| fallible site | 可失败点 | library's description | 库的描述 |
| text field | 文本框 | on-screen keyboard | 屏幕键盘 |
| selection, surrounding text | 选区，周围文本 | primary selection (Linux) | 主选区 |
| hotspot (of a cursor) | 热点 | handler (the system's) | 处理程序 |
| body (physics), dynamic body | 刚体，动态刚体 | constraint, joint, motor | 约束，关节，马达 |
| impulse, center of mass | 冲量，质心 | collision group filter, sub group | 碰撞组过滤器，子组 |
| object layer, layer pair | 对象层，层对 | character, capsule | 角色，胶囊体 |
| ragdoll, soft body, vehicle | 布娃娃，软体，载具 | hair, groom | 毛发，发束 |
| sweep (a shape cast) | 扫掠 | world space | 世界空间 |
| debug draw, debug overlay | 调试绘制，调试叠加层 | widget, UI node, rect | 控件，UI 节点，矩形 |
| entity file, binary scene | 实体文件，二进制场景 | codec | 编解码器 |
| data model, data kind | 数据模型，数据类型 | kind table (of an entity file) | 类型表 |
| part (of an asset), variant | 部件，变体 | path hint, referrer | 路径提示，引用方 |
| source (of an import), description (`.import.toml`) | 源文件，描述文件 | preset | 预设 |
| cook, mount (a pack) | 烘焙，挂载 | feature tag | 特性标签 |
| residency, resident | 驻留，常驻 | warm (an import), stub | 保温，存根 |
| propagation (of transforms) | 传播 | sync-in (of the physics world) | 同步入 |
| static, kinematic, dynamic (motion type) | 静态，运动学，动态 | sensor, sub shape | 传感器，子形状 |
| broad phase, island | 宽相，岛 | solver iterations | 求解器迭代次数 |
| sleep, wake (a body) | 休眠，唤醒 | contact cache, warm starting | 接触缓存，热启动 |
| degrees of freedom | 自由度 | spring: frequency, stiffness, damping | 弹簧：频率，刚度，阻尼 |
| ray cast, shape cast, overlap | 射线投射，形状投射，重叠 | rest pose | 静止姿态 |
| chassis, suspension, axle, track | 底盘，悬架，车轴，履带 | gear box, clutch, differential, anti-roll bar | 变速箱，离合器，差速器，防侧倾杆 |
| bit for bit | 逐位一致 | slot (a saved state), checkpoint | 槽，检查点 |

A word with a common Chinese rendering that the table lacks takes that rendering (着色器, 纹理, 网格, 碰撞体); add it here when a second entry needs it.

## Writing

- **Sentences.** Declarative, present tense. Leave the subject out where Chinese does; when one is needed, 你, never 您. Prefer active verbs to 被, and split an English sentence with several clauses into two Chinese ones. Write 读取 `x`, not 对 `x` 进行读取.
- **Punctuation.** Full-width in Chinese text: ，。：；？！、（）“”. An enumeration takes 、 between short items and ， between clauses. Parentheses and quotes around Chinese text are full-width; a code span is never quoted.
- **Spacing.** One space between Chinese and Latin letters, digits or a code span (`生成一个 Timer`, `每 5 秒`, `读取它的 `TimerFired` 事件`); none next to full-width punctuation.
- **Markdown.** Keep the English's structure: paragraphs, lists, emphasis, links. A Chinese line is never wrapped: a paragraph is one line.

## Keys

- **`summary`**: one sentence or two, at most 160 characters; about half the English's length is usual. It ends with 。.
- **`keywords`**: two to five Chinese words a reader would type to find the entry, chosen for Chinese rather than translated from the English keywords (`刚体`, `射线检测`). Search splits Chinese into two-character pieces, so a short exact word ranks well, and a keyword shared with a nearby entry can outrank it: an operation's keywords name the task, a capability's or component's name the thing. A C function that mirrors a capability (`luna_platform_clipboard_get`, `platform.clipboard.get`) leaves the capability's bare word (`剪贴板`) to the capability and takes narrower ones.
- **`details`, `goal`**: multi-line literal strings between `'''` lines, the English's paragraphs as Chinese paragraphs, a blank line between them.
- **`steps`**: as many strings as the English has steps, in its order; one that holds `"` is a literal string `'…'`.
- **`fields.<name>`, `params.<name>`, `errors.<STATUS>`, `returns`, `examples.<n>.title`, `title`, `deprecated`**: each written where its English has text, and only there.
- **`source`**: the value the docs report gives for the entry.

## Host and C functions

Their params and summaries repeat the same sentences across many functions; each is translated one way everywhere, and a later change to one changes them all:

| English | 中文 |
|---|---|
| The App. | 目标 App。 |
| The handle of the call in progress (`run_chunk`, `invoke` or an API call). | 进行中的调用（`run_chunk`、`invoke` 或一次 API 调用）的句柄。 |
| Length in bytes of the preceding pointer's data. | 前一个指针所指数据的字节长度。 |
| Length of `name` in bytes. | `name` 的字节长度。 |
| Receives the result. / Receives the id. | 接收结果。/ 接收 id。 |
| Receives a pointer valid until the data changes. | 接收一个指针，在数据改变之前有效。 |
| The deferred commands of the chunk. | 块的延迟命令。 |
| The load context handle passed to `luna_module_load`. | 传给 `luna_module_load` 的加载上下文句柄。 |
| Passed to the callback unchanged. | 原样传给回调。 |
| Receives the width in pixels. | 接收宽度，以像素计。 |
| Deferred like `insert`: … | 与 `insert` 一样延迟执行：… |
| … if it fits in `cap` | 能放进 `cap` 时 … |
| `NOT_FOUND` for a call that runs no compiled script code, such as a native hot module's. | 不运行编译后脚本代码的调用（例如原生热模块的调用）返回 `NOT_FOUND`。 |
| Null is ignored. | null 会被忽略。 |
| use read_blob (a `deprecated` text) | 改用 read_blob |

A C function and its `luna_platform_*` twin have the same English and take the same Chinese.

## Physics and asset entries

The components, API entries and capabilities of `luna.physics` and `luna.assets` repeat sentences of their own, translated the same way wherever they appear:

| English | 中文 |
|---|---|
| Settings of a hinge joint. | 铰链关节的设置。 |
| Written by `luna.physics`: whether the entity's `Ragdoll` exists (`status` 1) or could not be made (3, reason logged). | 由 `luna.physics` 写入：实体的 `Ragdoll` 是否存在（`status` 1），或无法创建（3，原因写入日志）。 |
| `layers` holds a bit per object layer to report (0 reports every layer); `flags` bit 1 leaves sensors out. | `layers` 中每一位对应一个要报告的对象层（0 报告所有层）；`flags` 的第 1 位排除传感器。 |
| `INVALID` for a body that is not dynamic or a non-finite vector, `NOT_FOUND` without a body. | 刚体不是动态的或向量不是有限值时返回 `INVALID`，没有刚体时返回 `NOT_FOUND`。 |
| `NOT_FOUND` if a symbol is not interned. | 某个符号未驻留时返回 `NOT_FOUND`。 |
| FAILED in the browser, which has no project files. | 在浏览器中返回 FAILED，因为那里没有项目文件。 |
| Ragdoll entity from physics.ragdoll.create. | 来自 physics.ragdoll.create 的布娃娃实体。 |

## Rendering entries

`luna.renderer` and `luna.render_import` keep in English what Chinese graphics programmers write in English: G-buffer, LOD, HZB, BVH, BRDF, HDR, TAA, FXAA, ACES, EV, sRGB, RGBA8, WGSL, LVGM, glTF, GLB, OBJ, SVG, PNG, JPEG, bindless (the bindless path), and a `debug_view`'s or a format's name in a code span. The rest take one Chinese word each:

| English | 中文 | English | 中文 |
|---|---|---|---|
| renderer, render, draw | 渲染器，渲染，绘制 | frame, view, target | 帧，视图，目标 |
| pass, render pass, slot | 通道，渲染通道，槽 | render graph, barrier | 渲染图，屏障 |
| frame image, output | 帧图像，输出 | render target | 渲染目标 |
| compute (pass, shader), workgroup, dispatch | 计算，工作组，派发 | indirect draw, fullscreen | 间接绘制，全屏 |
| texture, texel, mip (a level) | 纹理，纹素，mip（mip 级） | upload, read back | 上传，回读 |
| mesh, cluster, cluster slot | 网格，簇，簇槽 | virtual geometry, mesh builder | 虚拟几何，网格构建器 |
| instance (of a mesh), primitive | 实例，图元 | material, material slot | 材质，材质槽 |
| culling, frustum, back-face, occlusion | 剔除，视锥，背面，遮挡 | visibility buffer, depth buffer | 可见性缓冲，深度缓冲 |
| forward pass, deferred | 前向通道，延迟 | resolve (material, temporal) | 解析 |
| opaque, see-through, cutout | 不透明，透明，镂空 | blend, add (a material's) | 混合，叠加 |
| lit, unlit, transmitting | 受光照，无光照，透光 | shading, shade | 着色 |
| base colour, albedo, normal | 基础色，反照率，法线 | roughness, metalness, emission | 粗糙度，金属度，自发光 |
| directional light, sun | 平行光，太阳 | point light, spot light | 点光源，聚光灯 |
| illuminance, intensity, range | 照度，强度，范围 | radiance, irradiance, luma | 辐亮度，辐照度，亮度 |
| shadow map, cascade | 阴影贴图，级联 | shadow atlas, tile | 阴影图集，图块 |
| caster (of a shadow), bias | 投射体，偏移 | sky, atmosphere, sun disc, cloud | 天空，大气，太阳圆盘，云层 |
| fog, height falloff | 雾，高度衰减 | probe, capture | 探针，捕获 |
| decal | 贴花 | strand (of `StrandSet`) | 发丝 |
| post-process setting group | 后处理设置组 | post-process volume, blend weight | 后处理体积，混合权重 |
| override (a volume's switch) | 覆盖开关 | look (of a view) | 画面风格 |
| bloom, threshold, knee | 泛光，阈值，拐点 | exposure, eye adaptation | 曝光，人眼适应 |
| tone mapping, tonemap, tone curve | 色调映射，色调映射，色调曲线 | white balance | 白平衡 |
| colour grading, grading table | 调色，调色表 | vignette, film grain | 暗角，胶片颗粒 |
| chromatic aberration, lens flare | 色差，镜头光晕 | depth of field, motion blur | 景深，运动模糊 |
| motion vector | 运动矢量 | ambient occlusion | 环境光遮蔽 |
| screen-space reflections | 屏幕空间反射 | antialiasing, sharpen | 抗锯齿，锐化 |
| jitter, history, reproject | 抖动，历史，重投影 | prefilter | 预过滤 |
| render scale, scale-up pass | 渲染缩放，放大通道 | debug view | 调试视图 |
| camera, field of view | 相机，视场角 | portable path | 可移植路径 |
| VRAM cache | VRAM 缓存 | straight alpha | 非预乘 alpha |
| rasterize (an SVG) | 光栅化 | data URI, percent-decoded | data URI，百分号解码 |

Their repeated sentences:

| English | 中文 |
|---|---|
| Read and blended as `luna-renderer::BloomSettings` is. | 读取和混合方式与 `luna-renderer::BloomSettings` 相同。 |
| … a post-process setting group. | ……，一个后处理设置组。 |
| It is a mode, so a volume switches it to its own from a blend weight of one half instead of blending it. | 它是一种模式，所以体积不混合它，而是在混合权重达到一半时把它切换为体积自己的值。 |
| The shadow is the light's own. | 阴影属于光本身。 |
| (both by default) | （默认都是如此） |
| The settings of `luna.render_import.<x>`, written in an import description or a preset (…). | `luna.render_import.<x>` 的设置，写在描述文件或预设中（……）。 |
| … in blob `luna-scene::source` of `source` | `source` 的 blob `luna-scene::source` 中的 … |
| gives `asset` the component `X` and … as blob `Y` | 给 `asset` 添加组件 `X`，并把……作为 blob `Y` |
| `FAILED` in the browser, which has no mesh builder. | 在浏览器中返回 `FAILED`，因为那里没有网格构建器。 |
| Eye adaptation's exposure is kept on the GPU and is not reported. | 人眼适应的曝光保存在 GPU 上，不会报告。 |
| A surface whose texture is away is drawn with its material's own factors. | 纹理不在的表面用其材质自身的系数绘制。 |

A singleton's summary is generated as "Singleton of `<module>`." in every App; its translation is "`<module>` 的单例。", and what the singleton holds is listed by name under its fields, with no text to translate.

## UI entries

`luna.ui`'s components, channels and capabilities keep Godot's class and property names in English (Godot 的 Button, and Godot 的 `RichTextLabel` where the English writes a code span), as they keep BBCode, RTL, Ctrl, Shift and Escape. Where `luna.ui`'s own string tables (`crates/luna-ui/strings/zh-CN.strings.toml`) already name a thing for players, the docs use the same word: 取色器, 色板, 节点图编辑器, 小地图, 吸附, 端口, 插槽, 文件对话框, 收藏夹, 最近访问. The rest:

| English | 中文 | English | 中文 |
|---|---|---|---|
| node, root, screen root | 节点，根节点，屏幕根节点 | widget kind, part (of a widget) | 控件类型，部件 |
| lay out, layout, arranger | 排布，布局，排布器 | slot (an arranger's) | 排布槽 |
| anchor, offset, size flags | 锚点，偏移，尺寸标志 | minimum, desired, maximum size | 最小、期望、最大尺寸 |
| container, separation | 容器，间隔 | logical units, physical pixels | 逻辑单位，物理像素 |
| theme, theme type, variation | 主题，主题类型，变体 | theme constant, style box | 主题常量，样式框 |
| icon, font, face (of a font) | 图标，字体，字体面 | resource entity (Godot's resource) | 资源实体 |
| button, toggle, check box, radio button | 按钮，切换，复选框，单选按钮 | button group, check button (a switch) | 按钮组，开关按钮 |
| line edit, text edit, code edit | 单行文本框，多行文本框，代码编辑框 | spin box | 数字输入框 |
| slider, grabber, scroll bar | 滑动条，滑块，滚动条 | scroll container, progress bar | 滚动容器，进度条 |
| popup, popup menu, menu item, submenu | 弹出窗口，弹出菜单，菜单项，子菜单 | menu bar, menu button, option button | 菜单栏，菜单按钮，选项按钮 |
| tab, tab bar, tab container | 选项卡，选项卡栏，选项卡容器 | item list, item | 条目列表，条目 |
| tree, tree item, cell, column | 树，树项，单元格，列 | gutter, fold | 边栏，折叠 |
| graph edit, graph element, graph node, graph frame | 节点图编辑器，图元素，图节点，图框 | port, slot (of a graph node), connection | 端口，插槽，连接 |
| colour picker, swatch, swatches, eyedropper | 取色器，色块，色板，吸管 | accept dialog, confirmation dialog | 提示对话框，确认对话框 |
| embedded window, OS window | 嵌入式窗口，系统窗口 | window focus, focus owner | 窗口焦点，焦点所有者 |
| hover, press, release | 悬停，按下，松开 | drag, drop, drag and drop | 拖动，放下，拖放 |
| modulate, pivot, hit testing | 调制，轴心，命中测试 | mouse filter | 鼠标过滤 |
| shortcut, tooltip, placeholder | 快捷键，工具提示，占位文本 | type-ahead | 键入查找 |
| rich text label, tag (BBCode) | 富文本标签，标记 | effect (rich text), glyph | 特效，字形 |
| wrap, overrun, tab stop | 换行，溢出，制表位 | paragraph, indent | 段落，缩进 |
| nine-patch | 九宫格 | virtual joystick, dead zone | 虚拟摇杆，死区 |
| view panner, world panel, quad | 视图平移器，世界面板，四边形 | video player, image sequence | 视频播放器，图像序列 |
| message (`luna.i18n`), active language | 消息，当前语言 | key (of a message) | 键 |
| string table, watch (of tables) | 字符串表，监视 | remap (an asset per language), cut (a font) | 重映射，裁剪 |

Their repeated sentences:

| English | 中文 |
|---|---|
| Written by `luna.ui`: … / `luna.ui` writes the rest: … | 由 `luna.ui` 写入：… / 其余由 `luna.ui` 写入：… |
| (Godot's X) | （Godot 的 X） |
| Tag: … (a marker component) | 标记组件：… |
| -1 none / -1 for none / 0 none | -1 表示没有 / 0 表示没有 |
| A … over the node's `UiRange` | 基于节点 `UiRange` 的 … |
| What X remembers between inputs | X 在两次输入之间记住的内容 |
| a press whose single selection waits for its release (`deferred`) | 一次单选要等到松开才生效的按下（`deferred`） |
| when the type-ahead text was last typed (`search_time`) | 上一次键入查找文字的时间（`search_time`） |
| the whole-pixel scroll position | 以整像素计的滚动位置 |
| An item of the X it is a child of | 它作为子节点所在的 X 中的一个条目 |

## UI API entries

`luna.ui`'s API entries and `luna.ui_import`'s add these words, and say a Godot method's name as the English does (Godot 的 `create_item`):

| English | 中文 | English | 中文 |
|---|---|---|---|
| code edit, code region | 代码编辑框，代码区域 | completion (code) | 代码补全 |
| main gutter marker | 主边栏标记 | breakpoint, bookmark, executing line | 断点，书签，执行行 |
| toggle button, value widget | 切换按钮，数值控件 | foldable container, foldable group | 可折叠容器，可折叠组 |
| window root, popup safe rect | 窗口根节点，弹出安全矩形 | recent colours (of a picker) | 最近颜色 |
| context menu | 上下文菜单 | occurrence (of a word) | 匹配项 |
| undo history, saved version | 撤销历史，已保存的版本 | wrapped line | 换行后的行 |
| inline editor, cursor cell | 内联编辑器，光标单元格 | drop section | 放置区段 |
| check state, indeterminate | 勾选状态，不确定 | composition (IME) | 组字 |

Their repeated sentences:

| English | 中文 |
|---|---|
| `NOT_FOUND` if `node` is no code edit. | `node` 不是代码编辑框时返回 `NOT_FOUND`。 |
| `INVALID` for another operation. | 其他操作返回 `INVALID`。 |
| Emits nothing. | 不发出事件。 |
| …, cause api. | …，原因为 api。 |
| at the end of the frame | 在帧末 |
| Emits what the edit does (`lines_edited_from` at once; `text_changed`, `caret_changed` at the end of the frame), cause api. | 发出编辑产生的事件（立即发出 `lines_edited_from`；在帧末发出 `text_changed`、`caret_changed`），原因为 api。 |
| After this frame's layout the window grows to its minimum (`wrap_controls`), shrinks to the screen and a popup (`luna-ui::UiPopup`) moves inside it; `luna-ui::UiWindow` on the root then holds the rect. | 本帧布局之后，窗口增大到它的最小尺寸（`wrap_controls`），缩小到屏幕之内，弹出窗口（`luna-ui::UiPopup`）移到屏幕之内；之后根节点上的 `luna-ui::UiWindow` 保存这个矩形。 |

A number a field holds is given with its meaning in the English (`0 top, 1 bottom`) and in Chinese the same way, full-width commas between the values (`0 顶部，1 底部`).

## Script modules' entries

The example script modules (`example.counter_js`, `example.orbit`, `game.spin`, `game.turret`) add gain 增益, turret 炮塔, cooldown 冷却, and body 物体 for a thing that orbits (a body physics moves stays 刚体). A capability's example note is its `examples.<n>.title`.
