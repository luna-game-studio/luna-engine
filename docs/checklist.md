# 完成清单

用户目标拆成的逐项清单，验收以它为准。规则：

- 每次合并工单后更新本文件：勾选完成项，写上工单号；工单遗留的缺口记进 D 节，并指定负责工单。
- 一项只有在代码合并、测试通过、证据可查（工单的 Resolution 评论）时才勾选。
- 明确不做的项写成 `[-]`，并写明理由和决定出处。
- 目标达成 = A、B、C 节全部是 `[x]` 或 `[-]`，D 节为空，E 节全部通过。

状态：`[x]` 完成，`[~]` 进行中或部分完成，`[ ]` 未开始，`[-]` 明确不做。

## A. 用户原始要求逐句

- [x] 用 wayfinder 流程推进：地图 #1，研究、拷问、任务工单（R8.1）
- [x] 深度研究，要求落到文档：`docs/requirements.md`、`docs/research/`、`docs/design/`、`docs/adr/`
- [x] Rust 引擎，原生 Vulkan 和浏览器 WebGPU（R1）— #10 #23 #27
- [x] 先实现基于 archetype 的 ECS，按实体 id 和行区间多线程，系统顺序执行（R2）— #8 #17
- [x] 模块化，外围模块可热插拔且互不影响；模块开发范式（POD 组件等）（R3.1–R3.3）— #9 #18 #19，`docs/guides/module-authoring.md`
- [x] 插件是一组模块的集合（R3.4）— #18
- [x] RHI 与 Vulkan、WebGPU 后端（R4）— #10 #23
- [x] 跨平台 API（R1.3）— #11
- [x] RenderGraph（R5.1）— #12
- [x] 延迟渲染（R5.2）— #13 #24
- [x] GPU 驱动渲染，完整实现（R5.3）— #24 #26 #28
- [x] Vulkan 全面 bindless（R5.5）— #28 #30
- [x] 虚拟几何体（R5.4）— #14 #20 #24 #26
- [x] 后期特效与它的管理（参考 Flax 的特效清单、虚幻的 Post Process Volume 混合模型）：Bloom、曝光、色调映射模式、调色、暗角，由体积按优先级/混合半径/混合权重/逐项覆盖折叠成每个视图的设置块（R5、R6.1）— 地图 #228
- [~] 要实现的渲染类技术种类对标 Flax 与 Unreal（R17）— 地图 #238 #244 #249 #253 #257 #266 #286 已关闭，#260 #277 #279 #283 未关闭；勾选的含义与各行状态见 C22，缺口见 D 节
- [x] 面向 Agent：每个功能都有 MCP 能力，渐进式暴露，可查文档（R6）— #15 #22 #48 #51
- [x] 尽可能提供 C 接口，为脚本语言做准备（R7）— #16 #21 #51
- [x] 参考 Jolt 实现物理，采用相同的优化和性能策略（R9.1）— #36 #38 #39 #50
- [x] Jolt 的全部能力都要实现（R9.0）— 见 C 节
- [x] 全程自主决策（R8.3）
- [x] 自渲染 UI，Godot 里有的 UI 组件都要有（R10）— 地图 #59，见 C16
- [x] 调研各引擎的引擎层、gameplay、扩展开发约束与范式，设计本引擎的开发范式，并据此对引擎整体做架构改造；物理也按本引擎架构重审（R11）— 地图 #115，见 C17
- [x] 以上完成后，研究并实现适合嵌入的脚本语言（作为模块实现），原生与浏览器都高性能，适配架构与范式，脚本本身就能编写模块（R12）— 地图 #166
- [x] 为引擎设计资产文本格式（分节式自定义格式，所有打包前资产含项目与模块描述都用它表达，ID 比 GUID 短），并实现外部格式到内部格式的转换管线（R13）— 地图 #190
- [x] ECS 容器 World 全引擎改名为 Registry（R16）— #211
- [x] 资源管理模块：运行时资源的 RAM 与 VRAM 缓存，按引用持有，LRU 加时间淘汰（R15）— 地图 #212
- [ ] 多 App：等资产管理模块完成后再考虑，重点是资产共享（R14）

## B. 需求编号

| 需求 | 状态 | 工单 |
|---|---|---|
| R1.1–R1.3 | [x] | #10 #11 #23 #27 |
| R2.1–R2.4 | [x] | #8 #17（Miri Tree Borrows 验证） |
| R3.1–R3.4 | [x] | #9 #18 #19 |
| R4.1–R4.3 | [x] | #10 #23 |
| R5.1–R5.5 | [x] | #12 #13 #14 #20 #24 #25 #26 #28 #30 |
| R5 后期特效 | [x] | 地图 #228（`docs/design/renderer.md` 的 Post-process effects、ADR 0029） |
| R6.1、R6.4 | [x] | #15 #22 #40 #48 #51 |
| R6.2、R6.3 | [x] | #15（四个静态工具，BM25 文档查询） |
| R7.1、R7.2 | [x] | #16 #21 #40 #51 |
| R8.1–R8.3 | [x] | 地图 #1 |
| R9.0 | [x] | 见 C 节 |
| R9.1 | [x] | 分层 broadphase、对象层过滤、岛屿与大岛拆分、warm starting、接触缓存、休眠、CCD、多线程分阶段、SIMD 数学 [x]（#36 #38 #39）；帧临时分配（预热后缓冲不再增长）[x]（#38 #39） |
| R9.2 | [x] | #40 |
| R9.3 | [x] | #39（1 线程与 8 线程逐位一致） |
| R9.4 | [x] | 刚体 #40；调试绘制 #48；约束、角色、软体、载具、布娃娃、头发、运行时碰撞层 #51 |
| R10.0–R10.4 | [x] | 地图 #59，见 C16 |
| R11.0–R11.3 | [x] | 地图 #115，见 C17 |
| R12.0–R12.3 | [x] | 地图 #166，见 C18 |
| R13.0–R13.5 | [x] | 地图 #190，见 C19 |
| R14.0 | [ ] | 等资产管理模块完成后再考虑 |
| R15.0–R15.2 | [~] | 地图 #212，纹理先行（#215 #216）。R15.1 的显存预算在 portable 路径（浏览器）上不成立：那里的材质纹理共用一张数组纹理，淘汰只让出纹理索引，数组的层数不变，显存不降（`docs/design/resources.md`“The portable path”），由地图 #349 下的工单负责；测试与测量的缺口见 D 节（#344） |
| R16.0 | [x] | #211 |
| R17.0 | [~] | 见 C22；缺口见 D 节 |

## C. Jolt 能力（R9.0）

分类对应 `docs/research/jolt-feature-inventory.md` 的章节，切片编号对应其第 11 节。每个切片都要镜像该节列出的 Jolt 单元测试。

### C1 数学与几何（P0）
- [x] glam 上的 SIMD 数学、双精度位置 — #34
- [x] 跨平台确定性特性经过验证：原生与 wasm32 跑同一场景逐帧状态哈希一致 — #58
- [x] AABox、OrientedBox、Plane、射线测试、ClosestPoint、GJK、EPA、ConvexHullBuilder（3D/2D）、ClipPoly — #34

### C2 形状（P1 P2 P4 P5，inventory §1）
- [x] Sphere、Box、Capsule、TaperedCapsule、Cylinder、TaperedCylinder、Triangle、ConvexHull — #34
- [x] Scaled、RotatedTranslated、OffsetCenterOfMass、StaticCompound、MutableCompound、Empty、Plane — #35
- [x] Mesh（与 Jolt 字节一致的 AABB 树与三角形编码）、HeightField — #37
- [x] 用户形状与可注册的碰撞分派表 — #35
- [x] 子形状 ID、缩放规则、质量属性、材质 — #34 #35
- [x] SoftBodyShape（软体的查询视图）— #47
- [x] 形状的二进制保存/恢复（全部形状，含 ID 映射）— #42
- [x] StaticCompound 的半精度节点 — #50

### C3 碰撞查询（P3 P6，inventory §2）
- [x] CastRay、CollidePoint、CollideShape、CastShape（窄相，基于刚体）— #35 #36 #38
- [x] broadphase 查询：射线、AABox、球、点、OBB、AABox 投射 — #36
- [x] 收集器（all、closest、closest-per-body、any、提前退出）、各类过滤器、碰撞组 — #35 #36
- [x] TransformedShape、collect_transformed_shapes — #36
- [x] 复合形状拆成叶子形状的逐叶碰撞（CollideShapeVsShapePerLeaf）— #50

### C4 刚体与步进（P6 P7 P8，inventory §3 §4 §10.5）
- [x] BodyManager、BodyInterface、创建设置、运动类型、允许的自由度、质量覆盖 — #36 #38
- [x] 力、冲量、阻尼、速度钳制、陀螺力、MoveKinematic、运动类型切换、步进监听器 — #38
- [x] 接触缓存、流形归约、推测接触、带 warm starting 的顺序冲量、摩擦与恢复、位置求解 — #38
- [x] ContactListener、ContactSettings、组合函数、EstimateCollisionResponse、SimShapeFilter — #38
- [x] 分层 quad-tree broadphase、对象层与 broadphase 层 — #36

### C5 岛屿、休眠、传感器、多线程、CCD（P9 P10，inventory §3.3 §3.4 §4.3 §10.4）
- [x] IslandBuilder、LargeIslandSplitter、整岛休眠、激活监听器、ActivateBodiesInAABox — #39
- [x] 传感器（静态、运动学、检测静态物体）、kinematic 与非动态物体碰撞 — #39
- [x] rayon 多线程步进，wasm32 单线程 — #39
- [x] LinearCast CCD、增强内部边消除、InternalEdgeRemovingCollector — #39
- [x] 合并接触结果时的哈希插入改为并行（性能）— #50

### C6 约束（P11 P12，inventory §5）
- [x] 框架：ConstraintManager、约束部件、优先级、步数覆盖、启用/禁用、SpringSettings 三种模式、MotorSettings 四种状态、GetTotalLambda* — #41
- [x] Point、Distance、Fixed、Hinge、Slider — #41
- [x] Cone、SwingTwist（cone/pyramid）、SixDOF、Path + Hermite、Gear、RackAndPinion、Pulley — #41
- [x] 约束参与岛屿划分和大岛拆分；约束 setup 与 find collisions 并行重叠 — #41

### C7 确定性、状态、序列化（P13，inventory §10.2 §10.3）
- [x] StateRecorder（过滤器、校验模式、分段恢复），刚体、接触、约束、软体顶点的 Save/RestoreState — #42
- [x] 形状、材质、组过滤器、约束设置（含 Path）、刚体与软体设置、PhysicsScene 的二进制保存/恢复 — #42
- [x] 跨运行确定性测试（PhysicsDeterminismTests，1 与 16 线程逐步一致）— #42
- [x] 回滚（存档、前进、恢复、重跑逐位一致）— #42

- [x] Jolt ObjectStream（文本 `.tof`、二进制 `.bof`）读写全部可序列化设置类型，能加载 Jolt 样例资产 — #52

### C8 浮力（P14，inventory §10.1）
- [x] 逐形状浸没体积、ApplyBuoyancyImpulse（两种变体）— #42

### C9 角色（P15，inventory §6）
- [x] CharacterVirtual 全部能力，刚体版 Character — #43
- [x] 角色的 SaveState/RestoreState — #42

### C10 载具（P16，inventory §7）
- [x] VehicleConstraint 与步进监听器、车轮、悬挂、碰撞检测器（射线、球、圆柱）— #44
- [x] WheeledVehicleController（引擎、自动/手动变速器、离合、差速器含限滑、防倾杆、轮胎摩擦曲线）— #44
- [x] Motorcycle、Tracked — #44

### C11 骨骼与布娃娃（P17，inventory §9）
- [x] Skeleton、SkeletonPose、SkeletalAnimation、SkeletonMapper — #45
- [x] RagdollSettings（Stabilize、DisableParentChildCollisions、保存/恢复）、Ragdoll（姿态、运动学或马达驱动）— #45

### C12 软体（P18 P19，inventory §8）
- [x] 共享设置（全部约束类型、并行分组）、XPBD 子步求解、休眠 — #46
- [x] 软体与刚体碰撞（全部形状的 CollideSoftBodyVertices、碰撞平面、摩擦、恢复、双向耦合、顶点半径）— #47
- [x] SoftBodyContactListener、传感器、蒙皮（SkinVertices、back stop）、状态保存/恢复、软体查询 — #47
- [x] 软体参与岛屿和 CCD — #47
- [x] 软体作为动态网格渲染（布料的面、绳子的管状网格），命令数与顶点数无关 — #57

### C13 调试绘制与工具（P20，inventory §10.7）
- [x] DebugRenderer 映射到 luna 渲染器；刚体、约束、骨骼、载具、软体的绘制；录制与回放 — #48
- [x] 步进中的调试绘制（接触点、支撑面、接触点归约、接触流形、LinearCast）、角色跟踪绘制、GJK/EPA/凸包构建过程绘制、叠加层调试三角形投射阴影 — #53
- [x] 其余 Jolt 调试绘制开关：内部边消除、高度场遍历、浸没体积、Mesh 三角形分组 — #56

### C14 头发（P21，inventory §10.9）
- [x] GPU 上的 Cosserat 头发，跑在 luna-rhi compute 上（wgpu、Vulkan；与 Jolt CPU compute 后端对照）— #49
- [x] 头发运行状态异步读回与恢复（禁用/启用、`physics.save_state`/`restore_state` 逐位继续），头发线条渲染 — #54
- [x] `physics.hair.get` 不等待 GPU（Vulkan 异步读回）— #57

### C15 物理的 Agent 与 C 接口（R9.4）
- [x] 刚体：ECS 模块、11 个 `physics.*` 能力、`luna_physics_*` C 接口、demo — #40
- [x] 约束、角色、软体、载具、布娃娃、头发的能力、C 接口和 demo 场景；运行时修改碰撞层、注册碰撞组过滤器 — #51
- [x] `physics.shape_cast`、`physics.get_body`；创建后修改 `RigidBody` 能生效；可配置的层、自由度、碰撞组 — #50
- [x] `physics.save_state`、`physics.restore_state`，`luna_physics_save_state`、`luna_physics_restore_state` — #42
- [x] C 接口的存档/恢复包含头发状态 — #57
- [x] `physics.debug_draw`、`luna_physics_set_debug_draw` — #48

### C16 UI（R10，地图 #59）
- [x] 调研：Godot 4.7 UI 完整清单（119 个类，切片 U0–U40）— #60
- [x] 调研：自渲染 UI 的架构 — #61
- [x] 设计：`docs/design/ui.md`，ADR 0004–0009；实施工单如下（均为 #59 的子工单）
- [x] U0 平台服务：剪贴板（含 Linux primary selection）、IME 组合事件与候选窗位置、网页隐藏 textarea 文本桥、文本输入与按键分离（重复标志、物理/逻辑键、command 修饰键）、Godot 全部光标形状与自定义图片光标、虚拟键盘类型提示、触摸与手柄（gilrs）、输入动作与 Godot 默认 `ui_*` 表；无头 mock 后端，MCP 能力与 C 接口，见 `docs/design/platform.md` — #62
- [x] U0b 平台服务 II：IME 周边文本与删除周边、缩放/平移手势、文件拖放、剪贴板图片、打开 URI、按形状自定义光标图片、Safari 复制、Wayland 剪贴板回退 — #114
- [x] U2a ECS 的 Blob 与事件通道（host 函数、C 接口、`ecs.events`） — #64
- [x] U3a RHI 混合模式与纹理拷贝；帧输出改为编码的 `Rgba8Unorm` — #65
- [x] U1 `luna-ui` crate、UI 树与矩形模型（锚点、偏移、grow、最小/最大尺寸、RTL） — #66
- [x] U6 文本 I：`luna-text`、字体加载与回退、整形 — #67
- [x] U2 布局两遍（按层并行、增量）与 UI 事件模型（两级、程序化规则、重入规则） — #68
- [x] U3 UI 图元池、绘制顺序与批次、`ui` 渲染 pass（portable 与 bindless） — #71
- [x] U7 文本 II：BiDi、分段、断行、两端对齐（含 kashida）、省略号、光标与命中测试 — #69
- [x] U8a 文本 III-a：字形光栅化（灰度、LCD、彩色、MSDF、描边、合成粗体与斜体、hinting、子像素、过采样）与 CPU 图集（脏矩形、整页 LRU 淘汰），以及字符串工具（标识符、字母、去变音符） — #70
- [x] U4 StyleBox：空、线、纹理九宫格、Flat（圆角、边框、阴影、倾斜、抗锯齿） — #72
- [x] U8b UI 中的文本：布局测量（段落整形缓存）、字形图元与 GPU 图集、十六进制方框、按根缩放过采样、翻译目录与自动翻译、语言区域与布局方向、字体实体与 `UiFont` — #73
- [x] U3c UI 材质（自定义 WGSL 片段程序） — #81
- [x] U5 主题级联与默认主题（全部取值、98 个图标、Open Sans） — #74
- [x] U9 指针路由与悬停（命中测试、捕获、STOP/PASS/IGNORE、光标形状） — #75
- [x] U10 焦点、键盘/手柄导航、输入阶段顺序、快捷键 — #76
- [x] U11 拖放服务（阈值状态机、类型化载荷、源与目标组件、预览层、取消、键盘拖放、跨根拖放、`luna.ui.api.v1`） — #77
- [x] U3b 离屏 UI：clip_children、渲染目标、世界空间面板、线性 HDR 根 — #80
- [x] U40 无障碍基础（原生 AccessKit，网页 aria-live），各控件工单交付各自角色 — #78
- [x] U12 叠加层：嵌入式窗口、弹出窗口、模态、内容缩放、工具提示（窗口根、堆叠与窗口焦点、移动/缩放/关闭、装饰、弹出族放置、`wrap_controls`、`luna.ui.window.v1`） — #79
- [x] U13 静态显示控件（Panel、ColorRect、ReferenceRect、分隔线、NinePatchRect、TextureRect） — #82
- [x] U14 Label：段落、换行与裁剪、对齐与两端对齐、溢出省略、可见字符与比例、最大行数与跳过行、制表位、大写、样式框最小尺寸、裁剪绘制、叠加描边与阴影、BMFont 字形、期望尺寸 — #83
- [x] U16 数值控件（Range 值模型：十进制吸附、取整、越界许可、指数比例、Registry 数据共享；Slider、ScrollBar、ProgressBar（不定进度）、TextureProgressBar（9 种填充）；`luna.ui.api.v1` `range_set`） — #85
- [x] U17 基础容器（Margin、PanelContainer、AspectRatio、Grid、Flow） — #86
- [x] U26 输入解释器（VirtualJoystick、ViewPanner） — #95
- [x] U15 按钮（Button、CheckBox、CheckButton、LinkButton、TextureButton、ButtonGroup） — #84
- [x] U18 ScrollContainer — #87
- [x] U18 后续：`UiMouse.force_pass_scroll` 默认开启，平移与缩放手势穿过 STOP 节点（同 Godot） — #171
- [x] U19 SplitContainer — #88
- [x] U20 FoldableContainer 与 FoldableGroup — #89
- [x] U21 LineEdit 与 SpinBox — #90
- [x] U25 ItemList — #94
- [x] U27 SubViewportContainer 与 VideoStreamPlayer（解码见 U27b，3D 内容见 U27c） — #96
- [x] U32 RichTextLabel I：文档、BBCode、排版 — #101
- [x] U36 GraphEdit I：画布、节点、端口 — #105
- [x] U22 菜单与下拉（PopupMenu、MenuButton、OptionButton、MenuBar） — #91
- [x] U23 对话框（AcceptDialog、ConfirmationDialog） — #92
- [x] U24 TabBar 与 TabContainer — #93
- [x] U28 TextEdit I：缓冲、撤销、多光标 — #97
- [x] U33 RichTextLabel II：图片、表格、特效、交互 — #102
- [x] U34 Tree I：模型、视图、选择 — #103
- [x] U37 GraphEdit II：连线、选择、框架 — #106
- [x] U38 ColorPicker 与 ColorPickerButton — #107
- [x] U41 UI 演示、性能基准与浏览器冒烟测试 — #109
- [x] U29 TextEdit II：输入、视口、绘制 — #98
- [x] U35 Tree II：编辑与拖放 — #104
- [x] U39 FileDialog — #108
- [x] U30 CodeEdit I — #99
- [x] U31 CodeEdit II — #100
- [x] U8c 文本补充：SVG-in-OpenType 彩色字形（resvg）、竖排文本方向 — #110
- [x] U12b 原生操作系统子窗口（桌面，Window 的 embed_subwindows=false） — #111
- [x] U27b 视频解码：VideoStreamPlayer 的 Ogg Theora（Godot 内置格式），原生与 wasm；音轨解码为 PCM 供将来的音频模块使用 — #112
- [x] U27c 渲染器多视图：把任意相机渲染到纹理，供 SubViewport 显示 3D 场景 — #113
- [x] U40b 原生子窗口各自的无障碍树（每窗口一个 AccessKit 适配器） — #172
- [x] U33b 富文本按资产路径加载 [img] 与 [font] — #173
- [x] U41b 达到冷启动与 resize 预算 — #174

### C17 开发范式与架构改造（R11，地图 #115）
- [x] 调研：各引擎的引擎层架构范式 — #116
- [x] 调研：各引擎的 gameplay 开发范式 — #117
- [x] 调研：各引擎的扩展与工具范式 — #118
- [x] 调研：本引擎现有范式审计 — #119
- [x] 调研：按本引擎架构重审物理 — #120
- [x] 设计：`docs/design/paradigm.md`、ADR 0010–0022、指南与改造工单 — #121
- [x] R11-01 ECS 写标记、每个系统一个 tick、tick 钳制，ECS 开销基准 — #122
- [x] R11-02 ABI 2 的机器可读描述（只增不改）与统一状态码表 — #123
- [x] R11-03 能力 id 规则（动词表）与能力目录字段，`render.stats` 不再阻塞 GPU — #124
- [x] R11-04 RHI 句柄带设备纪元、Vulkan 暂存环形缓冲 — #125
- [x] R11-05 物理：按变更日志同步进（10 万休眠刚体 < 0.5 ms） — #126
- [x] R11-06 符号表、单例实体、组件默认值与描述符标志 — #127
- [x] R11-07 ECS 查询、结构变更与事件的开销 — #128
- [x] R11-08 物理：按活跃列表同步出 — #129
- [x] R11-09 核心层级（父子链接、连带销毁） — #130
- [x] R11-10 调度 v2：声明访问、标签与先后约束、固定步长阶段组 — #131
- [x] R11-11 物理：接触与触发事件通道 — #132
- [x] R11-12 物理：碰撞层表作为单例数据 — #133
- [x] R11-13 实体 id 规则、命令即数据、并行生成的确定性 id — #134
- [x] R11-14 模块契约 v2（清单、缓存与状态 blob、故障挂起依赖、系统只在模块内） — #135
- [x] R11-15 热模块对等 I：系统内的数据访问 — #136
- [x] R11-16 `luna-scene`：Transform、GlobalTransform、传播与可见性 — #137
- [x] R11-17 UI 改用核心层级 — #138
- [x] R11-18 `luna.logic`：计时器、状态机、标签、随机数 — #139
- [x] R11-19 Registry 快照与按字段名的布局迁移 — #140
- [x] R11-20 模块 API 表 — #141
- [x] R11-21 调用边界；Agent 链接成为普通模块 — #142
- [x] R11-22 C 接口对等 — #143
- [x] R11-23 平台模块与帧循环进入调度 — #144
- [x] R11-24 渲染器状态成为模块缓存，渲染资源成为实体 — #145
- [x] R11-25 物理进入固定步长阶段 — #146
- [x] R11-26 热模块对等 II：清单、授权与 wasm 限额 — #147
- [x] R11-27 输入与输入动作成为 Registry 数据 — #148
- [x] R11-28 渲染槽位与 GPU 数据实体 — #149
- [x] R11-29 UI 名称、控件种类与设置成为 Registry 数据 — #150
- [x] R11-30 UI 绘制数据经由 Registry 交给渲染器 — #151
- [x] R11-31 物理：形状实体 — #152
- [x] R11-32 场景与预制体 — #153
- [x] R11-33 渲染器按变更提取、RenderGraph 低开销构建 — #154
- [x] R11-34 调试线、动态网格与发丝成为 Registry 数据 — #155
- [x] R11-35 资源与导入器注册表 — #156
- [x] R11-36 物理：声明式约束 — #157
- [x] R11-37 物理：角色与载具声明式 — #158
- [x] R11-38 物理：软体与布娃娃声明式 — #159
- [x] R11-39 物理查询 API 表，C 接口与能力改为写组件 — #160
- [x] R11-40 物理：头发声明式并走渲染槽位 — #161
- [x] R11-41 演示改为范式（模块、场景文件、资源） — #162
- [x] R11-42 gameplay 示例（Rust 模块、热模块、C、Agent） — #163
- [x] R11-43 物理：通过状态 blob 存档与恢复 — #164
- [x] R11-45 结构化 API 与操作说明文档（按模块分开、随模块存放），引擎启动时读取并经接口提供（docs.search / docs.get，C，覆盖率测试）— #168
- [x] R11-46 引擎自带 HTTP 文档浏览服务器（本机、只读、随模块实时更新；网页版走 agent link 与静态导出）— #169
- [x] R11-44 范式检查与收尾（移除类型化资源、范式测试、文档复核） — #165

### C18 脚本语言（R12，地图 #166）

三条扩展路径（ADR 0023）：原生用共享库模块；网页把有源码的模块静态链接进引擎的 wasm 构建；各平台都用脚本做灵活扩展（网页上运行时加代码只能用脚本）。wasm 热模块移除（#176）。设计见 `docs/design/scripting.md`，切片草稿见 `docs/design/scripting-slices/`。

- [x] 调研：脚本语言与运行时 — #167
- [x] 设计：`docs/design/scripting.md`、ADR 0023、术语表、切片 S1–S12 — #175
- [x] 移除 wasm 热模块（原生扩展只用动态库） — #176
- [x] S1 `luna.script` 基于 QuickJS-NG：JavaScript 脚本模块（沙箱：授权、fuel、内存与栈限额） — #177
- [x] S2 用 oxc 支持 TypeScript、契约模块与生成的类型声明 — #178
- [x] S3 脚本在查询之外的数据访问；脚本提供与使用 API 表 — #179
- [x] S4 `script.eval` 与 `script.describe` — #180
- [x] S5 浏览器 JS 后端（独立 realm） — #181
- [x] S6 V8 后端（`v8` 特性，默认关闭） — #182
- [x] S7 并行脚本系统（每个工作线程一个副本） — #183
- [x] S8 确定性：`luna.math`，脚本模块测试覆盖所有后端 — #184
- [x] S9 MCP 能力目录迁移 I：API 表项、eval 示例、标记弃用 — #185
- [x] S10 MCP 能力目录迁移 II：删除已弃用能力；物理设置、暂停、调试绘制、碰撞组过滤表改为 Registry 数据 — #186
- [x] S11 TypeScript 写的 gameplay 示例、指南与范式文档 — #187
- [x] S12 网页：把源码模块静态链接进 wasm 构建 — #188
- [x] S13 运行时快速路径：send 无分配并分批、小原型块、访问器内联（变换步骤，各后端通用） — #189

### C19 资产文本格式与转换管线（R13，地图 #190）

打包前的所有文件都用一种分节式文本格式 `.luna`；资产 ID 是 10 个字符（50 位随机数，Crockford base32）；源文件加导入描述是权威数据，导入结果是 `.luna-cache/` 下可再生的缓存；打包把文本编译成按 ID 索引的 `.lpk`（ADR 0025）。设计见 `docs/design/assets.md`，示例文件见 `docs/design/assets-examples/`，切片草稿见 `docs/design/assets-slices/`。

- [x] 设计：资产文本格式、资产 ID、转换管线、ADR 0025、切片 A1–A12 — #191
- [x] A1 `luna-format`：解析器、文档模型、规范写出器、诊断、serde 桥接 — #192
- [x] A2 资产 ID 与本地名：ID 类型、`AssetId` 与 `Name` 组件，替换 `Guid` — #193
- [x] A3 组件描述符的字段提示（单位、枚举与标志名、颜色、符号），引擎组件补上提示 — #194
- [x] A4 场景文件：按描述符读写实体节、编解码器 v2、`scene.load`/`save` 改用文本，JSON 场景全部迁移 — #195
- [x] A5 组合：预制体实例、部件覆盖、删除、变体、`use=`，写出时与预制体求差 — #196
- [x] A6 资产数据库：项目根、扫描与索引、共享数据资产、种类、移动与 ID 冲突修复、`luna.assets.v1`、资产能力 — #197
- [x] A7 导入管线：导入描述、带设置组件的 `importer.v2`、预设、缓存、部件、依赖、热重载，现有导入器迁移 — #198
- [x] A8 新源格式：glTF/GLB、JPEG、SVG、OGV — #199
- [x] A9 项目文件、特性标签与 `[when]`、`luna::run_project`，演示改由项目文件启动 — #200
- [x] A10 模块文件改用新格式：清单、文档、API 描述；移除 `toml` — #201
- [x] A11 契约文件与离线检查 — #202
- [x] A12 打包：包描述、烘焙、`.lpk`、挂载、`luna-asset` 工具，网页演示改用包 — #203

### C21 资源管理（R15，地图 #212）

- [x] S1 `luna-resource`：`ResourceRef` 与带预算、LRU、空闲淘汰的通用缓存；`luna.resource` 模块（设置、RAM 缓存、清扫系统、`resource.stats`、文档）— #215
- [x] S2 渲染器纹理进入 VRAM 缓存，mip 链进入 RAM 缓存；按存活材质固定，淘汰后按需重传 — #216
- [~] S3 文档、术语表、演示接线 — #217；演示场景下的测量（材质数、小预算下的常驻纹理字节）没有做，见 D 节 — #344

### C22 渲染技术种类对标（R17）

种类清单、每个种类做到哪一步见 `docs/research/rendering-techniques-inventory.md`，设计见 `docs/design/renderer.md`，决定见 ADR 0029–0035。一行勾选表示：该行所属的技术种类满足清单文档“Done when”一节写的完成条件，即所列的每项行为在三个后端上、在第二个视图里都有 GPU 测试显示，没做的部分在清单文档里写明不做。工单都已合并但完成条件没有满足的行标 `[~]`，写明还差什么、由哪个工单负责。括号里的种类编号是清单文档表格的行号。

- [~] 后期特效的其余分组（地图 #238，种类 14）：分影调范围调色 #239；胶片颗粒、色差、屏幕淡出 #240；眼部适应 #241；FXAA #242；景深 #243 已合并；完成条件未满足：之后新增的画面设置不能由体积混合 — #313；调色 LUT 没有做，做还是写明不做没有决定，没有负责工单
- [~] 渲染技术种类清单与第一批种类（地图 #244，种类 4、6、8、9 的第一批）：距离与高度雾、带太阳的天空 #245；方向光阴影贴图 #246；间接光的来源（决定）#247；来自天空的间接光与屏幕空间环境光遮蔽 #248 已合并；环境光遮蔽（种类 8）满足完成条件；阴影、间接光、雾没有满足，分别见下面的“级联阴影”“环境探针与预滤波天空”“大气、天空与雾”三行
- [~] 时域族（地图 #249，种类 15 与种类 12 的 TAA）：运动矢量 #250；TAA #251；运动模糊 #252 已合并；完成条件未满足：动态网格不保留上一帧的姿态，只带相机的运动，自己移动时没有速度也不模糊，没有负责工单
- [~] 反射（地图 #253，种类 7）：屏幕空间反射 #254；随机方向与时域 resolve #255；未命中时回退到天空 #256 已合并；完成条件未满足：命中点不在步进的两步之间细化、历史不按新帧裁剪、没有空间降噪 — #343；探针不从场景捕获 — #264
- [~] 透明（地图 #257，种类 10）：前向 pass 混合透明材质 #258；按深度切片从后往前 #259，切片冲突的修正 #265 已合并；完成条件没有满足，还差的部分见下面的“透明 II”行
- [~] 级联阴影（地图 #266，种类 4）：两级 #267；四级 #268；级联之间渐变 #269；按包围球拟合并按整纹素对齐，相机移动、转动时阴影边缘不爬动 #339 已合并；完成条件未满足：相机看不见的投射物不投影 — #338；点光源没有阴影 — #334；只有第一盏聚光灯投影，也没有写明的预算 — #347；镂空与透明表面投下整个三角形的影子 — #341
- [~] 环境探针与预滤波天空（地图 #260）：预滤波天空 #261、间接光读它的最粗 mip #262、粗糙反射按粗糙度回退 #263 已合并；探针组件已有，从场景捕获没有做 — #264
- [~] 贴花（地图 #277）：盒子贴花 #272、混合模式 #278 已合并；贴花纹理没有采样（#287 未实现即关闭）— #335
- [~] 透明 II（地图 #279）：扭曲 #280、透射 #281 已合并；相关工单：自发光贴图 #298，前向 pass 采样材质贴图 #299 #300 #301，贴图的透明度使表面透明 #302，镂空 #303 #304，点光源穿过玻璃两条路径一致 #308，切片内排序 #309，按三角形自身深度排序（嵌套的透明表面）#340；缺口 #341 #342
- [~] 大气、天空与雾（地图 #283）：雾散射太阳 #282、大气散射 #289、雾的辉光受阴影 #290、程序云层 #291 已合并；froxel 体积雾没有做 — #337
- [~] 抗锯齿（地图 #286，种类 12）：形态学抗锯齿 #293 已合并；相关工单：放大后锐化 #285 #294，三次滤波放大 #288；地图已关闭。完成条件要的三样（一种空间抗锯齿、一种时域抗锯齿、锐化）都已合并，各自的测试是否覆盖三个后端和第二个视图没有核对，核对后勾选
- [~] 其余渲染工单（不属于上面的地图，都已合并）：半透明光照模式 #270；渲染比例与放大 #271；深度调试视图 #273；锐化 #274；透明表面受点光源照明、受太阳阴影 #275；镜头光晕 #284；聚光灯 #295 #297；光照复杂度调试视图 #296；聚光灯阴影 #305；级联贴图跨帧保留 #311；白平衡 #312；按视图的光源网格 #314。“bindless 与 portable 路径的差异可见”#276 没有做，按不做关闭，不计入。这些工单所属的种类里完成条件没有满足的：直接光照（种类 5）— bindless 路径没有光源网格，前向 pass 不读网格 — #336；放大（种类 13）— 时域放大没有做，做还是写明不做没有决定，没有负责工单

### C23 实现审查（地图 #316）

- [x] 对资源管理、深化重构与渲染各种类的实现做审查并修复：审查 #317–#324，修复 #325–#333；审查后仍开着的缺口各有负责工单，记在 D 节
- [x] 多重间接绘制在任何设备上都有效：是否为一条 GPU 命令由后端决定（Vulkan 后端在设备没有 `multiDrawIndirect` 或数量超过 `maxDrawIndirectCount` 时逐块绘制，WebGPU 后端把数量交给 wgpu），没有对应的能力位 — #346
- [x] 导入的缓存键、资源键与“是否已是最新”的判定是可以直接调用和测试的函数；`Database` 的 `loaded`、`importing` 是私有字段，只经由方法和守卫写入 — #345

## D. 遗留缺口

工单的 Resolution 中记录、尚未关闭的缺口。负责工单关闭时从这里删除。

| 缺口 | 来源 | 负责 |
|---|---|---|
| 环境探针不从场景捕获：探针的辐射只是它的 `color` | 地图 #260 | #264 |
| 后期特效的 64 位覆盖掩码已满：之后加入的九个设置是 `RenderSettings` 字段，体积无法混合。审查中怀疑、尚未证实：脚本写不了掩码 bit 31 以上的位 | 地图 #228，审查 #319 | #313 |
| 点光源不投射阴影 | #307 #310（未实现即关闭） | #334 |
| 贴花纹理没有采样，贴花只有纯色 | #287（未实现即关闭） | #335 |
| bindless 路径没有光源网格，光照 pass 每个像素遍历全部光源 | #314 | #336 |
| 没有 froxel 体积雾：雾只沿视线做解析积分，只受太阳照亮 | 地图 #283 | #337 |
| 阴影的投射体取自相机的可见三角形表：视锥外、背向相机、被遮挡的几何体和动态网格都不投射阴影 | #246（ADR 0030），审查 #320 | #338 |
| 一个深度切片超过 1024 个透明三角形时，多出的不绘制（计入 `dropped_transparent_triangles`）；相交的透明三角形、比两个表面间距还大的三角形仍按三角形中心的深度混合 | 地图 #257 #279，审查 #321 | #340 |
| 透明表面与镂空表面按整个三角形投射实心阴影 | 审查 #321 | #341 |
| 扭曲表面显示的是前向 pass 之前的画面副本，它后面的透明表面消失 | #280，审查 #321 | #342 |
| 屏幕空间反射没有空间降噪、没有历史钳制、没有命中点细化 | 地图 #253，审查 #320 | #343 |
| 资源缓存：bindless 路径的淘汰、wgpu 与 Vulkan 后端、设备释放时仍有常驻条目，这三处没有测试；演示场景下的测量没有做 | 地图 #212（#217），审查 #317 | #344 |
| 只有帧里第一盏聚光灯投射阴影 | #305 | #347 |

已知且接受的偏差（不算缺口）：
- 动态网格（软体渲染）没有纹理坐标、没有 GPU 缓冲顶点源、没有剔除，索引每帧重传；需求只要求软体可见且命令数与规模无关，这些是以后的优化。演示里的绳子末端打折来自绳子模拟本身（只有边约束、没有弯曲约束），与 Jolt 的同类设置一致。
- CCD 只处理直线运动，高速旋转的物体仍可能穿透，Jolt 也一样。
- 40×40 布料在测地距离恰好相等时，LRA 约束的顺序和 Jolt 不同，因为 Jolt 的构建用了 FMA。
- 排序中键值相等的元素，顺序可能和 Jolt 不同。
- 软体的查询视图（SoftBodyShape）在每次更新后刷新，`vertices_mut()` 直接改的位置要到下次更新才能被查询看到。
- 头发：模拟子集用固定种子 xorshift 选取（Jolt 用 mt19937）；头皮最近三角形用暴力搜索；网格耦合场景 1 秒后与 Jolt 相差 2.8e-3（定点舍入放大）。
- Gear、RackAndPinion 读取搭档铰链/滑块刚体的位姿取自步进开始时，而不是实时值；搭档固定时与 Jolt 一致。
- 布娃娃样例的验收里，运动学、软关键帧、骨架映射和堆叠测试经 ObjectStream 加载 Jolt 的 `Human.tof` 及动画资产；约束类型、二进制存档和动力驱动测试仍用代码生成的人体（Jolt 的 `RagdollLoader::sCreate`）和程序生成的走路动画；`RagdollSettings` 的二进制保存总是包含形状和碰撞组过滤器。
- ObjectStream：没有保留形状设置的刚体由已构建的形状反推设置（凸包丢失输入点顺序和容差，复合形状子形状位置可能差最后一位）；无法反推的网格、高度场和用户形状写为空形状，读回时报错，与 Jolt 一致。
- Mesh、HeightField、Plane 的浸没体积为 0：Jolt 也不支持（断言 "Not supported"）。
- `from_physics_world` 跳过路径约束和载具：Jolt 的路径约束不给出设置，场景也只收两体约束。
- 通过校验但取值极端的数据（例如离刚体很远的约束点）仍可能让模拟发散成 NaN，debug 构建里会触发断言；Jolt 在 debug 构建里同样断言。release 下长时间模糊测试全部通过。
- 载具对照场景里锁死后轮刹车的阶段是混沌的（1e-7 m/s 的初速扰动在 9 秒后差 8 cm），7–9 秒处与不用 FMA 的 Jolt 构建差 3–5 cm；之前的落地侧倾已修复（位置求解对每个轮子都用修正前的车身位姿）。

明确不做：
- [-] 软件光栅化（64 位原子）。设计上是可选层级，"never required"，见 `docs/design/virtual-geometry-runtime.md`。
- [-] 虚拟几何体流式加载。v1 全部常驻，资产格式保留了以后做流式的可能，同上文档。
- [-] NativeMenu 全局菜单：只有 macOS 提供，本引擎的目标平台（Linux/Windows 原生、浏览器）没有对应设施；MenuBar 照常嵌入绘制，与 Godot 在这些平台上的行为一致。
- [-] Graphite 整形：没有 Rust 实现（HarfRust 也不支持），Graphite 字体极少见。
- [-] AccessKit 网页适配器：AccessKit 没有网页适配器，Godot 在网页上也没有无障碍；网页端用 aria-live 和文本桥（U40）。

## E. 最终验收

每一行写明它上次运行时的提交。不是在当前提交上运行的行标 `[~]`，由最终验收复跑（另一张工单）在当前提交上重跑、附上日志后再勾选。

- [~] `cargo test --workspace` 全绿 — 上次记录：release 1124 个测试通过，0 失败（`fc6b5e80`，2026-11-05）；debug 2993 个通过，0 失败，24 个忽略（R11-44 复跑，`33a7573c`，2026-11-08）。此后各工单合并前跑的是 debug 的 `cargo test-all`（整个工作区，开 Vulkan 特性）；release 此后没有运行记录
- [~] luna-physics 五种特性配置全绿（default、double-precision、cross-platform-deterministic、object-layer-u32、全部；各 663 个，确定性配置另含原生对 wasm32 的逐帧对照）— 上次运行于 `fc6b5e80`（2026-11-05）。`cargo test-all` 只跑默认配置，原生对 wasm32 的逐帧对照在默认配置下是被忽略的测试
- [~] `cargo clippy --workspace --all-targets -D warnings`（默认、开 Vulkan 特性、luna-physics 全特性）、`cargo fmt --check` — 三种配置上次一起运行于 `fc6b5e80`（2026-11-05）。此后各工单合并前跑 `cargo clippy-all`（开 Vulkan 特性）和 `cargo fmt --all -- --check`；默认特性和 luna-physics 全特性两种配置此后没有运行记录
- [~] wasm32 构建：luna-demo、luna-physics、luna-physics-module、luna-physics-hair、luna-renderer、luna-ecs、luna-vgeo、hot-counter（R11-44 另含 luna、luna-app、luna-ui、luna-logic、luna-scene、luna-video、luna-example-gameplay）— 上次运行于 `70da7d39`（2026-11-08，R11-44）；此后没有全部十五个 crate 的构建记录，这期间新增的着色器没有在浏览器里编译过
- [~] luna-ecs 在 Miri（Tree Borrows）下通过 — 上次运行于 `fc6b5e80`（2026-11-05）
- [~] Vulkan 在 Khronos 校验层下无报错；bindless 与 portable 图像一致（测试容差：最多 4 个像素差 1 级）— 上次运行于 `fc6b5e80`（2026-11-05），设备是 B580 与 lavapipe，加载器日志确认层已加载。现在的构建机是 NVIDIA GeForce RTX 5090 D v2，装有校验层，`cargo test-all` 的 Vulkan 测试在它上面跑；缺层时测试照样通过，要等构建机的 `env.sh` 设置 `LUNA_VK_REQUIRE`（见 AGENTS.md）之后缺层才是错误。B580 和 lavapipe 上此后没有通过的记录
- [~] 原生 demo（wgpu、Vulkan）和 Chrome WebGPU demo 实跑，全程通过 MCP 驱动，有截图，包括物理（`mcp_smoke.py`、`browser_smoke.py` 均 ok；刚体、关节链、角色、布料、绳子、汽车、布娃娃、头发、软体网格、调试绘制、无 GPU 超时）— 上次运行于 `fc6b5e80`（2026-11-05）
- [~] C 冒烟程序通过（`-Wall -Wextra -Werror`）— 上次单独记录于 `fc6b5e80`（2026-11-05）；它也是 `cargo test-all` 里的一个测试（`crates/luna-capi/tests/c_smoke.rs`）
- [~] 文档与代码一致：requirements、design、README、GLOSSARY、demo.md — 上次独立审查并修正于 `fc6b5e80`（2026-11-05）；此后的两次审查（#324、#357）又找到不一致，修正在地图 #349 的工单里
- [~] 地图 #1 的全部子工单关闭（57 个）；本清单 A–D 节还没有全部完成：A 的 R14 与 R17、C21–C23 里未勾选的项、D 节的缺口
